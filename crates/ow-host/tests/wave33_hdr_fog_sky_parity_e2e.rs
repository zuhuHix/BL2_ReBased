//! Wave 33-A (`w33-hdr-fog-sky`) synthetic unit + Naga/WGSL + headless-`wgpu` `Rgba16Float` GPU
//! E2E verification for:
//! 1. Static Mesh / Sky / `fs_sm3_dynamic_lights` / Aurora HDR headroom (`#1053` BUG A Part 2):
//!    BasePass (`SkyLight/LightMap + baked static fill + emissive`) strictly clamped to `[0.0, 4.0]`
//!    while additive `DominantDirectionalLight + DynamicLights + Specular + HeightFog` (plus sky
//!    dome & aurora ribbons) accumulate up to the finite `16.0` HDR safety ceiling (`>= 14.0`,
//!    `UNVERIFIED`) with zero NaN/Inf/negative radiance.
//! 2. Fullscreen `HeightFog` (`fs_height_fog`) directional sun inscattering phase via
//!    `HeightFogUniforms.sun_info`: sunward hemisphere boosts warm sunlit horizon haze vs
//!    anti-sunward while `sun_info == vec4(0.0)` (or `sun_info.w <= 0.0`) remains bit-identical
//!    (`UNVERIFIED` scattering curve constants).
//! 3. Sky dome double-sun-spot suppression when cooked `Mat_SkyTimeOfDay_Master` `s_spot` is active,
//!    and `LightMode::None` fallback static mesh indoor sky occlusion / `raw_sky_lower.w`
//!    attenuation + zero/NaN sky uniform sanitization (`UNVERIFIED`).
//! 4. Strict `GLOBALS_BYTES == 480` and `HEIGHT_FOG_UNIFORM_BYTES == 208` layout invariants.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use std::sync::{Arc, Mutex};

use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::render::{
    BASEPASS_HDR_CEILING, DEPTH_FORMAT, LIGHTS_BUFFER_BYTES, SCENE_HDR_FORMAT,
    SCENE_HDR_SAFETY_CEILING, globals_uniform_bytes, height_fog_uniform_bytes_len,
    height_fog_wgsl_source, scene_wgsl_source,
};
use wgpu::util::DeviceExt;

const MATERIAL_BYTES: usize = 18 * 16;
const INSTANCE_BYTES: u64 = 176;
const VERTEX_BYTES: u64 = 56;
const VERTEX_LIGHT_BYTES: u64 = 16;

/// Serializes ALL headless `wgpu` tests (with poison recovery) so Windows WARP / D3D12 software
/// adapters never race under concurrent adapter/device initialization.
static GPU_LOCK: Mutex<()> = Mutex::new(());

type ValidationErrors = Arc<Mutex<Vec<String>>>;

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
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave33-hdr-fog-sky-e2e"),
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

/// Decodes IEEE-754 binary16 (FP16) bits to `f32` for exact `Rgba16Float` GPU readback checks.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x03FF);
    if exp == 0 {
        if frac == 0 {
            f32::from_bits(sign)
        } else {
            let mut m = frac;
            let mut e = -14i32;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            let mant = (m & 0x03FF) << 13;
            let exp_bits = ((e + 127) as u32) << 23;
            f32::from_bits(sign | exp_bits | mant)
        }
    } else if exp == 0x1F {
        f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
    } else {
        let exp_bits = (exp + 112) << 23;
        f32::from_bits(sign | exp_bits | (frac << 13))
    }
}

fn decode_rgba16f(raw: &[u8], width: u32, height: u32, padded_row: usize) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height as usize {
        let row = &raw[y * padded_row..y * padded_row + (width as usize) * 8];
        for px in row.chunks_exact(8) {
            out.push([
                f16_to_f32(u16::from_le_bytes([px[0], px[1]])),
                f16_to_f32(u16::from_le_bytes([px[2], px[3]])),
                f16_to_f32(u16::from_le_bytes([px[4], px[5]])),
                f16_to_f32(u16::from_le_bytes([px[6], px[7]])),
            ]);
        }
    }
    out
}

fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

fn pixel_bits_eq(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0].to_bits() == b[0].to_bits()
        && a[1].to_bits() == b[1].to_bits()
        && a[2].to_bits() == b[2].to_bits()
        && a[3].to_bits() == b[3].to_bits()
}

#[derive(Clone, Copy)]
struct TestGlobalsCfg {
    vp: Mat4,
    sun_dir: [f32; 3],
    sun_rgb: [f32; 3],
    sky_upper: [f32; 3],
    sky_lower: [f32; 3],
    exposure: f32,
    camera_pos: [f32; 3],
    sunlit_glow: f32,
    sky_brightness: f32,
    cloud_brightness: f32,
    sun_spot_brightness: f32,
    aurora_intensity: f32,
    raw_sky_upper: [f32; 3],
    raw_sky_lower: [f32; 3],
    indoor_sky_atten: f32,
}

impl TestGlobalsCfg {
    fn new(vp: Mat4) -> Self {
        Self {
            vp,
            sun_dir: [0.0, 0.0, 1.0],
            sun_rgb: [0.0; 3],
            sky_upper: [0.0; 3],
            sky_lower: [0.0; 3],
            exposure: 1.0,
            camera_pos: [0.0; 3],
            sunlit_glow: 0.0,
            sky_brightness: 1.0,
            cloud_brightness: 0.0,
            sun_spot_brightness: 2.0,
            aurora_intensity: 0.0,
            raw_sky_upper: [0.0; 3],
            raw_sky_lower: [0.0; 3],
            indoor_sky_atten: 0.0,
        }
    }

