//! Clean-room runtime compiler & fullscreen `wgpu` pipeline bridge for Borderlands 2's cooked
//! `GlobalShaderCache-PC-D3D-SM3.bin` post-process shaders (`TExponentialHeightFogPixelShader`,
//! `FOneLayerFogPixelShader`, `FEdgeDetectionPostProcessBlendPixelShader`,
//! `FForegroundEdgeDetectionPostProcessBlendPixelShader`, `FUberPostProcessBlendPixelShader0000`,
//! `FLUTBlenderPixelShader`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built strictly on [`crate::sm3_wgsl`]
//! (`GlobalShaderCache`, `compile_sm3_to_wgsl`, `Sm3DiskCache`) and `wgpu 30.0.1` with zero new
//! Cargo dependencies, zero Gearbox shader bytes, and zero hardcoded coordinates (`AGENTS.md`
//! Rules 1–11).
//!
//! **Verification status (`AGENTS.md` Rule 7):** Shader translation, CTAB constant binding lookup,
//! and Naga/wgpu pipeline compilation are structural/runtime host checks and remain **`UNVERIFIED`**
//! against live `Borderlands2.exe` pre-Uber HDR render targets.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::sm3_runtime::sm3_constants_layout;
use crate::sm3_wgsl::{
    CompiledSm3Shader, GlobalShaderCache, GlobalShaderEntry, Sm3DiskCache, Sm3Error,
    Sm3ParamRegSet, Sm3SamplerDim, Sm3Stage, compile_sm3_to_wgsl,
};

/// Canonical BL2 global post-process passes present in `GlobalShaderCache-PC-D3D-SM3.bin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GlobalSm3PassKind {
    ExpHeightFog,
    OneLayerFog,
    FourLayerFog,
    EdgeDetection,
    ForegroundEdgeDetection,
    UberPostProcess,
    LutBlender,
}

impl GlobalSm3PassKind {
    /// All canonical post-process pass kinds in execution order.
    pub const ALL: [Self; 7] = [
        Self::ExpHeightFog,
        Self::OneLayerFog,
        Self::FourLayerFog,
        Self::EdgeDetection,
        Self::ForegroundEdgeDetection,
        Self::UberPostProcess,
        Self::LutBlender,
    ];

    /// Substring selector matching the cooked `GlobalShaderEntry::shader_type` name.
    pub const fn shader_type_prefix(self) -> &'static str {
        match self {
            Self::ExpHeightFog => "TExponentialHeightFogPixelShader<MSAASF_NoMSAA>",
            Self::OneLayerFog => "FOneLayerFogPixelShader",
            Self::FourLayerFog => "FFourLayerFogPixelShader",
            Self::EdgeDetection => "FEdgeDetectionPostProcessBlendPixelShader",
            Self::ForegroundEdgeDetection => "FForegroundEdgeDetectionPostProcessBlendPixelShader",
            Self::UberPostProcess => "FUberPostProcessBlendPixelShader0000",
            Self::LutBlender => "FLUTBlenderPixelShader<1>",
        }
    }
}

/// Compiled global SM3 pixel shader + generated fullscreen-triangle adapter vertex shader + CTAB
/// parameter register lookup table.
#[derive(Debug, Clone)]
pub struct CompiledGlobalSm3Pass {
    pub kind: GlobalSm3PassKind,
    pub shader_type: String,
    pub compiled_ps: CompiledSm3Shader,
    pub adapter_vs_wgsl: String,
    pub float4_params: BTreeMap<String, (u16, u16)>,
    pub sampler_params: BTreeMap<String, u16>,
}

impl CompiledGlobalSm3Pass {
    /// Packs a named `float4` CTAB uniform register into a flat `[f32; 4]` constant array.
    pub fn set_float4(&self, consts: &mut [[f32; 4]], name: &str, value: [f32; 4]) -> bool {
        let Some(&(base, _count)) = self.float4_params.get(name) else {
            return false;
        };
        let idx = usize::from(base);
        if idx < consts.len() {
            consts[idx] = value;
            true
        } else {
            false
        }
    }

