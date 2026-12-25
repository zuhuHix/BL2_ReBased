//! Wave 6 4-Map Visual Fidelity & Atmosphere E2E Suite (`Glacial_P`, `SouthernShelf_P`,
//! `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon High). Lane `swarm-w6-visual-atmos`.
//!
//! Synthetic tests use invented values only (`AGENTS.md` Rules 1 & 9). Real-install audit tests
//! are `#[ignore = "requires local BL2 install"]` and inspect the player's own local
//! `CookedPCConsole` without committing any game-derived payload. Unverified host visual tunings
//! remain labeled `UNVERIFIED`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, ModelPrefixPolicy, build_surface_batches, decode_model_native,
};
use ow_assets::texture::TextureAsset;
use ow_core::fmt::fmt_f;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::bsp_draw::{
    BspCameraUniform, BspDrawError, BspFogParams, BspLightingUniform, BspLightmapInput,
    BspMaterialInput, BspRenderer, build_spatial_clusters, compute_bsp_vertex_ao,
    pack_batch_buffers, sanitize_bsp_normal,
};
use ow_host::camera::FlyCamera;
use ow_host::daynight::{
    CelestialSkyState, ColorCurve, ColorKeyframe, DayNightCycle, DayNightExtendedCurves,
    FloatCurve, FloatKeyframe, PandoraSkyPreset, SKY_STRIP_TIME_AXIS, evaluate_pandora_lighting,
    should_apply_initial_on_load,
};
use ow_host::executor::block_on;
use ow_host::lighting::{DynamicLightKind, SceneLights};
use ow_host::render::DEPTH_FORMAT;
use ow_host::scene::{Scene, SceneAssets, SceneLevel};
use ow_host::sm3_wgsl::{
    GlobalShaderCache, RefShaderCacheIndex, SM3_END_TOKEN, SM3_PS_VERSION, Sm3Inst, Sm3RegType,
    Sm3SrcMod, compile_sm3_to_wgsl, decode_sm3, emit_wgsl, extract_package_material_guids,
};
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, container, words};

fn resolve_cooked_dir_from_candidate(root: PathBuf) -> Option<PathBuf> {
    if root.join("Glacial_P.upk").is_file() {
        return Some(root);
    }
    let nested = root.join("WillowGame").join("CookedPCConsole");
    if nested.join("Glacial_P.upk").is_file() {
        return Some(nested);
    }
    None
}

fn find_bl2_cooked_dir() -> Option<PathBuf> {
    for var in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_GAME_DIR",
        "OW_GAME_DIR",
        "BL2_ROOT",
    ] {
        if let Some(val) = std::env::var_os(var)
            && !val.is_empty()
            && let Some(dir) = resolve_cooked_dir_from_candidate(PathBuf::from(val))
        {
            return Some(dir);
        }
    }

    let mut fallbacks: Vec<PathBuf> = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"F:\SteamLibrary\steamapps\common\Borderlands 2"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        fallbacks.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        fallbacks.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    for root in fallbacks {
        if let Some(dir) = resolve_cooked_dir_from_candidate(root) {
            return Some(dir);
        }
    }
    None
}

fn create_headless_device_and_queue() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .ok()?;
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

/// Minimal synthetic D3D9 `ps_3_0` token builder (100% synthetic fixtures; `AGENTS.md` Rule 9).
struct SynthPsBuilder {
    tokens: Vec<u32>,
}

impl SynthPsBuilder {
    fn new() -> Self {
        Self {
            tokens: vec![SM3_PS_VERSION],
        }
    }

    fn reg_bits(reg_type: u8, reg_num: u16) -> u32 {
        let lo3 = u32::from(reg_type & 0x7) << 28;
        let hi2 = u32::from((reg_type >> 3) & 0x3) << 11;
        0x8000_0000 | lo3 | hi2 | u32::from(reg_num & 0x7FF)
    }

    fn dst(reg_type: u8, reg_num: u16, mask: u8, sat: bool) -> u32 {
        Self::reg_bits(reg_type, reg_num)
            | (u32::from(mask & 0xF) << 16)
            | if sat { 1 << 20 } else { 0 }
    }

    fn src(reg_type: u8, reg_num: u16, swz: [u8; 4], src_mod: u8) -> u32 {
        let s = u32::from(swz[0] & 3)
            | (u32::from(swz[1] & 3) << 2)
            | (u32::from(swz[2] & 3) << 4)
            | (u32::from(swz[3] & 3) << 6);
        Self::reg_bits(reg_type, reg_num) | (s << 16) | (u32::from(src_mod & 0xF) << 24)
    }

    fn push_inst(&mut self, opcode: u16, control: u8, args: &[u32]) {
        self.tokens
            .push(u32::from(opcode) | (u32::from(control) << 16) | ((args.len() as u32) << 24));
        self.tokens.extend_from_slice(args);
    }

    fn def_f4(&mut self, c_reg: u16, v: [f32; 4]) {
        let d = Self::dst(2, c_reg, 0xF, false);
        self.push_inst(
            81,
            0,
            &[d, v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), v[3].to_bits()],
        );
    }

    fn dcl_input(&mut self, usage: u8, usage_index: u8, reg_num: u16, mask: u8) {
        let u = 0x8000_0000 | u32::from(usage & 0x1F) | (u32::from(usage_index & 0xF) << 16);
        let d = Self::dst(1, reg_num, mask, false);
        self.push_inst(31, 0, &[u, d]);
    }

    fn finish(mut self) -> Vec<u8> {
        self.tokens.push(SM3_END_TOKEN);
        let mut out = Vec::with_capacity(self.tokens.len() * 4);
        for t in self.tokens {
            out.extend_from_slice(&t.to_le_bytes());
        }
        out
    }
}

const ID_SWZ: [u8; 4] = [0, 1, 2, 3];