    fn pack(&self) -> [u8; 480] {
        let mut out = [0u8; 480];
        let mut pos = 0usize;
        let push_mat = |out: &mut [u8], pos: &mut usize, m: &Mat4| {
            for col in &m.cols {
                for &v in col {
                    out[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
                    *pos += 4;
                }
            }
        };
        let push_row = |out: &mut [u8], pos: &mut usize, r: [f32; 4]| {
            for v in r {
                out[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
                *pos += 4;
            }
        };
        push_mat(&mut out, &mut pos, &self.vp);
        push_row(&mut out, &mut pos, [self.sun_dir[0], self.sun_dir[1], self.sun_dir[2], 0.0]);
        push_row(&mut out, &mut pos, [self.sun_rgb[0], self.sun_rgb[1], self.sun_rgb[2], 0.0]);
        push_row(&mut out, &mut pos, [self.sky_upper[0], self.sky_upper[1], self.sky_upper[2], 0.0]);
        push_row(&mut out, &mut pos, [self.sky_lower[0], self.sky_lower[1], self.sky_lower[2], 0.0]);
        push_row(&mut out, &mut pos, [self.exposure, 0.0, 0.0, 0.0]);
        push_row(&mut out, &mut pos, [self.camera_pos[0], self.camera_pos[1], self.camera_pos[2], 0.0]);
        push_row(&mut out, &mut pos, [0.0; 4]); // fog_color
        push_row(&mut out, &mut pos, [0.0; 4]); // rim_color
        push_row(&mut out, &mut pos, [0.0; 4]); // fog2_color_max
        push_row(&mut out, &mut pos, [0.0; 4]); // fog2_params
        push_row(&mut out, &mut pos, [0.0; 4]); // fog2_extra
        push_row(&mut out, &mut pos, [1.0, 1.0, 1.0, 0.0]); // lightmap_tint
        push_mat(&mut out, &mut pos, &Mat4::IDENTITY); // shadow_view_proj
        push_row(&mut out, &mut pos, [0.0, 0.0005, 1.0 / 2048.0, 0.0]); // shadow_params
        push_row(&mut out, &mut pos, [self.aurora_intensity, 0.0, 0.0, 0.0]); // celestial_a
        push_row(&mut out, &mut pos, [1.0, self.sunlit_glow, 0.0, 0.20109]); // celestial_b
        push_row(&mut out, &mut pos, [1.0, 1.0, 1.0, 0.0]); // sky_tint
        push_row(&mut out, &mut pos, [1.0, 1.0, 1.0, 1.0]); // tod_spec_sdf
        push_row(&mut out, &mut pos, [0.0, 1.0, 0.0, 0.0]); // sdf_sky_ctrl
        push_row(
            &mut out,
            &mut pos,
            [self.sky_brightness, self.cloud_brightness, self.sun_spot_brightness, 0.0],
        );
        push_row(&mut out, &mut pos, [1.0, 0.0, 0.0, 0.0]); // cam_fwd_ctrl
        push_row(&mut out, &mut pos, [self.raw_sky_upper[0], self.raw_sky_upper[1], self.raw_sky_upper[2], 0.0]);
        push_row(
            &mut out,
            &mut pos,
            [self.raw_sky_lower[0], self.raw_sky_lower[1], self.raw_sky_lower[2], self.indoor_sky_atten],
        );
        assert_eq!(pos, 480);
        out
    }
}

fn pack_material(
    color: [f32; 3],
    emissive: [f32; 3],
    is_sky: bool,
    mat_flags: u32,
    sky_brightness: f32,
) -> [u8; MATERIAL_BYTES] {
    let mut rows = [[0.0f32; 4]; 18];
    rows[0] = [color[0], color[1], color[2], 1.0];
    rows[1] = [0.33, 0.0, 0.0, 0.0]; // opaque lit
    rows[2] = [0.5, sky_brightness, 0.0, 0.0]; // sky params
    rows[3] = [if is_sky { 1.0 } else { 0.0 }, mat_flags as f32, 0.0, 0.0];
    rows[4] = [emissive[0], emissive[1], emissive[2], 0.0];
    rows[5] = [0.0, 0.0, 0.0, 16.0];
    let mut out = [0u8; MATERIAL_BYTES];
    for (i, r) in rows.iter().enumerate() {
        for (j, &v) in r.iter().enumerate() {
            let off = (i * 4 + j) * 4;
            out[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    out
}

fn pack_instance(light_mode: f32, shadow_mode: f32) -> [u8; INSTANCE_BYTES as usize] {
    let rows: [[f32; 4]; 11] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0, 1.0, light_mode],
        [1.0, 1.0, 1.0, shadow_mode],
    ];
    let mut out = [0u8; INSTANCE_BYTES as usize];
    for (i, r) in rows.iter().enumerate() {
        for (j, &v) in r.iter().enumerate() {
            let off = (i * 4 + j) * 4;
            out[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    out
}

fn pack_single_point_light(pos: [f32; 3], radius: f32, color: [f32; 3], is_static_baked: bool) -> Vec<u8> {
    let mut buf = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    buf[0..4].copy_from_slice(&1u32.to_le_bytes());
    let inv_r = if radius > 0.0 { 1.0 / radius } else { 0.0 };
    let words: [f32; 16] = [
        pos[0],
        pos[1],
        pos[2],
        inv_r,
        color[0],
        color[1],
        color[2],
        0.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        1.0,
        2.0,
        if is_static_baked { 1.0 } else { 0.0 },
        0.0,
    ];
    for (i, w) in words.iter().enumerate() {
        let off = 16 + i * 4;
        buf[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
    buf
}

struct HdrSceneHarness {
    fs_main_pipe: wgpu::RenderPipeline,
    sm3_dyn_pipe: wgpu::RenderPipeline,
    globals_buf: wgpu::Buffer,
    lights_buf: wgpu::Buffer,
    mat_buf: wgpu::Buffer,
    inst_buf: wgpu::Buffer,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    vlight_buf: wgpu::Buffer,
    bg0: wgpu::BindGroup,
    bg1_layout: wgpu::BindGroupLayout,
    bg2: wgpu::BindGroup,
    repeat_sampler: wgpu::Sampler,
    clamp_sampler: wgpu::Sampler,
    flat_nrm_view: wgpu::TextureView,
    white_view: wgpu::TextureView,
    black_view: wgpu::TextureView,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    size: (u32, u32),
    padded_row: u64,
}

impl HdrSceneHarness {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, size: (u32, u32)) -> Self {
        let unpadded_row = u64::from(size.0) * 8; // Rgba16Float = 8 bytes/px
        let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let padded_row = unpadded_row.div_ceil(align) * align;

        let make_1x1 = |label: &str, rgba: [u8; 4]| -> wgpu::TextureView {
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &rgba,
            );
            tex.create_view(&Default::default())
        };

        let white_view = make_1x1("w33 white", [255, 255, 255, 255]);
        let black_view = make_1x1("w33 black", [0, 0, 0, 255]);
        let flat_nrm_view = make_1x1("w33 flat_nrm", [128, 128, 255, 255]);
        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w33 shadow"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let shadow_view = shadow_tex.create_view(&Default::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w33 shadow cmp"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w33 repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w33 clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let smp_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform_entry = |binding: u32, vis: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };

        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w33 bgl0"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let bg1_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w33 bgl1"),
            entries: &[
                tex_entry(0),
                smp_entry(1),
                tex_entry(2),
                uniform_entry(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
                smp_entry(4),
                tex_entry(5),
                tex_entry(6),
                tex_entry(7),
            ],
        });
        let bgl2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w33 bgl2"),
            entries: &[tex_entry(0), tex_entry(1), tex_entry(2), smp_entry(3)],
        });

        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w33 globals"),
            size: globals_uniform_bytes(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w33 lights"),
            size: LIGHTS_BUFFER_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mat_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w33 mat"),
            size: MATERIAL_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w33 bg0"),
            layout: &bgl0,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: lights_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&shadow_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&shadow_sampler) },
            ],
        });
        let bg2 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w33 bg2"),
            layout: &bgl2,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&black_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&black_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&white_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&clamp_sampler) },
            ],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w33 scene shader"),
            source: wgpu::ShaderSource::Wgsl(scene_wgsl_source().into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("w33 pl"),
            bind_group_layouts: &[Some(&bgl0), Some(&bg1_layout), Some(&bgl2)],
            immediate_size: 0,
        });

        let make_pipe = |label: &str, entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_BYTES,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &[
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 24, shader_location: 2 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 32, shader_location: 10 },
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &[
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 3 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 4 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 32, shader_location: 5 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 48, shader_location: 6 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 64, shader_location: 7 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 80, shader_location: 8 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 96, shader_location: 9 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 112, shader_location: 11 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 128, shader_location: 12 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 144, shader_location: 13 },
                                wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 160, shader_location: 14 },
                            ],
                        }),
                        Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_LIGHT_BYTES,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &[wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Uint32x4,
                                offset: 0,
                                shader_location: 15,
                            }],
                        }),
                    ],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let fs_main_pipe = make_pipe("w33 fs_main pipe", "fs_main");
        let sm3_dyn_pipe = make_pipe("w33 sm3_dyn pipe", "fs_sm3_dynamic_lights");

        // Large vertical quad at x = 200 facing -X (normal = [-1, 0, 0]).
        let quad_verts: [[f32; 14]; 4] = [
            [200.0, -250.0, -250.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0],
            [200.0,  250.0, -250.0, -1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0],
            [200.0,  250.0,  250.0, -1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0],
            [200.0, -250.0,  250.0, -1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0],
        ];
        let mut vb_bytes = Vec::with_capacity(4 * VERTEX_BYTES as usize);
        for v in quad_verts {
            for f in v {
                vb_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w33 vb"),
            contents: &vb_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let mut ib_bytes = Vec::with_capacity(24);
        for i in indices {
            ib_bytes.extend_from_slice(&i.to_le_bytes());
        }
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w33 ib"),
            contents: &ib_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });
        let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w33 inst"),
            size: INSTANCE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vlight_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w33 vlight"),
            contents: &[0u8; 4 * VERTEX_LIGHT_BYTES as usize],
            usage: wgpu::BufferUsages::VERTEX,
        });

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w33 hdr target"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w33 depth"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w33 readback"),
            size: padded_row * u64::from(size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Self {
            fs_main_pipe,
            sm3_dyn_pipe,
            globals_buf,
            lights_buf,
            mat_buf,
            inst_buf,
            vb,
            ib,
            vlight_buf,
            bg0,
            bg1_layout,
            bg2,
            repeat_sampler,
            clamp_sampler,
            flat_nrm_view,
            white_view,
            black_view,
            target,
            target_view,
            depth_view,
            readback,
            size,
            padded_row,
        }
    }

    fn make_bg1(
        &self,
        device: &wgpu::Device,
        colour_view: &wgpu::TextureView,
        data_view: &wgpu::TextureView,
        emissive_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w33 bg1"),
            layout: &self.bg1_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(colour_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.repeat_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(data_view) },
                wgpu::BindGroupEntry { binding: 3, resource: self.mat_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.clamp_sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&self.flat_nrm_view) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(emissive_view) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&self.black_view) },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        use_sm3_dyn: bool,
        globals: &[u8; 480],
        lights: &[u8],
        mat: &[u8; MATERIAL_BYTES],
        inst: &[u8; INSTANCE_BYTES as usize],
        bg1: &wgpu::BindGroup,
    ) -> Vec<[f32; 4]> {
        queue.write_buffer(&self.globals_buf, 0, globals);
        queue.write_buffer(&self.lights_buf, 0, lights);
        queue.write_buffer(&self.mat_buf, 0, mat);
        queue.write_buffer(&self.inst_buf, 0, inst);

        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w33 hdr pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(if use_sm3_dyn { &self.sm3_dyn_pipe } else { &self.fs_main_pipe });
            pass.set_bind_group(0, &self.bg0, &[]);
            pass.set_bind_group(1, bg1, &[]);
            pass.set_bind_group(2, &self.bg2, &[]);
            pass.set_vertex_buffer(0, self.vb.slice(..));
            pass.set_vertex_buffer(1, self.inst_buf.slice(..));
            pass.set_vertex_buffer(2, self.vlight_buf.slice(..));
            pass.set_index_buffer(self.ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..6, 0, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_row as u32),
                    rows_per_image: Some(self.size.1),
                },
            },
            wgpu::Extent3d {
                width: self.size.0,
                height: self.size.1,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);

        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let pixels = decode_rgba16f(&mapped, self.size.0, self.size.1, self.padded_row as usize);
        drop(mapped);
        self.readback.unmap();
        pixels
    }
}