    /// Packs a multi-register `float4` CTAB parameter array (e.g. `FogInScattering[0..4]`).
    pub fn set_float4_slice(&self, consts: &mut [[f32; 4]], name: &str, values: &[[f32; 4]]) -> usize {
        let Some(&(base, count)) = self.float4_params.get(name) else {
            return 0;
        };
        let max_n = usize::from(count).min(values.len());
        let mut written = 0usize;
        for (i, &v) in values.iter().take(max_n).enumerate() {
            let idx = usize::from(base) + i;
            if idx < consts.len() {
                consts[idx] = v;
                written += 1;
            }
        }
        written
    }

    /// Looks up the D3D9 sampler slot (`s0..s15`) for a named CTAB sampler (e.g. `SceneColorTexture`).
    pub fn sampler_slot(&self, name: &str) -> Option<u16> {
        self.sampler_params.get(name).copied()
    }

    /// Allocates a zeroed constant register buffer sized for this compiled shader and seeds any
    /// inline `def cN, ...` literals.
    pub fn new_const_buffer(&self) -> Vec<[f32; 4]> {
        let len = (self.compiled_ps.const_buffer_len as usize).max(16);
        let mut buf = vec![[0.0f32; 4]; len];
        for &(slot, val) in &self.compiled_ps.inline_defs {
            let idx = usize::from(slot);
            if idx < buf.len() {
                buf[idx] = val;
            }
        }
        buf
    }
}

/// Generates a WebGPU fullscreen-triangle vertex shader whose `@location(N)` outputs match every
/// inter-stage input declared by `compiled_ps`.
///
/// Output semantics:
/// - `@builtin(position)` covers the full clip-space quad `[-1, 1]` using 3 vertices (`0..3`).
/// - Every `@location(N)` receives `vec4<f32>(uv.x, uv.y, ndc.x, ndc.y)` so pixel shaders reading
///   screen UVs (`.xy`) or NDC clip coordinates (`.zw`) receive exact fullscreen coordinates.
pub fn generate_fullscreen_adapter_vs_wgsl(compiled_ps: &CompiledSm3Shader) -> String {
    let mut locs: Vec<u32> = compiled_ps
        .inputs
        .iter()
        .filter_map(|i| i.wgsl_location)
        .collect();
    locs.sort_unstable();
    locs.dedup();

    let mut out = String::with_capacity(512);
    out.push_str("struct VsOut {\n");
    out.push_str("    @builtin(position) pos: vec4<f32>,\n");
    for &loc in &locs {
        let _ = writeln!(out, "    @location({loc}) v{loc}: vec4<f32>,");
    }
    out.push_str("}\n\n");
    out.push_str("@vertex\nfn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {\n");
    out.push_str("    let x = f32(i32(vid & 1u) * 4 - 1);\n");
    out.push_str("    let y = f32(i32((vid >> 1u) & 1u) * 4 - 1);\n");
    out.push_str("    let uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);\n");
    out.push_str("    var o: VsOut;\n");
    out.push_str("    o.pos = vec4<f32>(x, y, 0.0, 1.0);\n");
    for &loc in &locs {
        let _ = writeln!(out, "    o.v{loc} = vec4<f32>(uv.x, uv.y, x, y);");
    }
    out.push_str("    return o;\n");
    out.push_str("}\n");
    out
}

/// CPU-side library of compiled BL2 global post-process shaders loaded from
/// `GlobalShaderCache-PC-D3D-SM3.bin`.
#[derive(Debug, Clone, Default)]
pub struct GlobalSm3Library {
    pub passes: BTreeMap<GlobalSm3PassKind, CompiledGlobalSm3Pass>,
    pub compile_errors: Vec<(GlobalSm3PassKind, String)>,
}

