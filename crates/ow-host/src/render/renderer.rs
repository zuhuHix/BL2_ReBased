use super::*;

// Retain module-level `render::mod` import of `back_to_front` without modifying `render/mod.rs`.
const _: fn(&[(usize, u32, [f32; 3])], [f32; 3]) -> Vec<(usize, u32)> = back_to_front;

/// High bit stored inside `SceneRenderer::batch_visible_mark[idx]` tagging standard opaque/masked
/// batches (`material.flags.x < 0.5 && mat_flags == 0`) that route through the lean 7-fetch
/// `fs_opaque_basic` pipeline instead of monolithic 25-fetch `fs_main` (`UNVERIFIED` host
/// optimization).
const BATCH_OPAQUE_BASIC_FLAG: u32 = 1 << 31;
/// Low 31-bit mask isolating the per-frame visibility generation inside `batch_visible_mark[idx]`.
const VIS_GEN_MASK: u32 = 0x7FFF_FFFF;

/// Returns `true` when a `Pass::Opaque` / `Pass::Masked` slot has `material.flags.x < 0.5` and
/// `mat_flags == 0` so the lean 7-fetch `fs_opaque_basic` entry point is bit-identical to
/// `fs_main` (`UNVERIFIED` host optimization).
fn is_opaque_basic_slot(slot: Option<&MaterialSlot>, pass: Pass) -> bool {
    if !matches!(pass, Pass::Opaque | Pass::Masked) {
        return false;
    }
    let Some(s) = slot else {
        return true;
    };
    if s.sky.is_some() {
        return false;
    }
    let (_, is_master_world_vcolor) =
        crate::material::unpack_specular_power_and_master_world(s.specular_power);
    let mut mat_flags = crate::material::material_shader_flags_for_slot(
        &s.path,
        s.blend,
        s.unlit,
        &s.diffuse,
        is_master_world_vcolor,
    );
    if is_borealis_aurora_slot(&s.path) {
        mat_flags |= MATERIAL_FLAG_BOREALIS_AURORA;
    }
    if s.blend == Blend::Masked && is_menumap_foliage_slot(&s.path) {
        mat_flags |= MATERIAL_FLAG_FOLIAGE_LUMA_MASK;
    }
    if let Some(extra) = s.extra.as_deref()
        && (extra.decal_spec.is_some()
            || extra.master_igloo_walls.is_some()
            || extra.master_rocks.is_some()
            || extra.master_world_colorize.is_some())
    {
        return false;
    }
    mat_flags == 0
}

/// Builds a scene `wgpu::RenderPipeline` targeting a specific fragment entry point (`fs_main`,
/// `fs_sky`, or `fs_opaque_basic`) using `shared`'s exact pipeline layout and vertex buffers.
fn build_scene_pipeline_for_entry(
    shared: &SharedDeviceResources,
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    pass: Pass,
    two_sided: bool,
    mirrored: bool,
    entry_point: &str,
) -> wgpu::RenderPipeline {
    let front_face = if mirrored {
        MIRRORED_FRONT_FACE
    } else {
        FRONT_FACE
    };
    let cull_mode = (!two_sided && pass != Pass::Sky).then_some(wgpu::Face::Back);
    let blend = match pass {
        Pass::Sky | Pass::Opaque | Pass::Masked => wgpu::BlendState::REPLACE,
        Pass::Translucent => wgpu::BlendState::ALPHA_BLENDING,
        Pass::Additive => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        },
        Pass::Modulate => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        },
    };
    let (write, compare) = match pass {
        Pass::Opaque => (false, wgpu::CompareFunction::Equal),
        Pass::Masked => (true, wgpu::CompareFunction::GreaterEqual),
        Pass::Sky => (false, wgpu::CompareFunction::Always),
        _ => (false, wgpu::CompareFunction::GreaterEqual),
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry_point),
        layout: Some(&shared.layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                        7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                        11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_LIGHT_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(write),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: SCENE_HDR_FORMAT,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn build_scene_pipeline_for_pass(
    shared: &SharedDeviceResources,
    pass: Pass,
    two_sided: bool,
    mirrored: bool,
) -> wgpu::RenderPipeline {
    if pass == Pass::Sky {
        RENDER_PIPELINE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        shared
            .render_pipeline_compiles
            .fetch_add(1, Ordering::Relaxed);
        build_scene_pipeline_for_entry(
            shared,
            &shared.device,
            &shared.shader,
            pass,
            two_sided,
            mirrored,
            "fs_sky",
        )
    } else {
        shared.build_scene_pipeline(pass, two_sided, mirrored)
    }
}

type OpaqueBasicPipelineMap = DetMap<(Pass, bool, bool), wgpu::RenderPipeline>;
type OpaqueBasicPipelineCache =
    Vec<(std::sync::Weak<SharedDeviceResources>, OpaqueBasicPipelineMap)>;

static OPAQUE_BASIC_PIPELINES: OnceLock<Mutex<OpaqueBasicPipelineCache>> = OnceLock::new();

/// Ensures `fs_opaque_basic` pipelines for every key in `needed` exist in the per-device weak
/// cache without duplicating compiles across `SceneRenderer`s sharing a `DeviceRenderCache`.
fn ensure_opaque_basic_pipelines(
    shared: &Arc<SharedDeviceResources>,
    needed: &BTreeSet<(Pass, bool, bool)>,
) {
    if needed.is_empty() {
        return;
    }
    let cache = OPAQUE_BASIC_PIPELINES.get_or_init(|| Mutex::new(Vec::new()));
    let mut missing: Vec<(Pass, bool, bool)> = Vec::new();
    {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(w, _)| w.strong_count() > 0);
        let existing = guard
            .iter()
            .find(|(w, _)| w.ptr_eq(&Arc::downgrade(shared)))
            .map(|(_, m)| m);
        for &k in needed {
            if existing.is_none_or(|m| !m.contains_key(&k)) {
                missing.push(k);
            }
        }
    }
    if missing.is_empty() {
        return;
    }
    let mut compiled: Vec<((Pass, bool, bool), wgpu::RenderPipeline)> =
        Vec::with_capacity(missing.len());
    for &(pass, two_sided, mirrored) in &missing {
        RENDER_PIPELINE_COMPILES.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        shared
            .render_pipeline_compiles
            .fetch_add(1, Ordering::Relaxed);
        let p = build_scene_pipeline_for_entry(
            shared,
            &shared.device,
            &shared.shader,
            pass,
            two_sided,
            mirrored,
            "fs_opaque_basic",
        );
        compiled.push(((pass, two_sided, mirrored), p));
    }
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|(w, _)| w.strong_count() > 0);
    let weak = Arc::downgrade(shared);
    if let Some((_, map)) = guard.iter_mut().find(|(w, _)| w.ptr_eq(&weak)) {
        for (k, p) in compiled {
            map.insert(k, p);
        }
    } else {
        let mut map = DetMap::new();
        for (k, p) in compiled {
            map.insert(k, p);
        }
        guard.push((weak, map));
    }
}

/// Snapshots the cached `fs_opaque_basic` pipeline handles (`Arc`-backed, cheap clone) for
/// `shared` before beginning Pass 2 so no mutex is held during render-pass encoding.
fn snapshot_opaque_basic_pipelines(
    shared: &Arc<SharedDeviceResources>,
) -> Option<OpaqueBasicPipelineMap> {
    let cache = OPAQUE_BASIC_PIPELINES.get()?;
    let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    let weak = Arc::downgrade(shared);
    guard
        .iter()
        .find(|(w, _)| w.ptr_eq(&weak))
        .map(|(_, map)| map.clone())
}

/// Returns `true` when two packed 64-byte `shadow_vp` matrices match bit-identically or within
/// `1e-5` per float lane (allowing static Pass-0 shadow-map caching on idle/texel-snapped frames).
#[inline]
fn shadow_mat_bytes_approx_eq(prev: &[u8; 64], curr: &[u8; 64]) -> bool {
    if prev == curr {
        return true;
    }
    for i in 0..16 {
        let off = i * 4;
        let a = f32::from_le_bytes([prev[off], prev[off + 1], prev[off + 2], prev[off + 3]]);
        let b = f32::from_le_bytes([curr[off], curr[off + 1], curr[off + 2], curr[off + 3]]);
        if !a.is_finite() || !b.is_finite() || (a - b).abs() > 1e-5 {
            return false;
        }
    }
    true
}

/// Action chosen for a `translucent_without_alpha` (opaque-diffuse translucent) batch after
/// [`Sm3RuntimeScene`] binding (**UNVERIFIED** host gating heuristic).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwaBatchAction {
    /// Ordinary slot (not `pre_skipped` and not `translucent_without_alpha`).
    KeepStandard,
    /// Opaque-diffuse translucent slot with a live SM3 shader binding: keep alive for SM3 while
    /// clearing `resolved_material` so toggling SM3 off never falls back to a solid opaque quad.
    KeepSm3Only,
    /// Pre-skipped (`blended_undecoded`) or unbound `translucent_without_alpha` stand-in: prune.
    Prune,
}

/// Classifies whether a batch should be retained normally, retained as SM3-only shader-alpha, or
/// pruned (**UNVERIFIED** host gating heuristic).
pub fn classify_twa_batch_action(
    is_pre_skipped: bool,
    is_twa: bool,
    sm3_bound: bool,
) -> TwaBatchAction {
    if is_pre_skipped {
        TwaBatchAction::Prune
    } else if !is_twa {
        TwaBatchAction::KeepStandard
    } else if sm3_bound {
        TwaBatchAction::KeepSm3Only
    } else {
        TwaBatchAction::Prune
    }
}

/// Returns `true` when `slot` carries a valid cooked SM3 shader identity (`material_id` or
/// `base_material_id`) or decal metadata that [`Sm3RuntimeScene`] can attempt to bind, rejecting
/// empty/placeholder `Sm3MaterialData` stand-ins (**UNVERIFIED** host gating heuristic).
pub fn sm3_slot_has_shader_candidate(slot: &MaterialSlot) -> bool {
    slot.extra.as_deref().is_some_and(|e| {
        e.is_decal
            || e.sm3
                .as_deref()
                .is_some_and(|d| d.material_id.is_some() || d.base_material_id.is_some())
    })
}

/// Returns `true` when a normal/emissive/specular texture candidate is non-stub, non-empty, and
/// does not reference `Common_Textures.Stub.*` even if the caller left `candidate.stub == false`
/// (**UNVERIFIED** host fallback hygiene).
pub fn is_usable_non_stub_candidate(candidate: &crate::draw::DiffuseCandidate) -> bool {
    if candidate.stub {
        return false;
    }
    let trimmed = candidate.path.trim();
    !trimmed.is_empty() && !trimmed.to_ascii_lowercase().contains("common_textures.stub.")
}

/// Coarse per-batch dynamic light cap for SM3 additive dynamic-light AABB culling: aligns
/// discrete GPU profiles with [`DISCRETE_GPU_MAX_DYNAMIC_LIGHTS`] (`64`) while strictly respecting
/// integrated-GPU (`16`), default (`32`), and any lower caller budgets (**UNVERIFIED** host
/// performance budget).
pub fn effective_sm3_batch_light_cap(max_dynamic_lights: usize) -> usize {
    let ceiling = DISCRETE_GPU_MAX_DYNAMIC_LIGHTS.max(SM3_MAX_DYNAMIC_LIGHTS);
    max_dynamic_lights.min(ceiling)
}

/// Sub-pass bucket for blended static-mesh draws (**UNVERIFIED** host pass-ordering rule):
/// `Modulate` decals (wall grime, stains, graffiti) render first on the fogged opaque scene
/// BEFORE world depth-edge comic ink (`post_fog_edge_apply`), while `Translucent` and `Additive`
/// sheets (glass, fogsheets, water, `BorealisMesh` aurora) render AFTER `post_fog_edge_apply`
/// so depth-edge cel-shading ink never darkens on top of aurora or translucent sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlendedSubPass {
    /// `Blend::Modulate` decals drawn before `post_fog_edge_apply` and before translucent/additive sheets.
    ModulateDecals = 0,
    /// `Blend::Translucent` and `Blend::Additive` sheets drawn after `post_fog_edge_apply`.
    TranslucentAndAdditive = 1,
}

/// Maps a material [`Blend`] mode to its blended sub-pass bucket, or `None` for non-blended
/// (`Opaque` / `Masked`) materials (**UNVERIFIED** host pass-ordering rule).
pub fn blended_sub_pass_for_blend(blend: Blend) -> Option<BlendedSubPass> {
    match blend {
        Blend::Modulate => Some(BlendedSubPass::ModulateDecals),
        Blend::Translucent | Blend::Additive => Some(BlendedSubPass::TranslucentAndAdditive),
        _ => None,
    }
}

/// Sanitizes a squared sort distance so non-finite values (`NaN`/`±Inf`) sort deterministically
/// after finite distances without panicking (**UNVERIFIED** host sorting guard).
fn sanitize_sort_distance(dist_sq: f64) -> f64 {
    if dist_sq.is_finite() {
        dist_sq
    } else {
        f64::NEG_INFINITY
    }
}

/// Deterministic comparator for blended draw entries `(sub_pass, dist_sq, batch_idx, instance_idx)`:
/// 1. [`BlendedSubPass::ModulateDecals`] always precedes [`BlendedSubPass::TranslucentAndAdditive`]
///    regardless of camera distance so wall decals never sort in front of foreground glass/fogsheets.
/// 2. Within each sub-pass, larger `dist_sq` (farther from eye) draws first (back-to-front);
///    non-finite distances sort deterministically last.
/// 3. Equal distances break ties deterministically by `(batch_idx, instance_idx)` ascending.
///
/// (**UNVERIFIED** against running `Borderlands2.exe`.)
pub fn compare_blended_draw_order(
    a: (BlendedSubPass, f64, usize, u32),
    b: (BlendedSubPass, f64, usize, u32),
) -> std::cmp::Ordering {
    a.0.cmp(&b.0)
        .then_with(|| sanitize_sort_distance(b.1).total_cmp(&sanitize_sort_distance(a.1)))
        .then_with(|| a.2.cmp(&b.2))
        .then_with(|| a.3.cmp(&b.3))
}

/// Stably partitions an already back-to-front-sorted blended draw slice `(dist_sq, batch_idx, instance_idx)`
/// so all `Modulate` decals (`is_modulate(batch_idx) == true`) precede all `Translucent`/`Additive`
/// draws (`is_modulate(batch_idx) == false`), preserving exact back-to-front distance order and
/// deterministic tie-breaking within each sub-pass (**UNVERIFIED** host pass-ordering rule).
///
/// Returns `modulate_count`: `draws[..modulate_count]` is the `Modulate` sub-pass and
/// `draws[modulate_count..]` is the `Translucent`/`Additive` sub-pass.
pub fn partition_blended_draws_modulate_first<F>(
    draws: &mut [(f64, usize, u32)],
    mut is_modulate: F,
) -> usize
where
    F: FnMut(usize) -> bool,
{
    if draws.is_empty() {
        return 0;
    }
    let mut modulate_count = 0usize;
    let mut saw_non_modulate = false;
    let mut needs_partition = false;
    for &(_, batch_idx, _) in draws.iter() {
        if is_modulate(batch_idx) {
            modulate_count += 1;
            if saw_non_modulate {
                needs_partition = true;
            }
        } else {
            saw_non_modulate = true;
        }
    }
    if needs_partition {
        draws.sort_by_key(|&(_, batch_idx, _)| u8::from(!is_modulate(batch_idx)));
    }
    modulate_count
}

/// Ordered GPU render passes executed after Pass 2 (`scene` opaque/sky/masked) and before
/// `viewmodel_pass` + `PostProcessPass` resolve.
///
/// Confirmed against `ORACLE-LIVE-3` `ref_01_final.png` vs `ref_01_nooutline.png`: real BL2's
/// distant glacier cliff comic outlines are fog-tinted icy blue (`[95, 111, 137]`, `p10 = 94.0`)
/// while near foreground silhouettes remain pure `#000000` (`p10 = 0.0`), proving world
/// `EdgeDetection` runs strictly BEFORE `HeightFog` and BEFORE `Translucent`/`Additive` sheets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenePostOpaquePass {
    /// Pass 3a: `Blend::Modulate` decals (wall grime/graffiti) drawn before world ink and fog.
    BlendedModulateDecals,
    /// Pass 3b: Pre-fog world `EdgeApply` comic ink drawn AFTER opaque + modulate decals and
    /// BEFORE `HeightFog` and translucent/additive sheets (`BorealisMesh` aurora, glass, fogsheets).
    PreFogWorldEdgeApply,
    /// Pass 4: Fullscreen `HeightFog` composited over opaque geometry, modulate decals, and world ink.
    FullscreenHeightFog,
    /// Pass 5: `SceneColorCopy` + `SceneDepthCopy` for SM3 refraction/depth-reading shaders.
    SceneColorDepthCopy,
    /// Pass 6: `Blend::Translucent` and `Blend::Additive` static-mesh sheets (including `BorealisMesh`).
    BlendedTranslucentAndAdditive,
    /// Pass 7: Caller-supplied `hooks.post_ink_translucent` (VFX, rarity loot beams, lens splats).
    PostInkTranslucentHook,
}

/// Inputs governing which post-opaque scene passes execute on a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScenePostOpaquePassInputs {
    pub debug_pass_mode: DebugPassMode,
    pub ink_outlines_enabled: bool,
    pub world_ink_strength: f32,
    pub has_active_fog: bool,
    pub has_inv_view_proj: bool,
    pub has_scene_copy_bindings: bool,
    pub modulate_draw_count: usize,
    pub translucent_additive_draw_count: usize,
    pub has_post_ink_translucent_hook: bool,
}

/// Computes the exact deterministic post-opaque render pass schedule for [`SceneRenderer::encode_with_hooks`].
pub fn plan_post_opaque_passes(inputs: ScenePostOpaquePassInputs) -> Vec<ScenePostOpaquePass> {
    let mut passes = Vec::with_capacity(6);
    if inputs.modulate_draw_count > 0 {
        passes.push(ScenePostOpaquePass::BlendedModulateDecals);
    }
    let run_world_edge = inputs.ink_outlines_enabled
        && inputs.debug_pass_mode == DebugPassMode::Final
        && inputs.world_ink_strength.is_finite()
        && inputs.world_ink_strength > 0.0;
    if run_world_edge {
        passes.push(ScenePostOpaquePass::PreFogWorldEdgeApply);
    }
    let run_fog = matches!(
        inputs.debug_pass_mode,
        DebugPassMode::Final | DebugPassMode::NoOutline | DebugPassMode::NoPost
    );
    let use_fullscreen_fog = run_fog && inputs.has_active_fog && inputs.has_inv_view_proj;
    if use_fullscreen_fog {
        passes.push(ScenePostOpaquePass::FullscreenHeightFog);
    }
    let has_any_blended =
        inputs.modulate_draw_count > 0 || inputs.translucent_additive_draw_count > 0;
    if inputs.has_scene_copy_bindings && has_any_blended {
        passes.push(ScenePostOpaquePass::SceneColorDepthCopy);
    }
    if inputs.translucent_additive_draw_count > 0 {
        passes.push(ScenePostOpaquePass::BlendedTranslucentAndAdditive);
    }
    if inputs.has_post_ink_translucent_hook {
        passes.push(ScenePostOpaquePass::PostInkTranslucentHook);
    }
    passes
}