fn pack_height_fog_uniforms(
    inv_vp: &Mat4,
    eye: [f32; 3],
    cam_fwd: [f32; 3],
    size: (u32, u32),
    fog_color: [f32; 3],
    fog_max_opacity: f32,
    fog_density: f32,
    sun_info: [f32; 4],
) -> [u8; 208] {
    let mut out = [0u8; 208];
    let mut pos = 0usize;
    for col in &inv_vp.cols {
        for &v in col {
            out[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
            pos += 4;
        }
    }
    let rows: [[f32; 4]; 9] = [
        [eye[0], eye[1], eye[2], 0.0],
        [cam_fwd[0], cam_fwd[1], cam_fwd[2], 20_000.0],
        [fog_color[0], fog_color[1], fog_color[2], fog_max_opacity],
        [fog_density, 0.0, 0.0, 100_000.0],
        [0.0, size.0 as f32, size.1 as f32, 0.0],
        [0.0; 4],
        [0.0; 4],
        [0.0, 0.0, 10.0, 0.0],
        sun_info,
    ];
    for r in rows {
        for v in r {
            out[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
            pos += 4;
        }
    }
    assert_eq!(pos, 208);
    out
}

fn run_height_fog_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: (u32, u32),
    depth_clear: f32,
    uniform_bytes: &[u8; 208],
) -> Vec<[f32; 4]> {
    let unpadded_row = u64::from(size.0) * 8;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded_row = unpadded_row.div_ceil(align) * align;

    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w33 fog depth"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let depth_view = depth_tex.create_view(&Default::default());

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w33 fog target"),
        size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SCENE_HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&Default::default());

    let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("w33 fog uniform"),
        contents: uniform_bytes,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w33 fog bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("w33 fog bg"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&depth_view) },
            wgpu::BindGroupEntry { binding: 1, resource: ubuf.as_entire_binding() },
        ],
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w33 height fog shader"),
        source: wgpu::ShaderSource::Wgsl(height_fog_wgsl_source().into()),
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w33 fog pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w33 fog pipe"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_height_fog"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_height_fog"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_HDR_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w33 fog readback"),
        size: padded_row * u64::from(size.1),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut enc = device.create_command_encoder(&Default::default());
    // Initialize depth texture to `depth_clear`.
    {
        let _dpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w33 fog depth clear"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(depth_clear),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
    }
    // Run fullscreen fs_height_fog directly to inspect exact `(inscatter.rgb, t_total)`.
    {
        let mut fpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w33 fog draw"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        fpass.set_pipeline(&pipe);
        fpass.set_bind_group(0, &bg, &[]);
        fpass.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row as u32),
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

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let pixels = decode_rgba16f(&mapped, size.0, size.1, padded_row as usize);
    drop(mapped);
    readback.unmap();
    pixels
}