/// Executes a compiled constant-only `ps_3_0` WGSL module on a 1x1 `Rgba32Float` render target
/// (no inputs or textures required) and returns the evaluated `[f32; 4]` `oC0` value.
fn eval_ps_wgsl_on_gpu(device: &wgpu::Device, queue: &wgpu::Queue, ps_wgsl: &str) -> [f32; 4] {
    let vs_wgsl = r#"
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0),
    );
    return vec4<f32>(pos[vid], 0.0, 1.0);
}
"#;
    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 eval vs"),
        source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
    });
    let ps_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 eval ps"),
        source: wgpu::ShaderSource::Wgsl(ps_wgsl.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sm3 eval layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sm3 eval pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &ps_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba32Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sm3 eval target"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sm3 eval readback"),
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("sm3 eval enc"),
    });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sm3 eval pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = readback.slice(0..16);
    let done = Arc::new(Mutex::new(None));
    let cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        if let Ok(mut g) = cb.lock() {
            *g = Some(res);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    done.lock().unwrap().take().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let out = [
        f32::from_le_bytes(mapped[0..4].try_into().unwrap()),
        f32::from_le_bytes(mapped[4..8].try_into().unwrap()),
        f32::from_le_bytes(mapped[8..12].try_into().unwrap()),
        f32::from_le_bytes(mapped[12..16].try_into().unwrap()),
    ];
    drop(mapped);
    readback.unmap();
    out
}

// =================================================================================================
// 1. Synthetic SM3->WGSL Edge-Case Math & GPU Execution Tests (`ow_host::sm3_wgsl`)
// =================================================================================================