impl SceneRenderer {
    /// Uploads `plan` for drawing into `format` targets lit by `lighting`, decoding its textures through `textures`.
    /// `Err` for a target format the renderer does not draw into ([`capture_order`]), a buffer larger than the device
    /// allows, or more instances in a batch than a draw can count.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<TextureAsset, String>,
    ) -> Result<SceneRenderer, String> {
        let mut wrapped = |path: &str| textures(path).map(GpuTexture::Rgba);
        Self::new_with_gpu_textures(device, queue, format, plan, lighting, &mut wrapped)
    }

    /// Uploads `plan` like [`SceneRenderer::new`], accepting native BC1/BC3 [`GpuTexture`] payloads when the device
    /// supports [`wgpu::Features::TEXTURE_COMPRESSION_BC`] and falling back to RGBA8 otherwise.
    pub fn new_with_gpu_textures(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
    ) -> Result<SceneRenderer, String> {
        let default_cache = GpuTextureDiskCache::default_dir().and_then(|dir| {
            let stamps = GpuTextureDiskCache::discover_install_source_stamps();
            (!stamps.is_empty()).then(|| (GpuTextureDiskCache::at_dir(dir), stamps))
        });
        let cache_arg = default_cache
            .as_ref()
            .map(|(cache, stamps)| (cache, stamps.as_slice()));
        Self::new_with_gpu_textures_cached(
            device, queue, format, plan, lighting, textures, cache_arg, None, false, None,
        )
    }

    /// Uploads `plan` like [`SceneRenderer::new_with_gpu_textures`] with an explicit SM3 shader
    /// library override (`Some(Some(lib))` enables SM3 using `lib`, `Some(None)` disables SM3
    /// regardless of environment, `None` follows `OPENWILLOW_SM3_SHADERS` + default discovery).
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_gpu_textures_and_sm3(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
        sm3_override: Option<Option<Arc<Sm3ShaderLibrary>>>,
    ) -> Result<SceneRenderer, String> {
        Self::new_with_gpu_textures_cached(
            device,
            queue,
            format,
            plan,
            lighting,
            textures,
            None,
            None,
            false,
            sm3_override,
        )
    }

    /// Uploads `plan` like [`SceneRenderer::new_with_gpu_textures`] using an explicit
    /// [`GpuTextureDiskCache`] + source-file manifest `(cache, stamps)` and optional
    /// [`DeviceRenderCache`] (used by tests and warm multi-map launchers; strict
    /// `(path, len, mtime)` + checksum validation).
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_gpu_textures_with_cache(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
        cache: &GpuTextureDiskCache,
        stamps: &[SourceFileStamp],
        device_cache: Option<&DeviceRenderCache>,
    ) -> Result<SceneRenderer, String> {
        Self::new_with_gpu_textures_cached(
            device,
            queue,
            format,
            plan,
            lighting,
            textures,
            Some((cache, stamps)),
            device_cache,
            true,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_gpu_textures_cached(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        plan: &DrawPlan,
        lighting: Lighting,
        textures: &mut dyn FnMut(&str) -> Result<GpuTexture, String>,
        disk_cache: Option<(&GpuTextureDiskCache, &[SourceFileStamp])>,
        device_cache: Option<&DeviceRenderCache>,
        persist_inline_textures: bool,
        sm3_override: Option<Option<Arc<Sm3ShaderLibrary>>>,
    ) -> Result<SceneRenderer, String> {
        if capture_order(format).is_none() {
            return Err(format!(
                "the renderer draws into 8-bit RGBA or BGRA targets, not {format:?}"
            ));
        }
        let max_buffer = device.limits().max_buffer_size;
        let fits = |what: &str, bytes: u64| {
            if bytes > max_buffer {
                Err(format!(
                    "{what} of {bytes} bytes exceed the device's {max_buffer}-byte buffers"
                ))
            } else {
                Ok(())
            }
        };

        // Pre-validate mesh vertex/index byte sizes before allocating GPU resources (preserves exact error checks).
        let mut mesh_v_lens = Vec::with_capacity(plan.meshes.len());
        let mut mesh_i_lens = Vec::with_capacity(plan.meshes.len());
        let mut total_vertex_bytes = 0u64;
        let mut total_index_bytes = 0u64;
        for m in &plan.meshes {
            let v_bytes = (m.vertices.len() as u64)
                .checked_mul(VERTEX_BYTES as u64)
                .ok_or("vertices size overflows")?;
            let i_bytes = (m.indices.len() as u64)
                .checked_mul(4)
                .ok_or("indices size overflows")?;
            fits("vertices", v_bytes)?;
            fits("indices", i_bytes)?;
            total_vertex_bytes += v_bytes;
            total_index_bytes += i_bytes;
            mesh_v_lens.push(v_bytes as usize);
            mesh_i_lens.push(i_bytes as usize);
        }

        // Pre-validate per-vertex lightmap streams and longest mesh zero-light buffer.
        let mut vlight_lens = Vec::with_capacity(plan.lightings.len());
        let mut total_vertex_light_bytes = 0u64;
        for l in &plan.lightings {
            let count = l
                .samples
                .as_deref()
                .map_or(0, |s| s.len())
                .max(l.override_colors.as_deref().map_or(0, |c| c.len()))
                .max(l.shadow_1d.as_deref().map_or(0, |s| s.len()));
            let bytes = (count as u64)
                .checked_mul(VERTEX_LIGHT_BYTES)
                .ok_or("vertex light buffer size overflows")?;
            fits("vertex light", bytes)?;
            total_vertex_light_bytes += bytes;
            vlight_lens.push(bytes as usize);
        }
        let longest = plan
            .meshes
            .iter()
            .map(|m| m.vertices.len())
            .max()
            .unwrap_or(1)
            .max(1);
        let zero_bytes = (longest as u64)
            .checked_mul(VERTEX_LIGHT_BYTES)
            .ok_or("the zero light buffer's size overflows")?;
        fits("the zero light buffer", zero_bytes)?;

        // Reuse shared WGSL shader module, bind group layouts, pipeline layouts, samplers, and 1x1
        // fallback textures via explicit `DeviceRenderCache` or active `Gpu` session ID (compiled
        // ONCE per device session without ever colliding across separate `wgpu::Instance` hubs).
        let shared = if let Some(explicit) = device_cache {
            Arc::clone(&explicit.0)
        } else if let Some(session_id) = crate::app::attaching_gpu_session_id() {
            SharedDeviceResources::get_or_create_for_session(session_id, device, queue)
        } else {
            Arc::new(SharedDeviceResources::create(device, queue))
        };

        let max_dimension = device.limits().max_texture_dimension_2d;
        let shadow_map_dim = DIRECTIONAL_SHADOW_MAP_SIZE.min(max_dimension).max(256);
        let shadow_depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("directional shadow depth"),
            size: wgpu::Extent3d {
                width: shadow_map_dim,
                height: shadow_map_dim,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_depth_view = shadow_depth_texture.create_view(&Default::default());
        // Clear the directional shadow depth map to 1.0 once at startup so its initial layout is
        // valid even on frames where directional shadowing is disabled.
        {
            let mut init_enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("init directional shadow depth"),
            });
            let _ = init_enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear directional shadow depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            queue.submit([init_enc.finish()]);
        }
        let shadow_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("directional shadow globals"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("directional shadow globals"),
            layout: &shared.shadow_globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_globals.as_entire_binding(),
            }],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let edge_apply_world_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("edge apply world uniforms"),
            size: EDGE_APPLY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let edge_apply_fg_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("edge apply fg uniforms"),
            size: EDGE_APPLY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let height_fog_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("height fog uniforms"),
            size: HEIGHT_FOG_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let light_attenuation_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light attenuation uniforms"),
            size: LIGHT_ATTENUATION_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_copy_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene color/depth copy uniforms"),
            size: SCENE_COPY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (empty_lights, _) = pack_dynamic_lights(&[]);
        let lights_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("dynamic lights"),
            contents: &empty_lights,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &shared.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&shadow_depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&shared.shadow_sampler),
                },
            ],
        });

        let mut upload = UploadStats::default();
        let supports_bc = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);

        // Pre-scan translucent non-decal slots so opaque-alpha checks only run on textures that
        // actually need `translucent_without_alpha` (~5% of textures instead of all 394).
        let mut translucent_paths: DetSet<&str> = DetSet::new();
        for slot in &plan.slots {
            if Pass::of(Some(slot)) == Pass::Translucent
                && !crate::material::is_grafitto_decal_slot(&slot.path)
                && slot.extra.as_deref().is_none_or(|e| e.decal_spec.is_none())
            {
                for c in &slot.diffuse {
                    translucent_paths.insert(c.path.as_str());
                }
            }
        }

        // Load warm on-disk pre-decoded texture/lightmap pack when enabled and manifest-verified.
        let pack_key = disk_cache.map(|_| GpuTextureDiskCache::plan_pack_key(plan));
        let mut warm_pack: Option<DetMap<String, CachedGpuTexture>> =
            match (disk_cache, pack_key.as_deref()) {
                (Some((cache, stamps)), Some(key)) => cache.load_pack(key, stamps),
                _ => None,
            };
        let cache_was_hit = warm_pack.is_some();
        let mut to_persist: DetMap<String, CachedGpuTexture> = DetMap::new();
        let mut saw_tfc_texture = false;

        // Resolve unique `(path, srgb, luma_as_alpha)` uploads and flush them in bounded parallel
        // staging batches (~24 MiB) via `copy_buffer_to_texture` (eliminating ~3,800 individual
        // StagingBuffer allocations from `queue.write_texture`).
        let mut tex_key_to_id: DetMap<(String, bool, bool), Option<usize>> = DetMap::new();
        let mut finished_views: Vec<Option<(wgpu::TextureView, bool)>> = Vec::new();
        let mut pending_batch: Vec<PendingTextureUpload> = Vec::new();
        let mut pending_batch_bytes: usize = 0;

        let mut resolve_tex = |path: &str,
                               srgb: bool,
                               luma_as_alpha: bool,
                               upload: &mut UploadStats,
                               finished_views: &mut Vec<Option<(wgpu::TextureView, bool)>>,
                               pending_batch: &mut Vec<PendingTextureUpload>,
                               pending_batch_bytes: &mut usize|
         -> Option<usize> {
            let key = (path.to_string(), srgb, luma_as_alpha);
            if let Some(existing) = tex_key_to_id.get(&key) {
                return *existing;
            }
            let fetched: Option<(CachedGpuTexture, bool)> = if let Some(cached) =
                warm_pack.as_mut().and_then(|m| m.get(path).cloned())
            {
                Some((cached, true))
            } else {
                textures(path).ok().and_then(|gpu_tex| {
                    CachedGpuTexture::from_gpu_texture(
                        gpu_tex,
                        max_dimension,
                        supports_bc && !luma_as_alpha,
                    )
                })
            };
            let Some((cached_tex, from_tfc)) = fetched else {
                upload.textures_failed += 1;
                tex_key_to_id.insert(key, None);
                return None;
            };
            if from_tfc {
                saw_tfc_texture = true;
            }
            if disk_cache.is_some()
                && !cache_was_hit
                && (persist_inline_textures || from_tfc)
                && !to_persist.contains_key(path)
            {
                to_persist.insert(path.to_string(), cached_tex.clone());
            }
            let tex_id = finished_views.len();
            finished_views.push(None);
            let need_alpha_check = !luma_as_alpha && translucent_paths.contains(path);
            let payload_bytes = cached_tex.total_payload_bytes();
            pending_batch.push(PendingTextureUpload {
                tex_id,
                tex: cached_tex,
                srgb,
                luma_as_alpha,
                need_alpha_check,
            });
            *pending_batch_bytes += payload_bytes;
            tex_key_to_id.insert(key, Some(tex_id));
            if *pending_batch_bytes >= TEXTURE_STAGING_BATCH_BYTES {
                flush_texture_batch(
                    device,
                    queue,
                    supports_bc,
                    max_buffer,
                    pending_batch,
                    finished_views,
                    upload,
                );
                *pending_batch_bytes = 0;
            }
            Some(tex_id)
        };

        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        enum TexRef {
            Grey,
            White,
            WhiteLinear,
            BlackSrgb,
            FlatNormal,
            Uploaded(usize),
        }

        struct PendingMaterialSlot {
            colour: TexRef,
            data: TexRef,
            normal: TexRef,
            emissive: TexRef,
            specular: TexRef,
            params: Vec<u8>,
            check_translucent_opaque: Option<usize>,
            untextured_twa: bool,
            pre_skipped: bool,
        }

        let mut pending_slots: Vec<PendingMaterialSlot> = Vec::with_capacity(plan.slots.len());
        let mut sky_complete = Vec::with_capacity(plan.slots.len());
        let mut has_borealis_mesh = false;
        for slot in &plan.slots {
            let pass = Pass::of(Some(slot));
            if let Some(sky) = &slot.sky {
                let strip = resolve_tex(
                    &sky.strip,
                    true,
                    false,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                );
                let clouds = resolve_tex(
                    &sky.clouds,
                    true,
                    false,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                );
                // Optional probe for `Mat_SkyTimeOfDay_Master` `Masks` (`Sky_Multi2`) without
                // incrementing `upload.textures_failed` when absent in synthetic scenes.
                let mut masks_id: Option<usize> = None;
                let mut mask_candidates: Vec<String> = slot
                    .diffuse
                    .iter()
                    .filter(|c| {
                        let lo = c.path.to_ascii_lowercase();
                        lo.contains("sky_multi") || lo.contains("masks")
                    })
                    .map(|c| c.path.clone())
                    .collect();
                if let Some((pkg_prefix, _)) = sky.strip.split_once(':') {
                    mask_candidates.push(format!("{pkg_prefix}:Prop_Skybox.Textures.Sky_Multi2"));
                    mask_candidates.push(format!("{pkg_prefix}:Common_Materials.Sky.Sky_Multi2"));
                    mask_candidates.push(format!("{pkg_prefix}:Common_Textures.Sky.Sky_Multi2"));
                    mask_candidates.push("Prop_Skybox.Textures.Sky_Multi2".into());
                    mask_candidates.push("Common_Materials.Sky.Sky_Multi2".into());
                    mask_candidates.push("Common_Textures.Sky.Sky_Multi2".into());
                } else {
                    let strip_lo = sky.strip.to_ascii_lowercase();
                    if strip_lo.contains("transition") || strip_lo.contains("prop_skybox") {
                        mask_candidates.push("Prop_Skybox.Textures.Sky_Multi2".into());
                        mask_candidates.push("Common_Materials.Sky.Sky_Multi2".into());
                        mask_candidates.push("Common_Textures.Sky.Sky_Multi2".into());
                    }
                }
                for cand in &mask_candidates {
                    let prev_failed = upload.textures_failed;
                    if let Some(id) = resolve_tex(
                        cand,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        masks_id = Some(id);
                        break;
                    }
                    upload.textures_failed = prev_failed;
                }
                let params = material_bytes_with_sky_time_of_day(
                    Some(slot),
                    pass,
                    0.0,
                    [0.0; 3],
                    masks_id.is_some(),
                    lighting.sky_time_of_day(),
                );
                sky_complete.push(strip.is_some() && clouds.is_some());
                pending_slots.push(PendingMaterialSlot {
                    colour: strip.map_or(TexRef::Grey, TexRef::Uploaded),
                    data: clouds.map_or(TexRef::Grey, TexRef::Uploaded),
                    normal: TexRef::FlatNormal,
                    emissive: masks_id.map_or(TexRef::BlackSrgb, TexRef::Uploaded),
                    specular: TexRef::WhiteLinear,
                    params,
                    check_translucent_opaque: None,
                    untextured_twa: false,
                    pre_skipped: false,
                });
                continue;
            }
            sky_complete.push(false);
            let is_borealis = is_borealis_aurora_slot(&slot.path);
            if is_borealis {
                has_borealis_mesh = true;
            }

            let non_stub_normals: Vec<_> = slot
                .normal_candidates
                .iter()
                .filter(|c| is_usable_non_stub_candidate(c))
                .cloned()
                .collect();
            let (normal_ref, normal_strength) = if non_stub_normals.is_empty() {
                (TexRef::FlatNormal, 0.0f32)
            } else {
                let mut failed_nrm: Vec<String> = Vec::new();
                let picked_nrm = loop {
                    let Some(pick) =
                        pick_from(&non_stub_normals, &|p| !failed_nrm.iter().any(|f| f == p))
                    else {
                        break None;
                    };
                    let path = pick.path.clone();
                    match resolve_tex(
                        &path,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        Some(id) => break Some(id),
                        None => failed_nrm.push(path),
                    }
                };
                match picked_nrm {
                    Some(id) => {
                        upload.normal_maps += 1;
                        (TexRef::Uploaded(id), 1.0f32)
                    }
                    None => (TexRef::FlatNormal, 0.0f32),
                }
            };

            let sanitized_emissive = sanitize_rgb(slot.emissive_color, [0.0; 3]);
            let has_emissive_color = sanitized_emissive.iter().any(|&c| c > 0.0);
            let non_stub_emissive: Vec<_> = slot
                .emissive_candidates
                .iter()
                .filter(|c| is_usable_non_stub_candidate(c))
                .cloned()
                .collect();
            let allow_constant_over_stub =
                crate::material::is_switch_dome_emissive_slot(&slot.path);
            let (emissive_ref, effective_emissive_color) = if !has_emissive_color {
                (TexRef::BlackSrgb, [0.0; 3])
            } else if slot.emissive_candidates.is_empty()
                || (non_stub_emissive.is_empty() && allow_constant_over_stub)
            {
                (TexRef::White, sanitized_emissive)
            } else if non_stub_emissive.is_empty() {
                (TexRef::BlackSrgb, [0.0; 3])
            } else {
                let mut failed_emis: Vec<String> = Vec::new();
                let picked_emis = loop {
                    let Some(pick) = pick_from(&non_stub_emissive, &|p| {
                        !failed_emis.iter().any(|f| f == p)
                    }) else {
                        break None;
                    };
                    let path = pick.path.clone();
                    match resolve_tex(
                        &path,
                        true,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        Some(id) => break Some(id),
                        None => failed_emis.push(path),
                    }
                };
                match picked_emis {
                    Some(id) => {
                        upload.emissive_maps += 1;
                        (TexRef::Uploaded(id), sanitized_emissive)
                    }
                    None => (TexRef::BlackSrgb, [0.0; 3]),
                }
            };

            let non_stub_spec: Vec<_> = slot
                .specular_candidates
                .iter()
                .filter(|c| is_usable_non_stub_candidate(c))
                .cloned()
                .collect();
            let (specular_ref, has_specular_map) = if non_stub_spec.is_empty() {
                (TexRef::WhiteLinear, false)
            } else {
                let mut failed_spec: Vec<String> = Vec::new();
                let picked_spec = loop {
                    let Some(pick) =
                        pick_from(&non_stub_spec, &|p| !failed_spec.iter().any(|f| f == p))
                    else {
                        break None;
                    };
                    let path = pick.path.clone();
                    match resolve_tex(
                        &path,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        Some(id) => break Some(id),
                        None => failed_spec.push(path),
                    }
                };
                match picked_spec {
                    Some(id) => {
                        upload.specular_maps += 1;
                        (TexRef::Uploaded(id), true)
                    }
                    None => (TexRef::WhiteLinear, false),
                }
            };

            let recalibrated_emissive = crate::material::bloom_recalibrated_emissive_color(
                &slot.path,
                effective_emissive_color,
            );
            // Resolve optional W8-4 master-material secondary textures (`p_Masks` for Master_World
            // sw_Colorize, `p_SnowDiffuse` + `WaterHqNoise_Gray` for Master_Rocks, `Snow_Dif` for
            // Master_IglooWalls) without inflating `upload.textures_failed` if absent in synthetic scenes.
            let mut extras_tex = ExtraTexAvailability::default();
            let mut extra_data_ref: Option<TexRef> = None;
            let mut extra_spec_ref: Option<TexRef> = None;
            if let Some(extra) = slot.extra.as_deref() {
                if let Some(igloo) = &extra.master_igloo_walls {
                    if let Some(snow_path) = igloo.snow_detail_diffuse.as_deref() {
                        let prev_failed = upload.textures_failed;
                        if let Some(id) = resolve_tex(
                            snow_path,
                            true,
                            false,
                            &mut upload,
                            &mut finished_views,
                            &mut pending_batch,
                            &mut pending_batch_bytes,
                        ) {
                            extra_data_ref = Some(TexRef::Uploaded(id));
                            extras_tex.has_igloo_snow = true;
                        } else {
                            upload.textures_failed = prev_failed;
                        }
                    }
                } else if let Some(rocks) = &extra.master_rocks {
                    if rocks.enable_snow_on_top {
                        if let Some(snow_path) = rocks.snow_diffuse_texture.as_deref() {
                            let prev_failed = upload.textures_failed;
                            if let Some(id) = resolve_tex(
                                snow_path,
                                true,
                                false,
                                &mut upload,
                                &mut finished_views,
                                &mut pending_batch,
                                &mut pending_batch_bytes,
                            ) {
                                extra_data_ref = Some(TexRef::Uploaded(id));
                                extras_tex.has_rocks_snow = true;
                            } else {
                                upload.textures_failed = prev_failed;
                            }
                        }
                        if let Some(noise_path) = rocks.noise_texture.as_deref() {
                            let prev_failed = upload.textures_failed;
                            if let Some(id) = resolve_tex(
                                noise_path,
                                false,
                                false,
                                &mut upload,
                                &mut finished_views,
                                &mut pending_batch,
                                &mut pending_batch_bytes,
                            ) {
                                extra_spec_ref = Some(TexRef::Uploaded(id));
                                extras_tex.has_rocks_noise = true;
                            } else {
                                upload.textures_failed = prev_failed;
                            }
                        }
                    }
                } else if let Some(mw) = &extra.master_world_colorize
                    && let Some(masks_path) = mw.masks_texture.as_deref()
                {
                    let prev_failed = upload.textures_failed;
                    if let Some(id) = resolve_tex(
                        masks_path,
                        false,
                        false,
                        &mut upload,
                        &mut finished_views,
                        &mut pending_batch,
                        &mut pending_batch_bytes,
                    ) {
                        extra_data_ref = Some(TexRef::Uploaded(id));
                        extras_tex.has_mw_masks = true;
                    } else {
                        upload.textures_failed = prev_failed;
                    }
                }
            }
            let final_specular_ref = extra_spec_ref.unwrap_or(specular_ref);
            let params = material_bytes_with_extras(
                Some(slot),
                pass,
                normal_strength,
                recalibrated_emissive,
                has_specular_map,
                None,
                extras_tex,
            );
            if slot.constant.is_some() {
                pending_slots.push(PendingMaterialSlot {
                    colour: TexRef::White,
                    data: extra_data_ref.unwrap_or(TexRef::Grey),
                    normal: normal_ref,
                    emissive: emissive_ref,
                    specular: final_specular_ref,
                    params,
                    check_translucent_opaque: None,
                    untextured_twa: false,
                    pre_skipped: false,
                });
                continue;
            }
            if slot.diffuse.is_empty() {
                let is_grafitto_decal = crate::material::is_grafitto_decal_slot(&slot.path);
                let untextured_twa = pass == Pass::Translucent
                    && !is_grafitto_decal
                    && slot.extra.as_deref().is_none_or(|e| e.decal_spec.is_none());
                pending_slots.push(PendingMaterialSlot {
                    colour: TexRef::Grey,
                    data: extra_data_ref.unwrap_or(TexRef::Grey),
                    normal: normal_ref,
                    emissive: emissive_ref,
                    specular: final_specular_ref,
                    params,
                    check_translucent_opaque: None,
                    untextured_twa,
                    pre_skipped: false,
                });
                continue;
            }
            let is_world_map = crate::material::is_world_map_slot(&slot.path);
            let is_mountain_distant = crate::material::is_mountain_distant_slot(&slot.path);
            let is_grafitto_decal = crate::material::is_grafitto_decal_slot(&slot.path);
            let best = pick_from(&slot.diffuse, &|_| true).map(|c| c.path.clone());
            let mut failed: Vec<String> = Vec::new();
            let chosen = loop {
                let Some(pick) = pick_from(&slot.diffuse, &|p| !failed.iter().any(|f| f == p))
                else {
                    break None;
                };
                let path = pick.path.clone();
                let luma_as_alpha = pass == Pass::Translucent
                    && path.to_ascii_lowercase().ends_with("round_sphere_dif");
                let upload_srgb = !is_world_map;
                match resolve_tex(
                    &path,
                    upload_srgb,
                    luma_as_alpha,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                ) {
                    Some(id) => break Some((path, id)),
                    None => failed.push(path),
                }
            };
            match chosen {
                Some((path, colour_id)) => {
                    if best.as_deref() != Some(path.as_str()) {
                        upload.fallbacks += 1;
                    }
                    let data_ref = if is_mountain_distant {
                        let snow_cand = slot.diffuse.iter().find(|c| {
                            c.path
                                .rsplit_once(':')
                                .map_or(c.path.as_str(), |(_, tail)| tail)
                                .eq_ignore_ascii_case(crate::material::MAT_MOUNTAIN_SNOW_TEXTURE)
                        });
                        snow_cand
                            .and_then(|c| {
                                resolve_tex(
                                    &c.path,
                                    true,
                                    false,
                                    &mut upload,
                                    &mut finished_views,
                                    &mut pending_batch,
                                    &mut pending_batch_bytes,
                                )
                            })
                            .map_or(TexRef::Uploaded(colour_id), TexRef::Uploaded)
                    } else if is_borealis {
                        let mut caustic_id = slot
                            .diffuse
                            .iter()
                            .find(|c| c.path.to_ascii_lowercase().contains("caustic"))
                            .and_then(|c| {
                                let prev_failed = upload.textures_failed;
                                let id = resolve_tex(
                                    &c.path,
                                    false,
                                    false,
                                    &mut upload,
                                    &mut finished_views,
                                    &mut pending_batch,
                                    &mut pending_batch_bytes,
                                );
                                if id.is_none() {
                                    upload.textures_failed = prev_failed;
                                }
                                id
                            });
                        if caustic_id.is_none() {
                            let prev_failed = upload.textures_failed;
                            caustic_id = resolve_tex(
                                "FX_ENV_Misc.Textures.Caustic_Dif",
                                false,
                                false,
                                &mut upload,
                                &mut finished_views,
                                &mut pending_batch,
                                &mut pending_batch_bytes,
                            );
                            if caustic_id.is_none() {
                                upload.textures_failed = prev_failed;
                            }
                        }
                        caustic_id.map_or(TexRef::WhiteLinear, TexRef::Uploaded)
                    } else {
                        extra_data_ref.unwrap_or(TexRef::Grey)
                    };
                    let check_translucent_opaque = (pass == Pass::Translucent
                        && !is_grafitto_decal
                        && slot.extra.as_deref().is_none_or(|e| e.decal_spec.is_none()))
                    .then_some(colour_id);
                    pending_slots.push(PendingMaterialSlot {
                        colour: TexRef::Uploaded(colour_id),
                        data: data_ref,
                        normal: normal_ref,
                        emissive: emissive_ref,
                        specular: final_specular_ref,
                        params,
                        check_translucent_opaque,
                        untextured_twa: false,
                        pre_skipped: false,
                    });
                }
                None => {
                    upload.grey_materials += 1;
                    let pre_skipped = if pass.blended() {
                        upload.blended_undecoded += 1;
                        true
                    } else {
                        false
                    };
                    pending_slots.push(PendingMaterialSlot {
                        colour: TexRef::Grey,
                        data: extra_data_ref.unwrap_or(TexRef::Grey),
                        normal: normal_ref,
                        emissive: emissive_ref,
                        specular: final_specular_ref,
                        params,
                        check_translucent_opaque: None,
                        untextured_twa: false,
                        pre_skipped,
                    });
                }
            }
        }

        // Resolve baked lightmap/shadowmap texture candidates into the same batched uploader.
        struct PendingLightingSlot {
            c0: Option<usize>,
            c1: Option<usize>,
            shadow: Option<usize>,
        }
        let mut pending_lightings = Vec::with_capacity(plan.lightings.len());
        let mut lighting_ok = Vec::with_capacity(plan.lightings.len());
        for l in &plan.lightings {
            let mut fetch_opt = |key: &Option<String>, srgb: bool| match key {
                Some(k) => resolve_tex(
                    k,
                    srgb,
                    false,
                    &mut upload,
                    &mut finished_views,
                    &mut pending_batch,
                    &mut pending_batch_bytes,
                )
                .map(Some)
                .ok_or(()),
                None => Ok(None),
            };
            let c0 = fetch_opt(&l.textures[0], true);
            let c1 = fetch_opt(&l.textures[1], true);
            let shadow = fetch_opt(&l.shadow, false);
            let light_ok = c0.is_ok() && c1.is_ok();
            let shadow_ok = shadow.is_ok();
            if !light_ok || !shadow_ok {
                upload.lighting_failed += 1;
            }
            pending_lightings.push(PendingLightingSlot {
                c0: c0.ok().flatten(),
                c1: c1.ok().flatten(),
                shadow: shadow.ok().flatten(),
            });
            lighting_ok.push((light_ok, shadow_ok));
        }

        // Final parallel texture staging + batched GPU copy submit.
        flush_texture_batch(
            device,
            queue,
            supports_bc,
            max_buffer,
            &mut pending_batch,
            &mut finished_views,
            &mut upload,
        );
        drop(warm_pack);

        // Persist freshly decoded TFC/explicit texture pack to disk cache for future warm launches.
        if let (Some((cache, stamps)), Some(key)) = (disk_cache, pack_key.as_deref())
            && !cache_was_hit
            && !to_persist.is_empty()
            && (persist_inline_textures || saw_tfc_texture)
        {
            let _ = cache.save_pack(key, stamps, &to_persist);
        }
        drop(to_persist);

        // Build ONE aligned material uniform arena buffer (instead of ~400 separate uniform buffers)
        // and create deduplicated material bind groups.
        let min_uniform_align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let mat_stride = MATERIAL_BYTES.div_ceil(min_uniform_align) * min_uniform_align;
        let default_mat_params = material_bytes(None, Pass::Opaque, 0.0, [0.0; 3], false);
        let uniform_chunk_cap =
            ((max_buffer.min(16 * 1024 * 1024)) / mat_stride).max(1) * mat_stride;
        let total_mat_entries = 1 + pending_slots.len();
        let mut mat_uniform_chunks: Vec<Vec<u8>> = Vec::new();
        let mut mat_uniform_locs: Vec<(usize, u64)> = Vec::with_capacity(total_mat_entries);
        let mut push_mat_uniform = |params: &[u8]| {
            let need_new = match mat_uniform_chunks.last() {
                None => true,
                Some(buf) => (buf.len() as u64).saturating_add(mat_stride) > uniform_chunk_cap,
            };
            if need_new {
                mat_uniform_chunks.push(Vec::new());
            }
            let chunk_idx = mat_uniform_chunks.len().saturating_sub(1);
            if let Some(chunk) = mat_uniform_chunks.last_mut() {
                let offset = chunk.len() as u64;
                chunk.extend_from_slice(params);
                chunk.resize(offset.saturating_add(mat_stride) as usize, 0u8);
                mat_uniform_locs.push((chunk_idx, offset));
            }
        };
        push_mat_uniform(&default_mat_params);
        for slot in &pending_slots {
            push_mat_uniform(&slot.params);
        }
        let mat_uniform_arenas: Vec<wgpu::Buffer> = mat_uniform_chunks
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("material uniform arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::UNIFORM,
                })
            })
            .collect();
        let mat_binding_size = NonZeroU64::new(MATERIAL_BYTES);
        let view_of_channel = |r: TexRef, fallback: &'static str| -> &wgpu::TextureView {
            let fallback_view = match fallback {
                "normal" => &shared.flat_normal,
                "emissive" => &shared.black_srgb,
                "specular" => &shared.white_linear,
                _ => &shared.grey,
            };
            match r {
                TexRef::Grey => &shared.grey,
                TexRef::White => &shared.white,
                TexRef::WhiteLinear => &shared.white_linear,
                TexRef::BlackSrgb => &shared.black_srgb,
                TexRef::FlatNormal => &shared.flat_normal,
                TexRef::Uploaded(id) => finished_views
                    .get(id)
                    .and_then(Option::as_ref)
                    .map_or(fallback_view, |(v, _)| v),
            }
        };
        let make_material_group = |colour: TexRef,
                                   data: TexRef,
                                   normal: TexRef,
                                   emissive: TexRef,
                                   specular: TexRef,
                                   uniform_loc: (usize, u64)| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("material"),
                layout: &shared.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view_of_channel(
                            colour, "colour",
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&shared.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(view_of_channel(
                            data, "data",
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &mat_uniform_arenas[uniform_loc.0],
                            offset: uniform_loc.1,
                            size: mat_binding_size,
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&shared.clamp_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(view_of_channel(
                            normal, "normal",
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(view_of_channel(
                            emissive, "emissive",
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(view_of_channel(
                            specular, "specular",
                        )),
                    },
                ],
            })
        };
        let default_group = make_material_group(
            TexRef::Grey,
            TexRef::Grey,
            TexRef::FlatNormal,
            TexRef::BlackSrgb,
            TexRef::WhiteLinear,
            mat_uniform_locs[0],
        );
        let mut material_groups = Vec::with_capacity(pending_slots.len());
        // Split genuinely unrenderable `blended_undecoded` slots (`pre_skipped`) from opaque-diffuse
        // translucent slots (`translucent_without_alpha`) so cooked SM3 shaders that compute alpha
        // procedurally (smoke plumes, TitleCards, VSS icon sign, moon projector) can bind via SM3
        // before any unbound slots are pruned (`UNVERIFIED`).
        let mut pre_skipped = vec![false; pending_slots.len()];
        let mut translucent_without_alpha = vec![false; pending_slots.len()];
        for (index, slot) in pending_slots.iter().enumerate() {
            pre_skipped[index] = slot.pre_skipped;
            if !slot.pre_skipped {
                let staged_opaque = slot.check_translucent_opaque.is_some_and(|colour_id| {
                    finished_views
                        .get(colour_id)
                        .and_then(Option::as_ref)
                        .is_none_or(|(_, opaque)| *opaque)
                });
                if staged_opaque || slot.untextured_twa {
                    translucent_without_alpha[index] = true;
                }
            }
            material_groups.push(make_material_group(
                slot.colour,
                slot.data,
                slot.normal,
                slot.emissive,
                slot.specular,
                mat_uniform_locs[index + 1],
            ));
        }
        upload.slots = material_groups.len();
        drop(pending_slots);

        // Deduplicate lighting bind groups by resolved `(c0, c1, shadow)` texture IDs so hundreds
        // of per-vertex lightmap slots sharing fallback atlases create only ONE bind group.
        let mut lighting_groups: Vec<wgpu::BindGroup> = Vec::new();
        let mut lighting_slot_group: Vec<u32> = Vec::with_capacity(pending_lightings.len());
        let mut lighting_dedup: DetMap<(Option<usize>, Option<usize>, Option<usize>), u32> =
            DetMap::new();
        for l in &pending_lightings {
            let key = (l.c0, l.c1, l.shadow);
            let gid = if let Some(&existing) = lighting_dedup.get(&key) {
                existing
            } else {
                let c0 = l.c0.map_or(&shared.black_srgb, |id| {
                    finished_views
                        .get(id)
                        .and_then(Option::as_ref)
                        .map_or(&shared.black_srgb, |(v, _)| v)
                });
                let c1 = l.c1.map_or(&shared.black_srgb, |id| {
                    finished_views
                        .get(id)
                        .and_then(Option::as_ref)
                        .map_or(&shared.black_srgb, |(v, _)| v)
                });
                let shadow = l.shadow.map_or(&shared.white_linear, |id| {
                    finished_views
                        .get(id)
                        .and_then(Option::as_ref)
                        .map_or(&shared.white_linear, |(v, _)| v)
                });
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("lighting"),
                    layout: &shared.lighting_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(c0),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(c1),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(shadow),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&shared.clamp_sampler),
                        },
                    ],
                });
                let new_id = u32::try_from(lighting_groups.len())
                    .map_err(|_| "lighting bind group count overflows u32")?;
                lighting_groups.push(group);
                lighting_dedup.insert(key, new_id);
                new_id
            };
            lighting_slot_group.push(gid);
        }
        upload.lightings = lighting_slot_group.len();
        upload.vertex_light_bytes = total_vertex_light_bytes;
        upload.vertex_bytes = total_vertex_bytes;
        upload.index_bytes = total_index_bytes;
        upload.meshes = plan.meshes.len();

        // Optional clean-room runtime D3D9 SM3 -> WGSL material shader bridge (Lane SM3-LIVE-1;
        // gated by `OPENWILLOW_SM3_SHADERS`, with zero cost when disabled and seamless per-batch
        // fallback to Wave 8's WGSL pipeline for any unbound or incompatible shader). Resolve early
        // so `translucent_without_alpha` shader-alpha batches stay alive into `Sm3RuntimeScene`
        // compilation when SM3 is enabled, and are skipped immediately when SM3 is disabled.
        let (sm3_shaders_enabled, sm3_library) = match sm3_override {
            Some(Some(lib)) => (true, Some(lib)),
            Some(None) => (false, None),
            None => {
                let enabled = sm3_shaders_enabled_from_env();
                let lib = if enabled {
                    Sm3ShaderLibrary::discover_default()
                } else {
                    None
                };
                (enabled, lib)
            }
        };
        let sm3_can_bind = sm3_shaders_enabled
            && sm3_library.is_some()
            && plan.slots.iter().any(sm3_slot_has_shader_candidate);

        // Build batch metadata and identify the exact set of pipeline variants needed by `plan`.
        let mesh_bounds: Vec<Option<([f32; 3], [f32; 3])>> =
            plan.meshes.iter().map(MeshData::local_bounds).collect();
        let mut dynamic_plan_batches: DetSet<usize> = DetSet::new();
        for refs in plan.dynamic_placements.values() {
            for r in refs {
                dynamic_plan_batches.insert(r.batch);
            }
        }
        let total_instances_est: usize = plan.batches.iter().map(|b| b.instances.len()).sum();
        let mut instance_data =
            Vec::with_capacity(total_instances_est.saturating_mul(INSTANCE_BYTES as usize));
        let mut batches = Vec::with_capacity(plan.batches.len());
        let mut batch_upload_info: DetMap<usize, (u64, bool, bool)> = DetMap::new();

        for (plan_batch_index, b) in plan.batches.iter().enumerate() {
            let Some(range) = plan
                .meshes
                .get(b.key.mesh as usize)
                .and_then(|m| m.sections.get(b.key.section as usize))
            else {
                continue;
            };
            let slot = b.key.material.and_then(|m| plan.slots.get(m as usize));
            let mat_idx = b.key.material.map(|m| m as usize);
            let is_pre_skipped = mat_idx
                .and_then(|m| pre_skipped.get(m))
                .copied()
                .unwrap_or(false);
            let is_twa = mat_idx
                .and_then(|m| translucent_without_alpha.get(m))
                .copied()
                .unwrap_or(false);
            let slot_can_try_sm3 =
                sm3_can_bind && slot.is_some_and(sm3_slot_has_shader_candidate);
            if is_pre_skipped || (is_twa && !slot_can_try_sm3) {
                upload.skipped_instances += b.instances.len();
                continue;
            }
            let pass = Pass::of(slot);
            if pass == Pass::Sky
                && b.key
                    .material
                    .and_then(|m| sky_complete.get(m as usize))
                    .copied()
                    .unwrap_or(false)
            {
                upload.sky_batches += 1;
            }
            let instance_offset = instance_data.len() as u64;
            let (light_ok, shadow_ok) = b
                .key
                .lighting
                .and_then(|l| lighting_ok.get(l as usize))
                .copied()
                .unwrap_or((false, false));
            for i in &b.instances {
                instance_bytes(i, light_ok, shadow_ok, &mut instance_data);
            }
            let is_dynamic = dynamic_plan_batches.contains(&plan_batch_index);
            let bounds = if pass == Pass::Sky || is_dynamic {
                None
            } else {
                b.bounds
            };
            let bounding_sphere = bounds.and_then(|(min, max)| aabb_bounding_sphere(min, max));
            let instance_bounds = if pass.blended() {
                if is_dynamic {
                    vec![None; b.instances.len()]
                } else {
                    let local = mesh_bounds.get(b.key.mesh as usize).copied().flatten();
                    b.instances
                        .iter()
                        .map(|i| local.and_then(|lb| transform_aabb(lb, &i.world)))
                        .collect()
                }
            } else {
                Vec::new()
            };
            let instance_spheres = if pass.blended() {
                instance_bounds
                    .iter()
                    .map(|ib| ib.and_then(|(min, max)| aabb_bounding_sphere(min, max)))
                    .collect()
            } else {
                Vec::new()
            };
            let is_decal = slot.is_some_and(|s| s.extra.as_deref().is_some_and(|e| e.is_decal));
            let base_instance = u32::try_from(instance_offset / INSTANCE_BYTES)
                .map_err(|_| "instance base index overflows u32")?;
            let resolved_material = b
                .key
                .material
                .filter(|&m| (m as usize) < material_groups.len());
            let resolved_lighting = b
                .key
                .lighting
                .and_then(|l| lighting_slot_group.get(l as usize).copied());
            let resolved_vertex_light = b
                .key
                .lighting
                .filter(|&l| vlight_lens.get(l as usize).copied().unwrap_or(0) > 0);
            let bounds = bounds.filter(|&(min, max)| {
                min.iter().all(|c| c.is_finite())
                    && max.iter().all(|c| c.is_finite())
                    && min[0] <= max[0]
                    && min[1] <= max[1]
                    && min[2] <= max[2]
            });
            batch_upload_info.insert(plan_batch_index, (instance_offset, light_ok, shadow_ok));
            batches.push(GpuBatch {
                key: b.key,
                pass,
                is_decal,
                first_index: range.first_index,
                index_count: range.index_count,
                base_instance,
                instances: u32::try_from(b.instances.len())
                    .map_err(|_| format!("a batch of {} instances", b.instances.len()))?,
                resolved_material,
                resolved_lighting,
                resolved_vertex_light,
                plan_batch_index,
                bounds,
                bounding_sphere,
                origins: b
                    .instances
                    .iter()
                    .map(|i| [i.world.cols[3][0], i.world.cols[3][1], i.world.cols[3][2]])
                    .collect(),
                instance_bounds,
                instance_spheres,
            });
        }
        // Frame order: sky, opaque (and masked), then the blended passes; within each pass, sort by
        // pipeline state (two_sided, mirrored), material bind group, lighting bind group, mesh buffers,
        // and section to minimize redundant GPU state switches during pass encoding.
        batches.sort_by_key(|b| {
            (
                b.pass,
                b.key.two_sided,
                b.key.mirrored,
                b.key.material,
                b.key.lighting,
                b.key.mesh,
                b.key.section,
            )
        });
        let mut plan_to_gpu_batch: DetMap<usize, usize> = DetMap::new();
        for (gpu_idx, b) in batches.iter().enumerate() {
            plan_to_gpu_batch.insert(b.plan_batch_index, gpu_idx);
        }

        let sm3_runtime = if sm3_can_bind
            && let Some(sm3_lib) = sm3_library.as_ref()
        {
            let lm_view_for = |opt_id: Option<usize>, fallback: &'static str| -> &wgpu::TextureView {
                opt_id
                    .and_then(|id| finished_views.get(id).and_then(Option::as_ref))
                    .map(|(v, _)| v)
                    .unwrap_or_else(|| match fallback {
                        "white" => &shared.white_linear,
                        _ => &shared.black_srgb,
                    })
            };
            let mut sm3_inputs: Vec<Sm3BatchInput<'_>> = Vec::with_capacity(batches.len());
            for (gpu_idx, b) in batches.iter().enumerate() {
                let slot = b.key.material.and_then(|m| plan.slots.get(m as usize));
                // Keep Wave 8's two-sided foliage cutout path for `Menumap` masked shrubs
                // (`Foliage3TypeCombiner` / `MainMenuDeco` / `MainMenuDeadGrass`). Dynamic skies
                // (`Mati_Sky_Dynamic_INST`) now run directly on compiled SM3 `Mat_SkyTimeOfDay_Master`
                // with cooked per-axis `samplers_uv` (`AddressX = Wrap, AddressY = Clamp`) so
                // `Glacial_P` and `Menumap` both get exact compiled sky shading with zero V-wrap seam.
                if b.pass == Pass::Masked
                    && slot.is_some_and(|s| is_menumap_foliage_slot(&s.path))
                {
                    continue;
                }
                let (light_ok_b, shadow_ok_b) = b
                    .key
                    .lighting
                    .and_then(|l| lighting_ok.get(l as usize))
                    .copied()
                    .unwrap_or((false, false));
                let has_vertex_light = b
                    .key
                    .lighting
                    .and_then(|l| plan.lightings.get(l as usize))
                    .is_some_and(|ls| ls.samples.as_deref().is_some_and(|s| !s.is_empty()));
                let first_inst = plan
                    .batches
                    .get(b.plan_batch_index)
                    .and_then(|pb| pb.instances.first());
                let (light_mode, shadow_mode, lm_scale_0, lm_scale_1) = match first_inst {
                    Some(inst) => (
                        inst.light.mode,
                        inst.light.shadow,
                        inst.light.scales[0],
                        inst.light.scales[1],
                    ),
                    None => (
                        LightMode::None,
                        ShadowMode::None,
                        [1.0, 1.0, 1.0],
                        [1.0, 1.0, 1.0],
                    ),
                };
                let (lm0_view, lm1_view, shadow_view) = match b
                    .key
                    .lighting
                    .and_then(|l| pending_lightings.get(l as usize))
                {
                    Some(pl) => (
                        lm_view_for(pl.c0, "black"),
                        lm_view_for(pl.c1, "black"),
                        lm_view_for(pl.shadow, "white"),
                    ),
                    None => (
                        &shared.black_srgb,
                        &shared.black_srgb,
                        &shared.white_linear,
                    ),
                };
                let object_center_radius = match b.bounding_sphere {
                    Some((c, r)) => [c[0], c[1], c[2], r],
                    None => [0.0, 0.0, 0.0, 100.0],
                };
                let is_borealis = slot.is_some_and(|s| is_borealis_aurora_slot(&s.path));
                let slot_diffuse_path = slot
                    .and_then(|s| pick_from(&s.diffuse, &|_| true))
                    .map(|c| c.path.as_str());
                sm3_inputs.push(Sm3BatchInput {
                    batch_index: gpu_idx,
                    material_index: b.key.material,
                    slot,
                    pass: b.pass.to_sm3_pass(),
                    two_sided: b.key.two_sided,
                    mirrored: b.key.mirrored,
                    light_mode,
                    shadow_mode,
                    light_ok: light_ok_b,
                    shadow_ok: shadow_ok_b,
                    has_vertex_light,
                    lightmap_scale_0: lm_scale_0,
                    lightmap_scale_1: lm_scale_1,
                    object_center_radius,
                    is_borealis,
                    is_decal: b.is_decal,
                    lm0_view,
                    lm1_view,
                    shadow_view,
                    slot_diffuse_path,
                });
            }
            let fallbacks = Sm3FallbackViews {
                grey_srgb: &shared.grey,
                white_linear: &shared.white_linear,
                light_attenuation: &shared.white_linear,
                scene_color: &shared.grey,
                scene_depth: &shared.white_linear,
                repeat_sampler: &shared.sampler,
                clamp_sampler: &shared.clamp_sampler,
                samplers_uv: Some(&shared.samplers_uv),
            };
            let mut sm3_extra_views: DetMap<(String, bool), Option<wgpu::TextureView>> =
                DetMap::new();
            let mut sm3_cube_views: DetMap<(String, bool), Option<wgpu::TextureView>> =
                DetMap::new();
            let textures_cell = std::cell::RefCell::new(&mut *textures);
            let sm3_scene = Sm3RuntimeScene::build_with_cubes(
                device,
                queue,
                &shared.globals_layout,
                sm3_lib,
                plan.slots.len(),
                &sm3_inputs,
                &fallbacks,
                INSTANCE_BYTES,
                VERTEX_LIGHT_BYTES,
                DEPTH_FORMAT,
                FRONT_FACE,
                MIRRORED_FRONT_FACE,
                |path, srgb| {
                    let key = (path.to_string(), srgb);
                    if let Some(existing) = sm3_extra_views.get(&key) {
                        return existing.clone();
                    }
                    if let Some(Some(id)) = tex_key_to_id.get(&(path.to_string(), srgb, false))
                        && let Some(Some((v, _))) = finished_views.get(*id)
                    {
                        let cloned = Some(v.clone());
                        sm3_extra_views.insert(key, cloned.clone());
                        return cloned;
                    }
                    // Decode & upload any additional SM3-only cooked texture on demand.
                    let gpu_tex = (textures_cell.borrow_mut())(path).ok()?;
                    let (cached_tex, _) =
                        CachedGpuTexture::from_gpu_texture(gpu_tex, max_dimension, supports_bc)?;
                    let mut one_views: Vec<Option<(wgpu::TextureView, bool)>> = vec![None];
                    let mut one_batch = vec![PendingTextureUpload {
                        tex_id: 0,
                        tex: cached_tex,
                        srgb,
                        luma_as_alpha: false,
                        need_alpha_check: false,
                    }];
                    let mut dummy_upload = UploadStats::default();
                    flush_texture_batch(
                        device,
                        queue,
                        supports_bc,
                        max_buffer,
                        &mut one_batch,
                        &mut one_views,
                        &mut dummy_upload,
                    );
                    let view = one_views.into_iter().next().flatten().map(|(v, _)| v);
                    sm3_extra_views.insert(key, view.clone());
                    view
                },
                |cube_path, faces, srgb| {
                    let key = (cube_path.to_string(), srgb);
                    if let Some(existing) = sm3_cube_views.get(&key) {
                        return existing.clone();
                    }
                    let mut tex_fn = textures_cell.borrow_mut();
                    let view = upload_cube_texture(
                        device,
                        queue,
                        faces,
                        srgb,
                        max_dimension,
                        supports_bc,
                        *tex_fn,
                    );
                    sm3_cube_views.insert(key, view.clone());
                    view
                },
            );
            Some(sm3_scene)
        } else {
            None
        };
        drop(pending_lightings);
        drop(finished_views);

        // Immediately after `Sm3RuntimeScene` builds, retain `translucent_without_alpha` batches
        // that bound cleanly via SM3 (marking `resolved_material = None` so runtime SM3-off
        // toggling never falls back to solid-quad Wave 8 alpha) and prune every unbound
        // `translucent_without_alpha` batch while preserving `batches` indices for SM3 lookup.
        let mut twa_slot_bound_sm3 = vec![false; translucent_without_alpha.len()];
        let mut pruned_batch = vec![false; batches.len()];
        for (gpu_idx, b) in batches.iter_mut().enumerate() {
            let Some(mat_idx) = b.key.material.map(|m| m as usize) else {
                continue;
            };
            let is_twa = translucent_without_alpha
                .get(mat_idx)
                .copied()
                .unwrap_or(false);
            if !is_twa {
                continue;
            }
            let sm3_bound = sm3_runtime
                .as_ref()
                .is_some_and(|sm3| sm3.basepass(gpu_idx).is_some());
            match classify_twa_batch_action(false, is_twa, sm3_bound) {
                TwaBatchAction::KeepSm3Only => {
                    if let Some(bound_flag) = twa_slot_bound_sm3.get_mut(mat_idx) {
                        *bound_flag = true;
                    }
                    b.resolved_material = None;
                }
                TwaBatchAction::Prune => {
                    upload.skipped_instances += b.instances as usize;
                    b.instances = 0;
                    b.origins.clear();
                    b.instance_bounds.clear();
                    b.instance_spheres.clear();
                    b.bounds = None;
                    b.bounding_sphere = None;
                    b.resolved_material = None;
                    if let Some(flag) = pruned_batch.get_mut(gpu_idx) {
                        *flag = true;
                    }
                    plan_to_gpu_batch.remove(&b.plan_batch_index);
                    batch_upload_info.remove(&b.plan_batch_index);
                }
                TwaBatchAction::KeepStandard => {}
            }
        }
        for (&is_twa, &bound_sm3) in translucent_without_alpha
            .iter()
            .zip(twa_slot_bound_sm3.iter())
        {
            if is_twa && !bound_sm3 {
                upload.translucent_without_alpha += 1;
            }
        }

        let mut needed_scene_keys: BTreeSet<(Pass, bool, bool)> = BTreeSet::new();
        let mut needed_basic_keys: BTreeSet<(Pass, bool, bool)> = BTreeSet::new();
        let mut needed_depth_keys: BTreeSet<(bool, bool)> = BTreeSet::new();
        let mut is_basic_batch = vec![false; batches.len()];
        for (gpu_idx, b) in batches.iter().enumerate() {
            if pruned_batch[gpu_idx] {
                continue;
            }
            needed_scene_keys.insert((b.pass, b.key.two_sided, b.key.mirrored));
            let slot = b.key.material.and_then(|m| plan.slots.get(m as usize));
            if is_opaque_basic_slot(slot, b.pass) {
                is_basic_batch[gpu_idx] = true;
                needed_basic_keys.insert((b.pass, b.key.two_sided, b.key.mirrored));
            }
            if b.pass == Pass::Opaque {
                needed_depth_keys.insert((b.key.two_sided, b.key.mirrored));
            }
        }
        let mut dynamic_instances: DetMap<ExportKey, Vec<DynamicInstanceSlot>> = DetMap::new();
        for (&export_key, refs) in &plan.dynamic_placements {
            let mut slots = Vec::with_capacity(refs.len());
            for r in refs {
                if let Some(&(base_offset, light_ok, shadow_ok)) = batch_upload_info.get(&r.batch)
                    && let Some(&template) = plan
                        .batches
                        .get(r.batch)
                        .and_then(|b| b.instances.get(r.instance))
                {
                    let byte_offset = base_offset + (r.instance as u64) * INSTANCE_BYTES;
                    let initially_hidden = is_zero_scaled_world(&template.world);
                    slots.push(DynamicInstanceSlot {
                        byte_offset,
                        light_ok,
                        shadow_ok,
                        saved_world: template.world,
                        saved_normal: template.normal,
                        visible: !initially_hidden,
                        initially_hidden,
                        visibility_dirty: false,
                        template,
                        gpu_batch: plan_to_gpu_batch.get(&r.batch).copied(),
                        instance_index: r.instance,
                    });
                }
            }
            if !slots.is_empty() {
                dynamic_instances.insert(export_key, slots);
            }
        }
        upload.instance_bytes = instance_data.len() as u64;
        fits("instances", upload.instance_bytes)?;

        // Check per-device pipeline cache and gather only missing variants to compile.
        let mut pipelines: DetMap<(Pass, bool, bool), wgpu::RenderPipeline> = DetMap::new();
        let mut missing_scene_keys = Vec::new();
        {
            let guard = shared.pipelines.lock().unwrap_or_else(|e| e.into_inner());
            for &k in &needed_scene_keys {
                if let Some(p) = guard.get(&k) {
                    pipelines.insert(k, p.clone());
                } else {
                    missing_scene_keys.push(k);
                }
            }
        }
        let mut depth_prepass_pipelines: DetMap<(bool, bool), wgpu::RenderPipeline> = DetMap::new();
        let mut missing_depth_keys = Vec::new();
        {
            let guard = shared
                .depth_prepass_pipelines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for &k in &needed_depth_keys {
                if let Some(p) = guard.get(&k) {
                    depth_prepass_pipelines.insert(k, p.clone());
                } else {
                    missing_depth_keys.push(k);
                }
            }
        }

        // Plan merged arena chunks for mesh vertices, mesh indices, and per-vertex light streams.
        let arena_limit = max_buffer.min(MESH_ARENA_CHUNK_BYTES);
        let (v_chunks, v_slices) = plan_arena_chunks(&mesh_v_lens, arena_limit);
        let (i_chunks, i_slices) = plan_arena_chunks(&mesh_i_lens, arena_limit);
        let (vl_chunks, vl_slices) = plan_arena_chunks(&vlight_lens, arena_limit);

        // Run parallel pipeline compilation CONCURRENTLY with parallel CPU arena packing for
        // mesh vertices, mesh indices, and per-vertex lightmap streams (deterministic order).
        let mut compiled_scene: Vec<((Pass, bool, bool), wgpu::RenderPipeline)> = Vec::new();
        let mut compiled_depth: Vec<((bool, bool), wgpu::RenderPipeline)> = Vec::new();
        let mut v_chunk_bytes: Vec<Vec<u8>> = Vec::new();
        let mut i_chunk_bytes: Vec<Vec<u8>> = Vec::new();
        let mut vl_chunk_bytes: Vec<Vec<u8>> = Vec::new();

        std::thread::scope(|scope| {
            let shared_ref = &shared;
            let meshes_ref = &plan.meshes;
            let lightings_ref = &plan.lightings;

            let v_handle = scope.spawn(|| {
                v_chunks
                    .iter()
                    .map(|c| {
                        pack_arena_chunk_parallel(c, |idx, dst| {
                            pack_mesh_vertices_into(&meshes_ref[idx], dst);
                        })
                    })
                    .collect::<Vec<_>>()
            });
            let i_handle = scope.spawn(|| {
                i_chunks
                    .iter()
                    .map(|c| {
                        pack_arena_chunk_parallel(c, |idx, dst| {
                            pack_mesh_indices_into(&meshes_ref[idx], dst);
                        })
                    })
                    .collect::<Vec<_>>()
            });
            let vl_handle = scope.spawn(|| {
                vl_chunks
                    .iter()
                    .map(|c| {
                        pack_arena_chunk_parallel(c, |idx, dst| {
                            let l = &lightings_ref[idx];
                            pack_vertex_light_stream_with_shadow_into(
                                l.samples.as_deref(),
                                l.override_colors.as_deref(),
                                l.shadow_1d.as_deref(),
                                dst,
                            );
                        })
                    })
                    .collect::<Vec<_>>()
            });

            let total_missing = missing_scene_keys.len() + missing_depth_keys.len();
            if total_missing >= 2 {
                let mut scene_handles = Vec::with_capacity(missing_scene_keys.len());
                for &(pass, two_sided, mirrored) in &missing_scene_keys {
                    scene_handles.push(scope.spawn(move || {
                        (
                            (pass, two_sided, mirrored),
                            build_scene_pipeline_for_pass(shared_ref, pass, two_sided, mirrored),
                        )
                    }));
                }
                let mut depth_handles = Vec::with_capacity(missing_depth_keys.len());
                for &(two_sided, mirrored) in &missing_depth_keys {
                    depth_handles.push(scope.spawn(move || {
                        (
                            (two_sided, mirrored),
                            shared_ref.build_depth_prepass_pipeline(two_sided, mirrored),
                        )
                    }));
                }
                for h in scene_handles {
                    if let Ok(item) = h.join() {
                        compiled_scene.push(item);
                    }
                }
                for h in depth_handles {
                    if let Ok(item) = h.join() {
                        compiled_depth.push(item);
                    }
                }
            } else {
                for &(pass, two_sided, mirrored) in &missing_scene_keys {
                    compiled_scene.push((
                        (pass, two_sided, mirrored),
                        build_scene_pipeline_for_pass(shared_ref, pass, two_sided, mirrored),
                    ));
                }
                for &(two_sided, mirrored) in &missing_depth_keys {
                    compiled_depth.push((
                        (two_sided, mirrored),
                        shared_ref.build_depth_prepass_pipeline(two_sided, mirrored),
                    ));
                }
            }

            v_chunk_bytes = v_handle.join().unwrap_or_default();
            i_chunk_bytes = i_handle.join().unwrap_or_default();
            vl_chunk_bytes = vl_handle.join().unwrap_or_default();
        });

        ensure_opaque_basic_pipelines(&shared, &needed_basic_keys);

        if !compiled_scene.is_empty() {
            let mut guard = shared.pipelines.lock().unwrap_or_else(|e| e.into_inner());
            for (k, p) in compiled_scene {
                guard.insert(k, p.clone());
                pipelines.insert(k, p);
            }
        }
        if !compiled_depth.is_empty() {
            let mut guard = shared
                .depth_prepass_pipelines
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for (k, p) in compiled_depth {
                guard.insert(k, p.clone());
                depth_prepass_pipelines.insert(k, p);
            }
        }

        // Upload merged vertex, index, vertex-light, zero-light, and instance buffers (typically
        // 5 GPU buffers total instead of ~1,500 individual `create_buffer_init` calls).
        let mut vertex_arenas: Vec<wgpu::Buffer> = v_chunk_bytes
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh vertex arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::VERTEX,
                })
            })
            .collect();
        if vertex_arenas.is_empty() && !plan.meshes.is_empty() {
            vertex_arenas.push(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("empty vertex arena"),
                contents: &[0u8; 16],
                usage: wgpu::BufferUsages::VERTEX,
            }));
        }
        let mut index_arenas: Vec<wgpu::Buffer> = i_chunk_bytes
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh index arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::INDEX,
                })
            })
            .collect();
        if index_arenas.is_empty() && !plan.meshes.is_empty() {
            index_arenas.push(device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("empty index arena"),
                contents: &[0u8; 16],
                usage: wgpu::BufferUsages::INDEX,
            }));
        }
        let meshes: Vec<GpuMesh> = v_slices
            .into_iter()
            .zip(i_slices)
            .map(|(vertices, indices)| GpuMesh { vertices, indices })
            .collect();

        let vertex_light_arenas: Vec<wgpu::Buffer> = vl_chunk_bytes
            .iter()
            .map(|bytes| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("vertex light arena"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::VERTEX,
                })
            })
            .collect();
        let vertex_lights: Vec<Option<ArenaSlice>> = vl_slices
            .into_iter()
            .map(|slice| (!slice.range.is_empty()).then_some(slice))
            .collect();

        let mut zero_data = vec![0u8; zero_bytes as usize];
        for dst in zero_data.chunks_exact_mut(VERTEX_LIGHT_BYTES as usize) {
            dst[8..12].copy_from_slice(&[255, 255, 255, 255]);
        }
        let zero_light = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("no vertex light"),
            contents: &zero_data,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let instances = (!instance_data.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("instances"),
                contents: &instance_data,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            })
        });

        let mut postprocess = PostProcessPass::new(device, queue, format)?;
        if sm3_shaders_enabled
            && let Some(global_lib) = crate::global_sm3::GlobalSm3Library::discover_default()
        {
            let _ = postprocess.attach_global_sm3(device, &global_lib);
        }

        // Precompute pass-partitioned, state-sorted draw-order index lists ONCE at upload time so
        // every pass minimizes GPU pipeline/bind-group/vertex-buffer switches with zero per-frame
        // sorting (`UNVERIFIED` host hot-path optimization).
        let mut sky_batches = Vec::new();
        let mut opaque_batches = Vec::new();
        let mut masked_batches = Vec::new();
        let mut blended_batches = Vec::new();
        for (idx, b) in batches.iter().enumerate() {
            if pruned_batch[idx] {
                continue;
            }
            match b.pass {
                Pass::Sky => sky_batches.push(idx),
                Pass::Opaque => opaque_batches.push(idx),
                Pass::Masked => masked_batches.push(idx),
                Pass::Translucent | Pass::Additive | Pass::Modulate => blended_batches.push(idx),
            }
        }
        let mut shadow_opaque_batches = opaque_batches.clone();
        shadow_opaque_batches.sort_by_key(|&idx| {
            let b = &batches[idx];
            (b.key.mesh, b.key.section)
        });
        let mut shadow_masked_batches = masked_batches.clone();
        shadow_masked_batches.sort_by_key(|&idx| {
            let b = &batches[idx];
            (b.key.material, b.key.mesh, b.key.section)
        });
        let mut depth_prepass_batches = opaque_batches.clone();
        depth_prepass_batches.sort_by_key(|&idx| {
            let b = &batches[idx];
            (b.key.two_sided, b.key.mirrored, b.key.mesh, b.key.section)
        });

        // Assign deterministic monotonic pipeline IDs in first-seen batch order (independent of
        // heap pointer address randomization) for SM3 BasePass and AdditiveSun state grouping.
        let mut base_pipe_ids: DetMap<usize, u32> = DetMap::new();
        let mut sun_pipe_ids: DetMap<usize, u32> = DetMap::new();
        let mut batch_sm3_base_id = vec![u32::MAX; batches.len()];
        let mut batch_sm3_sun_id = vec![u32::MAX; batches.len()];
        if let Some(sm3) = sm3_runtime.as_ref() {
            for idx in 0..batches.len() {
                if let Some(binding) = sm3.basepass(idx) {
                    let ptr = Arc::as_ptr(&binding.pipeline) as usize;
                    let next_id = u32::try_from(base_pipe_ids.len()).unwrap_or(u32::MAX - 1);
                    let id = *base_pipe_ids.entry(ptr).or_insert(next_id);
                    batch_sm3_base_id[idx] = id;
                }
                if let Some(binding) = sm3.additive_sun(idx) {
                    let ptr = Arc::as_ptr(&binding.pipeline) as usize;
                    let next_id = u32::try_from(sun_pipe_ids.len()).unwrap_or(u32::MAX - 1);
                    let id = *sun_pipe_ids.entry(ptr).or_insert(next_id);
                    batch_sm3_sun_id[idx] = id;
                }
            }
        }
        let vlight_key = |b: &GpuBatch| -> (bool, Option<u32>) {
            (b.resolved_vertex_light.is_some(), b.resolved_vertex_light)
        };
        let sort_scene_batches = |list: &mut Vec<usize>| {
            list.sort_by_key(|&idx| {
                let b = &batches[idx];
                let base_id = batch_sm3_base_id[idx];
                let is_sm3 = base_id != u32::MAX;
                let is_basic = is_basic_batch[idx];
                let (has_vl, vl_slot) = vlight_key(b);
                (
                    is_sm3,
                    base_id,
                    is_basic,
                    b.key.two_sided,
                    b.key.mirrored,
                    b.key.material,
                    b.resolved_lighting,
                    has_vl,
                    vl_slot,
                    b.key.mesh,
                    b.key.section,
                )
            });
        };
        sort_scene_batches(&mut opaque_batches);
        sort_scene_batches(&mut masked_batches);

        let mut sm3_sun_batches: Vec<usize> = opaque_batches
            .iter()
            .chain(masked_batches.iter())
            .copied()
            .filter(|&idx| batch_sm3_sun_id[idx] != u32::MAX)
            .collect();
        sm3_sun_batches.sort_by_key(|&idx| {
            let b = &batches[idx];
            let (has_vl, vl_slot) = vlight_key(b);
            (
                batch_sm3_sun_id[idx],
                has_vl,
                vl_slot,
                b.key.mesh,
                b.key.section,
            )
        });

        let mut sm3_dl_batches: Vec<usize> = opaque_batches
            .iter()
            .chain(masked_batches.iter())
            .copied()
            .filter(|&idx| batch_sm3_base_id[idx] != u32::MAX)
            .collect();
        sm3_dl_batches.sort_by_key(|&idx| {
            let b = &batches[idx];
            (
                b.key.two_sided,
                b.key.mirrored,
                b.key.material,
                b.key.mesh,
                b.key.section,
            )
        });
        let batch_visible_mark: Vec<u32> = is_basic_batch
            .iter()
            .map(|&basic| if basic { BATCH_OPAQUE_BASIC_FLAG } else { 0 })
            .collect();

        Ok(SceneRenderer {
            format,
            shared_resources: shared.clone(),
            pipelines,
            depth_prepass_pipelines,
            globals,
            lights_buffer,
            shadow_globals,
            shadow_globals_group,
            _shadow_depth_texture: shadow_depth_texture,
            shadow_depth_view,
            shadow_map_dim,
            shadow_strength: DEFAULT_DIRECTIONAL_SHADOW_STRENGTH,
            debug_pass_mode: DebugPassMode::Final,
            decals_enabled: true,
            terrain_shadow_bound: false,
            terrain_sm3_bound: false,
            has_borealis_mesh,
            edge_apply_world_uniform,
            edge_apply_fg_uniform,
            height_fog_uniform,
            light_attenuation_uniform,
            light_attenuation_target: None,
            scene_copy_uniform,
            scene_copy_targets: None,
            cached_encode_bgs: None,
            cached_vm_edge_bg: None,
            encode_bind_group_rebuilds: 0,
            live_overrides: LiveRenderOverrides::default(),
            aurora_sky_override: None,
            last_aurora_palette_words: None,
            dynamic_light_count: AtomicUsize::new(0),
            light_cache: Mutex::new(DynamicLightCache::new(DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS)),
            dynamic_light_cull_distance_uu: DEFAULT_DYNAMIC_LIGHT_CULL_DISTANCE_UU,
            detail_cull_min_dist_uu: DEFAULT_DETAIL_CULL_MIN_DIST_UU,
            detail_cull_tan_threshold: DEFAULT_DETAIL_CULL_TAN_THRESHOLD,
            shadow_opaque_scratch: Vec::with_capacity(shadow_opaque_batches.len()),
            shadow_masked_scratch: Vec::with_capacity(shadow_masked_batches.len()),
            sky_visible_scratch: Vec::with_capacity(sky_batches.len()),
            opaque_visible_scratch: Vec::with_capacity(opaque_batches.len()),
            masked_visible_scratch: Vec::with_capacity(masked_batches.len()),
            blended_scratch: Vec::new(),
            blended_sort_scratch: Vec::new(),
            sm3_light_spheres_scratch: Vec::new(),
            sky_batches,
            opaque_batches,
            masked_batches,
            blended_batches,
            shadow_opaque_batches,
            shadow_masked_batches,
            depth_prepass_batches,
            sm3_sun_batches,
            sm3_dl_batches,
            batch_visible_mark,
            visible_frame_gen: 0,
            sm3_dyn_light_pipelines_cache: None,
            last_uploaded_sm3_frame: None,
            last_uploaded_terrain_sm3_frame: None,
            last_globals_bytes: None,
            last_shadow_globals_bytes: None,
            last_height_fog_bytes: None,
            last_light_atten_bytes: None,
            last_edge_world_bytes: None,
            last_scene_copy_bytes: None,
            last_terrain_shadow_bytes: None,
            last_terrain_uniform_key: None,
            globals_group,
            lighting,
            sky_time_of_day: None,
            material_groups,
            default_group,
            lighting_groups,
            default_lighting: shared.default_lighting.clone(),
            vertex_light_arenas,
            vertex_lights,
            zero_light,
            vertex_arenas,
            index_arenas,
            meshes,
            instances,
            dynamic_instances,
            actor_visibility_keys: DetMap::new(),
            dirty_visibility_keys: Vec::new(),
            visibility_write_scratch: Vec::with_capacity(INSTANCE_BYTES as usize),
            batches,
            terrain: None,
            bsp: None,
            postprocess,
            pending_vm_depth: None,
            last_depth_prepass_draws: 0,
            last_visible_draws: 0,
            last_culled_draws: 0,
            last_visible_blended: 0,
            last_culled_blended: 0,
            last_state_binds: StateBindStats::default(),
            sm3_library,
            sm3_runtime,
            sm3_shaders_enabled,
            last_sm3_frame_uniforms: None,
            upload,
        })
    }

    /// Enables or disables live runtime SM3->WGSL material shader execution when an
    /// [`Sm3RuntimeScene`] or [`TerrainRenderer`] SM3 runtime was bound (`OPENWILLOW_SM3_SHADERS`).
    pub fn set_sm3_shaders_enabled(&mut self, enabled: bool) {
        self.sm3_shaders_enabled = enabled;
        if let Some(terrain) = self.terrain.as_mut() {
            terrain.set_sm3_shaders_enabled(enabled);
        }
    }

    /// Returns whether live runtime SM3->WGSL material shaders are actively executing.
    pub fn sm3_shaders_enabled(&self) -> bool {
        self.sm3_shaders_enabled && self.sm3_runtime.is_some()
    }

    /// Returns binding statistics for the active runtime SM3->WGSL scene, if loaded.
    pub fn sm3_runtime_stats(&self) -> Option<&Sm3BindStats> {
        self.sm3_runtime.as_ref().map(|r| &r.stats)
    }

    /// Returns terrain SM3->WGSL binding statistics when terrain is attached and bound.
    pub fn terrain_sm3_runtime_stats(&self) -> Option<&Sm3TerrainBindStats> {
        self.terrain
            .as_ref()
            .and_then(TerrainRenderer::sm3_runtime_stats)
    }

    /// Returns the dimensions of the active opaque `SceneColorCopy` / `SceneDepthCopy` targets,
    /// if allocated.
    pub fn scene_copy_target_size(&self) -> Option<(u32, u32)> {
        self.scene_copy_targets.as_ref().map(|t| t.size)
    }

    /// Returns the shared `Globals` bind group layout (`@group(2)` for SM3 vertex adapters,
    /// including [`Sm3SkinnedRuntime`]).
    pub fn globals_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.shared_resources.globals_layout
    }

    /// Returns the scene's per-frame `Globals` bind group (`@group(2)` for [`Sm3SkinnedRuntime`]).
    pub fn globals_bind_group(&self) -> &wgpu::BindGroup {
        &self.globals_group
    }

    /// Returns the session [`Sm3ShaderLibrary`] loaded by this renderer, if available.
    pub fn sm3_shader_library(&self) -> Option<&Arc<Sm3ShaderLibrary>> {
        self.sm3_library.as_ref()
    }

    /// Returns the most recent [`Sm3FrameUniforms`] computed for this renderer's last frame.
    pub fn last_sm3_frame_uniforms(&self) -> Option<&Sm3FrameUniforms> {
        self.last_sm3_frame_uniforms.as_ref()
    }

    /// Returns the most recent `Globals.celestial_b` (`vec4<f32>`, with `z = sky_time_sec`)
    /// uploaded to the GPU on the last encoded frame (zero heap allocations).
    pub fn last_globals_celestial_b(&self) -> Option<[f32; 4]> {
        let bytes = self.last_globals_bytes.as_ref()?;
        let slice = bytes.get(GLOBALS_CELESTIAL_B_OFFSET..GLOBALS_CELESTIAL_B_OFFSET + 16)?;
        let read_lane = |off: usize| -> Option<f32> {
            let chunk = slice.get(off..off + 4)?;
            let arr: [u8; 4] = chunk.try_into().ok()?;
            Some(f32::from_le_bytes(arr))
        };
        Some([
            read_lane(0)?,
            read_lane(4)?,
            read_lane(8)?,
            read_lane(12)?,
        ])
    }

    /// Binds live `FTerrainVertexFactory` SM3->WGSL shaders onto the currently attached
    /// [`TerrainRenderer`] using explicit per-`(mesh, layer)` [`crate::draw::Sm3MaterialData`]
    /// and a texture resolver (`UNVERIFIED` against live `Borderlands2.exe`).
    pub fn bind_terrain_sm3<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layer_sm3_data: Option<&[Vec<Option<crate::draw::Sm3MaterialData>>]>,
        resolve_tex_view: F,
    ) -> Option<Sm3TerrainBindStats>
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let lib = self.sm3_library.as_ref()?;
        let terrain = self.terrain.as_mut()?;
        let la_view = self
            .light_attenuation_target
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.view);
        let sc_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.grey, |t| &t.color_view);
        let sd_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.depth_view);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &self.shared_resources.grey,
            white_linear: &self.shared_resources.white_linear,
            light_attenuation: la_view,
            scene_color: sc_view,
            scene_depth: sd_view,
            repeat_sampler: &self.shared_resources.sampler,
            clamp_sampler: &self.shared_resources.clamp_sampler,
            samplers_uv: Some(&self.shared_resources.samplers_uv),
        };
        let stats = terrain.bind_sm3_shaders(
            device,
            queue,
            lib,
            layer_sm3_data,
            &fallbacks,
            resolve_tex_view,
        );
        terrain.set_sm3_shaders_enabled(self.sm3_shaders_enabled);
        self.terrain_sm3_bound = true;
        self.last_uploaded_terrain_sm3_frame = None;
        Some(stats)
    }

    /// Builds an [`Sm3SkinnedRuntime`] sharing this `SceneRenderer`'s `Globals` layout,
    /// `LightAttenuationTexture`, `SceneColorCopy`, and `SceneDepthCopy` targets (`UNVERIFIED`).
    pub fn build_sm3_skinned_runtime<'a, F>(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sections: &[Sm3SkinnedSectionInput<'a>],
        resolve_tex_view: F,
    ) -> Option<Sm3SkinnedRuntime>
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let lib = self.sm3_library.as_ref()?;
        let la_view = self
            .light_attenuation_target
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.view);
        let sc_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.grey, |t| &t.color_view);
        let sd_view = self
            .scene_copy_targets
            .as_ref()
            .map_or(&self.shared_resources.white_linear, |t| &t.depth_view);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &self.shared_resources.grey,
            white_linear: &self.shared_resources.white_linear,
            light_attenuation: la_view,
            scene_color: sc_view,
            scene_depth: sd_view,
            repeat_sampler: &self.shared_resources.sampler,
            clamp_sampler: &self.shared_resources.clamp_sampler,
            samplers_uv: Some(&self.shared_resources.samplers_uv),
        };
        Some(Sm3SkinnedRuntime::build(
            device,
            queue,
            &self.shared_resources.globals_layout,
            lib,
            SCENE_HDR_FORMAT,
            DEPTH_FORMAT,
            FRONT_FACE,
            sections,
            &fallbacks,
            resolve_tex_view,
        ))
    }

    /// Rebinds this `SceneRenderer`'s active viewport targets (`LightAttenuationTexture`,
    /// `SceneColorCopy`, `SceneDepthCopy`) onto an external [`Sm3SkinnedRuntime`].
    pub fn rebind_sm3_skinned_targets(
        &self,
        device: &wgpu::Device,
        skinned: &mut Sm3SkinnedRuntime,
    ) -> bool {
        let views = Sm3ViewportViews {
            light_attenuation: self
                .light_attenuation_target
                .as_ref()
                .map_or(&self.shared_resources.white_linear, |t| &t.view),
            scene_color: self
                .scene_copy_targets
                .as_ref()
                .map_or(&self.shared_resources.grey, |t| &t.color_view),
            scene_depth: self
                .scene_copy_targets
                .as_ref()
                .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
        };
        skinned.rebind_viewport_targets(
            device,
            &views,
            &self.shared_resources.sampler,
            &self.shared_resources.clamp_sampler,
        )
    }

    /// Reads back the current screen-space `LightAttenuationTexture` (`Rgba8Unorm`) as raw
    /// `(width, height, rgba_bytes)`, if allocated.
    pub fn readback_light_attenuation_rgba(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let target = self.light_attenuation_target.as_ref()?;
        let (width, height) = target.size;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let bpr = (width * 4).div_ceil(align) * align;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light attenuation readback"),
            size: u64::from(bpr) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("light attenuation readback"),
        });
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target._texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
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
        rx.recv().ok()?.ok()?;
        let mapped = slice.get_mapped_range().ok()?;
        let row_bytes = (width as usize) * 4;
        let mut out = Vec::with_capacity(row_bytes * (height as usize));
        for y in 0..(height as usize) {
            let start = y * (bpr as usize);
            out.extend_from_slice(&mapped[start..start + row_bytes]);
        }
        drop(mapped);
        staging.unmap();
        Some((width, height, out))
    }

    /// Colour attachment format used by the offscreen world scene render pass (`Rgba16Float` HDR).
    /// External renderers drawn inside [`SceneRenderer::encode_with`] (`TerrainRenderer`, `BspRenderer`,
    /// `PawnLayer`, `VfxRenderer`) must create their pipelines for this format.
    pub fn scene_color_format(&self) -> wgpu::TextureFormat {
        SCENE_HDR_FORMAT
    }

    /// Enables HDR post-processing (multi-pass bloom, reverse-Z SSAO, filmic tone mapping, and BL2 colour
    /// grading / optional 256x16 LUT) using `settings` and optional decoded `lut`.
    pub fn set_post_process(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        settings: PostProcessSettings,
        lut: Option<&TextureAsset>,
    ) {
        let sanitized = settings.sanitized();
        if let Some(rim) = sanitized.rim_shader_color {
            self.lighting = self.lighting.with_rim_color(Some(rim));
        }
        self.postprocess.config_mut().settings = sanitized;
        self.postprocess.config_mut().hdr_enabled = true;
        self.postprocess.set_lut(device, queue, lut);
    }

    /// Updates the active scene directional/sky/fog [`Lighting`] uploaded on subsequent frames
    /// (zero GPU allocation; used by live Pandora Day/Night Matinee progression in `PlayDrawer`;
    /// lane PERF-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live progression).
    pub fn set_lighting(&mut self, mut lighting: Lighting) {
        if lighting.fog.sky_time_sec == 0.0 {
            lighting.fog.sky_time_sec = self.lighting.fog.sky_time_sec;
        } else {
            lighting.fog.sky_time_sec = sanitize_world_time_sec(lighting.fog.sky_time_sec);
        }
        self.lighting = lighting;
    }

    /// Sets live visual tuning overrides for `--live-tune` without mutating the base scene
    /// [`Lighting`] (clearing any `Option` field restores the cooked/derived scene value;
    /// **UNVERIFIED**).
    pub fn set_live_render_overrides(&mut self, overrides: LiveRenderOverrides) {
        self.live_overrides = overrides;
    }

    /// Returns the currently active [`LiveRenderOverrides`].
    pub fn live_render_overrides(&self) -> &LiveRenderOverrides {
        &self.live_overrides
    }

    /// Sets the default directional sun shadow strength (`0.0` disables the directional shadow
    /// pass cleanly, `1.0` full modulation; overridden when `live_overrides.shadow_strength` is
    /// `Some`; **UNVERIFIED**).
    pub fn set_shadow_strength(&mut self, strength: f32) {
        self.shadow_strength = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            DEFAULT_DIRECTIONAL_SHADOW_STRENGTH
        };
    }

    /// Sets the pass-isolation [`DebugPassMode`] for 1:1 comparison against `ORACLE-LIVE-3`
    /// captures (default [`DebugPassMode::Final`]).
    pub fn set_debug_pass_mode(&mut self, mode: DebugPassMode) {
        self.debug_pass_mode = mode;
    }

    /// Returns the currently active [`DebugPassMode`].
    pub fn debug_pass_mode(&self) -> DebugPassMode {
        self.debug_pass_mode
    }

    /// Enables or disables rendering of projected `DecalActor` / `DecalComponent` batches
    /// (default `true`; set `false` for `ORACLE-LIVE-3` `ref_05_nodecals` isolation).
    pub fn set_decals_enabled(&mut self, enabled: bool) {
        self.decals_enabled = enabled;
    }

    /// Returns whether projected decal batches are currently enabled.
    pub fn decals_enabled(&self) -> bool {
        self.decals_enabled
    }

    /// Returns the built-in scene WGSL shader source (useful as a template for `--live-tune`
    /// shader hot-reload via [`SceneRenderer::reload_scene_shader_wgsl`]).
    pub fn default_scene_shader_wgsl() -> &'static str {
        SHADER
    }

    /// Validates and compiles a replacement scene WGSL shader module and rebuilds all active scene
    /// and depth-prepass pipelines using `wgpu::ErrorFilter::Validation`.
    ///
    /// On any WGSL syntax, type, or pipeline layout validation error, returns `Err(message)` while
    /// keeping the previous working pipelines 100% intact (never panics; **UNVERIFIED**).
    pub fn reload_scene_shader_wgsl(
        &mut self,
        device: &wgpu::Device,
        wgsl_source: &str,
    ) -> Result<(), String> {
        if wgsl_source.trim().is_empty() {
            return Err("scene WGSL shader source is empty".into());
        }
        let shader_internal_scope = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let shader_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene shader hot-reload"),
            source: wgpu::ShaderSource::Wgsl(wgsl_source.into()),
        });
        let val_err = crate::executor::block_on(shader_scope.pop());
        let int_err = crate::executor::block_on(shader_internal_scope.pop());
        if let Some(err) = val_err.or(int_err) {
            return Err(format!("WGSL validation error: {err}"));
        }

        let pipe_internal_scope = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let pipe_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let has_fs_sky = wgsl_source.contains("fn fs_sky");
        let mut new_pipelines: DetMap<(Pass, bool, bool), wgpu::RenderPipeline> = DetMap::new();
        for &(pass, two_sided, mirrored) in self.pipelines.keys() {
            let p = if pass == Pass::Sky && has_fs_sky {
                build_scene_pipeline_for_entry(
                    &self.shared_resources,
                    device,
                    &module,
                    pass,
                    two_sided,
                    mirrored,
                    "fs_sky",
                )
            } else {
                self.shared_resources.build_scene_pipeline_with_module(
                    device,
                    &module,
                    pass,
                    two_sided,
                    mirrored,
                )
            };
            new_pipelines.insert((pass, two_sided, mirrored), p);
        }
        let mut new_depth_pipelines: DetMap<(bool, bool), wgpu::RenderPipeline> = DetMap::new();
        for &(two_sided, mirrored) in self.depth_prepass_pipelines.keys() {
            let p = self
                .shared_resources
                .build_depth_prepass_pipeline_with_module(device, &module, two_sided, mirrored);
            new_depth_pipelines.insert((two_sided, mirrored), p);
        }
        let pipe_val_err = crate::executor::block_on(pipe_scope.pop());
        let pipe_int_err = crate::executor::block_on(pipe_internal_scope.pop());
        if let Some(err) = pipe_val_err.or(pipe_int_err) {
            return Err(format!("pipeline validation error: {err}"));
        }

        self.pipelines = new_pipelines;
        self.depth_prepass_pipelines = new_depth_pipelines;
        // Route hot-reloaded shaders through `self.pipelines` rather than cached `shared.shader`
        // `fs_opaque_basic` variants.
        for mark in &mut self.batch_visible_mark {
            *mark &= VIS_GEN_MASK;
        }
        Ok(())
    }

    /// Computes `(effective_lighting, shadow_strength, shadow_bias, sky_tint_rgb)` by layering
    /// [`LiveRenderOverrides`] over `self.lighting` on the stack (zero heap allocations).
    /// Returns the effective HDR world lighting for unlightmapped world props (loot containers and
    /// 3D world pickups) so they share the exact cooked `raw_sky`, HDR `exposure = 1.0`,
    /// `--live-tune` overrides, and unfogged opaque pass (when fullscreen `HeightFog` Pass 4 runs)
    /// used by static world geometry, terrain, and BSP (**UNVERIFIED**).
    pub fn world_prop_lighting(&self) -> Lighting {
        let (mut eff_lighting, _, _, _) = self.effective_frame_lighting();
        if self.hdr_post_process()
            && let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
        {
            eff_lighting.exposure = 1.0;
            eff_lighting.sky_upper = raw_u;
            eff_lighting.sky_lower = raw_l;
        }
        let pass_mode = self.debug_pass_mode;
        let run_fog = matches!(
            pass_mode,
            DebugPassMode::Final | DebugPassMode::NoOutline | DebugPassMode::NoPost
        );
        let has_active_fog = run_fog
            && (eff_lighting.fog.max_opacity > 0.0
                || eff_lighting
                    .fog
                    .secondary
                    .is_some_and(|l2| l2.max_opacity > 0.0));
        if self.hdr_post_process() && has_active_fog {
            let mut unfogged = eff_lighting.with_fog(FogParams::disabled());
            if let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky {
                unfogged.sky_upper = raw_u;
                unfogged.sky_lower = raw_l;
            }
            unfogged
        } else {
            eff_lighting
        }
    }

    /// Computes the exact directional sun shadow matrix and `[strength, bias, inv_dim, active]`
    /// parameters for this frame so external world layers (loot containers, world pickups) sample
    /// the identical shadow projection rendered by [`Self::encode_with_backdrop_and_viewmodel_depth`].
    pub fn frame_directional_shadow(
        &self,
        view_proj: &Mat4,
        eye: [f32; 3],
        size: (u32, u32),
    ) -> (Mat4, [f32; 4]) {
        let (mut eff_lighting, raw_shadow_strength, shadow_bias, _) =
            self.effective_frame_lighting();
        if self.hdr_post_process()
            && let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
        {
            eff_lighting.exposure = 1.0;
            eff_lighting.sky_upper = raw_u;
            eff_lighting.sky_lower = raw_l;
        }
        let run_dshadow = self.debug_pass_mode != DebugPassMode::NoDShadowNoFogNoPost;
        let shadow_strength = if run_dshadow { raw_shadow_strength } else { 0.0 };
        let cam_orient = extract_camera_orientation(view_proj, eye);
        let cam_fwd = cam_orient.map_or([1.0, 0.0, 0.0], |c| c.forward);
        let sun_peak = eff_lighting
            .sun[0]
            .max(eff_lighting.sun[1])
            .max(eff_lighting.sun[2]);
        let has_terrain_shadow_casters = self
            .terrain
            .as_ref()
            .is_some_and(|t| t.shadow_caster_mesh_count() > 0);
        let has_bsp_shadow_casters = self
            .bsp
            .as_ref()
            .is_some_and(|b| b.shadow_caster_batch_count() > 0);
        let shadow_vp_opt = if shadow_strength > 0.0
            && sun_peak.is_finite()
            && sun_peak > 1e-4
            && (self.instances.is_some() || has_terrain_shadow_casters || has_bsp_shadow_casters)
            && size.0 > 0
            && size.1 > 0
        {
            compute_directional_shadow_vp(
                eff_lighting.sun_direction,
                eye,
                cam_fwd,
                self.shadow_map_dim,
            )
        } else {
            None
        };
        let shadow_active = shadow_vp_opt.is_some();
        let shadow_vp = shadow_vp_opt.unwrap_or(Mat4::IDENTITY);
        let shadow_params = [
            shadow_strength,
            shadow_bias,
            1.0 / (self.shadow_map_dim as f32),
            if shadow_active { 1.0 } else { 0.0 },
        ];
        (shadow_vp, shadow_params)
    }

    /// Borrowed view of the directional sun shadow depth map rendered each frame.
    pub fn directional_shadow_view(&self) -> &wgpu::TextureView {
        &self.shadow_depth_view
    }

    /// Borrowed comparison sampler paired with [`Self::directional_shadow_view`].
    pub fn directional_shadow_sampler(&self) -> &wgpu::Sampler {
        &self.shared_resources.shadow_sampler
    }

    /// Borrowed bind group (`@group(0) @binding(0)`) carrying the active frame's directional sun
    /// shadow view-projection matrix (`mat4x4<f32>`) for Pass 0 `shadow_casters` callbacks.
    pub fn shadow_globals_bind_group(&self) -> &wgpu::BindGroup {
        &self.shadow_globals_group
    }

    /// Borrowed bind group layout paired with [`Self::shadow_globals_bind_group`].
    pub fn shadow_globals_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.shared_resources.shadow_globals_layout
    }

    fn effective_frame_lighting(&self) -> (Lighting, f32, f32, Option<[f32; 3]>) {
        let mut lit = self.lighting;
        let ov = &self.live_overrides;
        if let Some(dir) = ov.sun_direction
            && dir.iter().all(|v| v.is_finite())
        {
            let len_sq = f64::from(dir[0]) * f64::from(dir[0])
                + f64::from(dir[1]) * f64::from(dir[1])
                + f64::from(dir[2]) * f64::from(dir[2]);
            if len_sq.is_finite() && len_sq > 1e-10 {
                let inv = 1.0 / sqrt_f64(len_sq);
                lit.sun_direction = [
                    (f64::from(dir[0]) * inv) as f32,
                    (f64::from(dir[1]) * inv) as f32,
                    (f64::from(dir[2]) * inv) as f32,
                ];
            }
        }
        if let Some(col) = ov.sun_color_rgb
            && col.iter().all(|v| v.is_finite() && *v >= 0.0)
        {
            let base_peak = lit.sun[0].max(lit.sun[1]).max(lit.sun[2]);
            let mag = if base_peak.is_finite() && base_peak > 1e-4 { base_peak } else { 1.0 };
            lit.sun = [col[0] * mag, col[1] * mag, col[2] * mag];
        }
        if let Some(scale) = ov.sun_intensity_scale
            && scale.is_finite()
            && scale >= 0.0
        {
            let s = scale.clamp(0.0, 20.0);
            lit.sun = [lit.sun[0] * s, lit.sun[1] * s, lit.sun[2] * s];
        }
        if let Some(scale) = ov.fog_density_scale
            && scale.is_finite()
            && scale >= 0.0
        {
            let s = scale.clamp(0.0, 20.0);
            if s <= 0.0 {
                lit.fog.max_opacity = 0.0;
                lit.fog.density = 0.0;
                if let Some(sec) = lit.fog.secondary.as_mut() {
                    sec.max_opacity = 0.0;
                    sec.density = 0.0;
                }
            } else {
                lit.fog.density = (lit.fog.density * s).clamp(0.0, 0.05);
                if let Some(sec) = lit.fog.secondary.as_mut() {
                    sec.density = (sec.density * s).clamp(0.0, 0.05);
                }
            }
        }
        if let Some(fc) = ov.fog_color_rgb
            && fc.iter().all(|v| v.is_finite() && *v >= 0.0)
        {
            lit.fog.color = fc;
            if let Some(sec) = lit.fog.secondary.as_mut() {
                sec.color = fc;
            }
        }
        if let Some(aurora) = self.aurora_sky_override {
            let safe = aurora.sanitized();
            lit.fog.aurora_primary_rgb = safe.primary_rgb;
            lit.fog.aurora_secondary_rgb = safe.secondary_rgb;
            lit.fog.aurora_ribbon_phase = safe.ribbon_phase;
            lit.fog.aurora_intensity = safe.intensity;
        }
        if let Some(a) = ov.aurora_intensity
            && a.is_finite()
        {
            lit.fog.aurora_intensity = a.clamp(0.0, 2.0);
        }
        if let Some(st) = ov.star_visibility
            && st.is_finite()
        {
            lit.fog.star_visibility = st.clamp(0.0, 2.0);
        }
        if let Some(cb) = ov.cloud_brightness
            && cb.is_finite()
            && cb >= 0.0
        {
            lit.fog.cloud_brightness = cb.clamp(0.0, 4.0);
        }
        let shadow_strength = ov
            .shadow_strength
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(self.shadow_strength);
        let shadow_bias = ov
            .shadow_bias
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 0.05))
            .unwrap_or(DEFAULT_DIRECTIONAL_SHADOW_BIAS);
        let sky_tint = ov
            .sky_tint_rgb
            .filter(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0));
        (lit, shadow_strength, shadow_bias, sky_tint)
    }

    /// Sets an optional live sky `Time_of_Day` override (`0.0..SKY_TIME_AXIS`, zero GPU allocation)
    /// that drives the sky dome strip column (`material.sky.x` / `globals.fog2_extra.z`) on subsequent
    /// frames (`None` restores the cooked `SkyInputs::time_of_day`; **UNVERIFIED**).
    pub fn set_sky_time_of_day(&mut self, time_of_day: Option<f32>) {
        self.sky_time_of_day = time_of_day.filter(|t| t.is_finite());
    }

    /// Returns the active live sky `Time_of_Day` override, if any.
    pub fn sky_time_of_day(&self) -> Option<f32> {
        self.sky_time_of_day.or_else(|| self.lighting.sky_time_of_day())
    }

    /// Sets the live world animation clock (seconds) driving `globals.celestial_b.z`
    /// (`Mat_SkyTimeOfDay_Master`, `Master_ArauraBorealis`) and compiled SM3 material `Time`
    /// uniforms every frame (zero heap allocations).
    ///
    /// Non-finite (`NaN`, `±inf`) and non-positive values clamp cleanly to `0.0`; long sessions
    /// wrap gracefully at [`WORLD_TIME_WRAP_SECS`] to preserve `f32` precision. Static capture
    /// tests that never call this setter stay deterministic at `0.0`.
    pub fn set_world_time_sec(&mut self, secs: f32) {
        self.lighting.fog.sky_time_sec = sanitize_world_time_sec(secs);
    }

    /// Returns the active sanitized world animation clock (`sky_time_sec`, defaulting to `0.0`).
    pub fn world_time_sec(&self) -> f32 {
        sanitize_world_time_sec(self.lighting.fog.sky_time_sec)
    }

    /// Sets live night-sky aurora borealis ribbon parameters (`primary_rgb`, `secondary_rgb`,
    /// `ribbon_phase`, `intensity`; sanitized with zero GPU allocation; **UNVERIFIED**).
    ///
    /// When `intensity <= 1e-5`, the sky shader early-skips aurora emission for bit-identical
    /// daytime output.
    pub fn set_aurora_sky(&mut self, params: AuroraSkyParams) {
        self.aurora_sky_override = Some(params.sanitized());
    }

    /// Backwards-compatible alias for [`Self::set_aurora_sky`] (**UNVERIFIED**).
    pub fn set_aurora_params(&mut self, params: AuroraSkyParams) {
        self.set_aurora_sky(params);
    }

    /// Returns the active sanitized [`AuroraSkyParams`] driving the sky-dome shader
    /// (defaulting to `intensity = 0.0` when unset; **UNVERIFIED**).
    pub fn aurora_sky(&self) -> AuroraSkyParams {
        let mut params = if let Some(ov) = self.aurora_sky_override {
            ov
        } else {
            AuroraSkyParams {
                primary_rgb: self.lighting.fog.aurora_primary_rgb,
                secondary_rgb: self.lighting.fog.aurora_secondary_rgb,
                ribbon_phase: self.lighting.fog.aurora_ribbon_phase,
                intensity: self.lighting.fog.aurora_intensity,
            }
        };
        if let Some(a) = self.live_overrides.aurora_intensity
            && a.is_finite()
        {
            params.intensity = a;
        }
        params.sanitized()
    }

    /// Uploads packed 10-bit-per-channel aurora primary/secondary RGB tint words into
    /// `LightBuffer.count.yz` (bytes `4..12` of `self.lights_buffer`), skipping redundant writes
    /// on steady-state frames while keeping `Globals` strictly `480` bytes (**UNVERIFIED**).
    fn sync_aurora_palette_uniform(&mut self, queue: &wgpu::Queue, lighting: &Lighting) {
        let fog = lighting.fog.sanitized();
        let words = [
            pack_aurora_rgb10(fog.aurora_primary_rgb),
            pack_aurora_rgb10(fog.aurora_secondary_rgb),
        ];
        if self.last_aurora_palette_words != Some(words) {
            let mut bytes = [0u8; 8];
            bytes[0..4].copy_from_slice(&words[0].to_le_bytes());
            bytes[4..8].copy_from_slice(&words[1].to_le_bytes());
            queue.write_buffer(&self.lights_buffer, 4, &bytes);
            self.last_aurora_palette_words = Some(words);
        }
    }

    /// Enables or disables HDR post-processing (bloom, reverse-Z SSAO, filmic tone mapping, grading).
    /// When disabled, the HDR scene pass resolves linearly into `target` (preserving comic ink if enabled).
    pub fn set_hdr_post_process(&mut self, enabled: bool) {
        self.postprocess.config_mut().hdr_enabled = enabled;
    }

    /// Whether HDR post-processing (bloom, SSAO, filmic tone map, colour grading) is active.
    pub fn hdr_post_process(&self) -> bool {
        self.postprocess.config().hdr_enabled
    }

    /// Read-only access to the underlying [`PostProcessPass`].
    pub fn post_process(&self) -> &PostProcessPass {
        &self.postprocess
    }

    /// Mutable access to the underlying [`PostProcessPass`].
    pub fn post_process_mut(&mut self) -> &mut PostProcessPass {
        &mut self.postprocess
    }

    /// Number of dynamic-capable placements tracked for live GPU transform updates.
    pub fn dynamic_placement_count(&self) -> usize {
        self.dynamic_instances.len()
    }

    /// Updates the GPU world and normal matrices for every uploaded section instance of dynamic placement `key`
    /// via targeted `queue.write_buffer` writes with zero GPU buffer reallocation.
    ///
    /// Returns the number of uploaded section instances updated (`0` if `key` is unknown or `world_matrix`
    /// contains non-finite values).
    pub fn update_placement_transform(
        &mut self,
        queue: &wgpu::Queue,
        key: &ExportKey,
        world_matrix: [[f32; 4]; 4],
    ) -> usize {
        if !world_matrix.iter().flatten().all(|v| v.is_finite()) {
            return 0;
        }
        let Some(buffer) = self.instances.as_ref() else {
            return 0;
        };
        let Some(slots) = self.dynamic_instances.get_mut(key) else {
            return 0;
        };
        let normal = normal_matrix_from_cols(&world_matrix);
        let origin = [world_matrix[3][0], world_matrix[3][1], world_matrix[3][2]];
        let mut bytes = Vec::with_capacity(INSTANCE_BYTES as usize);
        let mut updated = 0usize;
        for slot in slots.iter_mut() {
            slot.saved_world = Mat4 { cols: world_matrix };
            slot.saved_normal = normal;
            if slot.visible {
                slot.template.world = slot.saved_world;
                slot.template.normal = slot.saved_normal;
            } else {
                slot.template.world = zero_scaled_world_at(&slot.saved_world);
                slot.template.normal = [[0.0; 3]; 3];
            }
            slot.visibility_dirty = false;
            bytes.clear();
            instance_bytes(&slot.template, slot.light_ok, slot.shadow_ok, &mut bytes);
            debug_assert_eq!(bytes.len(), INSTANCE_BYTES as usize);
            queue.write_buffer(buffer, slot.byte_offset, &bytes);
            if let Some(batch_idx) = slot.gpu_batch
                && let Some(batch) = self.batches.get_mut(batch_idx)
            {
                // Mark the mutated batch (and blended instance) uncullable so moving doors and loot
                // containers are never falsely culled by stale initial bounds.
                batch.bounds = None;
                batch.bounding_sphere = None;
                if let Some(o) = batch.origins.get_mut(slot.instance_index) {
                    *o = origin;
                }
                if let Some(ib) = batch.instance_bounds.get_mut(slot.instance_index) {
                    *ib = None;
                }
                if let Some(is) = batch.instance_spheres.get_mut(slot.instance_index) {
                    *is = None;
                }
            }
            updated += 1;
        }
        if updated > 0 {
            self.last_shadow_globals_bytes = None;
        }
        updated
    }

    fn bind_actor_visibility_alias(&mut self, alias: String, key: ExportKey) {
        let normalized = alias.to_ascii_lowercase();
        let keys = self.actor_visibility_keys.entry(normalized).or_default();
        if !keys.contains(&key) {
            keys.push(key);
        }
    }

    fn apply_slot_visibility_state(&mut self, key: ExportKey, visible: bool) -> bool {
        let Some(slots) = self.dynamic_instances.get_mut(&key) else {
            return false;
        };
        let mut any_changed = false;
        for slot in slots.iter_mut() {
            if slot.visible != visible {
                slot.visible = visible;
                slot.visibility_dirty = true;
                any_changed = true;
            }
        }
        if any_changed && !self.dirty_visibility_keys.contains(&key) {
            self.dirty_visibility_keys.push(key);
        }
        true
    }

    /// Registers a dynamic placement `key` under `actor_path` for O(1) visibility toggling via
    /// [`Self::set_actor_visibility`], applying `initially_hidden` without allocating GPU buffers.
    ///
    /// Returns `false` if `key` is not tracked in `dynamic_instances`.
    pub fn register_dynamic_actor(
        &mut self,
        actor_path: impl Into<String>,
        key: ExportKey,
        initially_hidden: bool,
    ) -> bool {
        let Some(slots) = self.dynamic_instances.get_mut(&key) else {
            return false;
        };
        let want_visible = !initially_hidden;
        let mut any_changed = false;
        for slot in slots.iter_mut() {
            slot.initially_hidden = initially_hidden;
            if slot.visible != want_visible {
                slot.visible = want_visible;
                slot.visibility_dirty = true;
                any_changed = true;
            }
        }
        if any_changed && !self.dirty_visibility_keys.contains(&key) {
            self.dirty_visibility_keys.push(key);
        }
        self.bind_actor_visibility_alias(actor_path.into(), key);
        true
    }

    /// Like [`Self::register_dynamic_actor`], also recording the unhidden `world_matrix` so
    /// placements that entered `DrawPlan` zero-scaled (actor-level `bHidden = true` `InterpActor`s
    /// such as `InterpActor_30`) unhide cleanly to their authored world pose.
    pub fn register_dynamic_actor_with_transform(
        &mut self,
        actor_path: impl Into<String>,
        key: ExportKey,
        world_matrix: [[f32; 4]; 4],
        initially_hidden: bool,
    ) -> bool {
        if !world_matrix.iter().flatten().all(|v| v.is_finite()) {
            return false;
        }
        let Some(slots) = self.dynamic_instances.get_mut(&key) else {
            return false;
        };
        let saved_world = Mat4 { cols: world_matrix };
        let saved_normal = normal_matrix_from_cols(&world_matrix);
        let want_visible = !initially_hidden;
        let mut any_changed = false;
        for slot in slots.iter_mut() {
            slot.saved_world = saved_world;
            slot.saved_normal = saved_normal;
            slot.initially_hidden = initially_hidden;
            if slot.visible != want_visible {
                slot.visible = want_visible;
                slot.visibility_dirty = true;
                any_changed = true;
            }
        }
        if any_changed && !self.dirty_visibility_keys.contains(&key) {
            self.dirty_visibility_keys.push(key);
        }
        self.bind_actor_visibility_alias(actor_path.into(), key);
        true
    }

    /// Registers all dynamic-capable placements from `scene` that exist in this renderer's
    /// `dynamic_instances` map for O(1) [`Self::set_actor_visibility`] lookups:
    /// - full component path (`p.path`, e.g. `TheWorld.PersistentLevel.InterpActor_30.StaticMeshComponent_...`),
    /// - parent actor path (`TheWorld.PersistentLevel.InterpActor_30`), and
    /// - unique short actor name (`InterpActor_30`, `SnowClump1`, `SnowClump2`) when unambiguous.
    ///
    /// Restores the authored unhidden world transform from `crate::draw::world_affine(&p.pose)`
    /// for actor-level `bHidden = true` placements and sets `initially_hidden = p.is_hidden()`.
    /// Returns the number of dynamic placements registered.
    pub fn register_dynamic_actors_from_scene(&mut self, scene: &crate::scene::Scene) -> usize {
        // Track distinct lowercased `actor_path`s per lowercased `short_name`:
        // `Some(first_actor_path_lower)` = unique actor (even with multiple components),
        // `None` = ambiguous across >= 2 distinct actors (do not bind short-name alias).
        let mut short_name_owner: DetMap<String, Option<String>> = DetMap::new();
        let mut entries: Vec<(
            ExportKey,
            String,
            Option<String>,
            Option<String>,
            Option<[[f32; 4]; 4]>,
            bool,
        )> = Vec::new();
        for (key, p) in scene.placements.iter() {
            if !self.dynamic_instances.contains_key(key) {
                continue;
            }
            let key = *key;
            let actor_path = p.path.rsplit_once('.').map(|(parent, _)| parent.to_string());
            let short_name = actor_path
                .as_deref()
                .and_then(|ap| ap.rsplit('.').next())
                .map(str::to_string);
            if let (Some(ap), Some(sn)) = (actor_path.as_deref(), short_name.as_deref()) {
                let sn_lower = sn.to_ascii_lowercase();
                let ap_lower = ap.to_ascii_lowercase();
                match short_name_owner.get_mut(&sn_lower) {
                    None => {
                        short_name_owner.insert(sn_lower, Some(ap_lower));
                    }
                    Some(slot @ Some(_)) => {
                        if slot.as_deref() != Some(ap_lower.as_str()) {
                            *slot = None;
                        }
                    }
                    Some(None) => {}
                }
            }
            let world_cols = crate::draw::world_affine(&p.pose)
                .map(|aff| crate::draw::Instance::new(&aff).world.cols);
            entries.push((key, p.path.clone(), actor_path, short_name, world_cols, p.is_hidden()));
        }
        let mut registered = 0usize;
        for (key, full_path, actor_path, short_name, world_cols, initially_hidden) in entries {
            let ok = match world_cols {
                Some(cols) => {
                    self.register_dynamic_actor_with_transform(full_path, key, cols, initially_hidden)
                }
                None => self.register_dynamic_actor(full_path, key, initially_hidden),
            };
            if ok {
                if let Some(ap) = actor_path {
                    self.bind_actor_visibility_alias(ap, key);
                }
                if let Some(sn) = short_name
                    && short_name_owner
                        .get(&sn.to_ascii_lowercase())
                        .is_some_and(Option::is_some)
                {
                    self.bind_actor_visibility_alias(sn, key);
                }
                registered += 1;
            }
        }
        registered
    }

    /// Toggles visibility of a registered dynamic actor (`actor_path`, ASCII case-insensitive) in
    /// O(1) with zero per-frame heap allocations for paths up to 256 bytes. Changes are flushed
    /// cleanly to the GPU instance buffer at the start of the next `encode*` pass with zero
    /// bind-group rebuilds.
    ///
    /// Returns `true` if `actor_path` resolved to at least one dynamic placement, or `false` if
    /// unknown (safe no-op).
    pub fn set_actor_visibility(&mut self, actor_path: &str, visible: bool) -> bool {
        with_ascii_lowercase_key(actor_path, |lower| {
            let Some(keys) = self.actor_visibility_keys.get(lower) else {
                return false;
            };
            let n = keys.len();
            if n == 0 {
                return false;
            }
            // Fast O(1) zero-allocation path for single-key actors (the common case).
            if n == 1 {
                let key = keys[0];
                return self.apply_slot_visibility_state(key, visible);
            }
            let mut matched = false;
            for i in 0..n {
                let Some(key) = self
                    .actor_visibility_keys
                    .get(lower)
                    .and_then(|ks| ks.get(i))
                    .copied()
                else {
                    break;
                };
                matched |= self.apply_slot_visibility_state(key, visible);
            }
            matched
        })
    }

    /// Returns the aggregated current visibility state across all dynamic components registered
    /// under `actor_path` (ASCII case-insensitive): `Some(true)` if any component slot is visible,
    /// `Some(false)` if registered with slots and all are hidden, or `None` if unregistered.
    pub fn is_actor_visible(&self, actor_path: &str) -> Option<bool> {
        with_ascii_lowercase_key(actor_path, |lower| {
            let keys = self.actor_visibility_keys.get(lower)?;
            let mut found_slot = false;
            for key in keys {
                if let Some(slots) = self.dynamic_instances.get(key) {
                    for slot in slots {
                        found_slot = true;
                        if slot.visible {
                            return Some(true);
                        }
                    }
                }
            }
            found_slot.then_some(false)
        })
    }

    /// Returns whether all dynamic components registered under `actor_path` (ASCII
    /// case-insensitive) were initially hidden (`bHidden = true`), or `None` if unregistered.
    pub fn is_actor_initially_hidden(&self, actor_path: &str) -> Option<bool> {
        with_ascii_lowercase_key(actor_path, |lower| {
            let keys = self.actor_visibility_keys.get(lower)?;
            let mut found_slot = false;
            for key in keys {
                if let Some(slots) = self.dynamic_instances.get(key) {
                    for slot in slots {
                        found_slot = true;
                        if !slot.initially_hidden {
                            return Some(false);
                        }
                    }
                }
            }
            found_slot.then_some(true)
        })
    }

    /// Resets every registered dynamic placement back to its `initially_hidden` visibility state.
    pub fn reset_actor_visibility(&mut self) {
        for (&key, slots) in self.dynamic_instances.iter_mut() {
            let mut key_changed = false;
            for slot in slots.iter_mut() {
                let want = !slot.initially_hidden;
                if slot.visible != want {
                    slot.visible = want;
                    slot.visibility_dirty = true;
                    key_changed = true;
                }
            }
            if key_changed && !self.dirty_visibility_keys.contains(&key) {
                self.dirty_visibility_keys.push(key);
            }
        }
    }

    /// Flushes any staged [`Self::set_actor_visibility`] changes to the GPU instance buffer with
    /// zero heap allocations on steady-state frames (single empty check when clean).
    fn flush_dirty_actor_visibility(&mut self, queue: &wgpu::Queue) {
        if self.dirty_visibility_keys.is_empty() {
            return;
        }
        let Some(buffer) = self.instances.as_ref() else {
            self.dirty_visibility_keys.clear();
            return;
        };
        for i in 0..self.dirty_visibility_keys.len() {
            let key = self.dirty_visibility_keys[i];
            let Some(slots) = self.dynamic_instances.get_mut(&key) else {
                continue;
            };
            for slot in slots.iter_mut() {
                if !slot.visibility_dirty {
                    continue;
                }
                if slot.visible {
                    slot.template.world = slot.saved_world;
                    slot.template.normal = slot.saved_normal;
                } else {
                    slot.template.world = zero_scaled_world_at(&slot.saved_world);
                    slot.template.normal = [[0.0; 3]; 3];
                }
                slot.visibility_dirty = false;
                self.visibility_write_scratch.clear();
                instance_bytes(
                    &slot.template,
                    slot.light_ok,
                    slot.shadow_ok,
                    &mut self.visibility_write_scratch,
                );
                debug_assert_eq!(self.visibility_write_scratch.len(), INSTANCE_BYTES as usize);
                queue.write_buffer(buffer, slot.byte_offset, &self.visibility_write_scratch);
                if let Some(batch_idx) = slot.gpu_batch
                    && let Some(batch) = self.batches.get_mut(batch_idx)
                {
                    batch.bounds = None;
                    batch.bounding_sphere = None;
                    if let Some(ib) = batch.instance_bounds.get_mut(slot.instance_index) {
                        *ib = None;
                    }
                    if let Some(is) = batch.instance_spheres.get_mut(slot.instance_index) {
                        *is = None;
                    }
                }
            }
        }
        self.dirty_visibility_keys.clear();
        self.last_shadow_globals_bytes = None;
    }

    /// Enables or disables the screen-space depth + luminance Sobel comic ink outline pass (enabled by default;
    /// **UNVERIFIED** host stylized post-process).
    pub fn set_ink_outlines(&mut self, enabled: bool) {
        self.postprocess.config_mut().ink_strength = if enabled {
            DEFAULT_WORLD_INK_STRENGTH
        } else {
            0.0
        };
    }

    /// Whether the world comic ink outline pass is enabled (default `true`).
    pub fn ink_outlines(&self) -> bool {
        self.postprocess.config().ink_strength > 0.0
    }

    /// Sets the maximum number of active dynamic lights uploaded per frame (clamped to
    /// [`MAX_DYNAMIC_LIGHTS`]; **UNVERIFIED** host performance budget).
    pub fn set_max_dynamic_lights(&mut self, max: usize) {
        let clamped = max.min(MAX_DYNAMIC_LIGHTS);
        let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
        if cache.max_dynamic_lights != clamped {
            cache.max_dynamic_lights = clamped;
            cache.dirty = true;
        }
    }

    /// Current per-frame dynamic light cap (`<= MAX_DYNAMIC_LIGHTS`).
    pub fn max_dynamic_lights(&self) -> usize {
        self.light_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .max_dynamic_lights
    }

    /// Configures dynamic light budget, tiny-detail culling thresholds, and post-process render
    /// scale / SSAO for an integrated/software GPU (`true`: [`INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS`]
    /// (`16`) lights, [`INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD`] (`0.008`),
    /// [`INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU`] (`700.0 uu`), `0.75x` internal render scale unless
    /// overridden by `OW_RENDER_SCALE`, and SSAO disabled) or discrete GPU (`false`:
    /// [`DISCRETE_GPU_MAX_DYNAMIC_LIGHTS`] (`64`) lights, [`DEFAULT_DETAIL_CULL_TAN_THRESHOLD`] (`0.004`),
    /// [`DEFAULT_DETAIL_CULL_MIN_DIST_UU`] (`900.0 uu`), `1.0x` render scale unless overridden by
    /// `OW_RENDER_SCALE`, and SSAO enabled; **UNVERIFIED** host performance profiles).
    pub fn set_integrated_gpu_profile(&mut self, integrated: bool) {
        let max_dim = self.shared_resources.device.limits().max_texture_dimension_2d;
        let target_shadow_dim = if integrated {
            INTEGRATED_GPU_SHADOW_MAP_SIZE
        } else {
            DIRECTIONAL_SHADOW_MAP_SIZE
        }
        .min(max_dim)
        .max(256);
        if self.shadow_map_dim != target_shadow_dim {
            self.shadow_map_dim = target_shadow_dim;
            self.last_shadow_globals_bytes = None;
            self.last_terrain_shadow_bytes = None;
        }
        if integrated {
            self.set_max_dynamic_lights(INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS);
            self.set_detail_cull_min_dist_uu(INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU);
            self.set_detail_cull_tan_threshold(INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD);
            self.postprocess.set_integrated_gpu_profile(true);
        } else {
            self.set_max_dynamic_lights(DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
            self.set_detail_cull_min_dist_uu(DEFAULT_DETAIL_CULL_MIN_DIST_UU);
            self.set_detail_cull_tan_threshold(DEFAULT_DETAIL_CULL_TAN_THRESHOLD);
            self.postprocess.set_integrated_gpu_profile(false);
        }
    }

    /// Configures dynamic light budget, tiny-detail culling thresholds, and post-process profile
    /// from a wgpu adapter's [`wgpu::DeviceType`] (**UNVERIFIED** host performance profiles).
    pub fn configure_for_device_type(&mut self, device_type: wgpu::DeviceType) {
        match device_type {
            wgpu::DeviceType::IntegratedGpu
            | wgpu::DeviceType::Cpu
            | wgpu::DeviceType::VirtualGpu => self.set_integrated_gpu_profile(true),
            wgpu::DeviceType::DiscreteGpu => self.set_integrated_gpu_profile(false),
            wgpu::DeviceType::Other => {
                self.set_max_dynamic_lights(DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS);
                self.set_detail_cull_min_dist_uu(DEFAULT_DETAIL_CULL_MIN_DIST_UU);
                self.set_detail_cull_tan_threshold(DEFAULT_DETAIL_CULL_TAN_THRESHOLD);
                self.postprocess.set_integrated_gpu_profile(false);
            }
        }
    }

    /// Sets the minimum distance (uu) before tiny-detail screen-size culling may skip a batch
    /// (**UNVERIFIED** host performance heuristic).
    pub fn set_detail_cull_min_dist_uu(&mut self, min_dist_uu: f32) {
        self.detail_cull_min_dist_uu = if min_dist_uu.is_finite() && min_dist_uu >= 0.0 {
            min_dist_uu
        } else {
            DEFAULT_DETAIL_CULL_MIN_DIST_UU
        };
    }

    /// Current minimum distance (uu) before tiny-detail culling may skip a batch.
    pub fn detail_cull_min_dist_uu(&self) -> f32 {
        self.detail_cull_min_dist_uu
    }

    /// Sets the tiny-detail angular culling threshold (`radius / distance`; `0.0` disables detail
    /// culling; **UNVERIFIED** host performance heuristic).
    pub fn set_detail_cull_tan_threshold(&mut self, tan_threshold: f32) {
        self.detail_cull_tan_threshold = if tan_threshold.is_finite() && tan_threshold >= 0.0 {
            tan_threshold
        } else {
            0.0
        };
    }

    /// Current tiny-detail angular culling threshold (`radius / distance`).
    pub fn detail_cull_tan_threshold(&self) -> f32 {
        self.detail_cull_tan_threshold
    }

    /// Caches `lights` and updates the scene's GPU dynamic light buffer (capped to
    /// [`SceneRenderer::max_dynamic_lights`]). Subsequent [`SceneRenderer::encode_with`] calls
    /// automatically frustum- and distance-cull the cached lights against the active camera and
    /// skip redundant GPU uploads when neither the lights nor the camera changed materially.
    ///
    /// Takes `&self` so callers such as `PlayDrawer` can push merged static + transient combat lights
    /// ([`crate::lighting::merge_frame_dynamic_lights`]) every frame cleanly.
    pub fn update_dynamic_lights(&self, queue: &wgpu::Queue, lights: &[DynamicLight]) -> usize {
        let mut cache = self.light_cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.initialized && cache.cached_lights.as_slice() == lights {
            return self.dynamic_light_count.load(Ordering::Relaxed);
        }
        cache.cached_lights.clear();
        cache.cached_lights.extend_from_slice(lights);
        cache.dirty = true;
        cache.initialized = true;
        let cap = cache.max_dynamic_lights.min(MAX_DYNAMIC_LIGHTS);
        if !cache.has_encoded_frame {
            // Upload an immediate capped baseline before the first rendered frame so the GPU buffer
            // and `dynamic_light_count()` are ready right after startup/tests; `dirty` stays true so
            // the first `encode_with` frustum-culls against the real camera.
            let selected = select_dynamic_lights(&cache.cached_lights, cap);
            let count = pack_dynamic_lights_ordered_into(&selected, cap, &mut cache.pack_scratch);
            queue.write_buffer(&self.lights_buffer, 0, &cache.pack_scratch);
            self.dynamic_light_count.store(count, Ordering::Relaxed);
            count
        } else {
            // In steady-state frame rendering (`PlayDrawer`), defer the single GPU upload to
            // `encode_with_backdrop` right after this call so we frustum-cull and write once.
            let valid_capped = cache
                .cached_lights
                .iter()
                .filter(|l| l.is_valid())
                .take(cap)
                .count();
            self.dynamic_light_count.store(valid_capped, Ordering::Relaxed);
            valid_capped
        }
    }

    /// Caches `lights` and immediately frustum-culls, ranks by camera importance (keeping
    /// `Transient.*` combat lights in priority slots), caps to [`SceneRenderer::max_dynamic_lights`],
    /// and uploads the visible subset into the GPU light buffer with zero buffer reallocation.
    pub fn update_dynamic_lights_for_camera(
        &mut self,
        queue: &wgpu::Queue,
        lights: &[DynamicLight],
        frustum: &Frustum,
        eye: [f32; 3],
    ) -> usize {
        {
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.cached_lights.clear();
            cache.cached_lights.extend_from_slice(lights);
            cache.dirty = true;
            cache.initialized = true;
            cache.last_cull_camera = None;
        }
        self.cull_and_upload_cached_lights(queue, frustum, eye, None)
    }

    /// Uploads up to [`SceneRenderer::max_dynamic_lights`] finite point/spot lights into the scene's
    /// GPU light buffer and caches the full slice for automatic per-frame frustum culling.
    pub fn set_dynamic_lights(&mut self, queue: &wgpu::Queue, lights: &[DynamicLight]) {
        let _ = self.update_dynamic_lights(queue, lights);
        self.sync_terrain_dynamic_lights_and_twilight(queue);
    }

    /// Number of active dynamic point/spot lights currently uploaded to the GPU.
    pub fn dynamic_light_count(&self) -> usize {
        self.dynamic_light_count.load(Ordering::Relaxed)
    }

    /// Frustum-culls `light_cache.cached_lights` against `frustum` + `dynamic_light_cull_distance_uu`
    /// and uploads the ranked top `max_dynamic_lights` subset into `lights_buffer` using reused
    /// scratch buffers (zero per-frame heap allocations).
    fn cull_and_upload_cached_lights(
        &mut self,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        eye: [f32; 3],
        cam_snapshot: Option<LightCullCamera>,
    ) -> usize {
        let max_dist = f64::from(self.dynamic_light_cull_distance_uu);
        let cam_finite = eye.iter().all(|c| c.is_finite());
        let use_dist_cull = cam_finite && max_dist.is_finite() && max_dist >= 0.0;
        let eye64 = if cam_finite {
            [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])]
        } else {
            [0.0; 3]
        };

        let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
        let DynamicLightCache {
            cached_lights,
            visible_indices,
            pack_scratch,
            max_dynamic_lights,
            dirty,
            last_cull_camera,
            ..
        } = cache;

        visible_indices.clear();
        let cap = (*max_dynamic_lights).min(MAX_DYNAMIC_LIGHTS);
        if cap > 0 {
            for (idx, light) in cached_lights.iter().enumerate() {
                if !light.is_valid() {
                    continue;
                }
                if !frustum.intersects_sphere(light.position, light.radius) {
                    continue;
                }
                if use_dist_cull {
                    let dx = f64::from(light.position[0]) - eye64[0];
                    let dy = f64::from(light.position[1]) - eye64[1];
                    let dz = f64::from(light.position[2]) - eye64[2];
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    let limit = max_dist + f64::from(light.radius);
                    let limit_sq = limit * limit;
                    if dist_sq.is_finite() && limit_sq.is_finite() && dist_sq > limit_sq {
                        continue;
                    }
                }
                visible_indices.push(idx);
            }
            if visible_indices.len() > cap {
                let cmp = |&ia: &usize, &ib: &usize| {
                    let a = &cached_lights[ia];
                    let b = &cached_lights[ib];
                    let a_trans = a.path.starts_with("Transient.");
                    let b_trans = b.path.starts_with("Transient.");
                    b_trans
                        .cmp(&a_trans)
                        .then_with(|| {
                            camera_light_importance(b, eye)
                                .total_cmp(&camera_light_importance(a, eye))
                        })
                        .then_with(|| b.score().total_cmp(&a.score()))
                        .then_with(|| a.level.cmp(&b.level))
                        .then_with(|| a.path.cmp(&b.path))
                        .then_with(|| ia.cmp(&ib))
                };
                visible_indices.select_nth_unstable_by(cap, cmp);
                visible_indices.truncate(cap);
                visible_indices.sort_unstable_by(cmp);
            }
        }
        let active = pack_dynamic_lights_ordered_into(
            visible_indices.iter().map(|&i| &cached_lights[i]),
            cap,
            pack_scratch,
        );
        queue.write_buffer(&self.lights_buffer, 0, pack_scratch);
        self.last_aurora_palette_words = None;
        self.dynamic_light_count.store(active, Ordering::Relaxed);
        if let Some(terrain) = &mut self.terrain {
            terrain.write_dynamic_lights_packed(queue, pack_scratch, active);
        }
        *last_cull_camera = cam_snapshot;
        *dirty = false;
        active
    }

    /// Synchronizes the GPU dynamic light buffer for the current frame, skipping frustum culling
    /// and GPU upload whenever lights are unchanged and the camera moved `<= 32 uu` and rotated
    /// `<= 3 deg` (**UNVERIFIED** host caching heuristic).
    fn sync_dynamic_lights_for_frame(
        &mut self,
        queue: &wgpu::Queue,
        frustum: &Frustum,
        view_proj: &Mat4,
        eye: [f32; 3],
    ) {
        let cam_snapshot = extract_camera_orientation(view_proj, eye);
        let should_update = {
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            cache.has_encoded_frame = true;
            if cache.cached_lights.is_empty() {
                if cache.dirty {
                    let active = pack_dynamic_lights_ordered_into(
                        std::iter::empty(),
                        0,
                        &mut cache.pack_scratch,
                    );
                    queue.write_buffer(&self.lights_buffer, 0, &cache.pack_scratch);
                    self.last_aurora_palette_words = None;
                    self.dynamic_light_count.store(active, Ordering::Relaxed);
                    if let Some(terrain) = &mut self.terrain {
                        terrain.write_dynamic_lights_packed(queue, &cache.pack_scratch, active);
                    }
                    cache.dirty = false;
                    cache.last_cull_camera = cam_snapshot;
                }
                return;
            }
            if cache.dirty {
                true
            } else {
                match (cache.last_cull_camera, cam_snapshot) {
                    (Some(prev), Some(curr)) => camera_moved_or_rotated(prev, curr),
                    _ => true,
                }
            }
        };
        if should_update {
            let _ = self.cull_and_upload_cached_lights(queue, frustum, eye, cam_snapshot);
        }
    }

    /// Attaches or detaches a [`TerrainRenderer`] drawn in the main opaque scene render pass.
    pub fn set_terrain(&mut self, terrain: Option<TerrainRenderer>) {
        self.terrain = terrain;
        self.terrain_shadow_bound = false;
        self.last_uploaded_terrain_sm3_frame = None;
        self.last_shadow_globals_bytes = None;
        self.last_terrain_shadow_bytes = None;
        self.last_terrain_uniform_key = None;
        self.terrain_sm3_bound = self
            .terrain
            .as_ref()
            .is_some_and(|t| t.sm3_runtime_stats().is_some());
        if let Some(t) = self.terrain.as_mut() {
            t.set_sm3_shaders_enabled(self.sm3_shaders_enabled);
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            if cache.initialized {
                cache.dirty = true;
            }
        }
    }

    /// Currently attached [`TerrainRenderer`], if any.
    pub fn terrain(&self) -> Option<&TerrainRenderer> {
        self.terrain.as_ref()
    }

    /// Mutable reference to the currently attached [`TerrainRenderer`], if any, allowing callers
    /// such as `play/drawer.rs` to forward per-frame dynamic lights and twilight state directly.
    pub fn terrain_mut(&mut self) -> Option<&mut TerrainRenderer> {
        self.last_uploaded_terrain_sm3_frame = None;
        self.last_shadow_globals_bytes = None;
        self.last_terrain_shadow_bytes = None;
        self.last_terrain_uniform_key = None;
        self.terrain.as_mut()
    }

    /// Synchronizes the attached [`TerrainRenderer`]'s twilight near-fog guard weight and packed
    /// dynamic point/spot lights from this `SceneRenderer`'s current lighting and light cache
    /// (**UNVERIFIED** host integration helper).
    pub fn sync_terrain_dynamic_lights_and_twilight(&mut self, queue: &wgpu::Queue) {
        let Some(terrain) = &mut self.terrain else {
            return;
        };
        let twilight = if self.lighting.fog.sky_twilight_weight.is_finite() {
            self.lighting.fog.sky_twilight_weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        terrain.set_twilight_weight(twilight);
        let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
        let active = self.dynamic_light_count.load(Ordering::Relaxed);
        terrain.write_dynamic_lights_packed(queue, &cache.pack_scratch, active);
    }

    /// Attaches or detaches a [`BspRenderer`] drawn in the main opaque scene render pass.
    pub fn set_bsp(&mut self, bsp: Option<BspRenderer>) {
        self.bsp = bsp;
        self.last_shadow_globals_bytes = None;
    }

    /// Currently attached [`BspRenderer`], if any.
    pub fn bsp(&self) -> Option<&BspRenderer> {
        self.bsp.as_ref()
    }

    /// The number of instanced draws a frame issues for opaque, masked and sky batches; blended batches are drawn
    /// one instance at a time ([`SceneRenderer::blended_instances`]).
    pub fn draw_calls(&self) -> usize {
        self.batches.iter().filter(|b| !b.pass.blended()).count()
    }

    /// Blended instances, each its own draw in back-to-front order.
    pub fn blended_instances(&self) -> usize {
        let sm3_active = self
            .sm3_shaders_enabled
            .then_some(self.sm3_runtime.as_ref())
            .flatten();
        self.batches
            .iter()
            .enumerate()
            .filter(|(idx, b)| {
                b.pass.blended()
                    && !(b.pass == Pass::Translucent
                        && b.resolved_material.is_none()
                        && sm3_active.is_none_or(|sm3| sm3.basepass(*idx).is_none()))
            })
            .map(|(_, b)| b.instances as usize)
            .sum()
    }

    /// Number of active `translucent_without_alpha` shader-alpha batches currently live-bound via
    /// `Sm3RuntimeScene` (`Pass::Translucent`, `resolved_material.is_none()`, and `sm3.basepass(idx).is_some()`;
    /// **UNVERIFIED** host diagnostic).
    pub fn twa_sm3_bound_batch_count(&self) -> usize {
        let Some(sm3) = self
            .sm3_shaders_enabled
            .then_some(self.sm3_runtime.as_ref())
            .flatten()
        else {
            return 0;
        };
        self.batches
            .iter()
            .enumerate()
            .filter(|(idx, b)| {
                b.instances > 0
                    && b.pass == Pass::Translucent
                    && b.resolved_material.is_none()
                    && sm3.basepass(*idx).is_some()
            })
            .count()
    }

    /// Number of dynamic light spheres snapshotted for coarse per-batch SM3 dynamic-light AABB
    /// culling during the most recent encoded frame (**UNVERIFIED** host diagnostic).
    pub fn sm3_batch_light_sphere_count(&self) -> usize {
        self.sm3_light_spheres_scratch.len()
    }

    /// Number of opaque instanced batches submitted to the depth pre-pass in the most recent frame.
    pub fn last_depth_prepass_draws(&self) -> usize {
        self.last_depth_prepass_draws
    }

    /// Whether Pass 0 (`directional_shadow_pass`) rendered attached [`TerrainRenderer`] meshes
    /// into the directional sun shadow map on the most recent frame (`UNVERIFIED` host diagnostic).
    ///
    /// Returns `false` before the first frame, when no terrain with meshes is attached, when
    /// directional shadows are disabled (`shadow_strength <= 0.0`, `DebugPassMode::NoDShadowNoFogNoPost`,
    /// or zero sun), or on zero-sized targets.
    pub fn last_terrain_shadow_pass_drawn(&self) -> bool {
        if !self
            .terrain
            .as_ref()
            .is_some_and(|t| t.shadow_caster_mesh_count() > 0)
        {
            return false;
        }
        let Some(bytes) = self.last_terrain_shadow_bytes else {
            return false;
        };
        let active = f32::from_le_bytes([bytes[76], bytes[77], bytes[78], bytes[79]]);
        active > 0.5
    }

    /// Whether Pass 0 (`directional_shadow_pass`) rendered attached [`BspRenderer`] batches into
    /// the directional sun shadow map on the most recent frame (`UNVERIFIED` host diagnostic).
    ///
    /// Returns `false` before the first frame, when no shadow-casting BSP batches are attached,
    /// when directional shadows are disabled (`shadow_strength <= 0.0`,
    /// `DebugPassMode::NoDShadowNoFogNoPost`, or zero sun), or on zero-sized targets.
    pub fn last_bsp_shadow_pass_drawn(&self) -> bool {
        self.bsp
            .as_ref()
            .is_some_and(|b| b.shadow_caster_batch_count() > 0 && b.last_shadow_pass_drawn())
    }

    /// Number of opaque, masked, and sky instanced batches actually submitted in the most recent frame
    /// after frustum culling.
    pub fn last_visible_draws(&self) -> usize {
        self.last_visible_draws
    }

    /// Number of opaque and masked instanced batches culled by the camera frustum in the most recent frame.
    pub fn last_culled_draws(&self) -> usize {
        self.last_culled_draws
    }

    /// Number of blended instances actually submitted in the most recent frame after frustum culling.
    pub fn last_visible_blended(&self) -> usize {
        self.last_visible_blended
    }

    /// Number of blended instances culled by the camera frustum in the most recent frame.
    pub fn last_culled_blended(&self) -> usize {
        self.last_culled_blended
    }

    /// GPU render-pass state bind counts from the most recent frame.
    pub fn last_state_binds(&self) -> StateBindStats {
        self.last_state_binds
    }

    /// Number of times resize-invariant per-frame fullscreen pass bind groups (`light_attenuation`,
    /// `edge_apply`, `height_fog`, `scene_copy`) were created (increments only on initial target
    /// creation or viewport resize; `0` hot-path rebuilds on steady-state frames).
    pub fn encode_bind_group_rebuilds(&self) -> usize {
        self.encode_bind_group_rebuilds
    }

    /// Encodes one frame into `target` (`width` x `height`, the renderer's format) seen through `view_proj` from
    /// `eye` (uu): the sky, the opaque and masked batches, attached terrain and BSP geometry, then every blended
    /// instance back to front.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
    ) {
        self.encode_with(device, queue, encoder, target, size, view_proj, eye, &mut |_| {});
    }

    /// [`SceneRenderer::encode`] with `world` called inside the scene pass, after the opaque/masked static meshes,
    /// terrain, and BSP batches and before the blended ones (lane H-PAWNS: skinned pawns drawn as world objects,
    /// depth-tested against the scene and under its translucency). `world` may set any pipeline, bind group and
    /// buffer whose layout fits the pass (this format, [`DEPTH_FORMAT`], one sample); the scene's own bindings are
    /// set again after it.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
    ) {
        let backdrop = self.postprocess.inventory_backdrop();
        self.encode_with_backdrop(device, queue, encoder, target, size, view_proj, eye, backdrop, world);
    }

    /// [`SceneRenderer::encode_with`] with an explicit per-frame [`crate::postprocess::InventoryBackdropParams`]
    /// forwarded into [`PostProcessPass::encode_resolve_with_backdrop`] (zero cost when
    /// `InventoryBackdropParams::disabled()`).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_backdrop(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
    ) {
        self.encode_with_backdrop_and_viewmodel(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            eye,
            backdrop,
            world,
            |_, _| {},
        );
    }

    /// Registers an optional first-person viewmodel reverse-Z `Depth32Float` view (with
    /// `TEXTURE_BINDING` usage) to isolate foreground arms/weapon pixels during the next
    /// post-process resolve pass (`FForegroundEdgeDetection`, zero world-ink bleed, zero world
    /// SSAO/sky bleed). Consumed once per frame; callers that create or resize the viewmodel depth
    /// buffer inside the viewmodel callback should prefer
    /// [`SceneRenderer::encode_with_backdrop_and_viewmodel_depth`].
    pub fn set_viewmodel_depth_view(&mut self, view: Option<wgpu::TextureView>) {
        self.pending_vm_depth = view;
    }

    /// [`SceneRenderer::encode_with_backdrop`] with an additional `viewmodel_pass` callback invoked on
    /// the HDR scene colour attachment (`SCENE_HDR_FORMAT`) after world + blended passes finish and
    /// BEFORE [`PostProcessPass::encode_resolve_with_backdrop`], so first-person weapons participate
    /// in HDR bloom, ACES filmic tone mapping, and BL2 colour grading while using their own depth pass
    /// (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_backdrop_and_viewmodel<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
        viewmodel_pass: F,
    ) where
        F: FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    {
        self.encode_with_backdrop_and_viewmodel_depth(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            eye,
            backdrop,
            world,
            |enc, hdr| {
                viewmodel_pass(enc, hdr);
                None
            },
        );
    }

    /// [`SceneRenderer::encode_with_backdrop_and_viewmodel`] where `viewmodel_pass` returns an
    /// optional `Depth32Float` view (with `TEXTURE_BINDING` usage) populated by the first-person
    /// arms + weapon pass, forwarding it into
    /// [`PostProcessPass::encode_resolve_with_backdrop_and_vm_depth`] so foreground pixels skip
    /// world SSAO, world `is_sky` exposure, and world-depth Willow ink and instead run BL2's
    /// two-sided `FForegroundEdgeDetection` (**UNVERIFIED** live calibration).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_backdrop_and_viewmodel_depth<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        world: &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
        viewmodel_pass: F,
    ) where
        F: FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Option<wgpu::TextureView>,
    {
        let mut vm_once = Some(viewmodel_pass);
        let mut vm_cb = |enc: &mut wgpu::CommandEncoder, hdr: &wgpu::TextureView| {
            vm_once.take().and_then(|f| f(enc, hdr))
        };
        self.encode_with_hooks(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            eye,
            backdrop,
            ScenePassHooks {
                shadow_casters: None,
                world_opaque: Some(world),
                post_ink_translucent: None,
                viewmodel_pass: Some(&mut vm_cb),
            },
        );
    }

    /// Full multi-pass scene render entry point exposing optional zero-allocation callbacks for:
    /// - Pass 0 (`directional_shadow_pass`, `Depth32Float`) via `hooks.shadow_casters`,
    /// - Pass 2 (`scene` opaque pass, HDR color + depth write) via `hooks.world_opaque`,
    /// - Pass 5a (`scene_blended_modulate`, `Modulate` decals before world ink),
    /// - Pass 5b (`post_fog_edge_apply`, world depth-edge comic ink after fog + modulate decals),
    /// - Pass 6 (`scene_blended_translucent`, `Translucent`/`Additive` sheets & `BorealisMesh` aurora
    ///   after world ink so depth edges do not darken on top of translucent/aurora sheets),
    /// - Pass 7 (`post_ink_translucent`, HDR color + **read-only** scene depth test AFTER Pass 6)
    ///   via `hooks.post_ink_translucent`, and
    /// - Foreground HDR viewmodel pass via `hooks.viewmodel_pass`.
    ///
    /// When `hooks.shadow_casters` and `hooks.post_ink_translucent` are `None`, no extra GPU
    /// render passes are opened, preserving bit-identical output against the opaque baseline
    /// (**UNVERIFIED** against live `Borderlands2.exe` pass ordering).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_with_hooks(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
        backdrop: crate::postprocess::InventoryBackdropParams,
        mut hooks: ScenePassHooks<'_>,
    ) {
        self.flush_dirty_actor_visibility(queue);
        if let Some(bsp) = &self.bsp {
            bsp.set_last_shadow_pass_drawn(false);
        }
        let sky_tod = self.sky_time_of_day();
        let (mut eff_lighting, raw_shadow_strength, shadow_bias, sky_tint_rgb) =
            self.effective_frame_lighting();
        // Exact BL2 HDR BasePass scale: when rendering a real cooked scene (`raw_sky.is_some()`)
        // through the HDR pipeline (`hdr_post_process()`), feed unscaled linear HDR radiance
        // (`exposure = 1.0`, NOT legacy SDR `1 / peak`) and exact raw cooked `SkyLight` (NOT
        // `calibrate_outdoor_gi_hemisphere` SDR inflation) into `UberPostProcess`
        // (`Tonemapper_Customizable`, `Range = 14.0`, `Scale = 1.0..1.5`; `basepass_fog_sky_spec.md` §1.4,
        // `ink_lut_hud_spec.md` §2.4).
        if self.hdr_post_process()
            && let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
        {
            eff_lighting.exposure = 1.0;
            eff_lighting.sky_upper = raw_u;
            eff_lighting.sky_lower = raw_l;
        }
        let pass_mode = self.debug_pass_mode;
        let run_dshadow = pass_mode != DebugPassMode::NoDShadowNoFogNoPost;
        let run_world_edge = self.ink_outlines() && pass_mode == DebugPassMode::Final;
        let run_fog = matches!(
            pass_mode,
            DebugPassMode::Final | DebugPassMode::NoOutline | DebugPassMode::NoPost
        );
        let run_uber_post = self.hdr_post_process()
            && matches!(pass_mode, DebugPassMode::Final | DebugPassMode::NoOutline);
        let shadow_strength = if run_dshadow { raw_shadow_strength } else { 0.0 };
        let cam_orient = extract_camera_orientation(view_proj, eye);
        let cam_fwd = cam_orient.map_or([1.0, 0.0, 0.0], |c| c.forward);
        let cam_fwd_f32 = [cam_fwd[0] as f32, cam_fwd[1] as f32, cam_fwd[2] as f32];
        let sun_peak = eff_lighting
            .sun[0]
            .max(eff_lighting.sun[1])
            .max(eff_lighting.sun[2]);
        let has_terrain_shadow_casters = self
            .terrain
            .as_ref()
            .is_some_and(|t| t.shadow_caster_mesh_count() > 0);
        let has_bsp_shadow_casters = self
            .bsp
            .as_ref()
            .is_some_and(|b| b.shadow_caster_batch_count() > 0);
        let has_shadow_casters =
            hooks.shadow_casters.is_some() || has_terrain_shadow_casters || has_bsp_shadow_casters;
        let shadow_vp_opt = if shadow_strength > 0.0
            && sun_peak.is_finite()
            && sun_peak > 1e-4
            && (self.instances.is_some() || has_shadow_casters)
            && size.0 > 0
            && size.1 > 0
        {
            compute_directional_shadow_vp(
                eff_lighting.sun_direction,
                eye,
                cam_fwd,
                self.shadow_map_dim,
            )
        } else {
            None
        };
        let shadow_active = shadow_vp_opt.is_some();
        let shadow_vp = shadow_vp_opt.unwrap_or(Mat4::IDENTITY);
        let shadow_params = [
            shadow_strength,
            shadow_bias,
            1.0 / (self.shadow_map_dim as f32),
            if shadow_active { 1.0 } else { 0.0 },
        ];
        // Resize the directional shadow depth map lazily when `set_integrated_gpu_profile`
        // switches between 1024x1024 (IntegratedGpu) and 2048x2048 (DiscreteGpu).
        if self._shadow_depth_texture.width() != self.shadow_map_dim {
            let shadow_depth_texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("directional shadow depth"),
                size: wgpu::Extent3d {
                    width: self.shadow_map_dim,
                    height: self.shadow_map_dim,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let shadow_depth_view = shadow_depth_texture.create_view(&Default::default());
            self.globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &self.shared_resources.globals_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.globals.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.lights_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&shadow_depth_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(
                            &self.shared_resources.shadow_sampler,
                        ),
                    },
                ],
            });
            self._shadow_depth_texture = shadow_depth_texture;
            self.shadow_depth_view = shadow_depth_view;
            self.cached_encode_bgs = None;
            self.terrain_shadow_bound = false;
            self.last_shadow_globals_bytes = None;
            self.last_terrain_shadow_bytes = None;
            if let Some(bsp) = &mut self.bsp {
                bsp.set_directional_shadow_map(
                    device,
                    &self.shadow_depth_view,
                    &self.shared_resources.shadow_sampler,
                );
            }
            if !shadow_active {
                let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear resized directional shadow depth"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
            }
        }
        let has_dynamic_shadow_casters = hooks.shadow_casters.is_some();
        let mut shadow_mat_bytes = [0u8; 64];
        let mut need_shadow_pass = false;
        if shadow_active {
            let mut pos = 0usize;
            for col in &shadow_vp.cols {
                for &v in col {
                    shadow_mat_bytes[pos..pos + 4].copy_from_slice(&v.to_le_bytes());
                    pos += 4;
                }
            }
            let shadow_vp_unchanged = self
                .last_shadow_globals_bytes
                .as_ref()
                .is_some_and(|prev| shadow_mat_bytes_approx_eq(prev, &shadow_mat_bytes));
            need_shadow_pass = has_dynamic_shadow_casters || !shadow_vp_unchanged;
            if need_shadow_pass {
                queue.write_buffer(&self.shadow_globals, 0, &shadow_mat_bytes);
            }
        } else {
            self.last_shadow_globals_bytes = None;
        }
        let has_active_fog = run_fog
            && (eff_lighting.fog.max_opacity > 0.0
                || eff_lighting
                    .fog
                    .secondary
                    .is_some_and(|l2| l2.max_opacity > 0.0));
        let inv_vp_opt = invert_mat4_f64(view_proj);
        let use_fullscreen_fog = has_active_fog && inv_vp_opt.is_some();
        let opaque_inline_fog = has_active_fog && !use_fullscreen_fog;
        let has_borealis_effective = self.has_borealis_mesh
            && self.live_overrides.aurora_intensity.is_none()
            && self.aurora_sky_override.is_none();
        let next_globals_bytes = globals_bytes_full(
            view_proj,
            eye,
            cam_fwd_f32,
            &eff_lighting,
            sky_tod,
            &shadow_vp,
            shadow_params,
            sky_tint_rgb,
            opaque_inline_fog,
            run_fog,
            has_borealis_effective,
        );
        if self.last_globals_bytes.as_ref() != Some(&next_globals_bytes) {
            queue.write_buffer(&self.globals, 0, &next_globals_bytes);
            self.last_globals_bytes = Some(next_globals_bytes);
        }
        // Auto-bind real BL2 `FTerrainVertexFactory` SM3 shaders onto an attached `TerrainRenderer`
        // once on first active SM3 frame when not explicitly bound via `bind_terrain_sm3`.
        if self.sm3_shaders_enabled
            && !self.terrain_sm3_bound
            && self.terrain.as_ref().is_some_and(|t| t.mesh_count() > 0)
            && self.sm3_library.is_some()
        {
            let _ = self.bind_terrain_sm3(device, queue, None, |_, _| None);
        }
        let (raw_u, raw_l) = eff_lighting
            .fog
            .raw_sky
            .unwrap_or((eff_lighting.sky_upper, eff_lighting.sky_lower));
        let lm_tint = eff_lighting
            .fog
            .lightmap_tint
            .unwrap_or([1.0, 1.0, 1.0]);
        let tod_spec = eff_lighting.fog.tod_specular_tint.unwrap_or(lm_tint);
        let sdf = eff_lighting.fog.sdf_shadow_params;
        let sm3_frame = Sm3FrameUniforms {
            view_proj: *view_proj,
            inv_view_proj: inv_vp_opt.unwrap_or(Mat4::IDENTITY),
            viewport_size: [size.0, size.1],
            near_plane: crate::camera::NEAR,
            camera_pos: eye,
            sun_dir: eff_lighting.sun_direction,
            sun_color: eff_lighting.sun,
            sky_upper: eff_lighting.sky_upper,
            sky_lower: eff_lighting.sky_lower,
            raw_sky_upper: raw_u,
            raw_sky_lower: raw_l,
            lightmap_tint: lm_tint,
            tod_specular_tint: tod_spec,
            sdf_shadow_params: sdf,
            rim_color: eff_lighting.rim_color().unwrap_or([0.0, 0.0, 0.0]),
            exposure: eff_lighting.exposure,
            time_sec: sanitize_world_time_sec(eff_lighting.fog.sky_time_sec),
            receive_dynamic_shadows: shadow_active && inv_vp_opt.is_some(),
            sky_time_of_day_override: sky_tod,
            sky_brightness_override: eff_lighting.fog.sky_brightness_override,
            cloud_brightness_override: eff_lighting.fog.sky_cloud_brightness_override,
            cloud_cap_opacity_override: eff_lighting.fog.sky_cloud_cap_opacity_override,
            sun_spot_brightness_override: eff_lighting
                .fog
                .sky_sun_spot_brightness_override
                .filter(|v| v.is_finite() && *v > 0.0),
            enable_aurora_override: eff_lighting.fog.enable_aurora_override,
            sky_horizon_color_multiplier_override: eff_lighting
                .fog
                .sky_horizon_color_multiplier_override,
        };
        self.last_sm3_frame_uniforms = Some(sm3_frame);
        let sm3_frame_opt = if self.sm3_shaders_enabled
            && (self.sm3_runtime.is_some()
                || self
                    .terrain
                    .as_ref()
                    .is_some_and(TerrainRenderer::sm3_shaders_enabled))
        {
            Some(sm3_frame)
        } else {
            None
        };
        // Terrain and BSP render unfogged into HDR SceneColor so pre-fog EdgeApply inks them
        // cleanly and fullscreen HeightFog Pass 4 applies identical exact BL2 fog across all passes.
        let mut unfogged_lighting = eff_lighting.with_fog(FogParams::disabled());
        if let Some((raw_u, raw_l)) = eff_lighting.fog.raw_sky
            && self.hdr_post_process()
        {
            unfogged_lighting.sky_upper = raw_u;
            unfogged_lighting.sky_lower = raw_l;
        }
        if let Some(terrain) = &mut self.terrain
            && terrain.mesh_count() > 0
        {
            if !self.terrain_shadow_bound {
                terrain.set_directional_shadow_map(
                    device,
                    &self.shadow_depth_view,
                    &self.shared_resources.shadow_sampler,
                );
                self.terrain_shadow_bound = true;
            }
            let mut t_sh_bytes = [0u8; 80];
            let mut t_pos = 0usize;
            for col in &shadow_vp.cols {
                for &v in col {
                    t_sh_bytes[t_pos..t_pos + 4].copy_from_slice(&v.to_le_bytes());
                    t_pos += 4;
                }
            }
            for &v in &shadow_params {
                t_sh_bytes[t_pos..t_pos + 4].copy_from_slice(&v.to_le_bytes());
                t_pos += 4;
            }
            if self.last_terrain_shadow_bytes.as_ref() != Some(&t_sh_bytes) {
                terrain.update_directional_shadow(queue, &shadow_vp, shadow_params);
                if shadow_active {
                    // Keep terrain shadow-caster light-space VP in lockstep with Pass 0
                    // (`UNVERIFIED` host directional shadow bias/cull tuning).
                    terrain.set_shadow_caster_view_proj(queue, &shadow_vp);
                }
                self.last_terrain_shadow_bytes = Some(t_sh_bytes);
            }
            let twilight = if eff_lighting.fog.sky_twilight_weight.is_finite() {
                eff_lighting.fog.sky_twilight_weight.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let light = unfogged_lighting.to_terrain_uniform();
            let terrain_u_key = (*view_proj, eye, light, twilight);
            if self.last_terrain_uniform_key.as_ref() != Some(&terrain_u_key) {
                terrain.set_twilight_weight(twilight);
                let cam = TerrainCameraUniform {
                    view_proj: *view_proj,
                    camera_pos: eye,
                };
                let _ = terrain.update_uniforms_with_twilight(queue, &cam, &light, twilight);
                self.last_terrain_uniform_key = Some(terrain_u_key);
            }
            if let Some(ref sm3_frame) = sm3_frame_opt
                && self
                    .last_uploaded_terrain_sm3_frame
                    .as_ref()
                    .is_none_or(|prev| !sm3_frame_bits_eq(prev, sm3_frame))
            {
                terrain.update_sm3_uniforms(queue, sm3_frame);
                self.last_uploaded_terrain_sm3_frame = Some(*sm3_frame);
            }
        }
        if let Some(bsp) = &mut self.bsp
            && bsp.batch_count() > 0
        {
            if !bsp.has_directional_shadow_map() {
                bsp.set_directional_shadow_map(
                    device,
                    &self.shadow_depth_view,
                    &self.shared_resources.shadow_sampler,
                );
            }
            // Synchronize both Pass-2 BSP directional shadow receiver uniforms and Pass-0 BSP
            // shadow-caster `light_view_proj` in lockstep (`UNVERIFIED` host shadow tuning).
            bsp.update_directional_shadow(queue, &shadow_vp, shadow_params);
            let cam = BspCameraUniform::new(*view_proj, eye);
            let light = unfogged_lighting.to_bsp_uniform();
            let _ = bsp.write_uniforms(&cam, &light);
        }
        if size.0 == 0 || size.1 == 0 {
            self.pending_vm_depth = None;
            self.last_depth_prepass_draws = 0;
            self.last_visible_draws = 0;
            self.last_culled_draws = 0;
            self.last_visible_blended = 0;
            self.last_culled_blended = 0;
            self.last_state_binds = StateBindStats::default();
            return;
        }
        let frustum = Frustum::from_view_proj(view_proj);
        self.sync_dynamic_lights_for_frame(queue, &frustum, view_proj, eye);
        self.sync_aurora_palette_uniform(queue, &eff_lighting);
        // Scale down detail culling threshold when strongly zoomed in (ADS sniper scopes, focal > 2.0)
        // so scoped-in distant detail meshes stay crisp (**UNVERIFIED** host heuristic).
        let effective_detail_tan = match cam_orient {
            Some(cam) if cam.focal > 2.0 => (f64::from(self.detail_cull_tan_threshold) * (2.0 / cam.focal)) as f32,
            _ => self.detail_cull_tan_threshold,
        };
        let detail_min_dist = self.detail_cull_min_dist_uu;
        let (scene_color_view, depth) = self.postprocess.begin_scene(device, size.0, size.1);
        let targets_gen = self.postprocess.targets_generation();
        if self
            .cached_encode_bgs
            .as_ref()
            .is_none_or(|c| c.targets_gen != targets_gen)
        {
            let light_attenuation_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen-space light attenuation (cached)"),
                layout: &self.shared_resources.light_attenuation_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.shadow_depth_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(
                            &self.shared_resources.shadow_sampler,
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.light_attenuation_uniform.as_entire_binding(),
                    },
                ],
            });
            let edge_apply_world_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("world edge apply (cached)"),
                layout: &self.shared_resources.edge_apply_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.edge_apply_world_uniform.as_entire_binding(),
                    },
                ],
            });
            let height_fog_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fullscreen height fog (cached)"),
                layout: &self.shared_resources.height_fog_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.height_fog_uniform.as_entire_binding(),
                    },
                ],
            });
            let scene_copy_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene color/depth copy (cached)"),
                layout: &self.shared_resources.scene_copy_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&scene_color_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.scene_copy_uniform.as_entire_binding(),
                    },
                ],
            });
            self.cached_encode_bgs = Some(CachedEncodeBindGroups {
                targets_gen,
                light_attenuation_bg,
                edge_apply_world_bg,
                height_fog_bg,
                scene_copy_bg,
            });
            self.encode_bind_group_rebuilds = self.encode_bind_group_rebuilds.saturating_add(1);
        }
        let mut visible_draws = 0usize;
        let mut culled_draws = 0usize;
        let mut visible_blended = 0usize;
        let mut culled_blended = 0usize;
        let mut state_binds = StateBindStats::default();

        // Pass 0: Real-time 2048x2048 directional sun shadow map pass (opaque + masked casters
        // inside the texel-snapped orthographic shadow frustum; skips sky & blended geometry).
        // Uses pre-sorted `shadow_opaque_batches` (by mesh) and `shadow_masked_batches` (by
        // material, mesh) to minimize redundant GPU buffer/bind-group switches, then invokes any
        // caller-supplied `shadow_casters` callback (e.g. real-time skinned character shadows),
        // any attached `TerrainRenderer` shadow-caster meshes, and any attached `BspRenderer`
        // shadow-caster batches in the same depth pass with zero extra render-pass clear/load
        // overhead (`UNVERIFIED` host shadow bias/cull tuning).
        if shadow_active
            && (self.instances.is_some()
                || hooks.shadow_casters.is_some()
                || has_terrain_shadow_casters
                || has_bsp_shadow_casters)
        {
            if need_shadow_pass {
                let shadow_frustum = Frustum::from_view_proj(&shadow_vp);
                self.shadow_opaque_scratch.clear();
                self.shadow_masked_scratch.clear();
                if self.instances.is_some() {
                    for &i in &self.shadow_opaque_batches {
                        let b = &self.batches[i];
                        if let Some((min, max)) = b.bounds
                            && !shadow_frustum.intersects_prevalidated_aabb(min, max)
                        {
                            continue;
                        }
                        self.shadow_opaque_scratch.push(i);
                    }
                    for &i in &self.shadow_masked_batches {
                        let b = &self.batches[i];
                        if let Some((min, max)) = b.bounds
                            && !shadow_frustum.intersects_prevalidated_aabb(min, max)
                        {
                            continue;
                        }
                        self.shadow_masked_scratch.push(i);
                    }
                }
                let mut spass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("directional_shadow_pass"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow_depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                spass.set_bind_group(0, &self.shadow_globals_group, &[]);
                if let Some(instances) = &self.instances {
                    spass.set_vertex_buffer(1, instances.slice(..));
                    if !self.shadow_opaque_scratch.is_empty() {
                        spass.set_pipeline(&self.shared_resources.shadow_opaque_pipeline);
                        let mut bound_mesh: Option<u32> = None;
                        for &batch_idx in &self.shadow_opaque_scratch {
                            let b = &self.batches[batch_idx];
                            let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                                continue;
                            };
                            if bound_mesh != Some(b.key.mesh) {
                                let vslice = self.vertex_arenas[mesh.vertices.arena]
                                    .slice(mesh.vertices.range.clone());
                                let islice = self.index_arenas[mesh.indices.arena]
                                    .slice(mesh.indices.range.clone());
                                spass.set_vertex_buffer(0, vslice);
                                spass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                                bound_mesh = Some(b.key.mesh);
                            }
                            let base = b.base_instance;
                            let first = b.first_index;
                            spass.draw_indexed(
                                first..first + b.index_count,
                                0,
                                base..base + b.instances,
                            );
                        }
                    }
                    if !self.shadow_masked_scratch.is_empty() {
                        spass.set_pipeline(&self.shared_resources.shadow_masked_pipeline);
                        let mut bound_mat: Option<Option<u32>> = None;
                        let mut bound_mesh: Option<u32> = None;
                        for &batch_idx in &self.shadow_masked_scratch {
                            let b = &self.batches[batch_idx];
                            let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                                continue;
                            };
                            let resolved_mat = b.resolved_material;
                            if bound_mat != Some(resolved_mat) {
                                let group = resolved_mat
                                    .and_then(|m| self.material_groups.get(m as usize))
                                    .unwrap_or(&self.default_group);
                                spass.set_bind_group(1, group, &[]);
                                bound_mat = Some(resolved_mat);
                            }
                            if bound_mesh != Some(b.key.mesh) {
                                let vslice = self.vertex_arenas[mesh.vertices.arena]
                                    .slice(mesh.vertices.range.clone());
                                let islice = self.index_arenas[mesh.indices.arena]
                                    .slice(mesh.indices.range.clone());
                                spass.set_vertex_buffer(0, vslice);
                                spass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                                bound_mesh = Some(b.key.mesh);
                            }
                            let base = b.base_instance;
                            let first = b.first_index;
                            spass.draw_indexed(
                                first..first + b.index_count,
                                0,
                                base..base + b.instances,
                            );
                        }
                    }
                }
                if let Some(shadow_casters) = hooks.shadow_casters.as_deref_mut() {
                    shadow_casters(&mut spass, &shadow_vp);
                }
                if let Some(terrain) = &self.terrain
                    && terrain.shadow_caster_mesh_count() > 0
                {
                    let _ = terrain
                        .draw_shadow_pass_with_frustum(&mut spass, Some(&shadow_frustum));
                }
                if let Some(bsp) = &self.bsp
                    && bsp.shadow_caster_batch_count() > 0
                {
                    let _ = bsp.draw_shadow_pass_with_frustum(&mut spass, Some(&shadow_frustum));
                }
                self.last_shadow_globals_bytes = if has_dynamic_shadow_casters {
                    None
                } else {
                    Some(shadow_mat_bytes)
                };
            } else if let Some(bsp) = &self.bsp
                && bsp.shadow_caster_batch_count() > 0
            {
                // Static shadow map reused cleanly without re-rendering Pass 0; BSP casters
                // remain valid inside the active shadow depth map.
                bsp.set_last_shadow_pass_drawn(true);
            }
        }

        // Run frustum and tiny-detail culling ONCE per frame across pre-partitioned, state-sorted
        // pass lists into reusable scratch buffers and a generation-stamped visibility table so
        // Pass 1 (depth pre-pass), Pass 2 (BasePass + AdditiveSun + SM3 dynamic lights), and Pass 5
        // (blended) share exact visibility with zero heap allocation and zero per-frame sorting.
        self.visible_frame_gen = self.visible_frame_gen.wrapping_add(1) & VIS_GEN_MASK;
        if self.visible_frame_gen == 0 {
            for mark in &mut self.batch_visible_mark {
                *mark &= BATCH_OPAQUE_BASIC_FLAG;
            }
            self.visible_frame_gen = 1;
        }
        let vis_gen = self.visible_frame_gen;
        self.sky_visible_scratch.clear();
        self.opaque_visible_scratch.clear();
        self.masked_visible_scratch.clear();
        self.blended_scratch.clear();
        if self.instances.is_some() {
            let decals_on = self.decals_enabled;
            for &i in &self.sky_batches {
                let b = &self.batches[i];
                if !decals_on && b.is_decal {
                    continue;
                }
                self.sky_visible_scratch.push(i);
                self.batch_visible_mark[i] =
                    (self.batch_visible_mark[i] & BATCH_OPAQUE_BASIC_FLAG) | vis_gen;
                visible_draws += 1;
            }
            for &i in &self.opaque_batches {
                let b = &self.batches[i];
                if !decals_on && b.is_decal {
                    continue;
                }
                if let Some((min, max)) = b.bounds
                    && !frustum.intersects_prevalidated_aabb(min, max)
                {
                    culled_draws += 1;
                    continue;
                }
                if let Some((center, radius)) = b.bounding_sphere
                    && should_cull_tiny_detail_sphere(
                        center,
                        radius,
                        eye,
                        detail_min_dist,
                        effective_detail_tan,
                    )
                {
                    culled_draws += 1;
                    continue;
                }
                self.opaque_visible_scratch.push(i);
                self.batch_visible_mark[i] =
                    (self.batch_visible_mark[i] & BATCH_OPAQUE_BASIC_FLAG) | vis_gen;
                visible_draws += 1;
            }
            for &i in &self.masked_batches {
                let b = &self.batches[i];
                if !decals_on && b.is_decal {
                    continue;
                }
                if let Some((min, max)) = b.bounds
                    && !frustum.intersects_prevalidated_aabb(min, max)
                {
                    culled_draws += 1;
                    continue;
                }
                if let Some((center, radius)) = b.bounding_sphere
                    && should_cull_tiny_detail_sphere(
                        center,
                        radius,
                        eye,
                        detail_min_dist,
                        effective_detail_tan,
                    )
                {
                    culled_draws += 1;
                    continue;
                }
                self.masked_visible_scratch.push(i);
                self.batch_visible_mark[i] =
                    (self.batch_visible_mark[i] & BATCH_OPAQUE_BASIC_FLAG) | vis_gen;
                visible_draws += 1;
            }
            let sm3_active_rt = if self.sm3_shaders_enabled {
                self.sm3_runtime.as_ref()
            } else {
                None
            };
            for &i in &self.blended_batches {
                let b = &self.batches[i];
                if !decals_on && b.is_decal {
                    continue;
                }
                if b.pass == Pass::Translucent
                    && b.resolved_material.is_none()
                    && sm3_active_rt.is_none_or(|sm3| sm3.basepass(i).is_none())
                {
                    continue;
                }
                if let Some((min, max)) = b.bounds
                    && !frustum.intersects_prevalidated_aabb(min, max)
                {
                    culled_blended += b.origins.len();
                    continue;
                }
                if let Some((center, radius)) = b.bounding_sphere
                    && should_cull_tiny_detail_sphere(
                        center,
                        radius,
                        eye,
                        detail_min_dist,
                        effective_detail_tan,
                    )
                {
                    culled_blended += b.origins.len();
                    continue;
                }
                let mut any_inst_visible = false;
                for (k, origin) in b.origins.iter().enumerate() {
                    if let Some((min, max)) = b.instance_bounds.get(k).copied().flatten()
                        && !frustum.intersects_aabb(min, max)
                    {
                        culled_blended += 1;
                        continue;
                    }
                    if let Some((center, radius)) = b.instance_spheres.get(k).copied().flatten()
                        && should_cull_tiny_detail_sphere(
                            center,
                            radius,
                            eye,
                            detail_min_dist,
                            effective_detail_tan,
                        )
                    {
                        culled_blended += 1;
                        continue;
                    }
                    self.blended_scratch
                        .push((i, u32::try_from(k).unwrap_or(u32::MAX), *origin));
                    any_inst_visible = true;
                }
                if any_inst_visible {
                    self.batch_visible_mark[i] =
                        (self.batch_visible_mark[i] & BATCH_OPAQUE_BASIC_FLAG) | vis_gen;
                }
            }
        }
        // Pack SM3 pixel-shader uniforms AFTER frustum culling so culled and static/unchanged
        // batches do zero CPU constant packing (`UNVERIFIED` host hot-path optimization).
        if let Some(ref sm3_frame) = sm3_frame_opt
            && let Some(sm3) = &mut self.sm3_runtime
        {
            let vis_marks = &self.batch_visible_mark;
            sm3.update_uniforms_visible(queue, sm3_frame, |batch_idx| {
                vis_marks
                    .get(batch_idx)
                    .is_some_and(|&m| (m & VIS_GEN_MASK) == vis_gen)
            });
            self.last_uploaded_sm3_frame = Some(*sm3_frame);
        }

        // Pass 1: Vertex-only reverse-Z depth pre-pass for all visible opaque batches and terrain
        // (zero fragment shading, zero material/lighting binds) in pre-sorted `(two_sided,
        // mirrored, mesh, section)` order so Pass 1.5 `LightAttenuation` resolves CSM shadows on
        // both static meshes and terrain, and Pass 2 rejects occluded pixels with minimal vertex/
        // index buffer switches.
        let mut depth_prepass_draws = 0usize;
        let has_opaque_prepass =
            self.instances.is_some() && !self.opaque_visible_scratch.is_empty();
        let has_terrain_prepass = self.terrain.as_ref().is_some_and(|t| t.mesh_count() > 0);
        let ran_depth_prepass = if has_opaque_prepass || has_terrain_prepass {
            let mut prepass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth_prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if let Some(instances) = &self.instances
                && !self.opaque_visible_scratch.is_empty()
            {
                prepass.set_bind_group(0, &self.globals_group, &[]);
                prepass.set_vertex_buffer(1, instances.slice(..));
                let mut bound_pipeline: Option<(bool, bool)> = None;
                let mut bound_mesh: Option<u32> = None;
                for &batch_idx in &self.depth_prepass_batches {
                    if (self.batch_visible_mark[batch_idx] & VIS_GEN_MASK) != vis_gen {
                        continue;
                    }
                    let b = &self.batches[batch_idx];
                    let (Some(mesh), Some(pipeline)) = (
                        self.meshes.get(b.key.mesh as usize),
                        self.depth_prepass_pipelines
                            .get(&(b.key.two_sided, b.key.mirrored)),
                    ) else {
                        continue;
                    };
                    let pkey = (b.key.two_sided, b.key.mirrored);
                    if bound_pipeline != Some(pkey) {
                        prepass.set_pipeline(pipeline);
                        bound_pipeline = Some(pkey);
                    }
                    if bound_mesh != Some(b.key.mesh) {
                        let vslice = self.vertex_arenas[mesh.vertices.arena]
                            .slice(mesh.vertices.range.clone());
                        let islice = self.index_arenas[mesh.indices.arena]
                            .slice(mesh.indices.range.clone());
                        prepass.set_vertex_buffer(0, vslice);
                        prepass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                        bound_mesh = Some(b.key.mesh);
                    }
                    let base = b.base_instance;
                    let first = b.first_index;
                    prepass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                    depth_prepass_draws += 1;
                }
            }
            if let Some(terrain) = &self.terrain
                && terrain.mesh_count() > 0
            {
                terrain.draw_depth_prepass(&mut prepass);
            }
            true
        } else {
            false
        };

        // Pass 1.5: Screen-space directional CSM `LightAttenuationTexture` resolve pass for
        // live SM3 material shaders (`TBasePassPixelShaderFDirectionalLightLightMapPolicy` &
        // `TLightPixelShaderFDirectionalLightPolicy`; **UNVERIFIED** against live `Borderlands2.exe`).
        // Reconstructs world position from the depth pre-pass and resolves 3x3 PCF directional
        // shadows into a viewport-sized `Rgba8Unorm` target bound as `LightAttenuationTexture`.
        let scene_size = self.postprocess.scene_size().unwrap_or(size);
        let any_sm3_needs_la = self.sm3_runtime.is_some()
            || self
                .terrain
                .as_ref()
                .is_some_and(TerrainRenderer::sm3_shaders_enabled);
        if self.sm3_shaders_enabled
            && any_sm3_needs_la
            && scene_size.0 > 0
            && scene_size.1 > 0
        {
            let needs_alloc = self
                .light_attenuation_target
                .as_ref()
                .is_none_or(|t| t.size != scene_size);
            if needs_alloc {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("sm3 light attenuation"),
                    size: wgpu::Extent3d {
                        width: scene_size.0,
                        height: scene_size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                let err = crate::executor::block_on(scope.pop());
                if let Some(e) = err {
                    eprintln!("render: light_attenuation texture validation error: {e}");
                    if let Some(sm3) = self.sm3_runtime.as_mut() {
                        let views = Sm3ViewportViews {
                            light_attenuation: &self.shared_resources.white_linear,
                            scene_color: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.grey, |t| &t.color_view),
                            scene_depth: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
                        };
                        let _ = sm3.rebind_viewport_targets(
                            device,
                            &views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        );
                    }
                    if let Some(terrain) = self.terrain.as_mut() {
                        let _ = terrain.rebind_sm3_light_attenuation(
                            device,
                            &self.shared_resources.white_linear,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        );
                    }
                    self.light_attenuation_target = None;
                } else {
                    let rebound_static = self.sm3_runtime.as_mut().is_none_or(|sm3| {
                        let views = Sm3ViewportViews {
                            light_attenuation: &view,
                            scene_color: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.grey, |t| &t.color_view),
                            scene_depth: self
                                .scene_copy_targets
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
                        };
                        sm3.rebind_viewport_targets(
                            device,
                            &views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        )
                    });
                    let rebound_terrain = self.terrain.as_mut().is_none_or(|terrain| {
                        terrain.rebind_sm3_light_attenuation(
                            device,
                            &view,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        )
                    });
                    if rebound_static && rebound_terrain {
                        self.light_attenuation_target = Some(LightAttenuationTarget {
                            size: scene_size,
                            _texture: tex,
                            view,
                        });
                    } else {
                        if let Some(sm3) = self.sm3_runtime.as_mut() {
                            let views = Sm3ViewportViews {
                                light_attenuation: &self.shared_resources.white_linear,
                                scene_color: self
                                    .scene_copy_targets
                                    .as_ref()
                                    .map_or(&self.shared_resources.grey, |t| &t.color_view),
                                scene_depth: self
                                    .scene_copy_targets
                                    .as_ref()
                                    .map_or(&self.shared_resources.white_linear, |t| &t.depth_view),
                            };
                            let _ = sm3.rebind_viewport_targets(
                                device,
                                &views,
                                &self.shared_resources.sampler,
                                &self.shared_resources.clamp_sampler,
                            );
                        }
                        if let Some(terrain) = self.terrain.as_mut() {
                            let _ = terrain.rebind_sm3_light_attenuation(
                                device,
                                &self.shared_resources.white_linear,
                                &self.shared_resources.sampler,
                                &self.shared_resources.clamp_sampler,
                            );
                        }
                        self.light_attenuation_target = None;
                    }
                }
            }

            if let Some(target) = self.light_attenuation_target.as_ref() {
                let mut resolved = false;
                if ran_depth_prepass
                    && shadow_active
                    && let Some(inv_vp) = inv_vp_opt
                    && let Some(cached) = self.cached_encode_bgs.as_ref()
                {
                    let la_bytes = light_attenuation_uniform_bytes(
                        &inv_vp,
                        &shadow_vp,
                        eye,
                        eff_lighting.sun_direction,
                        scene_size,
                        shadow_params,
                    );
                    if self.last_light_atten_bytes.as_ref() != Some(&la_bytes) {
                        queue.write_buffer(&self.light_attenuation_uniform, 0, &la_bytes);
                        self.last_light_atten_bytes = Some(la_bytes);
                    }
                    let mut lapass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("light_attenuation_pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &target.view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        ..Default::default()
                    });
                    lapass.set_pipeline(&self.shared_resources.light_attenuation_pipeline);
                    lapass.set_bind_group(0, &cached.light_attenuation_bg, &[]);
                    lapass.draw(0..3, 0..1);
                    resolved = true;
                }
                if !resolved {
                    let _clear_la = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("light_attenuation_clear"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &target.view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        ..Default::default()
                    });
                }
            }
        }

        // Snapshot active dynamic light spheres (aligned with discrete GPU
        // `DISCRETE_GPU_MAX_DYNAMIC_LIGHTS = 64` while strictly respecting the active iGPU/default
        // `cache.max_dynamic_lights` budget) and lazily cache the 4 additive dynamic-light
        // pipelines BEFORE beginning Pass 2 so SM3-rendered opaque/masked batches receive dynamic
        // point & spot lights with tight AABB culling, zero mutex locks, and zero pipeline clones
        // (`UNVERIFIED`).
        self.sm3_light_spheres_scratch.clear();
        let active_dyn_lights = self.dynamic_light_count.load(Ordering::Relaxed);
        let run_sm3_dyn_lights = if self.sm3_shaders_enabled
            && self.sm3_runtime.is_some()
            && active_dyn_lights > 0
            && self.instances.is_some()
            && !self.sm3_dl_batches.is_empty()
        {
            let cache = self.light_cache.get_mut().unwrap_or_else(|e| e.into_inner());
            let sm3_light_cap = effective_sm3_batch_light_cap(cache.max_dynamic_lights);
            for &idx in cache.visible_indices.iter().take(sm3_light_cap) {
                if let Some(l) = cache.cached_lights.get(idx)
                    && l.is_valid()
                {
                    self.sm3_light_spheres_scratch.push((l.position, l.radius));
                }
            }
            if !self.sm3_light_spheres_scratch.is_empty() {
                if self.sm3_dyn_light_pipelines_cache.is_none() {
                    self.sm3_dyn_light_pipelines_cache = Some([
                        self.shared_resources
                            .get_sm3_dynamic_lights_pipeline(false, false),
                        self.shared_resources
                            .get_sm3_dynamic_lights_pipeline(false, true),
                        self.shared_resources
                            .get_sm3_dynamic_lights_pipeline(true, false),
                        self.shared_resources
                            .get_sm3_dynamic_lights_pipeline(true, true),
                    ]);
                }
                true
            } else {
                false
            }
        } else {
            false
        };

        // Pass 2: Main HDR colour pass, loading the pre-filled reverse-Z depth buffer when the
        // opaque depth pre-pass ran.
        {
            let basic_pipelines = snapshot_opaque_basic_pipelines(&self.shared_resources);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: if ran_depth_prepass {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(0.0)
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            let draw = |pass: &mut wgpu::RenderPass<'_>,
                        bound: &mut Bound,
                        b: &GpuBatch,
                        use_basic: bool,
                        range: std::ops::Range<u32>| {
                let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                    return;
                };
                let (pipeline, is_basic_used) = if use_basic
                    && let Some(p) = basic_pipelines
                        .as_ref()
                        .and_then(|m| m.get(&(b.pass, b.key.two_sided, b.key.mirrored)))
                {
                    (p, true)
                } else if let Some(p) = self
                    .pipelines
                    .get(&(b.pass, b.key.two_sided, b.key.mirrored))
                {
                    (p, false)
                } else {
                    return;
                };
                let pipeline_key = (b.pass, b.key.two_sided, b.key.mirrored, is_basic_used);
                if bound.pipeline != Some(pipeline_key) {
                    pass.set_pipeline(pipeline);
                    bound.pipeline = Some(pipeline_key);
                    bound.stats.pipeline_binds += 1;
                }
                let resolved_material = b.resolved_material;
                if bound.material != Some(resolved_material) {
                    let group = resolved_material
                        .and_then(|m| self.material_groups.get(m as usize))
                        .unwrap_or(&self.default_group);
                    pass.set_bind_group(1, group, &[]);
                    bound.material = Some(resolved_material);
                    bound.stats.material_binds += 1;
                }
                let resolved_lighting = b.resolved_lighting;
                if bound.lighting != Some(resolved_lighting) {
                    let light_group = resolved_lighting
                        .and_then(|gid| self.lighting_groups.get(gid as usize))
                        .unwrap_or(&self.default_lighting);
                    pass.set_bind_group(2, light_group, &[]);
                    bound.lighting = Some(resolved_lighting);
                    bound.stats.lighting_binds += 1;
                }
                let resolved_vertex_light = b.resolved_vertex_light;
                if bound.vertex_light != Some(resolved_vertex_light) {
                    match resolved_vertex_light
                        .and_then(|l| self.vertex_lights.get(l as usize))
                        .and_then(Option::as_ref)
                    {
                        Some(slice) => {
                            let vl = self.vertex_light_arenas[slice.arena].slice(slice.range.clone());
                            pass.set_vertex_buffer(2, vl);
                        }
                        None => {
                            pass.set_vertex_buffer(2, self.zero_light.slice(..));
                        }
                    }
                    bound.vertex_light = Some(resolved_vertex_light);
                    bound.stats.vertex_light_binds += 1;
                }
                if bound.mesh != Some(b.key.mesh) {
                    let vslice = self.vertex_arenas[mesh.vertices.arena].slice(mesh.vertices.range.clone());
                    let islice = self.index_arenas[mesh.indices.arena].slice(mesh.indices.range.clone());
                    pass.set_vertex_buffer(0, vslice);
                    pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                    bound.mesh = Some(b.key.mesh);
                    bound.stats.mesh_binds += 1;
                }
                let base = b.base_instance;
                let first = b.first_index;
                pass.draw_indexed(
                    first..first + b.index_count,
                    0,
                    base + range.start..base + range.end,
                );
            };
            if let Some(instances) = &self.instances {
                pass.set_bind_group(0, &self.globals_group, &[]);
                // The instance buffer is bound once and each batch addressed by its first instance; pipelines,
                // bind groups, and vertex/index buffers are only bound when they change from the previous
                // visible draw (batches are sorted by pass, pipeline state, material, lighting, and mesh).
                pass.set_vertex_buffer(1, instances.slice(..));
                let mut bound = Bound::default();
                let sm3_active = if self.sm3_shaders_enabled {
                    self.sm3_runtime.as_ref()
                } else {
                    None
                };
                let mut in_sm3_mode = false;
                let mut draw_batch =
                    |pass: &mut wgpu::RenderPass<'_>, bound: &mut Bound, batch_idx: usize| {
                        let b = &self.batches[batch_idx];
                        if let Some(sm3) = sm3_active
                            && let Some(sm3_draw) = sm3.basepass(batch_idx)
                        {
                            let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                                return;
                            };
                            let base = b.base_instance;
                            if !in_sm3_mode {
                                pass.set_bind_group(2, &self.globals_group, &[]);
                                bound.pipeline = None;
                                bound.sm3_pipeline = None;
                                bound.sm3_uniform_ptr = None;
                                bound.sm3_sampler_ptr = None;
                                bound.material = None;
                                bound.lighting = None;
                                in_sm3_mode = true;
                            }
                            let pipe_ptr = Arc::as_ptr(&sm3_draw.pipeline) as usize;
                            if bound.sm3_pipeline != Some(pipe_ptr) {
                                pass.set_pipeline(&sm3_draw.pipeline.pipeline);
                                bound.sm3_pipeline = Some(pipe_ptr);
                                bound.stats.pipeline_binds += 1;
                            }
                            let uni_ptr = (&sm3_draw.uniform_group as *const wgpu::BindGroup) as usize;
                            let smp_ptr = (&sm3_draw.sampler_group as *const wgpu::BindGroup) as usize;
                            let mut rebound_mat = false;
                            if bound.sm3_uniform_ptr != Some(uni_ptr) {
                                pass.set_bind_group(0, &sm3_draw.uniform_group, &[]);
                                bound.sm3_uniform_ptr = Some(uni_ptr);
                                rebound_mat = true;
                            }
                            if bound.sm3_sampler_ptr != Some(smp_ptr) {
                                pass.set_bind_group(1, &sm3_draw.sampler_group, &[]);
                                bound.sm3_sampler_ptr = Some(smp_ptr);
                                rebound_mat = true;
                            }
                            if rebound_mat {
                                bound.stats.material_binds += 1;
                            }
                            let resolved_vertex_light = b.resolved_vertex_light;
                            if bound.vertex_light != Some(resolved_vertex_light) {
                                match resolved_vertex_light
                                    .and_then(|l| self.vertex_lights.get(l as usize))
                                    .and_then(Option::as_ref)
                                {
                                    Some(slice) => {
                                        let vl = self.vertex_light_arenas[slice.arena]
                                            .slice(slice.range.clone());
                                        pass.set_vertex_buffer(2, vl);
                                    }
                                    None => {
                                        pass.set_vertex_buffer(2, self.zero_light.slice(..));
                                    }
                                }
                                bound.vertex_light = Some(resolved_vertex_light);
                                bound.stats.vertex_light_binds += 1;
                            }
                            if bound.mesh != Some(b.key.mesh) {
                                let vslice = self.vertex_arenas[mesh.vertices.arena]
                                    .slice(mesh.vertices.range.clone());
                                let islice = self.index_arenas[mesh.indices.arena]
                                    .slice(mesh.indices.range.clone());
                                pass.set_vertex_buffer(0, vslice);
                                pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                                bound.mesh = Some(b.key.mesh);
                                bound.stats.mesh_binds += 1;
                            }
                            let first = b.first_index;
                            pass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                        } else {
                            if in_sm3_mode {
                                pass.set_bind_group(0, &self.globals_group, &[]);
                                bound.pipeline = None;
                                bound.sm3_pipeline = None;
                                bound.sm3_uniform_ptr = None;
                                bound.sm3_sampler_ptr = None;
                                bound.material = None;
                                bound.lighting = None;
                                in_sm3_mode = false;
                            }
                            let use_basic =
                                (self.batch_visible_mark[batch_idx] & BATCH_OPAQUE_BASIC_FLAG) != 0;
                            draw(pass, bound, b, use_basic, 0..b.instances);
                        }
                    };
                for &batch_idx in &self.sky_visible_scratch {
                    draw_batch(&mut pass, &mut bound, batch_idx);
                }
                for &batch_idx in &self.opaque_visible_scratch {
                    draw_batch(&mut pass, &mut bound, batch_idx);
                }
                for &batch_idx in &self.masked_visible_scratch {
                    draw_batch(&mut pass, &mut bound, batch_idx);
                }
                // Decoupled SM3 AdditiveSun pass in pre-sorted `(sun_pipeline, vertex_light, mesh)`
                // order (depth CompareFunction::Equal, BlendState::ADDITIVE), eliminating BasePass
                // <-> AdditiveSun pipeline ping-pong and deduplicating SM3 `set_pipeline` calls
                // (`UNVERIFIED` host hot-path optimization).
                if sun_peak.is_finite()
                    && sun_peak > 1e-4
                    && let Some(sm3) = sm3_active
                    && !self.sm3_sun_batches.is_empty()
                {
                    for &batch_idx in &self.sm3_sun_batches {
                        if (self.batch_visible_mark[batch_idx] & VIS_GEN_MASK) != vis_gen {
                            continue;
                        }
                        let Some(sun_draw) = sm3.additive_sun(batch_idx) else {
                            continue;
                        };
                        let b = &self.batches[batch_idx];
                        let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                            continue;
                        };
                        let base = b.base_instance;
                        if !in_sm3_mode {
                            pass.set_bind_group(2, &self.globals_group, &[]);
                            bound.pipeline = None;
                            bound.sm3_pipeline = None;
                            bound.sm3_uniform_ptr = None;
                            bound.sm3_sampler_ptr = None;
                            bound.material = None;
                            bound.lighting = None;
                            in_sm3_mode = true;
                        }
                        let pipe_ptr = Arc::as_ptr(&sun_draw.pipeline) as usize;
                        if bound.sm3_pipeline != Some(pipe_ptr) {
                            pass.set_pipeline(&sun_draw.pipeline.pipeline);
                            bound.sm3_pipeline = Some(pipe_ptr);
                            bound.stats.pipeline_binds += 1;
                        }
                        let uni_ptr = (&sun_draw.uniform_group as *const wgpu::BindGroup) as usize;
                        let smp_ptr = (&sun_draw.sampler_group as *const wgpu::BindGroup) as usize;
                        let mut rebound_mat = false;
                        if bound.sm3_uniform_ptr != Some(uni_ptr) {
                            pass.set_bind_group(0, &sun_draw.uniform_group, &[]);
                            bound.sm3_uniform_ptr = Some(uni_ptr);
                            rebound_mat = true;
                        }
                        if bound.sm3_sampler_ptr != Some(smp_ptr) {
                            pass.set_bind_group(1, &sun_draw.sampler_group, &[]);
                            bound.sm3_sampler_ptr = Some(smp_ptr);
                            rebound_mat = true;
                        }
                        if rebound_mat {
                            bound.stats.material_binds += 1;
                        }
                        let resolved_vertex_light = b.resolved_vertex_light;
                        if bound.vertex_light != Some(resolved_vertex_light) {
                            match resolved_vertex_light
                                .and_then(|l| self.vertex_lights.get(l as usize))
                                .and_then(Option::as_ref)
                            {
                                Some(slice) => {
                                    let vl = self.vertex_light_arenas[slice.arena]
                                        .slice(slice.range.clone());
                                    pass.set_vertex_buffer(2, vl);
                                }
                                None => {
                                    pass.set_vertex_buffer(2, self.zero_light.slice(..));
                                }
                            }
                            bound.vertex_light = Some(resolved_vertex_light);
                            bound.stats.vertex_light_binds += 1;
                        }
                        if bound.mesh != Some(b.key.mesh) {
                            let vslice = self.vertex_arenas[mesh.vertices.arena]
                                .slice(mesh.vertices.range.clone());
                            let islice = self.index_arenas[mesh.indices.arena]
                                .slice(mesh.indices.range.clone());
                            pass.set_vertex_buffer(0, vslice);
                            pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                            bound.mesh = Some(b.key.mesh);
                            bound.stats.mesh_binds += 1;
                        }
                        let first = b.first_index;
                        pass.draw_indexed(first..first + b.index_count, 0, base..base + b.instances);
                    }
                }
                // Bounded additive point & spot lights composited onto HDR SceneColor for every
                // SM3-rendered opaque/masked batch whose AABB intersects an active dynamic light.
                if run_sm3_dyn_lights
                    && let Some(dl_pipes) = self.sm3_dyn_light_pipelines_cache.as_ref()
                {
                    let mut dl_globals_bound = false;
                    let mut dl_pipe_idx: Option<usize> = None;
                    let mut dl_mat: Option<Option<u32>> = None;
                    let mut dl_mesh: Option<u32> = None;
                    for &batch_idx in &self.sm3_dl_batches {
                        if (self.batch_visible_mark[batch_idx] & VIS_GEN_MASK) != vis_gen {
                            continue;
                        }
                        let b = &self.batches[batch_idx];
                        if let Some((min, max)) = b.bounds
                            && !self
                                .sm3_light_spheres_scratch
                                .iter()
                                .any(|&(c, r)| aabb_intersects_sphere(min, max, c, r))
                        {
                            continue;
                        }
                        let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                            continue;
                        };
                        let base = b.base_instance;
                        if !dl_globals_bound {
                            pass.set_bind_group(0, &self.globals_group, &[]);
                            pass.set_bind_group(2, &self.default_lighting, &[]);
                            pass.set_vertex_buffer(2, self.zero_light.slice(..));
                            dl_globals_bound = true;
                        }
                        let pidx =
                            (usize::from(b.key.two_sided) << 1) | usize::from(b.key.mirrored);
                        if dl_pipe_idx != Some(pidx) {
                            pass.set_pipeline(&dl_pipes[pidx]);
                            dl_pipe_idx = Some(pidx);
                        }
                        let resolved_mat = b.resolved_material;
                        if dl_mat != Some(resolved_mat) {
                            let group = resolved_mat
                                .and_then(|m| self.material_groups.get(m as usize))
                                .unwrap_or(&self.default_group);
                            pass.set_bind_group(1, group, &[]);
                            dl_mat = Some(resolved_mat);
                        }
                        if dl_mesh != Some(b.key.mesh) {
                            let vslice = self.vertex_arenas[mesh.vertices.arena]
                                .slice(mesh.vertices.range.clone());
                            let islice = self.index_arenas[mesh.indices.arena]
                                .slice(mesh.indices.range.clone());
                            pass.set_vertex_buffer(0, vslice);
                            pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                            dl_mesh = Some(b.key.mesh);
                        }
                        let first = b.first_index;
                        pass.draw_indexed(
                            first..first + b.index_count,
                            0,
                            base..base + b.instances,
                        );
                    }
                }
                state_binds.pipeline_binds += bound.stats.pipeline_binds;
                state_binds.material_binds += bound.stats.material_binds;
                state_binds.lighting_binds += bound.stats.lighting_binds;
                state_binds.vertex_light_binds += bound.stats.vertex_light_binds;
                state_binds.mesh_binds += bound.stats.mesh_binds;
            }
            // Opaque terrain and BSP geometry share the reverse-Z depth buffer, camera, lighting, and distance fog.
            if let Some(terrain) = &self.terrain {
                terrain.draw_prepared(&mut pass);
            }
            if let Some(bsp) = &self.bsp {
                bsp.draw_bound(&mut pass);
            }
            // The world objects drawn by the caller (encode_with) — opaque pawns & world actors.
            if let Some(world_opaque) = hooks.world_opaque.as_deref_mut() {
                world_opaque(&mut pass);
            }
        }

        // Sort visible blended draws back-to-front and stably partition `Modulate` decals before
        // `Translucent`/`Additive` sheets (`BorealisMesh`, glass, fogsheets) so wall decals run
        // before world comic ink & `HeightFog`, while translucent/additive sheets run strictly AFTER
        // both world ink and `HeightFog`.
        let modulate_count = if !self.blended_scratch.is_empty() && self.instances.is_some() {
            crate::draw::back_to_front_into(
                &self.blended_scratch,
                eye,
                &mut self.blended_sort_scratch,
            );
            partition_blended_draws_modulate_first(&mut self.blended_sort_scratch, |batch_idx| {
                self.batches
                    .get(batch_idx)
                    .is_some_and(|b| b.pass == Pass::Modulate)
            })
        } else {
            self.blended_sort_scratch.clear();
            0
        };
        let total_blended_sorted = self.blended_sort_scratch.len();

        // Pass 3a: `Modulate` decals (wall grime, stains, graffiti) drawn back-to-front onto the
        // opaque scene BEFORE world depth-edge comic ink and BEFORE `HeightFog`.
        if modulate_count > 0 {
            self.encode_blended_subpass(
                encoder,
                "scene_blended_modulate",
                &scene_color_view,
                &depth,
                0..modulate_count,
                &mut visible_blended,
                &mut state_binds,
            );
        }

        // Pass 3b: Pre-fog world `EdgeDetectionPostProcessEffect_0` (applied AFTER opaque +
        // `Modulate` decals and STRICTLY BEFORE `HeightFog` and `Translucent`/`Additive` sheets).
        // Confirmed on `ORACLE-LIVE-3` `ref_01_final.png` vs `ref_01_nooutline.png`: near
        // foreground silhouettes (`z < fog_start`) remain pure `#000000` (`p10 = 0.0`), while
        // distant glacier cliffs (`z > fog_start`) naturally receive `HeightFog` inscatter
        // (`[95, 111, 137]`, `p10 = 94.0`) instead of stamping harsh black bars over fogged ridges.
        let world_ink_strength = self.postprocess.config().ink_strength;
        if run_world_edge
            && world_ink_strength.is_finite()
            && world_ink_strength > 0.0
            && let Some(cached) = self.cached_encode_bgs.as_ref()
        {
            let edge_fog_dissolve = [0.0, 0.0, 0.0];
            let edge_bytes = edge_apply_uniform_bytes_ex(
                scene_size.0,
                scene_size.1,
                crate::camera::NEAR,
                false,
                world_ink_strength,
                edge_fog_dissolve,
                false,
            );
            if self.last_edge_world_bytes.as_ref() != Some(&edge_bytes) {
                queue.write_buffer(&self.edge_apply_world_uniform, 0, &edge_bytes);
                self.last_edge_world_bytes = Some(edge_bytes);
            }
            let mut epass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pre_fog_edge_apply"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            epass.set_pipeline(&self.shared_resources.edge_apply_pipeline);
            epass.set_bind_group(0, &cached.edge_apply_world_bg, &[]);
            epass.draw(0..3, 0..1);
        }

        // Pass 4: Exact BL2 fullscreen `HeightFog` pass (disjoint slabs, sharp ceiling, view-space
        // SceneDepth, ExtinctionDistance -> T=0, 1/ln(2) inscattering) composited AFTER
        // `pre_fog_edge_apply` and BEFORE `SceneColorCopy` / `Translucent` / `BorealisMesh` /
        // `UberPostProcess`, so distant comic outlines fade naturally into atmospheric fog.
        if use_fullscreen_fog
            && let Some(inv_vp) = inv_vp_opt
            && let Some(cached) = self.cached_encode_bgs.as_ref()
        {
            let fog_bytes = height_fog_uniform_bytes(
                &inv_vp,
                eye,
                cam_fwd_f32,
                scene_size,
                crate::camera::NEAR,
                &eff_lighting,
            );
            if self.last_height_fog_bytes.as_ref() != Some(&fog_bytes) {
                queue.write_buffer(&self.height_fog_uniform, 0, &fog_bytes);
                self.last_height_fog_bytes = Some(fog_bytes);
            }
            let mut fpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fullscreen_height_fog"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            fpass.set_pipeline(&self.shared_resources.height_fog_pipeline);
            fpass.set_bind_group(0, &cached.height_fog_bg, &[]);
            fpass.draw(0..3, 0..1);
        }

        // Pass 5: Opaque `SceneColorCopy` & `SceneDepthCopy` resolve pass executed before
        // Pass 6 (`scene_blended_translucent`) ONLY when at least one **visible** blended batch
        // in `blended_sort_scratch[modulate_count..total_blended_sorted]` actually samples
        // `SceneColorTexture` or `SceneDepthTexture` (refraction, shields, ice, water, soft
        // fogsheets; **UNVERIFIED** against live `Borderlands2.exe`).
        let any_visible_uses_scene_copy = self.sm3_shaders_enabled
            && modulate_count < total_blended_sorted
            && scene_size.0 > 0
            && scene_size.1 > 0
            && self.sm3_runtime.as_ref().is_some_and(|sm3| {
                sm3.scene_copy_binding_count() > 0
                    && self.blended_sort_scratch[modulate_count..total_blended_sorted]
                        .iter()
                        .any(|&(_, batch_idx, _)| sm3.batch_uses_scene_copy(batch_idx))
            });
        if any_visible_uses_scene_copy {
            let needs_copy_alloc = self
                .scene_copy_targets
                .as_ref()
                .is_none_or(|t| t.size != scene_size);
            if needs_copy_alloc {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let make_copy_tex = |label: &'static str| {
                    let tex = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: scene_size.0,
                            height: scene_size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: SCENE_HDR_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    });
                    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                    (tex, view)
                };
                let (color_tex, color_view) = make_copy_tex("sm3 scene color copy");
                let (depth_tex, depth_view) = make_copy_tex("sm3 scene depth copy");
                let err = crate::executor::block_on(scope.pop());
                if let Some(e) = err {
                    eprintln!("render: scene_copy texture validation error: {e}");
                    if let Some(sm3) = self.sm3_runtime.as_mut() {
                        let fallback_views = Sm3ViewportViews {
                            light_attenuation: self
                                .light_attenuation_target
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.view),
                            scene_color: &self.shared_resources.grey,
                            scene_depth: &self.shared_resources.white_linear,
                        };
                        let _ = sm3.rebind_viewport_targets(
                            device,
                            &fallback_views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        );
                    }
                    self.scene_copy_targets = None;
                } else {
                    let rebound = self.sm3_runtime.as_mut().is_none_or(|sm3| {
                        let views = Sm3ViewportViews {
                            light_attenuation: self
                                .light_attenuation_target
                                .as_ref()
                                .map_or(&self.shared_resources.white_linear, |t| &t.view),
                            scene_color: &color_view,
                            scene_depth: &depth_view,
                        };
                        sm3.rebind_viewport_targets(
                            device,
                            &views,
                            &self.shared_resources.sampler,
                            &self.shared_resources.clamp_sampler,
                        )
                    });
                    if rebound {
                        self.scene_copy_targets = Some(SceneCopyTargets {
                            size: scene_size,
                            _color_texture: color_tex,
                            color_view,
                            _depth_texture: depth_tex,
                            depth_view,
                        });
                    } else {
                        if let Some(sm3) = self.sm3_runtime.as_mut() {
                            let fallback_views = Sm3ViewportViews {
                                light_attenuation: self
                                    .light_attenuation_target
                                    .as_ref()
                                    .map_or(&self.shared_resources.white_linear, |t| &t.view),
                                scene_color: &self.shared_resources.grey,
                                scene_depth: &self.shared_resources.white_linear,
                            };
                            let _ = sm3.rebind_viewport_targets(
                                device,
                                &fallback_views,
                                &self.shared_resources.sampler,
                                &self.shared_resources.clamp_sampler,
                            );
                        }
                        self.scene_copy_targets = None;
                    }
                }
            }

            if let Some(copy_targets) = self.scene_copy_targets.as_ref()
                && let Some(cached) = self.cached_encode_bgs.as_ref()
            {
                let copy_bytes = scene_copy_uniform_bytes(crate::camera::NEAR, scene_size);
                if self.last_scene_copy_bytes.as_ref() != Some(&copy_bytes) {
                    queue.write_buffer(&self.scene_copy_uniform, 0, &copy_bytes);
                    self.last_scene_copy_bytes = Some(copy_bytes);
                }
                let mut cpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene_color_depth_copy_pass"),
                    color_attachments: &[
                        Some(wgpu::RenderPassColorAttachment {
                            view: &copy_targets.color_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                        Some(wgpu::RenderPassColorAttachment {
                            view: &copy_targets.depth_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                    ],
                    depth_stencil_attachment: None,
                    ..Default::default()
                });
                cpass.set_pipeline(&self.shared_resources.scene_copy_pipeline);
                cpass.set_bind_group(0, &cached.scene_copy_bg, &[]);
                cpass.draw(0..3, 0..1);
            }
        }

        // Pass 6: `Translucent` and `Additive` sheets (glass, fogsheets, water, `BorealisMesh`
        // aurora) drawn back-to-front depth-tested against opaque depth AFTER `post_fog_edge_apply`
        // so depth-edge cel-shading ink does not darken on top of translucent/aurora sheets
        // (**UNVERIFIED** against running `Borderlands2.exe`).
        if modulate_count < total_blended_sorted {
            self.encode_blended_subpass(
                encoder,
                "scene_blended_translucent",
                &scene_color_view,
                &depth,
                modulate_count..total_blended_sorted,
                &mut visible_blended,
                &mut state_binds,
            );
        }

        self.last_depth_prepass_draws = depth_prepass_draws;
        self.last_visible_draws = visible_draws;
        self.last_culled_draws = culled_draws;
        self.last_visible_blended = visible_blended;
        self.last_culled_blended = culled_blended;
        self.last_state_binds = state_binds;

        // Pass 7: Post-fog & post-ink translucent VFX / rarity loot beam / camera-lens splat pass.
        // Executes AFTER Pass 3 (`fullscreen_height_fog`), Pass 5a (`scene_blended_modulate`),
        // Pass 5b (`post_fog_edge_apply`), and Pass 6 (`scene_blended_translucent`) targeting the
        // HDR scene color attachment (`Load`/`Store`) with **read-only** reverse-Z scene depth
        // testing (`depth_ops: None`) so near VFX & loot beams still occlude cleanly behind opaque
        // geometry while staying immune to background-depth height fog attenuation and `#000000`
        // Sobel comic ink outlines (**UNVERIFIED** against live `Borderlands2.exe` pass ordering).
        if let Some(post_ink_translucent) = hooks.post_ink_translucent.as_deref_mut() {
            let mut tpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post_ink_translucent"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scene_color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            post_ink_translucent(&mut tpass);
        }

        let returned_vm_depth = hooks
            .viewmodel_pass
            .as_deref_mut()
            .and_then(|vm| vm(encoder, &scene_color_view));
        let fallback_vm_depth = self.pending_vm_depth.take();
        let vm_depth = returned_vm_depth.or(fallback_vm_depth);
        if vm_depth.is_none() {
            self.cached_vm_edge_bg = None;
        }
        if run_world_edge
            && world_ink_strength > 0.0
            && let Some(ref vmd) = vm_depth
        {
            let fg_bytes = edge_apply_uniform_bytes(
                scene_size.0,
                scene_size.1,
                crate::ink::WILLOW_FOREGROUND_INK_NEAR_UU,
                true,
                world_ink_strength,
            );
            queue.write_buffer(&self.edge_apply_fg_uniform, 0, &fg_bytes);
            if self
                .cached_vm_edge_bg
                .as_ref()
                .is_none_or(|c| c.vm_depth_view != *vmd)
            {
                let fg_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("foreground edge apply (cached)"),
                    layout: &self.shared_resources.edge_apply_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(vmd),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.edge_apply_fg_uniform.as_entire_binding(),
                        },
                    ],
                });
                self.cached_vm_edge_bg = Some(CachedVmEdgeBindGroup {
                    vm_depth_view: vmd.clone(),
                    bind_group: fg_bg,
                });
            }
            if let Some(cached_vm) = self.cached_vm_edge_bg.as_ref() {
                let mut fgpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("foreground_edge_apply"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &scene_color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    ..Default::default()
                });
                fgpass.set_pipeline(&self.shared_resources.edge_apply_pipeline);
                fgpass.set_bind_group(0, &cached_vm.bind_group, &[]);
                fgpass.draw(0..3, 0..1);
            }
        }

        // World comic ink now runs post-fog via `post_fog_edge_apply` (or inside `PostProcessPass`
        // when `edge_apply_pipeline` is bypassed); keep `ink_applied_pre_fog = false` and prevent
        // duplicate ink in `fs_resolve` while honoring `DebugPassMode`.
        let prev_ink = self.postprocess.config().ink_strength;
        let prev_hdr = self.postprocess.config().hdr_enabled;
        let prev_pre_fog = self.postprocess.ink_applied_pre_fog();
        self.postprocess.set_ink_applied_pre_fog(false);
        self.postprocess.config_mut().ink_strength = 0.0;
        self.postprocess.config_mut().hdr_enabled = run_uber_post;
        self.postprocess.encode_resolve_with_backdrop_and_vm_depth(
            device,
            queue,
            encoder,
            target,
            size,
            view_proj,
            crate::camera::NEAR,
            backdrop,
            vm_depth.as_ref(),
        );
        self.postprocess.set_ink_applied_pre_fog(prev_pre_fog);
        self.postprocess.config_mut().ink_strength = prev_ink;
        self.postprocess.config_mut().hdr_enabled = prev_hdr;
    }

    /// Encodes one blended static-mesh sub-pass (`scene_blended_modulate` or
    /// `scene_blended_translucent`) over `self.blended_sort_scratch[draw_range]` using `Load`/`Store`
    /// on both HDR scene color and reverse-Z depth (**UNVERIFIED** against running `Borderlands2.exe`).
    #[allow(clippy::too_many_arguments)]
    fn encode_blended_subpass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        label: &'static str,
        scene_color_view: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        draw_range: std::ops::Range<usize>,
        visible_blended: &mut usize,
        state_binds: &mut StateBindStats,
    ) {
        let Some(instances) = self.instances.as_ref() else {
            return;
        };
        let Some(draws) = self.blended_sort_scratch.get(draw_range) else {
            return;
        };
        if draws.is_empty() {
            return;
        }
        let mut bpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: scene_color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        bpass.set_bind_group(0, &self.globals_group, &[]);
        bpass.set_vertex_buffer(1, instances.slice(..));
        let mut bound = Bound::default();
        let sm3_active = if self.sm3_shaders_enabled {
            self.sm3_runtime.as_ref()
        } else {
            None
        };
        let mut in_sm3_mode = false;
        let mut draw_idx = 0usize;
        while draw_idx < draws.len() {
            let (_, i, k_start) = draws[draw_idx];
            // Coalesce strictly contiguous ascending instance indices belonging to the same batch
            // so back-to-front draw order stays exact while cutting redundant per-instance draws.
            let mut run_end = k_start.saturating_add(1);
            let mut next_idx = draw_idx + 1;
            while next_idx < draws.len() {
                let (_, ni, nk) = draws[next_idx];
                if ni == i && nk == run_end {
                    run_end = run_end.saturating_add(1);
                    next_idx += 1;
                } else {
                    break;
                }
            }
            let run_len = next_idx - draw_idx;
            draw_idx = next_idx;
            if let Some(b) = self.batches.get(i) {
                if let Some(sm3) = sm3_active
                    && let Some(sm3_draw) = sm3.basepass(i)
                {
                    let Some(mesh) = self.meshes.get(b.key.mesh as usize) else {
                        continue;
                    };
                    if !in_sm3_mode {
                        bpass.set_bind_group(2, &self.globals_group, &[]);
                        bound.pipeline = None;
                        bound.sm3_pipeline = None;
                        bound.sm3_uniform_ptr = None;
                        bound.sm3_sampler_ptr = None;
                        bound.material = None;
                        bound.lighting = None;
                        in_sm3_mode = true;
                    }
                    let pipe_ptr = Arc::as_ptr(&sm3_draw.pipeline) as usize;
                    if bound.sm3_pipeline != Some(pipe_ptr) {
                        bpass.set_pipeline(&sm3_draw.pipeline.pipeline);
                        bound.sm3_pipeline = Some(pipe_ptr);
                        bound.stats.pipeline_binds += 1;
                    }
                    let uni_ptr = (&sm3_draw.uniform_group as *const wgpu::BindGroup) as usize;
                    let smp_ptr = (&sm3_draw.sampler_group as *const wgpu::BindGroup) as usize;
                    let mut rebound_mat = false;
                    if bound.sm3_uniform_ptr != Some(uni_ptr) {
                        bpass.set_bind_group(0, &sm3_draw.uniform_group, &[]);
                        bound.sm3_uniform_ptr = Some(uni_ptr);
                        rebound_mat = true;
                    }
                    if bound.sm3_sampler_ptr != Some(smp_ptr) {
                        bpass.set_bind_group(1, &sm3_draw.sampler_group, &[]);
                        bound.sm3_sampler_ptr = Some(smp_ptr);
                        rebound_mat = true;
                    }
                    if rebound_mat {
                        bound.stats.material_binds += 1;
                    }
                    let resolved_vertex_light = b.resolved_vertex_light;
                    if bound.vertex_light != Some(resolved_vertex_light) {
                        match resolved_vertex_light
                            .and_then(|l| self.vertex_lights.get(l as usize))
                            .and_then(Option::as_ref)
                        {
                            Some(slice) => {
                                let vl = self.vertex_light_arenas[slice.arena]
                                    .slice(slice.range.clone());
                                bpass.set_vertex_buffer(2, vl);
                            }
                            None => {
                                bpass.set_vertex_buffer(2, self.zero_light.slice(..));
                            }
                        }
                        bound.vertex_light = Some(resolved_vertex_light);
                        bound.stats.vertex_light_binds += 1;
                    }
                    if bound.mesh != Some(b.key.mesh) {
                        let vslice = self.vertex_arenas[mesh.vertices.arena]
                            .slice(mesh.vertices.range.clone());
                        let islice = self.index_arenas[mesh.indices.arena]
                            .slice(mesh.indices.range.clone());
                        bpass.set_vertex_buffer(0, vslice);
                        bpass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                        bound.mesh = Some(b.key.mesh);
                        bound.stats.mesh_binds += 1;
                    }
                    let base = b.base_instance;
                    let first = b.first_index;
                    bpass.draw_indexed(
                        first..first + b.index_count,
                        0,
                        base + k_start..base + run_end,
                    );
                    *visible_blended += run_len;
                    continue;
                }
                if b.pass == Pass::Translucent && b.resolved_material.is_none() {
                    continue;
                }
                if in_sm3_mode {
                    bpass.set_bind_group(0, &self.globals_group, &[]);
                    bound.pipeline = None;
                    bound.sm3_pipeline = None;
                    bound.sm3_uniform_ptr = None;
                    bound.sm3_sampler_ptr = None;
                    bound.material = None;
                    bound.lighting = None;
                    in_sm3_mode = false;
                }
                let (Some(mesh), Some(pipeline)) = (
                    self.meshes.get(b.key.mesh as usize),
                    self.pipelines
                        .get(&(b.pass, b.key.two_sided, b.key.mirrored)),
                ) else {
                    continue;
                };
                let pipeline_key = (b.pass, b.key.two_sided, b.key.mirrored, false);
                if bound.pipeline != Some(pipeline_key) {
                    bpass.set_pipeline(pipeline);
                    bound.pipeline = Some(pipeline_key);
                    bound.stats.pipeline_binds += 1;
                }
                let resolved_material = b.resolved_material;
                if bound.material != Some(resolved_material) {
                    let group = resolved_material
                        .and_then(|m| self.material_groups.get(m as usize))
                        .unwrap_or(&self.default_group);
                    bpass.set_bind_group(1, group, &[]);
                    bound.material = Some(resolved_material);
                    bound.stats.material_binds += 1;
                }
                let resolved_lighting = b.resolved_lighting;
                if bound.lighting != Some(resolved_lighting) {
                    let light_group = resolved_lighting
                        .and_then(|gid| self.lighting_groups.get(gid as usize))
                        .unwrap_or(&self.default_lighting);
                    bpass.set_bind_group(2, light_group, &[]);
                    bound.lighting = Some(resolved_lighting);
                    bound.stats.lighting_binds += 1;
                }
                let resolved_vertex_light = b.resolved_vertex_light;
                if bound.vertex_light != Some(resolved_vertex_light) {
                    match resolved_vertex_light
                        .and_then(|l| self.vertex_lights.get(l as usize))
                        .and_then(Option::as_ref)
                    {
                        Some(slice) => {
                            let vl =
                                self.vertex_light_arenas[slice.arena].slice(slice.range.clone());
                            bpass.set_vertex_buffer(2, vl);
                        }
                        None => {
                            bpass.set_vertex_buffer(2, self.zero_light.slice(..));
                        }
                    }
                    bound.vertex_light = Some(resolved_vertex_light);
                    bound.stats.vertex_light_binds += 1;
                }
                if bound.mesh != Some(b.key.mesh) {
                    let vslice = self.vertex_arenas[mesh.vertices.arena]
                        .slice(mesh.vertices.range.clone());
                    let islice = self.index_arenas[mesh.indices.arena]
                        .slice(mesh.indices.range.clone());
                    bpass.set_vertex_buffer(0, vslice);
                    bpass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                    bound.mesh = Some(b.key.mesh);
                    bound.stats.mesh_binds += 1;
                }
                let base = b.base_instance;
                let first = b.first_index;
                bpass.draw_indexed(
                    first..first + b.index_count,
                    0,
                    base + k_start..base + run_end,
                );
                *visible_blended += run_len;
            }
        }
        state_binds.pipeline_binds += bound.stats.pipeline_binds;
        state_binds.material_binds += bound.stats.material_binds;
        state_binds.lighting_binds += bound.stats.lighting_binds;
        state_binds.vertex_light_binds += bound.stats.vertex_light_binds;
        state_binds.mesh_binds += bound.stats.mesh_binds;
    }

    /// Draws one frame into a texture of its own and reads it back: `width` x `height` RGBA bytes, rows top first.
    pub fn capture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
    ) -> Result<Vec<u8>, String> {
        let (width, height) = size;
        let bgra = capture_order(self.format)
            .ok_or_else(|| format!("no capture conversion for {:?}", self.format))?;
        let companion_fmt = crate::ui::non_srgb_companion_format(self.format);
        let capture_view_formats: &[wgpu::TextureFormat] = if companion_fmt != self.format {
            std::slice::from_ref(&companion_fmt)
        } else {
            &[]
        };
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: capture_view_formats,
        });
        let view = target.create_view(&Default::default());
        let row = u64::from(width) * 4;
        let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let padded = row.div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture readback"),
            size: padded * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("capture"),
        });
        self.encode(device, queue, &mut encoder, &view, size, view_proj, eye);
        encoder.copy_texture_to_buffer(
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
                    bytes_per_row: Some(u32::try_from(padded).map_err(|e| e.to_string())?),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        // wgpu wants a Send callback; a Mutex in an Arc carries the outcome back to this thread.
        let mapped = Arc::new(Mutex::new(None));
        let done = Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut slot) = done.lock() {
                *slot = Some(r);
            }
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        let outcome = mapped
            .lock()
            .map_err(|_| "the capture callback panicked")?
            .take();
        match outcome {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err("the capture buffer was not mapped".into()),
        }
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
        for y in 0..u64::from(height) {
            let start = (y * padded) as usize;
            for px in data[start..start + row as usize].chunks_exact(4) {
                if bgra {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                } else {
                    out.extend_from_slice(px);
                }
            }
        }
        drop(data);
        readback.unmap();
        Ok(out)
    }

    /// Renders the scene's sky and opaque/masked batches directly into an offscreen
    /// [`SCENE_HDR_FORMAT`] (`Rgba16Float`) target and reads back linear HDR `[r, g, b, a]`
    /// pixels (rows top-first) with zero post-process/sRGB quantization (**UNVERIFIED**).
    pub fn capture_hdr_rgba16f(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        view_proj: &Mat4,
        eye: [f32; 3],
    ) -> Result<Vec<[f32; 4]>, String> {
        let (width, height) = size;
        if width == 0 || height == 0 {
            return Ok(Vec::new());
        }
        let (eff_lighting, _, _, sky_tint_rgb) = self.effective_frame_lighting();
        let sky_tod = self
            .sky_time_of_day
            .or_else(|| eff_lighting.sky_time_of_day());
        let cam_fwd_f32 = extract_camera_orientation(view_proj, eye)
            .map(|c| [c.forward[0] as f32, c.forward[1] as f32, c.forward[2] as f32])
            .unwrap_or([1.0, 0.0, 0.0]);
        let shadow_params = [
            0.0_f32,
            DEFAULT_DIRECTIONAL_SHADOW_BIAS,
            1.0 / (self.shadow_map_dim.max(1) as f32),
            0.0_f32,
        ];
        let has_borealis_effective = self.has_borealis_mesh
            && self.live_overrides.aurora_intensity.is_none()
            && self.aurora_sky_override.is_none();
        let next_globals_bytes = globals_bytes_full(
            view_proj,
            eye,
            cam_fwd_f32,
            &eff_lighting,
            sky_tod,
            &Mat4::IDENTITY,
            shadow_params,
            sky_tint_rgb,
            false,
            false,
            has_borealis_effective,
        );
        if self.last_globals_bytes.as_ref() != Some(&next_globals_bytes) {
            queue.write_buffer(&self.globals, 0, &next_globals_bytes);
            self.last_globals_bytes = Some(next_globals_bytes);
        }
        self.sync_aurora_palette_uniform(queue, &eff_lighting);

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hdr capture rgba16f"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = target.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hdr capture depth"),
            size: wgpu::Extent3d {
                width,
                height,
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

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("hdr capture encoder"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hdr_capture_scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR),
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
            if let Some(instances) = &self.instances {
                pass.set_bind_group(0, &self.globals_group, &[]);
                pass.set_vertex_buffer(1, instances.slice(..));
                for &batch_idx in self
                    .sky_batches
                    .iter()
                    .chain(self.opaque_batches.iter())
                    .chain(self.masked_batches.iter())
                {
                    let Some(b) = self.batches.get(batch_idx) else {
                        continue;
                    };
                    let (Some(mesh), Some(pipeline)) = (
                        self.meshes.get(b.key.mesh as usize),
                        self.pipelines
                            .get(&(b.pass, b.key.two_sided, b.key.mirrored)),
                    ) else {
                        continue;
                    };
                    pass.set_pipeline(pipeline);
                    let mat_group = b
                        .resolved_material
                        .and_then(|m| self.material_groups.get(m as usize))
                        .unwrap_or(&self.default_group);
                    pass.set_bind_group(1, mat_group, &[]);
                    let light_group = b
                        .resolved_lighting
                        .and_then(|gid| self.lighting_groups.get(gid as usize))
                        .unwrap_or(&self.default_lighting);
                    pass.set_bind_group(2, light_group, &[]);
                    match b
                        .resolved_vertex_light
                        .and_then(|l| self.vertex_lights.get(l as usize))
                        .and_then(Option::as_ref)
                    {
                        Some(slice) => {
                            let vl = self.vertex_light_arenas[slice.arena]
                                .slice(slice.range.clone());
                            pass.set_vertex_buffer(2, vl);
                        }
                        None => {
                            pass.set_vertex_buffer(2, self.zero_light.slice(..));
                        }
                    }
                    let vslice = self.vertex_arenas[mesh.vertices.arena]
                        .slice(mesh.vertices.range.clone());
                    let islice = self.index_arenas[mesh.indices.arena]
                        .slice(mesh.indices.range.clone());
                    pass.set_vertex_buffer(0, vslice);
                    pass.set_index_buffer(islice, wgpu::IndexFormat::Uint32);
                    let base = b.base_instance;
                    let first = b.first_index;
                    pass.draw_indexed(
                        first..first + b.index_count,
                        0,
                        base..base + b.instances,
                    );
                }
            }
        }

        let row = u64::from(width) * 8; // Rgba16Float = 8 bytes/pixel
        let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let padded = row.div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hdr capture readback"),
            size: padded * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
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
                    bytes_per_row: Some(u32::try_from(padded).map_err(|e| e.to_string())?),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        let mapped = Arc::new(Mutex::new(None));
        let done = Arc::clone(&mapped);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            if let Ok(mut slot) = done.lock() {
                *slot = Some(r);
            }
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        let outcome = mapped
            .lock()
            .map_err(|_| "the hdr capture callback panicked")?
            .take();
        match outcome {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err("the hdr capture buffer was not mapped".into()),
        }
        let data = slice.get_mapped_range().map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity((width as usize) * (height as usize));
        for y in 0..u64::from(height) {
            let start = (y * padded) as usize;
            let row_slice = &data[start..start + row as usize];
            for px in row_slice.chunks_exact(8) {
                let r = f16_bits_to_f32(u16::from_le_bytes([px[0], px[1]]));
                let g = f16_bits_to_f32(u16::from_le_bytes([px[2], px[3]]));
                let b = f16_bits_to_f32(u16::from_le_bytes([px[4], px[5]]));
                let a = f16_bits_to_f32(u16::from_le_bytes([px[6], px[7]]));
                out.push([r, g, b, a]);
            }
        }
        drop(data);
        readback.unmap();
        Ok(out)
    }
}