#[test]
fn wgsl_shaders_compile_cleanly_and_globals_is_480_bytes() {
    assert_eq!(globals_uniform_bytes(), 480);
    assert_eq!(height_fog_uniform_bytes_len(), 208);
    assert_eq!(BASEPASS_HDR_CEILING, 4.0);
    assert_eq!(SCENE_HDR_SAFETY_CEILING, 16.0);

    let scene_src = scene_wgsl_source();
    let fog_src = height_fog_wgsl_source();

    // Static safety audit across both shaders (zero unguarded pow, zero bare normalize).
    for (name, src) in [("scene", scene_src), ("height_fog", fog_src)] {
        for (idx, line) in src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let mut cur = code;
            while let Some(pos) = cur.find("pow(") {
                let after = &cur[pos + 4..];
                assert!(
                    after.starts_with("max(") || after.starts_with("cos_safe"),
                    "unguarded pow() in {name} line {}: {}",
                    idx + 1,
                    line.trim()
                );
                cur = after;
            }
            let mut ncur = code;
            while let Some(pos) = ncur.find("normalize(") {
                let prev = if pos > 0 { ncur.as_bytes()[pos - 1] } else { b' ' };
                assert!(
                    prev.is_ascii_alphanumeric() || prev == b'_',
                    "bare normalize() in {name} line {}: {}",
                    idx + 1,
                    line.trim()
                );
                ncur = &ncur[pos + 10..];
            }
        }
    }

    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };
    let _scene_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w33 validate scene wgsl"),
        source: wgpu::ShaderSource::Wgsl(scene_src.into()),
    });
    let _fog_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w33 validate height_fog wgsl"),
        source: wgpu::ShaderSource::Wgsl(fog_src.into()),
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert_no_gpu_errors(&errors);
}