impl GlobalSm3Library {
    /// Compiles all available canonical post-process shaders from a parsed [`GlobalShaderCache`].
    pub fn from_cache(cache: &GlobalShaderCache, disk_cache: Option<&Sm3DiskCache>) -> Self {
        let mut lib = Self::default();
        for kind in GlobalSm3PassKind::ALL {
            let want = kind.shader_type_prefix();
            let entry: Option<&GlobalShaderEntry> = cache
                .shaders
                .iter()
                .find(|s| s.shader_type == want)
                .or_else(|| cache.shaders.iter().find(|s| s.shader_type.starts_with(want)));
            let Some(entry) = entry else {
                continue;
            };
            let compiled = match disk_cache {
                Some(dc) => dc.compile_or_load(&entry.bytecode),
                None => compile_sm3_to_wgsl(&entry.bytecode),
            };
            match compiled {
                Ok(ps) if ps.stage == Sm3Stage::Fragment => {
                    let mut float4_params = BTreeMap::new();
                    let mut sampler_params = BTreeMap::new();
                    for p in &ps.param_map {
                        match p.reg_set {
                            Sm3ParamRegSet::Float4 => {
                                float4_params.insert(p.name.clone(), (p.base_index, p.num_registers));
                            }
                            Sm3ParamRegSet::Sampler => {
                                sampler_params.insert(p.name.clone(), p.base_index);
                            }
                            _ => {}
                        }
                    }
                    let adapter_vs_wgsl = generate_fullscreen_adapter_vs_wgsl(&ps);
                    lib.passes.insert(
                        kind,
                        CompiledGlobalSm3Pass {
                            kind,
                            shader_type: entry.shader_type.clone(),
                            compiled_ps: ps,
                            adapter_vs_wgsl,
                            float4_params,
                            sampler_params,
                        },
                    );
                }
                Ok(other) => {
                    lib.compile_errors.push((
                        kind,
                        format!("expected Fragment shader, got {:?}", other.stage),
                    ));
                }
                Err(e) => {
                    lib.compile_errors.push((kind, format!("{e}")));
                }
            }
        }
        lib
    }

    /// Loads `GlobalShaderCache-PC-D3D-SM3.bin` from a BL2 cooked folder and compiles its canonical
    /// post-process passes.
    pub fn load_from_cooked(cooked_dir: &Path, disk_cache: Option<&Sm3DiskCache>) -> Result<Self, Sm3Error> {
        let path = cooked_dir.join("GlobalShaderCache-PC-D3D-SM3.bin");
        let cache = GlobalShaderCache::load_file(&path)?;
        Ok(Self::from_cache(&cache, disk_cache))
    }

    /// Discovers and caches the local Borderlands 2 installation's `GlobalShaderCache-PC-D3D-SM3.bin`
    /// once per process (returns `None` when no BL2 install is present or `OPENWILLOW_SM3_SHADERS=0`).
    pub fn discover_default() -> Option<Arc<Self>> {
        static CACHE: OnceLock<Option<Arc<GlobalSm3Library>>> = OnceLock::new();
        CACHE
            .get_or_init(|| {
                let cooked = crate::sm3_runtime::discover_bl2_cooked_dir()?;
                Self::load_from_cooked(&cooked, None)
                    .ok()
                    .filter(|lib| !lib.passes.is_empty())
                    .map(Arc::new)
            })
            .clone()
    }

    pub fn get(&self, kind: GlobalSm3PassKind) -> Option<&CompiledGlobalSm3Pass> {
        self.passes.get(&kind)
    }
}

/// Live `wgpu::RenderPipeline` + bind-group layouts for one compiled global SM3 post-process pass.
pub struct GlobalSm3GpuPass {
    pub kind: GlobalSm3PassKind,
    pub shader_type: String,
    pub target_format: wgpu::TextureFormat,
    pub pipeline: wgpu::RenderPipeline,
    pub const_bgl: Option<wgpu::BindGroupLayout>,
    pub sampler_bgl: Option<wgpu::BindGroupLayout>,
    pub const_buffer_bytes: usize,
    pub const_buffer_len: u32,
    pub inline_defs: Vec<(u16, [f32; 4])>,
    pub float4_params: BTreeMap<String, (u16, u16)>,
    pub sampler_params: BTreeMap<String, u16>,
}

impl GlobalSm3GpuPass {
    /// Allocates a `[f32; 4]` constant register array seeded with the shader's inline `def cN`
    /// literals and sized to `const_buffer_len`.
    pub fn new_const_buffer(&self) -> Vec<[f32; 4]> {
        let len = (self.const_buffer_len as usize).max(16);
        let mut buf = vec![[0.0f32; 4]; len];
        for &(slot, val) in &self.inline_defs {
            let idx = usize::from(slot);
            if idx < buf.len() {
                buf[idx] = val;
            }
        }
        buf
    }