/// Decodes an IEEE 754 binary16 (`Rgba16Float`) bit pattern into `f32` in pure safe Rust.
fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let mant = u32::from(bits & 0x03FF);
    if exp == 0 {
        if mant == 0 {
            return f32::from_bits(sign);
        }
        let mut m = mant;
        let mut e: i32 = -14;
        while (m & 0x0400) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0x03FF;
        let f32_exp = ((e + 127) as u32) << 23;
        return f32::from_bits(sign | f32_exp | (m << 13));
    }
    if exp == 0x1F {
        return f32::from_bits(sign | 0x7F80_0000 | (mant << 13));
    }
    let f32_exp = (exp + (127 - 15)) << 23;
    f32::from_bits(sign | f32_exp | (mant << 13))
}

/// Optional per-frame pass callbacks supplied to [`SceneRenderer::encode_with_hooks`]
/// (zero heap allocation; any omitted hook defaults to a no-op with zero GPU pass overhead).
pub struct ScenePassHooks<'a> {
    /// Pass 0 (`directional_shadow_pass`, `Depth32Float`, `Clear(1.0)`): optional external
    /// directional shadow casters (e.g. real-time skinned characters) drawn into the directional
    /// sun shadow map using the frame's directional shadow view-projection matrix (`&Mat4`).
    pub shadow_casters: Option<&'a mut dyn FnMut(&mut wgpu::RenderPass<'_>, &Mat4)>,
    /// Pass 2 (`scene`, HDR color + reverse-Z `Depth32Float` write): opaque world actors,
    /// pawns, props, containers, and opaque pickup static meshes that receive depth write,
    /// `HeightFog`, and world `EdgeApply` comic ink outlines.
    pub world_opaque: Option<&'a mut dyn FnMut(&mut wgpu::RenderPass<'_>)>,
    /// Pass 7 (`post_ink_translucent`, HDR color `Load`/`Store` + **read-only** reverse-Z
    /// `Depth32Float` testing): translucent VFX, additive Borderlands rarity loot beams, and
    /// camera-lens snow splats that execute AFTER Pass 3 (`fullscreen_height_fog`), Pass 5a
    /// (`scene_blended_modulate`), Pass 5b (`post_fog_edge_apply`), and Pass 6
    /// (`scene_blended_translucent`), so they occlude cleanly behind opaque geometry without
    /// background-depth fog attenuation or `#000000` Sobel comic ink lines.
    pub post_ink_translucent: Option<&'a mut dyn FnMut(&mut wgpu::RenderPass<'_>)>,
    /// Foreground HDR first-person viewmodel pass invoked after `post_ink_translucent` and before
    /// `foreground_edge_apply` + `PostProcessPass` resolve, returning an optional foreground
    /// reverse-Z `Depth32Float` view for viewmodel-isolated comic ink.
    pub viewmodel_pass: Option<
        &'a mut dyn FnMut(&mut wgpu::CommandEncoder, &wgpu::TextureView) -> Option<wgpu::TextureView>,
    >,
}