#[test]
fn fs_main_clamps_basepass_to_4_and_allows_additive_hdr_up_to_16_without_nan_gpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let size = (16u32, 16u32);
    let h = HdrSceneHarness::new(&device, &queue, size);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).expect("vp");
    let bg1 = h.make_bg1(&device, &h.white_view, &h.black_view, &h.white_view);
    let inst = pack_instance(0.0, 0.0);
    let zero_lights = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    let center = (size.1 / 2 * size.0 + size.0 / 2) as usize;

    // (a) BasePass only (high SkyLight + high emissive, zero sun, zero dynamic lights) MUST clamp to <= 4.0.
    let mut g_base = TestGlobalsCfg::new(vp);
    g_base.sky_upper = [8.0, 9.0, 10.0];
    g_base.sky_lower = [8.0, 9.0, 10.0];
    let mat_emissive = pack_material([1.0, 1.0, 1.0], [6.0, 6.0, 6.0], false, 0, 1.0);
    let px_base = h.render(
        &device,
        &queue,
        false,
        &g_base.pack(),
        &zero_lights,
        &mat_emissive,
        &inst,
        &bg1,
    )[center];
    for ch in &px_base[..3] {
        assert!(
            ch.is_finite() && *ch >= 3.95 && *ch <= BASEPASS_HDR_CEILING + 0.01,
            "BasePass-only pixel must clamp strictly to 4.0, got {px_base:?}"
        );
    }

    // (b) BasePass (sky ~2.0) + additive DominantDirectionalLight (sun ~7.0 facing normal [-1,0,0])
    //     + dynamic point light MUST exceed 4.0 and stay <= 16.0.
    let mut g_sun = TestGlobalsCfg::new(vp);
    g_sun.sun_dir = [-1.0, 0.0, 0.0];
    g_sun.sun_rgb = [7.0, 6.5, 6.0];
    g_sun.sky_upper = [4.0, 4.0, 4.0];
    g_sun.sky_lower = [4.0, 4.0, 4.0];
    let mat_lit = pack_material([1.0, 1.0, 1.0], [0.0; 3], false, 0, 1.0);
    let dyn_light = pack_single_point_light([150.0, 0.0, 0.0], 500.0, [4.0, 3.5, 3.0], false);
    let px_sun = h.render(
        &device,
        &queue,
        false,
        &g_sun.pack(),
        &dyn_light,
        &mat_lit,
        &inst,
        &bg1,
    )[center];
    for ch in &px_sun[..3] {
        assert!(
            ch.is_finite() && *ch > 8.0 && *ch <= SCENE_HDR_SAFETY_CEILING,
            "sunlit + dynamic HDR pixel must exceed 4.0 and stay <= 16.0, got {px_sun:?}"
        );
    }

    // (c) Extreme additive sun clamps cleanly at SCENE_HDR_SAFETY_CEILING (16.0).
    let mut g_extreme = g_sun;
    g_extreme.sun_rgb = [60.0, 60.0, 60.0];
    let px_cap = h.render(
        &device,
        &queue,
        false,
        &g_extreme.pack(),
        &dyn_light,
        &mat_lit,
        &inst,
        &bg1,
    )[center];
    for ch in &px_cap[..3] {
        assert!(
            ch.is_finite() && (*ch - SCENE_HDR_SAFETY_CEILING).abs() <= 0.05,
            "extreme additive radiance must clamp cleanly to 16.0, got {px_cap:?}"
        );
    }

    // (d) NaN / +/-Inf / negative inputs produce strictly finite non-negative radiance <= 16.0.
    let mut g_bad = TestGlobalsCfg::new(vp);
    g_bad.sun_dir = [-1.0, 0.0, 0.0];
    g_bad.sun_rgb = [f32::NAN, f32::INFINITY, -5.0];
    g_bad.sky_upper = [f32::NEG_INFINITY, f32::NAN, 1.0];
    g_bad.sky_lower = [f32::NAN, -2.0, f32::INFINITY];
    g_bad.exposure = f32::NAN;
    let mat_bad = pack_material([1.0, 1.0, 1.0], [f32::NAN, f32::INFINITY, -1.0], false, 0, 1.0);
    let px_bad = h.render(
        &device,
        &queue,
        false,
        &g_bad.pack(),
        &zero_lights,
        &mat_bad,
        &inst,
        &bg1,
    );
    for (idx, px) in px_bad.iter().enumerate() {
        for ch in px {
            assert!(
                ch.is_finite() && *ch >= 0.0 && *ch <= SCENE_HDR_SAFETY_CEILING,
                "NaN/Inf/neg test pixel {idx} leaked invalid radiance: {px:?}"
            );
        }
    }
    assert_no_gpu_errors(&errors);
}

#[test]
fn fs_sm3_dynamic_lights_accumulates_above_4_up_to_16_and_sanitizes_nan_gpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let size = (16u32, 16u32);
    let h = HdrSceneHarness::new(&device, &queue, size);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).expect("vp");
    let bg1 = h.make_bg1(&device, &h.white_view, &h.black_view, &h.black_view);
    let inst = pack_instance(0.0, 0.0);
    let mat = pack_material([1.0, 1.0, 1.0], [0.0; 3], false, 0, 1.0);
    let g = TestGlobalsCfg::new(vp);
    let center = (size.1 / 2 * size.0 + size.0 / 2) as usize;

    // Bright runtime dynamic light exceeds old 4.0 ceiling cleanly.
    let bright_light = pack_single_point_light([160.0, 0.0, 0.0], 500.0, [10.0, 9.0, 8.0], false);
    let px_mid = h.render(&device, &queue, true, &g.pack(), &bright_light, &mat, &inst, &bg1)[center];
    assert!(
        px_mid[0].is_finite() && px_mid[0] > 6.0 && px_mid[0] <= SCENE_HDR_SAFETY_CEILING,
        "fs_sm3_dynamic_lights must accumulate above 4.0 up to 16.0, got {px_mid:?}"
    );

    // Extreme light clamps cleanly at 16.0.
    let extreme_light = pack_single_point_light([160.0, 0.0, 0.0], 500.0, [90.0, 90.0, 90.0], false);
    let px_cap = h.render(&device, &queue, true, &g.pack(), &extreme_light, &mat, &inst, &bg1)[center];
    for ch in &px_cap[..3] {
        assert!(
            ch.is_finite() && (*ch - SCENE_HDR_SAFETY_CEILING).abs() <= 0.05,
            "fs_sm3_dynamic_lights extreme light must clamp to 16.0, got {px_cap:?}"
        );
    }

    // NaN/Inf/negative light color produces finite non-negative output.
    let bad_light = pack_single_point_light(
        [160.0, 0.0, 0.0],
        500.0,
        [f32::NAN, f32::INFINITY, -10.0],
        false,
    );
    let px_bad = h.render(&device, &queue, true, &g.pack(), &bad_light, &mat, &inst, &bg1)[center];
    for ch in &px_bad[..3] {
        assert!(
            ch.is_finite() && *ch >= 0.0 && *ch <= SCENE_HDR_SAFETY_CEILING,
            "fs_sm3_dynamic_lights must sanitize NaN/Inf/neg, got {px_bad:?}"
        );
    }
    assert_no_gpu_errors(&errors);
}