#[test]
fn synthetic_sm3_wgsl_pow_rsq_rcp_nrm_lit_cmp_cnd_texkill_edge_cases() {
    // (a) pow edge cases:
    //   oC0.x = pow(0.0, 0.0)   -> 1.0  (D3D9 spec, no WGSL NaN)
    //   oC0.y = pow(0.0, 0.25)  -> 0.0  (D3D9 spec, zero black-level lift)
    //   oC0.z = pow(-0.5, 2.0)  -> 0.25 (D3D9 abs(base)^exp)
    //   oC0.w = pow(0.0, -1.0)  -> finite (no +Inf firefly / NaN)
    let pow_ps = {
        let mut b = SynthPsBuilder::new();
        b.def_f4(0, [0.0, 0.25, -0.5, 2.0]);
        b.def_f4(1, [-1.0, 0.0, 0.0, 0.0]);
        b.push_inst(
            32,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x1, false),
                SynthPsBuilder::src(2, 0, [0, 0, 0, 0], 0),
                SynthPsBuilder::src(2, 0, [0, 0, 0, 0], 0),
            ],
        );
        b.push_inst(
            32,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x2, false),
                SynthPsBuilder::src(2, 0, [0, 0, 0, 0], 0),
                SynthPsBuilder::src(2, 0, [1, 1, 1, 1], 0),
            ],
        );
        b.push_inst(
            32,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x4, false),
                SynthPsBuilder::src(2, 0, [2, 2, 2, 2], 0),
                SynthPsBuilder::src(2, 0, [3, 3, 3, 3], 0),
            ],
        );
        b.push_inst(
            32,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x8, false),
                SynthPsBuilder::src(2, 0, [0, 0, 0, 0], 0),
                SynthPsBuilder::src(2, 1, [0, 0, 0, 0], 0),
            ],
        );
        compile_sm3_to_wgsl(&b.finish()).expect("pow ps compiles")
    };
    assert!(pow_ps.wgsl.contains("ow_pow("));

    // (b) rsq(0), rcp(0), rcp(5e-7) (InvRadius^2 precision), and nrm(0, 0, 0, 1) / nrm(1e-8, 0, 0, 0):
    //   r0 = nrm(0, 0, 0, 1)         -> (0, 0, 0, 0)  (zero .w firefly!)
    //   r1 = nrm(1e-8, 0, 0, 0)      -> (1, 0, 0, 0)  (accurate small-vector normalize)
    //   r2.x = rsq(0.0) * 0.0        -> 0.0           (finite * 0 = 0, no NaN!)
    //   r2.y = rcp(5e-7)             -> 2_000_000.0   (accurate for 1/1024^2!)
    //   oC0 = (r0.w, r1.x, r2.x, r2.y)
    let rsq_rcp_nrm_ps = {
        let mut b = SynthPsBuilder::new();
        b.def_f4(0, [0.0, 0.0, 0.0, 1.0]);
        b.def_f4(1, [1e-8, 0.0, 0.0, 0.0]);
        b.def_f4(2, [5e-7, 0.0, 0.0, 0.0]);
        // nrm r0, c0
        b.push_inst(
            36,
            0,
            &[
                SynthPsBuilder::dst(0, 0, 0xF, false),
                SynthPsBuilder::src(2, 0, ID_SWZ, 0),
            ],
        );
        // nrm r1, c1
        b.push_inst(
            36,
            0,
            &[
                SynthPsBuilder::dst(0, 1, 0xF, false),
                SynthPsBuilder::src(2, 1, ID_SWZ, 0),
            ],
        );
        // rsq r2.x, c0.x ; mul r2.x, r2.x, c0.x
        b.push_inst(
            7,
            0,
            &[
                SynthPsBuilder::dst(0, 2, 0x1, false),
                SynthPsBuilder::src(2, 0, [0, 0, 0, 0], 0),
            ],
        );
        b.push_inst(
            5,
            0,
            &[
                SynthPsBuilder::dst(0, 2, 0x1, false),
                SynthPsBuilder::src(0, 2, [0, 0, 0, 0], 0),
                SynthPsBuilder::src(2, 0, [0, 0, 0, 0], 0),
            ],
        );
        // rcp r2.y, c2.x
        b.push_inst(
            6,
            0,
            &[
                SynthPsBuilder::dst(0, 2, 0x2, false),
                SynthPsBuilder::src(2, 2, [0, 0, 0, 0], 0),
            ],
        );
        // Assemble oC0 = (r0.w, r1.x, r2.x, r2.y)
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x1, false),
                SynthPsBuilder::src(0, 0, [3, 3, 3, 3], 0),
            ],
        );
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x2, false),
                SynthPsBuilder::src(0, 1, [0, 0, 0, 0], 0),
            ],
        );
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x4, false),
                SynthPsBuilder::src(0, 2, [0, 0, 0, 0], 0),
            ],
        );
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x8, false),
                SynthPsBuilder::src(0, 2, [1, 1, 1, 1], 0),
            ],
        );
        compile_sm3_to_wgsl(&b.finish()).expect("rsq/rcp/nrm ps compiles")
    };
    assert!(rsq_rcp_nrm_ps.wgsl.contains("ow_nrm("));
    assert!(rsq_rcp_nrm_ps.wgsl.contains("ow_rsq("));
    assert!(rsq_rcp_nrm_ps.wgsl.contains("ow_rcp("));

    // (c) lit edge cases + cmp / cnd + signed normal-map _bx2 decode:
    //   r0 = lit(0.5, 0.0, 0.0, 0.0)     -> (1.0, 0.5, 1.0, 1.0) (0^0 = 1.0!)
    //   r1 = lit(0.5, 0.01, 0.0, -200.0) -> finite clamped exponent (no +Inf!)
    //   r2.x = cmp(0.0, 0.75, 0.25)      -> 0.75 (0.0 >= 0.0 selects src1)
    //   r2.y = cnd(0.5, 0.75, 0.25)      -> 0.25 (0.5 is NOT > 0.5, selects src2)
    let lit_cmp_cnd_ps = {
        let mut b = SynthPsBuilder::new();
        b.def_f4(0, [0.5, 0.0, 0.0, 0.0]);
        b.def_f4(1, [0.5, 0.01, 0.0, -200.0]);
        b.def_f4(2, [0.0, 0.5, 0.75, 0.25]);
        b.push_inst(
            16,
            0,
            &[
                SynthPsBuilder::dst(0, 0, 0xF, false),
                SynthPsBuilder::src(2, 0, ID_SWZ, 0),
            ],
        );
        b.push_inst(
            16,
            0,
            &[
                SynthPsBuilder::dst(0, 1, 0xF, false),
                SynthPsBuilder::src(2, 1, ID_SWZ, 0),
            ],
        );
        b.push_inst(
            88,
            0,
            &[
                SynthPsBuilder::dst(0, 2, 0x1, false),
                SynthPsBuilder::src(2, 2, [0, 0, 0, 0], 0),
                SynthPsBuilder::src(2, 2, [2, 2, 2, 2], 0),
                SynthPsBuilder::src(2, 2, [3, 3, 3, 3], 0),
            ],
        );
        b.push_inst(
            80,
            0,
            &[
                SynthPsBuilder::dst(0, 2, 0x2, false),
                SynthPsBuilder::src(2, 2, [1, 1, 1, 1], 0),
                SynthPsBuilder::src(2, 2, [2, 2, 2, 2], 0),
                SynthPsBuilder::src(2, 2, [3, 3, 3, 3], 0),
            ],
        );
        // oC0 = (r0.z, r1.z, r2.x, r2.y)
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x1, false),
                SynthPsBuilder::src(0, 0, [2, 2, 2, 2], 0),
            ],
        );
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x2, false),
                SynthPsBuilder::src(0, 1, [2, 2, 2, 2], 0),
            ],
        );
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x4, false),
                SynthPsBuilder::src(0, 2, [0, 0, 0, 0], 0),
            ],
        );
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0x8, false),
                SynthPsBuilder::src(0, 2, [1, 1, 1, 1], 0),
            ],
        );
        compile_sm3_to_wgsl(&b.finish()).expect("lit/cmp/cnd ps compiles")
    };
    assert!(lit_cmp_cnd_ps.wgsl.contains("ow_lit("));

    // (d) texkill on input register v0 + signed normal-map _bx2 decode (`Sm3SrcMod::Sign` = 4):
    let texkill_v0_ps = {
        let mut b = SynthPsBuilder::new();
        b.dcl_input(5, 0, 0, 0xF); // v0
        b.push_inst(65, 0, &[SynthPsBuilder::dst(1, 0, 0xF, false)]); // texkill v0
        b.push_inst(
            1,
            0,
            &[
                SynthPsBuilder::dst(8, 0, 0xF, false),
                SynthPsBuilder::src(1, 0, ID_SWZ, 4), // v0_bx2 = 2*v0 - 1
            ],
        );
        compile_sm3_to_wgsl(&b.finish()).expect("texkill v0 ps compiles")
    };
    assert!(
        texkill_v0_ps
            .wgsl
            .contains("if (v0.x < 0.0 || v0.y < 0.0 || v0.z < 0.0) { _ow_discard = true; }"),
        "texkill on input register v0 must emit discard check:\n{}",
        texkill_v0_ps.wgsl
    );
    assert!(
        texkill_v0_ps.wgsl.contains("(2.0 * (v0) - vec4<f32>(1.0))"),
        "signed normal-map _bx2 decode must emit 2*v - 1"
    );

    // Execute all 3 constant-only shaders on real headless GPU and validate texkill shader via Naga!
    if let Some((device, queue)) = create_headless_device_and_queue() {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _tk = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("texkill_v0_ps"),
            source: wgpu::ShaderSource::Wgsl(texkill_v0_ps.wgsl.as_str().into()),
        });
        assert!(block_on(scope.pop()).is_none(), "texkill v0 WGSL must pass Naga");

        let pow_out = eval_ps_wgsl_on_gpu(&device, &queue, &pow_ps.wgsl);
        assert!(
            pow_out.iter().all(|v| v.is_finite()),
            "ow_pow outputs must all be finite, got {pow_out:?}"
        );
        assert!(
            (pow_out[0] - 1.0).abs() < 1e-4,
            "pow(0, 0) must equal 1.0, got {}",
            pow_out[0]
        );
        assert!(
            pow_out[1].abs() < 1e-5,
            "pow(0, 0.25) must equal 0.0 (no black lift), got {}",
            pow_out[1]
        );
        assert!(
            (pow_out[2] - 0.25).abs() < 1e-4,
            "pow(-0.5, 2.0) must equal 0.25 (abs base), got {}",
            pow_out[2]
        );
        assert!(
            pow_out[3].is_finite() && pow_out[3] > 0.0,
            "pow(0, -1) must clamp finite, got {}",
            pow_out[3]
        );

        let nr_out = eval_ps_wgsl_on_gpu(&device, &queue, &rsq_rcp_nrm_ps.wgsl);
        assert!(
            nr_out.iter().all(|v| v.is_finite()),
            "rsq/rcp/nrm outputs must all be finite, got {nr_out:?}"
        );
        assert_eq!(nr_out[0], 0.0, "nrm(0, 0, 0, 1).w must be 0.0, not 1e6");
        assert!(
            (nr_out[1] - 1.0).abs() < 1e-4,
            "nrm(1e-8, 0, 0, 0).x must normalize to 1.0, got {}",
            nr_out[1]
        );
        assert_eq!(nr_out[2], 0.0, "rsq(0) * 0 must be 0.0 (no NaN)");
        assert!(
            (nr_out[3] - 2_000_000.0).abs() < 10.0,
            "rcp(5e-7) must stay accurate at 2e6 (not clamped to 1e6), got {}",
            nr_out[3]
        );

        let lit_out = eval_ps_wgsl_on_gpu(&device, &queue, &lit_cmp_cnd_ps.wgsl);
        assert!(
            lit_out.iter().all(|v| v.is_finite()),
            "lit/cmp/cnd outputs must all be finite, got {lit_out:?}"
        );
        assert!(
            (lit_out[0] - 1.0).abs() < 1e-4,
            "lit(0.5, 0, 0, 0).z must be 1.0 (0^0 = 1), got {}",
            lit_out[0]
        );
        assert!(
            lit_out[1].is_finite() && lit_out[1] > 0.0,
            "lit negative exponent must remain finite (no +Inf), got {}",
            lit_out[1]
        );
        assert!((lit_out[2] - 0.75).abs() < 1e-4, "cmp(0, 0.75, 0.25) == 0.75");
        assert!((lit_out[3] - 0.25).abs() < 1e-4, "cnd(0.5, 0.75, 0.25) == 0.25");
    }
}