impl Default for ScenePassHooks<'_> {
    fn default() -> Self {
        Self {
            shadow_casters: None,
            world_opaque: None,
            post_ink_translucent: None,
            viewmodel_pass: None,
        }
    }
}

/// An RGBA texture with the given mip levels (largest first), sRGB for colour or linear for data.
pub(super) fn upload_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    levels: &[(u32, u32, &[u8])],
    srgb: bool,
) -> wgpu::Texture {
    let (width, height) = levels.first().map_or((1, 1), |l| (l.0, l.1));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("diffuse"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: u32::try_from(levels.len().max(1)).unwrap_or(1),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, (w, h, rgba)) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: u32::try_from(level).unwrap_or(0),
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(*h),
            },
            wgpu::Extent3d {
                width: *w,
                height: *h,
                depth_or_array_layers: 1,
            },
        );
    }
    texture
}

pub(super) fn wgpu_bc_format(format: CompressedFormat, srgb: bool) -> Option<wgpu::TextureFormat> {
    match (format, srgb) {
        (CompressedFormat::Bc1, true) => Some(wgpu::TextureFormat::Bc1RgbaUnormSrgb),
        (CompressedFormat::Bc1, false) => Some(wgpu::TextureFormat::Bc1RgbaUnorm),
        (CompressedFormat::Bc3, true) => Some(wgpu::TextureFormat::Bc3RgbaUnormSrgb),
        (CompressedFormat::Bc3, false) => Some(wgpu::TextureFormat::Bc3RgbaUnorm),
        _ => None,
    }
}