fn invert_mat4(m: &Mat4) -> Option<Mat4> {
    let mut a = [[0.0f64; 8]; 4];
    for col in 0..4 {
        for row in 0..4 {
            a[row][col] = f64::from(m.cols[col][row]);
        }
        a[col][col + 4] = 1.0;
    }
    for i in 0..4 {
        let mut pivot = i;
        let mut max_v = a[i][i].abs();
        for (r, row) in a.iter().enumerate().skip(i + 1) {
            if row[i].abs() > max_v {
                max_v = row[i].abs();
                pivot = r;
            }
        }
        if !max_v.is_finite() || max_v < 1e-12 {
            return None;
        }
        if pivot != i {
            a.swap(i, pivot);
        }
        let inv_diag = 1.0 / a[i][i];
        for v in &mut a[i] {
            *v *= inv_diag;
        }
        for r in 0..4 {
            if r != i {
                let f = a[r][i];
                for c in 0..8 {
                    a[r][c] -= f * a[i][c];
                }
            }
        }
    }
    let mut cols = [[0.0f32; 4]; 4];
    for col in 0..4 {
        for row in 0..4 {
            let v = a[row][col + 4] as f32;
            if !v.is_finite() {
                return None;
            }
            cols[col][row] = v;
        }
    }
    Some(Mat4 { cols })
}

#[test]
fn height_fog_sun_inscattering_enhances_sunward_and_is_bit_identical_when_zero_gpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let size = (24u32, 24u32);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).expect("vp");
    let inv_vp = invert_mat4(&vp).expect("invert vp");
    let fog_col = [0.22, 0.34, 0.56];
    let center = (size.1 / 2 * size.0 + size.0 / 2) as usize;

    // Use sky depth (0.0 -> SKY_VIRTUAL_DIST = 100000 uu) so view rays span the viewport around +X.
    let u_zero = pack_height_fog_uniforms(&inv_vp, [0.0; 3], [1.0, 0.0, 0.0], size, fog_col, 0.85, 0.00025, [0.0; 4]);
    let u_zero_w = pack_height_fog_uniforms(
        &inv_vp,
        [0.0; 3],
        [1.0, 0.0, 0.0],
        size,
        fog_col,
        0.85,
        0.00025,
        [1.0, 0.0, 0.0, 0.0],
    );
    let u_sunward = pack_height_fog_uniforms(
        &inv_vp,
        [0.0; 3],
        [1.0, 0.0, 0.0],
        size,
        fog_col,
        0.85,
        0.00025,
        [0.98, 0.0, 0.18, 0.85],
    );
    let u_antisun = pack_height_fog_uniforms(
        &inv_vp,
        [0.0; 3],
        [1.0, 0.0, 0.0],
        size,
        fog_col,
        0.85,
        0.00025,
        [-0.98, 0.0, 0.18, 0.85],
    );
    let u_nan = pack_height_fog_uniforms(
        &inv_vp,
        [0.0; 3],
        [1.0, 0.0, 0.0],
        size,
        fog_col,
        0.85,
        0.00025,
        [f32::NAN, 0.0, 0.0, f32::INFINITY],
    );

    let img_zero = run_height_fog_pass(&device, &queue, size, 0.0, &u_zero);
    let img_zero_w = run_height_fog_pass(&device, &queue, size, 0.0, &u_zero_w);
    let img_sunward = run_height_fog_pass(&device, &queue, size, 0.0, &u_sunward);
    let img_antisun = run_height_fog_pass(&device, &queue, size, 0.0, &u_antisun);
    let img_nan = run_height_fog_pass(&device, &queue, size, 0.0, &u_nan);

    // 1. sun_info == vec4(0) and sun_info.w == 0.0 are 100% bit-identical (zero regression).
    for (i, (&a, &b)) in img_zero.iter().zip(img_zero_w.iter()).enumerate() {
        assert!(
            pixel_bits_eq(a, b),
            "sun_info.w == 0.0 must be bit-identical to sun_info == 0 at px {i}: {a:?} vs {b:?}"
        );
    }

    // 2. Anti-sunward hemisphere matches zero-sun baseline at center (cos_theta < 0).
    assert!(
        pixel_bits_eq(img_antisun[center], img_zero[center]),
        "anti-sunward center must match baseline: {:?} vs {:?}",
        img_antisun[center],
        img_zero[center]
    );

    // 3. Sunward hemisphere has strictly higher & warmer radiance, bounded <= 16.0, same transmittance.
    let px_sun = img_sunward[center];
    let px_anti = img_antisun[center];
    assert!(
        luma(px_sun) > luma(px_anti) + 0.10,
        "sunward fog radiance must exceed anti-sunward: sun={px_sun:?} anti={px_anti:?}"
    );
    assert!(
        (px_sun[0] / px_sun[2].max(1e-4)) > (px_anti[0] / px_anti[2].max(1e-4)) + 0.15,
        "sunward fog must warm the horizon haze (higher R/B): sun={px_sun:?} anti={px_anti:?}"
    );
    assert!(
        (px_sun[3] - px_anti[3]).abs() < 1e-4,
        "directional inscattering must not alter fog transmittance alpha: sun={} anti={}",
        px_sun[3],
        px_anti[3]
    );
    for px in &img_sunward {
        for ch in px {
            assert!(
                ch.is_finite() && *ch >= 0.0 && *ch <= SCENE_HDR_SAFETY_CEILING,
                "sunward fog pixel must be finite and <= 16.0, got {px:?}"
            );
        }
    }

    // 4. NaN/Inf sun_info safely matches baseline with zero NaN leakage.
    for (i, (&a, &b)) in img_nan.iter().zip(img_zero.iter()).enumerate() {
        assert!(
            pixel_bits_eq(a, b),
            "NaN/Inf sun_info must fall back bit-identically at px {i}: {a:?} vs {b:?}"
        );
    }
    assert_no_gpu_errors(&errors);
}