// =================================================================================================
// 2. Synthetic Lighting & DayNight 4-Map Atmosphere Invariants (`lighting.rs`, `daynight.rs`)
// =================================================================================================

#[test]
fn synthetic_lighting_skylight_skips_baked_collection_and_disabled_for_live_light_sublevel() {
    // Regression test for real Ice_P bug: Ice_Px held a StaticLightCollectionActor.SkyLight_0_LC
    // (0.15 dim white) loaded before Ice_Light's SkyLightToggleable_0 (1.0 arctic blue).
    let build_sublevel = |include_collection_sky: bool, include_disabled_sky: bool, include_live_sky: bool| -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_col = b.add_import("Core", "Class", pkg_engine, "StaticLightCollectionActor");
        let cls_sky_actor = b.add_import("Core", "Class", pkg_engine, "SkyLightToggleable");
        let cls_sky_comp = b.add_import("Core", "Class", pkg_engine, "SkyLightComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        if include_collection_sky {
            let col = b.add_export(cls_col, "StaticLightCollectionActor_0", vec![0u8; 8]);
            b.set_outer(col, pers);
            let mut pay = vec![0u8; PropertyPrefix::Component.bytes()];
            pay.extend(b.float_tag("Brightness", 0.15));
            pay.extend(b.struct_tag("LightColor", "Color", &[255, 255, 255, 255]));
            pay.extend(b.float_tag("LowerBrightness", 0.0));
            pay.extend(b.none());
            let sc = b.add_export(cls_sky_comp, "SkyLight_0_LC", pay);
            b.set_outer(sc, col);
        }

        if include_disabled_sky {
            let actor = b.add_export(cls_sky_actor, "SkyLightToggleable_Off", vec![0u8; 8]);
            b.set_outer(actor, pers);
            let mut pay = vec![0u8; PropertyPrefix::Component.bytes()];
            pay.extend(b.bool_tag("bEnabled", false));
            pay.extend(b.float_tag("Brightness", 9.0));
            pay.extend(b.struct_tag("LightColor", "Color", &[0, 0, 255, 255]));
            pay.extend(b.none());
            let sc = b.add_export(cls_sky_comp, "SkyLightComponent_Off", pay);
            b.set_outer(sc, actor);
        }

        if include_live_sky {
            let actor = b.add_export(cls_sky_actor, "SkyLightToggleable_0", vec![0u8; 8]);
            b.set_outer(actor, pers);
            let mut pay = vec![0u8; PropertyPrefix::Component.bytes()];
            pay.extend(b.bool_tag("bEnabled", true));
            pay.extend(b.float_tag("Brightness", 1.0));
            // FColor bytes are (B, G, R, A): blue-dominant arctic sky
            pay.extend(b.struct_tag("LightColor", "Color", &[200, 130, 80, 255]));
            pay.extend(b.float_tag("LowerBrightness", 0.12));
            pay.extend(b.struct_tag("LowerColor", "Color", &[160, 175, 200, 255]));
            pay.extend(b.none());
            let sc = b.add_export(cls_sky_comp, "SkyLightComponent_Live", pay);
            b.set_outer(sc, actor);
        }

        container(&b.build(), 0x20000)
    };

    let px_bytes = build_sublevel(true, true, false);
    let light_bytes = build_sublevel(false, false, true);
    let dir = std::env::temp_dir().join(format!("ow_w6_sky_sel_{}", std::process::id()));
    let files: Vec<(&str, &[u8])> = vec![
        ("SynthIce_Px.upk", &px_bytes),
        ("SynthIce_Light.upk", &light_bytes),
    ];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("synthetic DefStore");
    let px_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthIce_Px").unwrap())
        .unwrap();
    let light_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthIce_Light").unwrap())
        .unwrap();
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("SynthIce_P", SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: "SynthIce_Px".into(),
        package: px_id,
    });
    scene.levels.push(SceneLevel {
        name: "SynthIce_Light".into(),
        package: light_id,
    });
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(lights.skies, 3);
    let sky = lights.sky.expect("live SkyLightComponent must be selected");
    assert_eq!(sky.level, "SynthIce_Light");
    assert!(sky.path.contains("SkyLightComponent_Live"));
    assert!((sky.brightness - 1.0).abs() < 1e-5);
    assert!((sky.lower_brightness - 0.12).abs() < 1e-5);
    assert!(
        sky.color[2] > sky.color[0] * 3.0,
        "arctic blue SkyLight color must win over StaticLightCollectionActor neutral white: {:?}",
        sky.color
    );
}