// ----------------------------------------------------------------------------------------------- the window hook

/// What a renderer plugged into the frame loop of [`crate::app`] does. The loop calls [`Drawer::attach`] once the
/// device exists, [`Drawer::encode`] for each frame instead of its clear, and passes window and mouse events on.
pub trait Drawer {
    /// The window's inner size in physical pixels, when the drawer wants one (a timing run at 1920 x 1080).
    fn window_size(&self) -> Option<(u32, u32)> {
        None
    }
    fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String>;
    fn window_event(&mut self, event: &winit::event::WindowEvent);
    /// The simulation's snapshot of this frame, before [`Drawer::encode`] (lane H4-PLAY: the play mode's view comes
    /// this way). The default ignores it.
    fn snapshot(&mut self, _snapshot: &crate::sim::Snapshot) {}
    /// Raw mouse motion in pixels (right and down positive).
    fn mouse_motion(&mut self, dx: f64, dy: f64);
    /// Encodes the frame into `target` of `size`, `dt` after the last one.
    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String>;
    /// After each presented frame.
    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String>;
}

/// What a [`SceneDrawer`] measured, shared with the caller through an `Rc`.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct DrawReport {
    /// From `attach` start to the end of the upload.
    pub upload_time: Duration,
    pub upload: UploadStats,
    pub draw_calls: usize,
    /// Blended instances, each drawn on its own in back-to-front order.
    pub blended_instances: usize,
    /// Uploaded terrain meshes and triangles (lane V4).
    pub terrain_meshes: usize,
    pub terrain_triangles: usize,
    /// Uploaded BSP surface batches and triangles (lane V4).
    pub bsp_batches: usize,
    pub bsp_triangles: u64,
    /// Active dynamic point/spot lights uploaded (lane V4).
    pub dynamic_lights: usize,
    /// Intervals between successive presents.
    pub intervals: Vec<Duration>,
    /// Where a screenshot was written, or why it was not.
    pub screenshot: Option<Result<PathBuf, String>>,
    pub size: Option<(u32, u32)>,
}