#[test]
fn sky_dome_hdr_ceiling_suppresses_double_sun_spot_and_aurora_headroom_gpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let size = (24u32, 24u32);
    let h = HdrSceneHarness::new(&device, &queue, size);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).expect("vp");
    let inst = pack_instance(0.0, 0.0);
    let zero_lights = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    let center = (size.1 / 2 * size.0 + size.0 / 2) as usize;

    let make_tex = |rgba: [u8; 4]| {
        let tex = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("w33 sky tex"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &rgba,
        );
        tex.create_view(&Default::default())
    };

    // (a) Bright cooked sky dome reaches > 4.0 and <= 16.0 (previously hard-clamped at 4.0).
    let strip_bright = make_tex([200, 210, 230, 255]);
    let spot_bright = make_tex([0, 0, 200, 255]); // data.b = 0.784 -> strong cooked s_spot
    let bg1_cooked = h.make_bg1(&device, &strip_bright, &spot_bright, &h.black_view);
    let sky_mat = pack_material([1.0; 3], [0.0; 3], true, 0, 1.0);

    let mut g_hdr_sky = TestGlobalsCfg::new(vp);
    g_hdr_sky.sun_dir = [1.0, 0.0, 0.0];
    g_hdr_sky.sun_rgb = [2.0, 1.9, 1.7];
    g_hdr_sky.sky_brightness = 8.0;
    g_hdr_sky.sun_spot_brightness = 6.0;
    g_hdr_sky.sunlit_glow = 0.0;
    let px_cooked_hdr = h.render(
        &device,
        &queue,
        false,
        &g_hdr_sky.pack(),
        &zero_lights,
        &sky_mat,
        &inst,
        &bg1_cooked,
    )[center];
    assert!(
        px_cooked_hdr[0].is_finite()
            && px_cooked_hdr[0] > 4.5
            && px_cooked_hdr[0] <= SCENE_HDR_SAFETY_CEILING,
        "cooked bright sky sun spot must exceed 4.0 up to 16.0, got {px_cooked_hdr:?}"
    );

    // (b) Double-sun-spot guard: at exact sun center (cos_sun ~ 1.0), when cooked s_spot is active,
    //     enabling sunlit_glow = 1.0 must NOT stack a sharp +3..+6 procedural sun disc peak on top,
    //     whereas with s_spot == 0 (no cooked spot) the procedural fallback disc produces a strong peak.
    let mut g_cooked_no_glow = TestGlobalsCfg::new(vp);
    g_cooked_no_glow.sun_dir = [0.995, 0.0, 0.10];
    g_cooked_no_glow.sun_rgb = [1.6, 1.5, 1.3];
    g_cooked_no_glow.sky_brightness = 1.0;
    g_cooked_no_glow.sun_spot_brightness = 4.0;
    g_cooked_no_glow.sunlit_glow = 0.0;
    let mut g_cooked_glow = g_cooked_no_glow;
    g_cooked_glow.sunlit_glow = 1.0;

    // Sample pixel aligned with sun_dir = (0.995, 0.0, 0.10) slightly above horizon center.
    let sun_row = (size.1 / 2 - 2) as usize;
    let sun_idx = sun_row * size.0 as usize + (size.0 / 2) as usize;
    let cooked_base = h.render(&device, &queue, false, &g_cooked_no_glow.pack(), &zero_lights, &sky_mat, &inst, &bg1_cooked)[sun_idx];
    let cooked_glow = h.render(&device, &queue, false, &g_cooked_glow.pack(), &zero_lights, &sky_mat, &inst, &bg1_cooked)[sun_idx];
    let cooked_delta = luma(cooked_glow) - luma(cooked_base);

    let bg1_no_spot = h.make_bg1(&device, &strip_bright, &h.black_view, &h.black_view);
    let mut g_fallback_no_glow = g_cooked_no_glow;
    g_fallback_no_glow.sun_spot_brightness = 2.0;
    let mut g_fallback_glow = g_fallback_no_glow;
    g_fallback_glow.sunlit_glow = 1.0;
    let fb_base = h.render(&device, &queue, false, &g_fallback_no_glow.pack(), &zero_lights, &sky_mat, &inst, &bg1_no_spot)[sun_idx];
    let fb_glow = h.render(&device, &queue, false, &g_fallback_glow.pack(), &zero_lights, &sky_mat, &inst, &bg1_no_spot)[sun_idx];
    let fb_delta = luma(fb_glow) - luma(fb_base);

    assert!(
        cooked_delta > 0.02 && cooked_delta < 0.75,
        "cooked s_spot sky should add only gentle horizon scatter (no double sun disc peak): delta={cooked_delta} base={cooked_base:?} glow={cooked_glow:?}"
    );
    assert!(
        fb_delta > cooked_delta * 3.0,
        "fallback sky without cooked s_spot should retain stronger procedural sun disc than cooked s_spot sky: fb_delta={fb_delta} cooked_delta={cooked_delta}"
    );

    // (c) BorealisMesh (`mat_flags = 256`) aurora ribbon HDR headroom above 4.0 and <= 16.0.
    let bg1_aurora = h.make_bg1(&device, &h.white_view, &h.white_view, &h.black_view);
    let aurora_mat = pack_material([1.0; 3], [0.0; 3], false, 256, 1.0);
    let mut g_aurora = TestGlobalsCfg::new(vp);
    g_aurora.aurora_intensity = 2.0;
    let px_aurora = h.render(
        &device,
        &queue,
        false,
        &g_aurora.pack(),
        &zero_lights,
        &aurora_mat,
        &inst,
        &bg1_aurora,
    )[center];
    let peak_aurora = px_aurora[0].max(px_aurora[1]).max(px_aurora[2]);
    assert!(
        peak_aurora.is_finite() && peak_aurora > 4.0 && peak_aurora <= SCENE_HDR_SAFETY_CEILING,
        "BorealisMesh aurora ribbon must allow HDR headroom > 4.0 and <= 16.0, got {px_aurora:?}"
    );
    assert_no_gpu_errors(&errors);
}