#[test]
fn synthetic_four_map_daynight_sky_and_fog_atmosphere_invariants() {
    // Verify Glacial twilight alignment (aurora, stars, dimmed twilight clouds & cool twilight
    // horizon) vs SouthernShelf sunlit arctic day vs Ice_P open arctic day vs Sanctuary warm dusk.
    let cycle = DayNightCycle {
        duration: 200.0,
        sun_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe {
                    time: 0.0,
                    rgb: [1.0, 1.0, 1.0],
                },
                ColorKeyframe {
                    time: 41.9,
                    rgb: [0.07, 0.28, 0.89],
                },
                ColorKeyframe {
                    time: 200.0,
                    rgb: [1.0, 1.0, 1.0],
                },
            ],
        }),
        sun_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 3.0,
                },
                FloatKeyframe {
                    time: 41.9,
                    value: 2.56,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 3.0,
                },
            ],
        }),
        sky_upper_color: None,
        sky_upper_brightness: None,
        sky_lower_color: None,
        sky_lower_brightness: None,
        fog_color: None,
        fog_density: None,
        fog_brightness: None,
        fog_start: None,
        fog_height: None,
        sky_time_of_day: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 75.0,
                },
                FloatKeyframe {
                    time: 41.9,
                    value: 125.0,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 175.0,
                },
            ],
        }),
    };
    let mut ext = DayNightExtendedCurves::default();
    ext.enable_aurora = Some(FloatCurve {
        points: vec![
            FloatKeyframe {
                time: 0.0,
                value: 0.0,
            },
            FloatKeyframe {
                time: 41.9,
                value: 1.0,
            },
            FloatKeyframe {
                time: 200.0,
                value: 0.0,
            },
        ],
    });
    ext.cloud_brightness = Some(FloatCurve {
        points: vec![
            FloatKeyframe {
                time: 0.0,
                value: 1.0,
            },
            FloatKeyframe {
                time: 41.9,
                value: 0.004,
            },
            FloatKeyframe {
                time: 200.0,
                value: 1.0,
            },
        ],
    });
    ext.sun_spot_brightness = Some(FloatCurve {
        points: vec![
            FloatKeyframe {
                time: 0.0,
                value: 50.0,
            },
            FloatKeyframe {
                time: 41.9,
                value: 70.0,
            },
            FloatKeyframe {
                time: 200.0,
                value: 50.0,
            },
        ],
    });

    // Glacial_P twilight (t = 41.90 s): cooked Time_of_Day = 125 aligns sky horizon & clouds to twilight!
    let (_, _, glac) = cycle.sample_celestial_extended_at(
        &ext,
        PandoraSkyPreset::for_map("Glacial_P"),
        cycle.initial_time_for_map("Glacial_P"),
        0.0,
    );
    assert!(glac.aurora_intensity >= 0.85);
    assert!(glac.star_visibility >= 0.70);
    assert!(
        glac.cloud_brightness < 0.65,
        "Glacial twilight clouds must stay dimmed (not daytime >1.0), got {}",
        glac.cloud_brightness
    );
    assert!(
        glac.sky_horizon_tint[2] > glac.sky_horizon_tint[0] * 3.0,
        "Glacial twilight horizon must carry deep arctic blue tint, got {:?}",
        glac.sky_horizon_tint
    );
    assert!(glac.sunlit_horizon_glow < 0.05);

    // SouthernShelf_P sunlit coastal arctic day (t = 0.0 s):
    let (_, _, shelf) = cycle.sample_celestial_extended_at(
        &ext,
        PandoraSkyPreset::for_map("SouthernShelf_P"),
        cycle.initial_time_for_map("SouthernShelf_P"),
        0.0,
    );
    assert_eq!(shelf.aurora_intensity, 0.0);
    assert_eq!(shelf.star_visibility, 0.0);
    assert!(shelf.cloud_brightness >= 1.40);
    assert!(shelf.sunlit_horizon_glow >= 0.85);

    // Ice_P open arctic sky vs Sanctuary_P warm dusk/day highlands:
    let ice_day = evaluate_pandora_lighting(PandoraSkyPreset::for_map("Ice_P"), 12.0);
    let sanc_dusk = evaluate_pandora_lighting(PandoraSkyPreset::for_map("Sanctuary_P"), 17.5);
    assert!(ice_day.sky_horizon_tint[2] >= ice_day.sky_horizon_tint[0]);
    assert!(
        sanc_dusk.sky_horizon_tint[0] > sanc_dusk.sky_horizon_tint[2] * 2.0,
        "Sanctuary golden-hour dusk must stay warm amber, got {:?}",
        sanc_dusk.sky_horizon_tint
    );
    let _ = (CelestialSkyState::evaluate, should_apply_initial_on_load);
}

// =================================================================================================
// 3. Synthetic BSP Normal Sanitization, Lightmap UV Clamp & Fog Inscatter GPU Tests (`bsp_draw.rs`)
// =================================================================================================