impl DrawReport {
    /// The `q`-quantile (0..=1) of the intervals by the nearest-rank rule, or `None` with no interval.
    pub fn quantile(&self, q: f64) -> Option<Duration> {
        let mut sorted = self.intervals.clone();
        sorted.sort_unstable();
        if sorted.is_empty() || !(0.0..=1.0).contains(&q) {
            return None;
        }
        let rank = ow_core::num::trunc_i32_f64(q * sorted.len() as f64 + 0.999_999);
        let index = usize::try_from(rank).unwrap_or(0).clamp(1, sorted.len()) - 1;
        sorted.get(index).copied()
    }
}

/// A [`DrawPlan`] in the window, seen by a [`FlyCamera`].
pub struct SceneDrawer {
    pub(super) plan: Option<DrawPlan>,
    pub(super) lighting: Lighting,
    pub(super) post_process: Option<PostProcessSettings>,
    pub(super) post_process_lut: Option<TextureAsset>,
    pub(super) dynamic_lights: Vec<DynamicLight>,
    pub(super) terrain_meshes: Vec<TerrainMesh>,
    pub(super) terrain_sm3_data: Option<Vec<Vec<Option<crate::draw::Sm3MaterialData>>>>,
    pub(super) bsp_batches: Vec<BspSurfaceBatch>,
    pub(super) bsp_materials: DetMap<String, BspMaterialPaths>,
    pub(super) textures: TextureSource,
    pub(super) gpu_textures: Option<GpuTextureSource>,
    pub(super) device_type: Option<wgpu::DeviceType>,
    pub(super) renderer: Option<SceneRenderer>,
    pub(super) camera: FlyCamera,
    pub(super) controls: Controls,
    pub(super) size: Option<(u32, u32)>,
    /// The window size asked for.
    pub(super) window: Option<(u32, u32)>,
    /// Write a screenshot after this many presented frames, to this file.
    pub(super) screenshot: Option<(u64, PathBuf)>,
    pub(super) presented: u64,
    pub(super) last_present: Option<Instant>,
    pub(super) report: Rc<RefCell<DrawReport>>,
}