#[test]
fn unlightmapped_fallback_static_mesh_attenuates_indoor_cobalt_sky_wash_gpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let size = (16u32, 16u32);
    let h = HdrSceneHarness::new(&device, &queue, size);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).expect("vp");
    let bg1 = h.make_bg1(&device, &h.white_view, &h.black_view, &h.black_view);
    let mat = pack_material([1.0, 1.0, 1.0], [0.0; 3], false, 0, 1.0);
    let zero_lights = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    let center = (size.1 / 2 * size.0 + size.0 / 2) as usize;

    let cobalt_up = [0.05, 0.20, 1.40];
    let cobalt_lo = [0.02, 0.08, 0.60];

    let mut g_outdoor = TestGlobalsCfg::new(vp);
    g_outdoor.sky_upper = cobalt_up;
    g_outdoor.sky_lower = cobalt_lo;
    g_outdoor.raw_sky_upper = cobalt_up;
    g_outdoor.raw_sky_lower = cobalt_lo;

    // 1. Outdoor unlightmapped prop (`LightMode::None`, `!sun_occluded`, `indoor_sky_atten = 0.0`):
    //    preserves full outdoor sky hemisphere.
    let inst_outdoor = pack_instance(0.0, 0.0);
    let px_outdoor = h.render(&device, &queue, false, &g_outdoor.pack(), &zero_lights, &mat, &inst_outdoor, &bg1)[center];
    assert!(
        px_outdoor[2] > 0.40 && px_outdoor[2] > px_outdoor[0] * 4.0,
        "outdoor unlightmapped prop must preserve full outdoor sky hemisphere: {px_outdoor:?}"
    );

    // 2. Indoor unlightmapped prop with `ShadowMode::Occluded` (`l3.w = 3.0`):
    //    zeroes outdoor cobalt sky wash completely while still receiving warm indoor point lights.
    let inst_indoor_occ = pack_instance(0.0, 3.0);
    let px_indoor_dark = h.render(&device, &queue, false, &g_outdoor.pack(), &zero_lights, &mat, &inst_indoor_occ, &bg1)[center];
    assert!(
        px_indoor_dark[0] == 0.0 && px_indoor_dark[1] == 0.0 && px_indoor_dark[2] == 0.0,
        "sun_occluded LightMode::None mesh must drop 100% of outdoor cobalt sky wash: {px_indoor_dark:?}"
    );
    let warm_lamp = pack_single_point_light([150.0, 0.0, 0.0], 400.0, [2.0, 1.2, 0.4], false);
    let px_indoor_lamp = h.render(&device, &queue, false, &g_outdoor.pack(), &warm_lamp, &mat, &inst_indoor_occ, &bg1)[center];
    assert!(
        px_indoor_lamp[0] > 1.0 && px_indoor_lamp[0] > px_indoor_lamp[2] * 3.0,
        "sun_occluded LightMode::None mesh must stay warmly lit by indoor lamps: {px_indoor_lamp:?}"
    );

    // 3. Optional per-frame `raw_sky_lower.w` indoor sky attenuation signal cleanly attenuates wash.
    let mut g_atten = g_outdoor;
    g_atten.indoor_sky_atten = 0.75;
    let px_atten = h.render(&device, &queue, false, &g_atten.pack(), &zero_lights, &mat, &inst_outdoor, &bg1)[center];
    assert!(
        (px_atten[2] - px_outdoor[2] * 0.25).abs() < 0.02,
        "indoor_sky_atten=0.75 must attenuate outdoor sky wash to 25%: atten={px_atten:?} outdoor={px_outdoor:?}"
    );

    // 4. Zero / NaN / Inf sky uniforms sanitize cleanly to finite 0.0 without poisoning.
    let mut g_nan_sky = TestGlobalsCfg::new(vp);
    g_nan_sky.sky_upper = [f32::NAN, -2.0, f32::INFINITY];
    g_nan_sky.sky_lower = [f32::NEG_INFINITY, f32::NAN, -1.0];
    g_nan_sky.indoor_sky_atten = f32::NAN;
    let px_nan = h.render(&device, &queue, false, &g_nan_sky.pack(), &zero_lights, &mat, &inst_outdoor, &bg1)[center];
    assert!(
        px_nan[0] == 0.0 && px_nan[1] == 0.0 && px_nan[2] == 0.0,
        "NaN/Inf/neg sky uniforms must sanitize to zero: {px_nan:?}"
    );
    assert_no_gpu_errors(&errors);
}