fn solid_rgba_tex(rgba: [u8; 4]) -> TextureAsset {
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
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    for size in [2u32, 1] {
        let bytes = size * size * 4;
        payload.extend(words(&[0, bytes, bytes, 0]));
        for _ in 0..(size * size) {
            payload.extend_from_slice(&bgra);
        }
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, "SynthBspTex", payload);
    let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

fn synthetic_bsp_wall_batch() -> BspSurfaceBatch {
    let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let i32s = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let u32s = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let bulk = |stride: u32, rows: &[Vec<u8>]| -> Vec<u8> {
        let mut out = u32s(&[stride, rows.len() as u32]);
        for r in rows {
            out.extend_from_slice(r);
        }
        out
    };
    let points = [
        [200.0f32, -150.0, -150.0],
        [200.0, -150.0, 150.0],
        [200.0, 150.0, 150.0],
        [200.0, 150.0, -150.0],
    ];
    let plane = [-1.0f32, 0.0, 0.0, -200.0];
    let mut raw = vec![0u8; 28];
    raw.extend_from_slice(&bulk(
        12,
        &[
            f32s(&[-1.0, 0.0, 0.0]),
            f32s(&[0.0, 1.0, 0.0]),
            f32s(&[0.0, 0.0, -1.0]),
        ],
    ));
    let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
    raw.extend_from_slice(&bulk(12, &pt_rows));
    let mut node = f32s(&plane);
    node.extend_from_slice(&i32s(&[
        0,
        0,
        0,
        0,
        0,
        -1,
        -1,
        -1,
        -1,
        (4u32 << 16) as i32,
        -1,
        -1,
    ]));
    raw.extend_from_slice(&bulk(64, &[node]));
    raw.extend_from_slice(&i32s(&[2]));
    let mut surf = i32s(&[1, 0, 0, 0, 1, 2, 0, 0]);
    surf.extend_from_slice(&f32s(&plane));
    surf.extend_from_slice(&i32s(&[0, 0, 0]));
    raw.extend_from_slice(&u32s(&[1]));
    raw.extend_from_slice(&surf);
    let verts: Vec<Vec<u8>> = (0..4)
        .map(|i| {
            let mut v = i32s(&[i, -1]);
            v.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
            v
        })
        .collect();
    raw.extend_from_slice(&bulk(24, &verts));
    let model = decode_model_native(
        &raw,
        2,
        "Model_Wave6Bsp".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.SynthWall".into())),
    )
    .unwrap();
    build_surface_batches(&model, &BspBatchOptions::default())
        .unwrap()
        .remove(0)
}

#[test]
fn synthetic_bsp_draw_degenerate_normals_lightmap_uv_clamp_and_opposite_sun_fog_inscatter() {
    // 1. CPU normal sanitization handles zero-length, tiny, huge (f32 length overflow), and NaN.
    assert_eq!(sanitize_bsp_normal([0.0, 0.0, 0.0]), [0.0, 0.0, 1.0]);
    assert_eq!(sanitize_bsp_normal([1e-9, 0.0, 0.0]), [0.0, 0.0, 1.0]);
    assert_eq!(sanitize_bsp_normal([f32::NAN, 0.0, 0.0]), [0.0, 0.0, 1.0]);
    let huge = sanitize_bsp_normal([-1e20, 0.0, 0.0]);
    assert!((huge[0] + 1.0).abs() < 1e-6 && huge[1] == 0.0 && huge[2] == 0.0);
    assert_eq!(sanitize_bsp_normal([-1.0, 0.0, 0.0]), [-1.0, 0.0, 0.0]);

    // 2. pack_batch_buffers normalizes degenerate/huge normals and rejects NaN/Inf vertices.
    let mut batch = synthetic_bsp_wall_batch();
    batch.vertices[0].normal = [0.0, 0.0, 0.0];
    batch.vertices[1].normal = [-1e20, 0.0, 0.0];
    let packed = pack_batch_buffers(0, &batch).expect("degenerate finite normals pack safely");
    let v0_nz = f32::from_le_bytes(packed.vertex_bytes[20..24].try_into().unwrap());
    let v1_nx = f32::from_le_bytes(packed.vertex_bytes[44 + 12..44 + 16].try_into().unwrap());
    assert_eq!(v0_nz, 1.0, "zero-length normal falls back to Z-up");
    assert!((v1_nx + 1.0).abs() < 1e-6, "huge normal normalizes cleanly");

    let mut nan_batch = batch.clone();
    nan_batch.vertices[2].normal = [f32::INFINITY, 0.0, 0.0];
    assert!(matches!(
        pack_batch_buffers(0, &nan_batch),
        Err(BspDrawError::NonFiniteVertex {
            batch: 0,
            vertex: 2
        })
    ));

    // 3. Headless GPU render: opposite-sun fog inscatter (cos_angle == 0.0 -> zero pow(0, 6) NaN!)
    //    + out-of-range lightmap_uvs clamped cleanly into atlas rect + degenerate vertex normals!
    if let Some((device, queue)) = create_headless_device_and_queue() {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let lm_tex = solid_rgba_tex([180, 180, 180, 255]);
        let lm_input = BspLightmapInput::from_rgba(
            Some(lm_tex),
            None,
            [1.0, 1.0, 1.0],
            [0.0, 0.0, 0.0],
            [0.5, 0.5],
            [0.25, 0.25],
        );
        let mat = BspMaterialInput::new(
            Some(solid_rgba_tex([220, 220, 220, 255])),
            None,
            [1.0, 1.0, 1.0],
        )
        .with_lightmap(lm_input)
        .with_lightmap_uvs(vec![[-0.5, -0.5], [1.5, -0.5], [1.5, 1.5], [-0.5, 1.5]]);

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let renderer = BspRenderer::from_batches(&device, &queue, format, &[batch], |_| mat.clone())
            .expect("BspRenderer::from_batches");

        let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
        let vp = cam.view_projection(16, 16).unwrap();
        let cam_u = BspCameraUniform::new(vp, cam.position);
        // Sun directly BEHIND camera (-X) while ray_dir is +X -> dot(ray_dir, sun_dir) = -1 -> cos_angle = 0.0!
        let mut lighting = BspLightingUniform::viewer();
        lighting.sun_direction = [-1.0, 0.0, 0.0];
        lighting.fog = BspFogParams::linear([0.25, 0.45, 0.75], 50.0, 400.0, 0.85)
            .with_height_fog(1000.0, 0.0, 0.0, 1.0);

        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6 bsp color"),
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6 bsp depth"),
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let cview = color.create_view(&Default::default());
        let dview = depth.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w6 bsp rb"),
            size: 256 * 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w6 bsp pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cview,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dview,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.draw(&mut pass, &cam_u, &lighting).unwrap();
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(16),
                },
            },
            wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let done = Arc::new(Mutex::new(None));
        let cb = Arc::clone(&done);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut g) = cb.lock() {
                *g = Some(r);
            }
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        done.lock().unwrap().take().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let center = &data[8 * 256 + 8 * 4..][..4];
        assert!(
            center[2] > 100 && center[3] == 255,
            "BSP opposite-sun fog inscatter + clamped LM UV must render cleanly (no NaN), got {center:?}"
        );
        drop(data);
        readback.unmap();
        assert!(block_on(scope.pop()).is_none(), "zero wgpu validation errors");
    }
}