impl SceneDrawer {
    pub fn new(
        plan: DrawPlan,
        lighting: Lighting,
        textures: TextureSource,
        camera: FlyCamera,
        window: Option<(u32, u32)>,
        screenshot: Option<(u64, PathBuf)>,
        report: Rc<RefCell<DrawReport>>,
    ) -> SceneDrawer {
        SceneDrawer {
            plan: Some(plan),
            lighting,
            post_process: None,
            post_process_lut: None,
            dynamic_lights: Vec::new(),
            terrain_meshes: Vec::new(),
            terrain_sm3_data: None,
            bsp_batches: Vec::new(),
            bsp_materials: DetMap::new(),
            textures,
            gpu_textures: None,
            device_type: None,
            renderer: None,
            camera,
            controls: Controls::default(),
            size: None,
            window,
            screenshot,
            presented: 0,
            last_present: None,
            report,
        }
    }

    /// Provides a GPU-native texture source (BC1/BC3 compressed blocks or RGBA8) for [`SceneRenderer`] upload.
    pub fn with_gpu_textures(mut self, gpu_textures: GpuTextureSource) -> SceneDrawer {
        self.gpu_textures = Some(gpu_textures);
        self
    }

    /// Configures GPU-tier performance budgets (dynamic light cap and tiny-detail culling threshold)
    /// from the adapter's [`wgpu::DeviceType`] (**UNVERIFIED** host performance profiles).
    pub fn with_device_type(mut self, device_type: wgpu::DeviceType) -> SceneDrawer {
        self.device_type = Some(device_type);
        self
    }