    /// Sets a named `float4` CTAB uniform register inside `consts`.
    pub fn set_float4(&self, consts: &mut [[f32; 4]], name: &str, value: [f32; 4]) -> bool {
        let Some(&(base, _count)) = self.float4_params.get(name) else {
            return false;
        };
        let idx = usize::from(base);
        if idx < consts.len() {
            consts[idx] = value;
            true
        } else {
            false
        }
    }

    /// Serializes `consts` into a byte buffer sized to `const_buffer_bytes` for `queue.write_buffer`.
    pub fn pack_const_bytes(&self, consts: &[[f32; 4]]) -> Vec<u8> {
        let mut out = vec![0u8; self.const_buffer_bytes];
        let max_slots = (self.const_buffer_bytes / 16).min(consts.len());
        for (i, slot) in consts.iter().take(max_slots).enumerate() {
            let base = i * 16;
            for (lane, &v) in slot.iter().enumerate() {
                let finite = if v.is_finite() { v } else { 0.0 };
                out[base + lane * 4..base + (lane + 1) * 4]
                    .copy_from_slice(&finite.to_le_bytes());
            }
        }
        out
    }
}

/// Collection of GPU-ready global SM3 post-process pipelines built on a `wgpu::Device`.
pub struct GlobalSm3PostRuntime {
    pub gpu_passes: BTreeMap<GlobalSm3PassKind, GlobalSm3GpuPass>,
    pub build_errors: Vec<(GlobalSm3PassKind, String)>,
    lut_const_buf: Option<wgpu::Buffer>,
    lut_const_bg: Option<wgpu::BindGroup>,
}