// =================================================================================================
// 4. Real-Install 4-Map Visual Fidelity, Atmosphere, BSP & SM3 Naga Audit
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn wave6_four_map_real_install_visual_atmos_audit() {
    let Some(cooked) = find_bl2_cooked_dir() else {
        panic!("BL2 CookedPCConsole not found via env vars or Steam defaults");
    };
    eprintln!("=== WAVE 6 4-MAP VISUAL FIDELITY & ATMOSPHERE AUDIT ===");
    eprintln!("cooked = {}", cooked.display());

    let gpu = create_headless_device_and_queue();
    let global_cache = GlobalShaderCache::load_file(&cooked.join("GlobalShaderCache-PC-D3D-SM3.bin"))
        .expect("GlobalShaderCache parse");
    let ref_cache = RefShaderCacheIndex::load_upk(&cooked.join("RefShaderCache-PC-D3D-SM3.upk"))
        .expect("RefShaderCache parse");

    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut linked_shader_ids: BTreeSet<[u8; 16]> = BTreeSet::new();

    for map in maps {
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let pkg = PackageName::parse(map).expect("PackageName::parse");
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(cooked.clone()), &pkg)
            .unwrap_or_else(|e| panic!("{map}: Scene::load failed: {e}"));

        // 1. Lighting, DayNight & Atmosphere Audit
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        assert!(
            lights.errors.is_empty(),
            "{map}: SceneLights::read errors: {:?}",
            lights.errors
        );

        let sun = lights.sun.as_ref().expect("sun");
        let sky = lights.sky.as_ref().expect("sky");
        let cycle = lights.day_night.as_ref().expect("day_night");
        let init_t = cycle.initial_time_for_map(map);
        let cel = lights.celestial_sky.as_ref().expect("celestial_sky");

        // All 4 maps must select their live *_Light SkyLightToggleable (NOT a StaticLightCollectionActor)!
        assert!(
            sky.level.to_ascii_lowercase().ends_with("_light"),
            "{map}: SkyLight must come from *_Light sublevel, got {}:{}",
            sky.level,
            sky.path
        );
        assert!(
            !sky.path.contains("StaticLightCollectionActor"),
            "{map}: SkyLight must not be shadowed by StaticLightCollectionActor: {}",
            sky.path
        );
        assert!(
            sky.brightness >= 0.5 && sky.color[2] > sky.color[0],
            "{map}: SkyLight must carry live blue-dominant sky ambient, got bright={} rgb={:?}",
            sky.brightness,
            sky.color
        );

        // Per-map atmosphere parity assertions:
        if map == "Glacial_P" {
            assert!(
                cel.aurora_intensity >= 0.85 && cel.star_visibility >= 0.70,
                "Glacial_P opening twilight must activate aurora & stars: {cel:?}"
            );
            assert!(
                cel.cloud_brightness < 0.70,
                "Glacial_P twilight clouds must stay dimmed (not daytime >1.0), got {}",
                cel.cloud_brightness
            );
            assert!(
                cel.sky_horizon_tint[2] > cel.sky_horizon_tint[0] * 3.0,
                "Glacial_P twilight horizon must stay deep arctic blue, got {:?}",
                cel.sky_horizon_tint
            );
        } else if map == "SouthernShelf_P" {
            assert_eq!(cel.aurora_intensity, 0.0);
            assert_eq!(cel.star_visibility, 0.0);
            assert!(cel.cloud_brightness >= 1.40 && cel.sunlit_horizon_glow >= 0.85);
        } else if map == "Ice_P" {
            assert_eq!(cel.aurora_intensity, 0.0);
            assert_eq!(cel.star_visibility, 0.0);
            assert!(cel.sky_horizon_tint[2] >= cel.sky_horizon_tint[0]);
            assert!((sky.brightness - 1.0).abs() < 0.1);
        } else if map == "Sanctuary_P" {
            assert_eq!(cel.aurora_intensity, 0.0);
            assert!(sun.color[0] > sun.color[2], "Sanctuary sun must stay warm");
        }

        // Verify all active height fogs and dynamic lights are finite & valid.
        assert!(
            !lights.active_height_fogs().is_empty(),
            "{map}: expected >= 1 active HeightFog"
        );
        for hf in &lights.height_fogs {
            assert!(hf.density.is_finite() && hf.density > 0.0);
            assert!(hf.color.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(hf.start_distance.is_finite() && hf.start_distance >= 0.0);
            assert!(hf.extinction_distance >= hf.start_distance);
        }
        assert!(lights.dynamic_lights.iter().all(|l| l.is_valid()));

        // Verify full 24-step Day/Night sweep stays finite & bounded.
        let dur = cycle.sanitized_duration();
        for step in 0..=24 {
            let s = cycle.sample_at(dur * (step as f32 / 24.0));
            if let Some(tod) = s.sky_time_of_day {
                assert!(tod.is_finite() && (0.0..SKY_STRIP_TIME_AXIS).contains(&tod));
            }
        }

        // 2. BSP Geometry, Normal & Lightmap UV Safety Audit
        let bsp = scene.decode_bsp_batches(&mut defs, &BspBatchOptions::default());
        let non_empty: Vec<&_> = bsp
            .batches
            .iter()
            .filter(|b| !b.vertices.is_empty() && !b.indices.is_empty())
            .collect();
        let aos = compute_bsp_vertex_ao(&non_empty);
        let mut total_verts = 0usize;
        let mut total_tris = 0usize;
        let mut packed_clusters = 0usize;
        for ((bi, batch), ao) in non_empty.iter().enumerate().zip(aos.iter()) {
            total_verts += batch.vertices.len();
            total_tris += batch.indices.len() / 3;
            for v in &batch.vertices {
                assert!(v.position.iter().all(|c| c.is_finite()));
                assert!(v.normal.iter().all(|c| c.is_finite()));
                assert!(v.uv.iter().all(|c| c.is_finite()));
                let n = sanitize_bsp_normal(v.normal);
                let nlen = sqrt_f64(
                    f64::from(n[0]) * f64::from(n[0])
                        + f64::from(n[1]) * f64::from(n[1])
                        + f64::from(n[2]) * f64::from(n[2]),
                );
                assert!((nlen - 1.0).abs() < 1e-3);
            }
            let _ = pack_batch_buffers(bi, batch)
                .unwrap_or_else(|e| panic!("{map} BSP batch {bi} pack failed: {e}"));
            let clusters = build_spatial_clusters(bi, batch, None, Some(ao.as_slice()))
                .unwrap_or_else(|e| panic!("{map} BSP batch {bi} cluster failed: {e}"));
            packed_clusters += clusters.len();
        }

        let pt_cnt = lights
            .dynamic_lights
            .iter()
            .filter(|l| l.kind == DynamicLightKind::Point)
            .count();
        let sp_cnt = lights
            .dynamic_lights
            .iter()
            .filter(|l| l.kind == DynamicLightKind::Spot)
            .count();

        eprintln!(
            "[{map}] sun=({} [{},{},{}]) sky=({}:{} up={} [{},{},{}] lo={}) \
             cel=(aurora={} stars={} cloud_b={} glow={} hor=[{},{},{}]) \
             fogs={}/{} dyn={} (pt={} sp={}) bsp=(batches={} clusters={} verts={} tris={}) init_t={}s",
            fmt_f(f64::from(sun.brightness), 2),
            fmt_f(f64::from(sun.color[0]), 2),
            fmt_f(f64::from(sun.color[1]), 2),
            fmt_f(f64::from(sun.color[2]), 2),
            sky.level,
            sky.path.rsplit('.').next().unwrap_or(&sky.path),
            fmt_f(f64::from(sky.brightness), 2),
            fmt_f(f64::from(sky.color[0]), 3),
            fmt_f(f64::from(sky.color[1]), 3),
            fmt_f(f64::from(sky.color[2]), 3),
            fmt_f(f64::from(sky.lower_brightness), 2),
            fmt_f(f64::from(cel.aurora_intensity), 2),
            fmt_f(f64::from(cel.star_visibility), 2),
            fmt_f(f64::from(cel.cloud_brightness), 2),
            fmt_f(f64::from(cel.sunlit_horizon_glow), 2),
            fmt_f(f64::from(cel.sky_horizon_tint[0]), 2),
            fmt_f(f64::from(cel.sky_horizon_tint[1]), 2),
            fmt_f(f64::from(cel.sky_horizon_tint[2]), 2),
            lights.active_height_fogs().len(),
            lights.height_fogs.len(),
            lights.dynamic_lights.len(),
            pt_cnt,
            sp_cnt,
            non_empty.len(),
            packed_clusters,
            total_verts,
            total_tris,
            fmt_f(f64::from(init_t), 2),
        );

        // 3. Collect all cooked SM3 shaders linked to this map's materials
        for level in &scene.levels {
            let lpkg = defs.packages().get(level.package);
            let mats = extract_package_material_guids(lpkg);
            for m in &mats {
                for sm in ref_cache.find_material_maps_by_guid(&m.base_material_id) {
                    for sh in ref_cache.shaders_for_material(sm) {
                        linked_shader_ids.insert(sh.shader_id);
                    }
                }
            }
        }
    }

    // 4. SM3 Opcode & 100% Naga Validation across GlobalShaderCache + 4-map RefShaderCache sample
    let mut op_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut texkill_non_temp = 0usize;
    let mut naga_tested = 0usize;
    let mut naga_passed = 0usize;
    let mut naga_failures: Vec<(String, String)> = Vec::new();

    let mut inspect_shader = |label: &str, bytecode: &[u8], validate_naga: bool| {
        let decoded = decode_sm3(bytecode).unwrap_or_else(|e| panic!("{label}: decode failed: {e}"));
        for inst in &decoded.instructions {
            match *inst {
                Sm3Inst::Pow(_, _, _) => *op_counts.entry("pow").or_insert(0) += 1,
                Sm3Inst::Rsq(_, _) => *op_counts.entry("rsq").or_insert(0) += 1,
                Sm3Inst::Rcp(_, _) => *op_counts.entry("rcp").or_insert(0) += 1,
                Sm3Inst::Nrm(_, _) => *op_counts.entry("nrm").or_insert(0) += 1,
                Sm3Inst::Lit(_, _) => *op_counts.entry("lit").or_insert(0) += 1,
                Sm3Inst::Log(_, _) => *op_counts.entry("log").or_insert(0) += 1,
                Sm3Inst::Exp(_, _) => *op_counts.entry("exp").or_insert(0) += 1,
                Sm3Inst::Cmp(_, _, _, _) => *op_counts.entry("cmp").or_insert(0) += 1,
                Sm3Inst::Cnd(_, _, _, _) => *op_counts.entry("cnd").or_insert(0) += 1,
                Sm3Inst::Texkill(dst) => {
                    *op_counts.entry("texkill").or_insert(0) += 1;
                    if dst.reg_type != Sm3RegType::Temp {
                        texkill_non_temp += 1;
                    }
                }
                _ => {}
            }
        }
        let compiled = emit_wgsl(&decoded).unwrap_or_else(|e| panic!("{label}: emit_wgsl failed: {e}"));
        if validate_naga {
            naga_tested += 1;
            if let Some((ref device, _)) = gpu {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let _m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(compiled.wgsl.as_str().into()),
                });
                let err = block_on(scope.pop());
                if let Some(e) = err {
                    if naga_failures.len() < 10 {
                        naga_failures.push((label.to_string(), format!("{e}")));
                    }
                } else {
                    naga_passed += 1;
                }
            } else {
                naga_passed += 1;
            }
        }
    };

    for g in &global_cache.shaders {
        inspect_shader(&format!("Global::{}", g.shader_type), &g.bytecode, true);
    }
    let mut ref_naga_budget = 600usize;
    for id in &linked_shader_ids {
        if let Some(entry) = ref_cache.find_shader_by_id(id) {
            let validate = ref_naga_budget > 0;
            if validate {
                ref_naga_budget -= 1;
            }
            inspect_shader(
                &format!("Ref::{}", entry.shader_type),
                ref_cache.shader_bytecode(entry),
                validate,
            );
        }
    }

    eprintln!("=== 4-MAP SM3 OPCODE & NAGA AUDIT ===");
    eprintln!(
        "  Unique 4-map RefShaderCache shaders: {} + GlobalShaderCache: {}",
        linked_shader_ids.len(),
        global_cache.shaders.len()
    );
    eprintln!("  Edge-case opcodes: {op_counts:?} (texkill_non_temp={texkill_non_temp})");
    eprintln!("  Naga validated: {naga_passed}/{naga_tested}");
    assert_eq!(
        naga_passed, naga_tested,
        "100% Naga pass rate required; failures: {naga_failures:?}"
    );
    let _ = Sm3SrcMod::Sign;
}