    /// Configures decoded level post-process settings and optional 256x16 colour-grading LUT (lane VP1).
    pub fn with_post_process(
        mut self,
        settings: Option<PostProcessSettings>,
        lut: Option<TextureAsset>,
    ) -> SceneDrawer {
        self.post_process = settings;
        self.post_process_lut = lut;
        self
    }

    /// Uploads dynamic point and spot lights alongside the scene (lane V4).
    pub fn with_dynamic_lights(mut self, lights: Vec<DynamicLight>) -> SceneDrawer {
        self.dynamic_lights = lights;
        self
    }

    /// Uploads decoded terrain meshes into a [`TerrainRenderer`] drawn in the main scene pass (lane V4).
    pub fn with_terrain(mut self, meshes: Vec<TerrainMesh>) -> SceneDrawer {
        self.terrain_meshes = meshes;
        self
    }

    /// Supplies per-`(mesh, layer)` cooked [`crate::draw::Sm3MaterialData`] so [`SceneDrawer`] binds
    /// multi-texture `FTerrainVertexFactory` SM3 shaders with real cooked secondary textures (`UNVERIFIED`).
    pub fn with_terrain_sm3_data(
        mut self,
        data: Vec<Vec<Option<crate::draw::Sm3MaterialData>>>,
    ) -> SceneDrawer {
        self.terrain_sm3_data = Some(data);
        self
    }

    /// Uploads decoded BSP surface batches and their pre-resolved material paths into a [`BspRenderer`] drawn in
    /// the main scene pass (lane V4).
    pub fn with_bsp(
        mut self,
        batches: Vec<BspSurfaceBatch>,
        materials: DetMap<String, BspMaterialPaths>,
    ) -> SceneDrawer {
        self.bsp_batches = batches;
        self.bsp_materials = materials;
        self
    }

    fn key(&mut self, code: winit::keyboard::KeyCode, down: bool) {
        use winit::keyboard::KeyCode;
        let c = &mut self.controls;
        match code {
            KeyCode::KeyW => c.forward = down,
            KeyCode::KeyS => c.back = down,
            KeyCode::KeyA => c.left = down,
            KeyCode::KeyD => c.right = down,
            KeyCode::KeyQ => c.down = down,
            KeyCode::KeyE => c.up = down,
            KeyCode::ShiftLeft | KeyCode::ShiftRight => c.fast = down,
            _ => {}
        }
    }
}

impl Drawer for SceneDrawer {
    fn window_size(&self) -> Option<(u32, u32)> {
        self.window
    }

    fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        let started = Instant::now();
        let plan = self.plan.take().ok_or("the scene is attached already")?;
        let mut renderer = if let Some(gpu_textures) = &mut self.gpu_textures {
            SceneRenderer::new_with_gpu_textures(
                device,
                queue,
                format,
                &plan,
                self.lighting,
                gpu_textures,
            )?
        } else {
            SceneRenderer::new(
                device,
                queue,
                format,
                &plan,
                self.lighting,
                &mut self.textures,
            )?
        };
        if let Some(device_type) = self.device_type {
            renderer.configure_for_device_type(device_type);
        }
        renderer.set_post_process(
            device,
            queue,
            self.post_process.clone().unwrap_or_default(),
            self.post_process_lut.as_ref(),
        );
        if !self.dynamic_lights.is_empty() {
            renderer.set_dynamic_lights(queue, &self.dynamic_lights);
        }
        let scene_fmt = renderer.scene_color_format();
        let terrain_meshes = std::mem::take(&mut self.terrain_meshes);
        let terrain_sm3_data = self.terrain_sm3_data.take();
        let (uploaded_terrain_meshes, uploaded_terrain_tris) = if !terrain_meshes.is_empty() {
            let terrain = TerrainRenderer::from_meshes(
                device,
                queue,
                scene_fmt,
                &terrain_meshes,
                &mut self.textures,
            )
            .map_err(|e| format!("uploading terrain: {e}"))?;
            let stats = terrain.stats();
            renderer.set_terrain(Some(terrain));
            let textures = &mut self.textures;
            let mut sm3_tex_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();
            let _ = renderer.bind_terrain_sm3(
                device,
                queue,
                terrain_sm3_data.as_deref(),
                |path, srgb| {
                    let key = (path.to_string(), srgb);
                    if let Some(cached) = sm3_tex_cache.get(&key) {
                        return cached.clone();
                    }
                    let view = (textures)(path).ok().and_then(|asset| {
                        let mip = asset.mips.first()?;
                        if mip.width == 0
                            || mip.height == 0
                            || mip.rgba.len() < (mip.width as usize).saturating_mul(mip.height as usize).saturating_mul(4)
                        {
                            return None;
                        }
                        let tex_fmt = if srgb {
                            wgpu::TextureFormat::Rgba8UnormSrgb
                        } else {
                            wgpu::TextureFormat::Rgba8Unorm
                        };
                        let tex = device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("terrain sm3 secondary texture"),
                            size: wgpu::Extent3d {
                                width: mip.width,
                                height: mip.height,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: tex_fmt,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        });
                        queue.write_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture: &tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &mip.rgba,
                            wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(mip.width.saturating_mul(4)),
                                rows_per_image: Some(mip.height),
                            },
                            wgpu::Extent3d {
                                width: mip.width,
                                height: mip.height,
                                depth_or_array_layers: 1,
                            },
                        );
                        Some(tex.create_view(&wgpu::TextureViewDescriptor::default()))
                    });
                    sm3_tex_cache.insert(key, view.clone());
                    view
                },
            );
            renderer.sync_terrain_dynamic_lights_and_twilight(queue);
            (stats.meshes, stats.triangles)
        } else {
            (0, 0)
        };
        let bsp_batches = std::mem::take(&mut self.bsp_batches);
        let bsp_materials = std::mem::take(&mut self.bsp_materials);
        let (uploaded_bsp_batches, uploaded_bsp_tris) = if !bsp_batches.is_empty() {
            let textures = &mut self.textures;
            let bsp = BspRenderer::from_batches(
                device,
                queue,
                scene_fmt,
                &bsp_batches,
                |mat_path| {
                    let paths = mat_path.and_then(|p| bsp_materials.get(p));
                    resolve_bsp_material_input(paths, textures)
                },
            )
            .map_err(|e| format!("uploading BSP: {e}"))?;
            let count = bsp.batch_count();
            let tris = bsp.triangle_count();
            renderer.set_bsp(Some(bsp));
            (count, tris)
        } else {
            (0, 0)
        };
        let mut report = self.report.borrow_mut();
        report.upload_time = started.elapsed();
        report.upload = renderer.upload;
        report.draw_calls = renderer.draw_calls();
        report.blended_instances = renderer.blended_instances();
        report.terrain_meshes = uploaded_terrain_meshes;
        report.terrain_triangles = uploaded_terrain_tris;
        report.bsp_batches = uploaded_bsp_batches;
        report.bsp_triangles = uploaded_bsp_tris;
        report.dynamic_lights = renderer.dynamic_light_count();
        self.renderer = Some(renderer);
        Ok(())
    }

    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        use winit::keyboard::PhysicalKey;
        match event {
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => self.controls.look = *state == ElementState::Pressed,
            WindowEvent::Focused(false) => self.controls = Controls::default(),
            _ => {}
        }
    }

    fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.camera.turn(&self.controls, dx, dy);
    }

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        self.camera.advance(&self.controls, dt.as_secs_f32());
        self.size = Some(size);
        let view_proj = self
            .camera
            .view_projection(size.0, size.1)
            .ok_or("the camera's matrices are not finite")?;
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        renderer.encode(
            device,
            queue,
            encoder,
            target,
            size,
            &view_proj,
            self.camera.position,
        );
        Ok(())
    }

    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        let now = Instant::now();
        self.presented += 1;
        let mut report = self.report.borrow_mut();
        if let Some(last) = self.last_present {
            report.intervals.push(now.duration_since(last));
        }
        self.last_present = Some(now);
        report.size = self.size;
        if let (Some((frame, path)), Some(size)) = (&self.screenshot, self.size)
            && *frame == self.presented
        {
            let result = self
                .camera
                .view_projection(size.0, size.1)
                .ok_or_else(|| "the camera's matrices are not finite".to_string())
                .and_then(|vp| {
                    let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
                    renderer.capture(device, queue, size, &vp, self.camera.position)
                })
                .and_then(|rgba| {
                    ow_assets::png::encode(size.0, size.1, &rgba).map_err(|e| e.to_string())
                })
                .and_then(|png| {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                    }
                    std::fs::write(path, png).map_err(|e| e.to_string())?;
                    Ok(path.clone())
                });
            report.screenshot = Some(result);
        }
        Ok(())
    }
}