impl GlobalSm3PostRuntime {
    /// Compiles every pass in `lib` into a validated `wgpu::RenderPipeline`.
    /// `GlobalSm3PassKind::LutBlender` targets `wgpu::TextureFormat::Rgba8Unorm` (matching BL2's
    /// `256x16` `ColorGradingLUT`); all other HDR passes target `target_format`.
    pub fn build_on_device(
        device: &wgpu::Device,
        lib: &GlobalSm3Library,
        target_format: wgpu::TextureFormat,
    ) -> Self {
        let mut runtime = Self {
            gpu_passes: BTreeMap::new(),
            build_errors: Vec::new(),
            lut_const_buf: None,
            lut_const_bg: None,
        };

        for (&kind, pass) in &lib.passes {
            let Some((has_c, has_i, has_b, const_bytes)) = sm3_constants_layout(&pass.compiled_ps) else {
                runtime
                    .build_errors
                    .push((kind, "unsupported SM3 constant layout".to_string()));
                continue;
            };
            let needs_const_bg = has_c || has_i || has_b;
            let const_bgl = if needs_const_bg {
                Some(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("global_sm3_const_bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                }))
            } else {
                None
            };

            let sampler_bgl = if !pass.compiled_ps.samplers_used.is_empty() {
                let mut entries = Vec::with_capacity(pass.compiled_ps.samplers_used.len() * 2);
                for smp in &pass.compiled_ps.samplers_used {
                    let view_dimension = match smp.dim {
                        Sm3SamplerDim::Tex2D => wgpu::TextureViewDimension::D2,
                        Sm3SamplerDim::TexCube => wgpu::TextureViewDimension::Cube,
                        Sm3SamplerDim::Tex3D => wgpu::TextureViewDimension::D3,
                    };
                    entries.push(wgpu::BindGroupLayoutEntry {
                        binding: smp.texture_binding,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension,
                            multisampled: false,
                        },
                        count: None,
                    });
                    entries.push(wgpu::BindGroupLayoutEntry {
                        binding: smp.sampler_binding,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    });
                }
                Some(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("global_sm3_sampler_bgl"),
                    entries: &entries,
                }))
            } else {
                None
            };

            let empty_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("global_sm3_empty_bgl"),
                entries: &[],
            });
            let mut bgls: Vec<Option<&wgpu::BindGroupLayout>> = Vec::new();
            if let Some(ref c) = const_bgl {
                bgls.push(Some(c));
            } else if sampler_bgl.is_some() {
                bgls.push(Some(&empty_bgl));
            }
            if let Some(ref s) = sampler_bgl {
                bgls.push(Some(s));
            }

            let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("global_sm3_pipe_layout"),
                bind_group_layouts: &bgls,
                immediate_size: 0,
            });

            let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("global_sm3_adapter_vs"),
                source: wgpu::ShaderSource::Wgsl(pass.adapter_vs_wgsl.as_str().into()),
            });
            let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("global_sm3_ps"),
                source: wgpu::ShaderSource::Wgsl(pass.compiled_ps.wgsl.as_str().into()),
            });

            let pass_format = match kind {
                GlobalSm3PassKind::LutBlender => wgpu::TextureFormat::Rgba8Unorm,
                _ => target_format,
            };
            let targets = [Some(wgpu::ColorTargetState {
                format: pass_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })];
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&pass.shader_type),
                layout: Some(&pipe_layout),
                vertex: wgpu::VertexState {
                    module: &vs_mod,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &fs_mod,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &targets,
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });

            if kind == GlobalSm3PassKind::LutBlender
                && let Some(ref c_bgl) = const_bgl
                && const_bytes > 0
            {
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("global_sm3_lut_blender_consts"),
                    size: const_bytes as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("global_sm3_lut_blender_const_bg"),
                    layout: c_bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: buf.as_entire_binding(),
                    }],
                });
                runtime.lut_const_buf = Some(buf);
                runtime.lut_const_bg = Some(bg);
            }

            runtime.gpu_passes.insert(
                kind,
                GlobalSm3GpuPass {
                    kind,
                    shader_type: pass.shader_type.clone(),
                    target_format: pass_format,
                    pipeline,
                    const_bgl,
                    sampler_bgl,
                    const_buffer_bytes: const_bytes,
                    const_buffer_len: pass.compiled_ps.const_buffer_len,
                    inline_defs: pass.compiled_ps.inline_defs.clone(),
                    float4_params: pass.float4_params.clone(),
                    sampler_params: pass.sampler_params.clone(),
                },
            );
        }

        runtime
    }

    /// Returns `true` when BL2's compiled `FLUTBlenderPixelShader<1>` pipeline and uniform buffer
    /// are ready to bake a `256x16` `Rgba8Unorm` ColorGrading LUT on the GPU.
    pub fn has_lut_blender(&self) -> bool {
        self.gpu_passes.contains_key(&GlobalSm3PassKind::LutBlender)
            && self.lut_const_buf.is_some()
            && self.lut_const_bg.is_some()
    }

    /// Encodes BL2's compiled `FLUTBlenderPixelShader<1>` pass to bake a `256x16` `Rgba8Unorm`
    /// ColorGrading LUT from `PostProcessSettings` (`Scene_Shadows`, `Scene_HighLights`,
    /// `Scene_MidTones`, `Scene_Desaturation`, `Scene_Colorize`; exact BL2 `FLUTBlender` CTAB
    /// uniform packing). Returns `true` if the pass was encoded.
    pub fn encode_lut_blender_1(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_lut_view: &wgpu::TextureView,
        settings: &crate::lighting::PostProcessSettings,
    ) -> bool {
        let (Some(pass), Some(buf), Some(bg)) = (
            self.gpu_passes.get(&GlobalSm3PassKind::LutBlender),
            self.lut_const_buf.as_ref(),
            self.lut_const_bg.as_ref(),
        ) else {
            return false;
        };
        let s = settings.sanitized();
        let desat = s.desaturation.clamp(0.0, 1.0);
        let inv_hi = [
            1.0 / s.high_lights[0].max(1e-4),
            1.0 / s.high_lights[1].max(1e-4),
            1.0 / s.high_lights[2].max(1e-4),
            0.0,
        ];
        let mut consts = pass.new_const_buffer();
        pass.set_float4(&mut consts, "LUTWeights", [1.0, 0.0, 0.0, 0.0]);
        pass.set_float4(
            &mut consts,
            "SceneShadowsAndDesaturation",
            [s.shadows[0], s.shadows[1], s.shadows[2], 1.0 - desat],
        );
        pass.set_float4(&mut consts, "SceneInverseHighLights", inv_hi);
        pass.set_float4(
            &mut consts,
            "SceneMidTones",
            [
                s.mid_tones[0].clamp(0.25, 4.0),
                s.mid_tones[1].clamp(0.25, 4.0),
                s.mid_tones[2].clamp(0.25, 4.0),
                0.0,
            ],
        );
        pass.set_float4(
            &mut consts,
            "SceneScaledLuminanceWeights",
            [desat * 0.30, desat * 0.59, desat * 0.11, 0.0],
        );
        pass.set_float4(
            &mut consts,
            "SceneColorize",
            [
                s.colorize[0].clamp(0.5, 1.5),
                s.colorize[1].clamp(0.5, 1.5),
                s.colorize[2].clamp(0.5, 1.5),
                1.0,
            ],
        );
        // DisplayGamma = 2.2 -> GammaInverse = 1 / 2.2 so 2.2 * GammaInverse == 1.0.
        pass.set_float4(
            &mut consts,
            "GammaColorScaleAndInverse",
            [1.0, 1.0, 1.0, 1.0 / 2.2],
        );
        pass.set_float4(&mut consts, "GammaOverlayColor", [0.0, 0.0, 0.0, 0.0]);

        let bytes = pass.pack_const_bytes(&consts);
        queue.write_buffer(buf, 0, &bytes);

        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("global_sm3_flut_blender_1"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_lut_view,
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
        rpass.set_pipeline(&pass.pipeline);
        rpass.set_bind_group(0, bg, &[]);
        rpass.draw(0..3, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sm3_wgsl::{SM3_END_TOKEN, SM3_PS_VERSION};

    fn synthetic_global_cache() -> GlobalShaderCache {
        // Minimal ps_3_0 returning c8 with CTAB binding `SharedFogParameter0` at c8
        let mut ctab = Vec::new();
        ctab.extend_from_slice(b"CTAB");
        let name = b"SharedFogParameter0\0";
        let info_off = 28u32;
        let str_off = info_off + 20;
        ctab.extend_from_slice(&28u32.to_le_bytes());
        ctab.extend_from_slice(&0u32.to_le_bytes());
        ctab.extend_from_slice(&SM3_PS_VERSION.to_le_bytes());
        ctab.extend_from_slice(&1u32.to_le_bytes());
        ctab.extend_from_slice(&info_off.to_le_bytes());
        ctab.extend_from_slice(&0u32.to_le_bytes());
        ctab.extend_from_slice(&0u32.to_le_bytes());
        // Entry: name_off, reg_set=2 (float4), base=8, count=1, 10 zero bytes
        ctab.extend_from_slice(&str_off.to_le_bytes());
        ctab.extend_from_slice(&2u16.to_le_bytes());
        ctab.extend_from_slice(&8u16.to_le_bytes());
        ctab.extend_from_slice(&1u16.to_le_bytes());
        ctab.extend_from_slice(&[0u8; 10]);
        ctab.extend_from_slice(name);
        while ctab.len() % 4 != 0 {
            ctab.push(0);
        }
        let comment_tok = 0xFFFEu32 | (((ctab.len() / 4) as u32) << 16);
        // mov oC0, c8
        let mov_op = 0x0001u32 | (2u32 << 24);
        let dst_oc0 = 0x800F_0000u32 | (8u32 << 28); // ColorOut 0, xyzw
        let src_c8 = 0x80E4_0008u32 | (2u32 << 28); // Const 8, xyzw

        let mut bc = Vec::new();
        bc.extend_from_slice(&SM3_PS_VERSION.to_le_bytes());
        bc.extend_from_slice(&comment_tok.to_le_bytes());
        bc.extend_from_slice(&ctab);
        bc.extend_from_slice(&mov_op.to_le_bytes());
        bc.extend_from_slice(&dst_oc0.to_le_bytes());
        bc.extend_from_slice(&src_c8.to_le_bytes());
        bc.extend_from_slice(&SM3_END_TOKEN.to_le_bytes());

        GlobalShaderCache {
            engine_version: 832,
            licensee_version: 46,
            platform: 0,
            shader_type_crcs: Vec::new(),
            shaders: vec![GlobalShaderEntry {
                shader_type: "TExponentialHeightFogPixelShader<MSAASF_NoMSAA>".to_string(),
                shader_id: [1u8; 16],
                platform: 0,
                frequency: 3,
                bytecode: bc,
            }],
        }
    }

    #[test]
    fn compiles_synthetic_global_sm3_and_packs_ctab_register() {
        let cache = synthetic_global_cache();
        let lib = GlobalSm3Library::from_cache(&cache, None);
        assert!(lib.compile_errors.is_empty(), "errors: {:?}", lib.compile_errors);
        let pass = lib
            .get(GlobalSm3PassKind::ExpHeightFog)
            .expect("ExpHeightFog compiled");
        assert!(pass.adapter_vs_wgsl.contains("fn vs_main"));
        let mut consts = pass.new_const_buffer();
        assert!(pass.set_float4(&mut consts, "SharedFogParameter0", [0.1, 0.2, 0.3, 1.0]));
        assert_eq!(consts[8], [0.1, 0.2, 0.3, 1.0]);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation (OPENWILLOW_BL2) and GPU adapter"]
    fn real_install_global_sm3_builds_wgpu_post_pipelines() {
        let root = std::env::var("OPENWILLOW_BL2").expect("OPENWILLOW_BL2 must be set");
        let cooked = std::path::PathBuf::from(root)
            .join("WillowGame")
            .join("CookedPCConsole");
        let lib = GlobalSm3Library::load_from_cooked(&cooked, None)
            .expect("load GlobalShaderCache-PC-D3D-SM3.bin");
        assert!(
            lib.compile_errors.is_empty(),
            "unexpected SM3 compile errors: {:?}",
            lib.compile_errors
        );
        assert!(
            lib.passes.len() >= 5,
            "expected >= 5 canonical BL2 global post shaders, got {}",
            lib.passes.len()
        );
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .expect("GPU adapter");
        let (device, queue) = crate::executor::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("GPU device");
        let rt = GlobalSm3PostRuntime::build_on_device(
            &device,
            &lib,
            wgpu::TextureFormat::Rgba16Float,
        );
        assert!(
            rt.build_errors.is_empty(),
            "unexpected wgpu build errors: {:?}",
            rt.build_errors
        );
        assert_eq!(rt.gpu_passes.len(), lib.passes.len());

        // Verify `FLUTBlenderPixelShader<1>` bakes an exact identity 256x16 LUT for default settings.
        let lut_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_flut_256x16"),
            size: wgpu::Extent3d {
                width: 256,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let rb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test_flut_rb"),
            size: 256 * 16 * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        assert!(rt.encode_lut_blender_1(
            &queue,
            &mut enc,
            &lut_view,
            &crate::lighting::PostProcessSettings::default(),
        ));
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &lut_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &rb,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256 * 4),
                    rows_per_image: Some(16),
                },
            },
            wgpu::Extent3d {
                width: 256,
                height: 16,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(enc.finish()));
        let slice = rb.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let sample = |r: usize, g: usize, b: usize| -> [u8; 4] {
            let off = (g * 256 + b * 16 + r) * 4;
            [data[off], data[off + 1], data[off + 2], data[off + 3]]
        };
        for &(r, g, b) in &[
            (0usize, 0usize, 0usize),
            (15, 0, 0),
            (0, 15, 0),
            (0, 0, 15),
            (8, 8, 8),
            (15, 15, 15),
        ] {
            let got = sample(r, g, b);
            let exp = [
                ((r * 255 + 7) / 15) as u8,
                ((g * 255 + 7) / 15) as u8,
                ((b * 255 + 7) / 15) as u8,
            ];
            for ch in 0..3 {
                assert!(
                    got[ch].abs_diff(exp[ch]) <= 2,
                    "FLUTBlender<1> identity LUT({r},{g},{b}) ch={ch}: got {} != expected {}",
                    got[ch],
                    exp[ch]
                );
            }
        }
        drop(data);
        rb.unmap();
    }
}
