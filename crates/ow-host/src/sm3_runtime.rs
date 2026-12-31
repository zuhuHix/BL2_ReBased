//! Clean-room runtime D3D9 SM3 -> WGSL material shader execution & uniform/sampler binding bridge
//! for [`crate::render::SceneRenderer`] (Lane SM3-LIVE-1).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built strictly clean-room on top of
//! [`crate::sm3_wgsl`] (`RefShaderCache-PC-D3D-SM3.upk`, `FMaterialShaderMap`,
//! `FUniformExpressionSet`, `CTAB`, and `OWSM3W01` disk cache) and `wgpu 30.0.1` with zero new
//! Cargo dependencies, zero Gearbox shader bytes, zero disassemblies, and zero hardcoded real
//! game coordinates or export indices (`AGENTS.md` Rules 1-11).
//!
//! **Verification status (`AGENTS.md` Rule 7):**
//! - All runtime SM3 shader binding rules, `FLocalVertexFactory` inter-stage varying mappings
//!   (`TEXCOORD0..7`, `COLOR0..1`), `FUniformExpressionSet` evaluation rules, sRGB/linear texture
//!   classification heuristics, and `TBasePassPixelShader` / `TLightPixelShader` constant-register
//!   bindings are structural observations of cooked packages and remain **`UNVERIFIED`** against
//!   the running `Borderlands2.exe`.
//! - Any material or shader whose `wgpu` validation fails or that relies on unbound mid-pass
//!   targets (such as `SceneColorTexture` refraction) falls back seamlessly per-batch to Wave 8's
//!   WGSL renderer with zero panics.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use ow_core::DetMap;

use crate::draw::{
    LightMode, MaterialSlot, ShadowMode, Sm3MaterialData, Sm3TextureFlags, VERTEX_BYTES,
};
use crate::executor::block_on;
use crate::frame::Mat4;
use crate::material::TexAddressMode;
use crate::postprocess::SCENE_HDR_FORMAT;
use crate::sm3_wgsl::{
    CompiledSm3Shader, MAX_CONST_ARRAY_LEN, MaterialShaderMapEntry, MaterialShaderRef,
    RefShaderCacheIndex, Sm3Decl, Sm3DiskCache, Sm3Inst, Sm3ParamRegSet, Sm3RegType,
    Sm3SamplerDim, Sm3Semantic, Sm3Src, Sm3Stage, Sm3UniformExpr, Sm3UniformExpressionSet,
    Sm3UniformParamLookup, decode_sm3, sm3_bytecode_cache_key,
};

/// Environment variable controlling live runtime SM3->WGSL material shader execution in
/// [`crate::render::SceneRenderer`].
///
/// Accepts `"1"`/`"on"`/`"true"`/`"yes"` to enable and `"0"`/`"off"`/`"false"`/`"no"` to force
/// Wave 8's WGSL fallback pipeline.
pub const SM3_SHADERS_ENV: &str = "OPENWILLOW_SM3_SHADERS";

/// Default toggle when [`SM3_SHADERS_ENV`] is unset (`true` = live runtime SM3->WGSL shaders
/// with screen-space CSM `LightAttenuationTexture` shadows enabled by default after `ORACLE-LIVE-3`
/// + `Menumap` parity validation; set `OPENWILLOW_SM3_SHADERS=0` to opt out to Wave 8 WGSL).
pub const SM3_SHADERS_DEFAULT_ENABLED: bool = true;

/// Parses an optional [`SM3_SHADERS_ENV`] string value, defaulting to
/// [`SM3_SHADERS_DEFAULT_ENABLED`] when unset or unrecognized.
pub fn parse_sm3_shaders_env_value(raw: Option<&str>) -> bool {
    let Some(text) = raw else {
        return SM3_SHADERS_DEFAULT_ENABLED;
    };
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => true,
        "0" | "off" | "false" | "no" => false,
        _ => SM3_SHADERS_DEFAULT_ENABLED,
    }
}

/// Returns whether runtime SM3->WGSL shaders are enabled according to [`SM3_SHADERS_ENV`].
pub fn sm3_shaders_enabled_from_env() -> bool {
    let raw = std::env::var_os(SM3_SHADERS_ENV);
    parse_sm3_shaders_env_value(raw.as_deref().and_then(|s| s.to_str()))
}

/// Render pass classification for SM3 runtime pipeline state selection (mirrors `render::Pass`
/// plus an additive dominant-directional sun pass for lightmapped geometry).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3PassKind {
    Sky,
    Opaque,
    Masked,
    Translucent,
    Additive,
    Modulate,
    /// Additive dominant-directional sun light pass (`Src=One, Dst=One`, `depth_compare=Equal`,
    /// `depth_write=false`) executed after BasePass for lightmapped opaque/masked batches
    /// (`TLightPixelShaderFDirectionalLightPolicy*`; `UNVERIFIED`).
    AdditiveSun,
}

/// UE3 `TBasePassPixelShader` lightmap policy selected for a batch (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3LightPolicy {
    NoLightMap,
    DirectionalTextureLm,
    DirectionalVertexLm,
    DirectionalLit,
}

/// Vertex-adapter varying convention matching the bound SM3 pixel shader stage (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3AdapterMode {
    BasePassNoLm,
    BasePassTextureLm,
    BasePassVertexLm,
    BasePassDirectionalLit,
    AdditiveSunLight,
}

impl From<Sm3LightPolicy> for Sm3AdapterMode {
    fn from(p: Sm3LightPolicy) -> Self {
        match p {
            Sm3LightPolicy::NoLightMap => Sm3AdapterMode::BasePassNoLm,
            Sm3LightPolicy::DirectionalTextureLm => Sm3AdapterMode::BasePassTextureLm,
            Sm3LightPolicy::DirectionalVertexLm => Sm3AdapterMode::BasePassVertexLm,
            Sm3LightPolicy::DirectionalLit => Sm3AdapterMode::BasePassDirectionalLit,
        }
    }
}

/// Vertex factory family selected when binding compiled BL2 SM3 shaders (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3VertexFactoryKind {
    Local,
    /// Decal static-quad batches: prefers `FLocalVertexFactory` and falls back to
    /// `FLocalDecalVertexFactory` for decal-only `MaterialShaderMap`s (`UNVERIFIED`).
    LocalDecal,
    Terrain,
    GpuSkin,
}

/// Safe cap on dynamic point/spot lights evaluated per SM3-rendered batch (`UNVERIFIED`).
pub const SM3_MAX_DYNAMIC_LIGHTS: usize = 32;

/// Default CSM-to-static-shadow distance fade start (uu) aligned to OpenWillow's directional
/// shadow frustum (`DIRECTIONAL_SHADOW_HALF_EXTENT_UU = 3600 uu`) inside BL2's cooked
/// `WholeSceneDynamicShadowRadius = 5000 uu` (`UNVERIFIED` against live `Borderlands2.exe`).
pub const DEFAULT_CSM_SHADOW_FADE_START_UU: f32 = 3_200.0;

/// Default CSM-to-static-shadow distance fade transition width (uu; `UNVERIFIED`).
pub const DEFAULT_CSM_SHADOW_FADE_RANGE_UU: f32 = 1_000.0;

/// Per-batch fallback reason tracked during [`Sm3RuntimeScene::build_with_cubes`] and aggregated
/// per material slot into [`Sm3FallbackBreakdown`].
///
/// Ordered from earliest rejection stage to furthest stage reached so multi-batch materials report
/// the furthest stage achieved before falling back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3FallbackReason {
    /// Material slot had no cooked `Sm3MaterialData` (and no registered decal SM3 data).
    NoSm3Data,
    /// Material slot had `Sm3MaterialData`, but `resolve_material_shader_map` found no entry
    /// in `RefShaderCache-PC-D3D-SM3.upk`.
    NoShaderMap,
    /// Shader map existed, but no matching vertex factory (`FLocalVertexFactory` /
    /// `FLocalDecalVertexFactory`) or `TBasePassPixelShader*` (`*SkyLight` / `*NoSkyLight`)
    /// was present.
    NoVfOrBasepassPs,
    /// BasePass PS existed, but failed bytecode translation, `is_runtime_compatible_ps_for_pass`,
    /// or `sm3_constants_layout` / uniform binding size checks.
    IncompatiblePs,
    /// BasePass PS was compatible, but `wgpu` pipeline compilation, sampler bind group creation,
    /// paired `AdditiveSun` commit, or uniform arena allocation failed.
    PipelineOrSamplerErr,
}

/// Exact per-reason breakdown of unbound/fallback material slots in [`Sm3BindStats`].
///
/// For every scene built by [`Sm3RuntimeScene::build_with_cubes`],
/// `fallback_breakdown.total() == fallback_materials` (accounting for every unbound slot in
/// `0..total_materials`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sm3FallbackBreakdown {
    pub no_sm3_data: usize,
    pub no_shader_map: usize,
    pub no_vf_or_basepass_ps: usize,
    pub incompatible_ps: usize,
    pub pipeline_or_sampler_err: usize,
    pub unreferenced_slots: usize,
}

impl Sm3FallbackBreakdown {
    /// Sum of all per-reason fallback counters.
    pub const fn total(&self) -> usize {
        self.no_sm3_data
            + self.no_shader_map
            + self.no_vf_or_basepass_ps
            + self.incompatible_ps
            + self.pipeline_or_sampler_err
            + self.unreferenced_slots
    }
}

/// Aggregates per-material-slot fallback reasons into an exact [`Sm3FallbackBreakdown`] whose
/// `.total()` equals `total_material_slots.saturating_sub(bound_mat_indices.len())`.
pub fn compute_fallback_breakdown(
    total_material_slots: usize,
    bound_mat_indices: &BTreeSet<u32>,
    fallback_reasons: &BTreeMap<u32, Sm3FallbackReason>,
) -> Sm3FallbackBreakdown {
    let mut bd = Sm3FallbackBreakdown::default();
    let mut accounted_unbound = 0usize;
    for (&mat_idx, &reason) in fallback_reasons {
        if bound_mat_indices.contains(&mat_idx) {
            continue;
        }
        if (mat_idx as usize) >= total_material_slots {
            continue;
        }
        accounted_unbound += 1;
        match reason {
            Sm3FallbackReason::NoSm3Data => bd.no_sm3_data += 1,
            Sm3FallbackReason::NoShaderMap => bd.no_shader_map += 1,
            Sm3FallbackReason::NoVfOrBasepassPs => bd.no_vf_or_basepass_ps += 1,
            Sm3FallbackReason::IncompatiblePs => bd.incompatible_ps += 1,
            Sm3FallbackReason::PipelineOrSamplerErr => bd.pipeline_or_sampler_err += 1,
        }
    }
    let fallback_materials = total_material_slots.saturating_sub(bound_mat_indices.len());
    bd.unreferenced_slots = fallback_materials.saturating_sub(accounted_unbound);
    bd
}

/// Summary statistics emitted when `Sm3RuntimeScene` binds a loaded map's materials.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sm3BindStats {
    pub bound_materials: usize,
    pub total_materials: usize,
    pub bound_batches: usize,
    pub total_batches: usize,
    pub additive_sun_batches: usize,
    pub scene_copy_batches: usize,
    pub bound_cube_textures: usize,
    pub real_cube_sampler_binds: usize,
    pub unique_pipelines: usize,
    pub disk_cached_shaders: usize,
    pub fresh_compiled_shaders: usize,
    pub fallback_materials: usize,
    pub fallback_breakdown: Sm3FallbackBreakdown,
    pub elapsed_ms: u64,
}

impl Sm3BindStats {
    /// Formats the standardized map-load binding summary line.
    pub fn log_line(&self) -> String {
        let fb = &self.fallback_breakdown;
        format!(
            "sm3 runtime: bound {}/{} materials ({} unique pipelines, cubes={} ({} binds), cached={}, fallback={} [no_sm3={}, no_map={}, no_vf_ps={}, incompat={}, pipe_err={}, unref={}]) in {} ms",
            self.bound_materials,
            self.total_materials,
            self.unique_pipelines,
            self.bound_cube_textures,
            self.real_cube_sampler_binds,
            self.disk_cached_shaders,
            self.fallback_materials,
            fb.no_sm3_data,
            fb.no_shader_map,
            fb.no_vf_or_basepass_ps,
            fb.incompatible_ps,
            fb.pipeline_or_sampler_err,
            fb.unreferenced_slots,
            self.elapsed_ms,
        )
    }
}

// ============================================================================
// Session-Global Shader Library (`RefShaderCache-PC-D3D-SM3.upk` + `OWSM3W01`)
// ============================================================================

/// Session-shared parsed `RefShaderCache-PC-D3D-SM3.upk` index backed by [`Sm3DiskCache`]
/// (`OWSM3W01`) and an in-memory compiled-shader cache so repeated lookups across materials and
/// map transitions resolve in sub-millisecond time.
pub struct Sm3ShaderLibrary {
    pub ref_cache: Arc<RefShaderCacheIndex>,
    disk_cache: Option<Sm3DiskCache>,
    compiled_cache: Mutex<BTreeMap<[u8; 16], Arc<CompiledSm3Shader>>>,
}

impl Sm3ShaderLibrary {
    /// Constructs a library directly from an in-memory [`RefShaderCacheIndex`] and optional
    /// [`Sm3DiskCache`] (also usable by synthetic tests).
    pub fn from_index(ref_cache: Arc<RefShaderCacheIndex>, disk_cache: Option<Sm3DiskCache>) -> Self {
        Self {
            ref_cache,
            disk_cache,
            compiled_cache: Mutex::new(BTreeMap::new()),
        }
    }

    /// Loads (or returns the session-cached) [`Sm3ShaderLibrary`] for the installed Borderlands 2
    /// `CookedPCConsole` directory containing `RefShaderCache-PC-D3D-SM3.upk`.
    pub fn open_for_cooked(cooked: &Path) -> Result<Arc<Self>, String> {
        static SESSION_CACHE: OnceLock<Mutex<BTreeMap<PathBuf, Arc<Sm3ShaderLibrary>>>> =
            OnceLock::new();
        let key = std::fs::canonicalize(cooked).unwrap_or_else(|_| cooked.to_path_buf());
        let cache = SESSION_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
        if let Some(existing) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(Arc::clone(existing));
        }
        let ref_path = resolve_ref_shader_cache_path(cooked).ok_or_else(|| {
            format!(
                "RefShaderCache-PC-D3D-SM3.upk not found under {}",
                cooked.display()
            )
        })?;
        let index = RefShaderCacheIndex::load_upk(&ref_path).map_err(|e| e.to_string())?;
        let disk_cache = Sm3DiskCache::default_dir().map(Sm3DiskCache::new);
        let lib = Arc::new(Self::from_index(Arc::new(index), disk_cache));
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, Arc::clone(&lib));
        Ok(lib)
    }

    /// Discovers the player's installed Borderlands 2 `CookedPCConsole` directory and opens the
    /// session-shared [`Sm3ShaderLibrary`].
    pub fn discover_default() -> Option<Arc<Self>> {
        let cooked = discover_bl2_cooked_dir()?;
        Self::open_for_cooked(&cooked).ok()
    }

    /// Compiles (or loads from in-memory / `OWSM3W01` disk cache) the shader identified by
    /// `shader_id`. Returns `(compiled, was_cached)`.
    pub fn get_or_compile_shader(
        &self,
        shader_id: &[u8; 16],
    ) -> Result<(Arc<CompiledSm3Shader>, bool), String> {
        if let Some(hit) = self
            .compiled_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(shader_id)
        {
            return Ok((Arc::clone(hit), true));
        }
        let entry = self
            .ref_cache
            .find_shader_by_id(shader_id)
            .ok_or_else(|| "shader_id not present in RefShaderCache".to_string())?;
        let bytecode = self.ref_cache.shader_bytecode(entry);
        let cache_key = sm3_bytecode_cache_key(bytecode);
        let (compiled, from_disk) = if let Some(ref dc) = self.disk_cache {
            if let Some(hit) = dc.load(cache_key) {
                (hit, true)
            } else {
                let c = crate::sm3_wgsl::compile_sm3_to_wgsl(bytecode)
                    .map_err(|e| e.to_string())?;
                let _ = dc.save(cache_key, &c);
                (c, false)
            }
        } else {
            let c =
                crate::sm3_wgsl::compile_sm3_to_wgsl(bytecode).map_err(|e| e.to_string())?;
            (c, false)
        };
        let arc = Arc::new(compiled);
        self.compiled_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(*shader_id, Arc::clone(&arc));
        Ok((arc, from_disk))
    }
}

fn resolve_ref_shader_cache_path(cooked: &Path) -> Option<PathBuf> {
    const NAME: &str = "RefShaderCache-PC-D3D-SM3.upk";
    let exact = cooked.join(NAME);
    if exact.is_file() {
        return Some(exact);
    }
    let lower = cooked.join(NAME.to_ascii_lowercase());
    if lower.is_file() {
        return Some(lower);
    }
    ow_core::install::resolve_or_join(cooked, NAME)
        .ok()
        .filter(|p| p.is_file())
}

/// Discovers the player's local Borderlands 2 `CookedPCConsole` folder from environment variables
/// or standard Steam/Aspyr install paths (reads nothing outside the install; `AGENTS.md` Rule 11).
pub fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in ["OPENWILLOW_BL2", "BL2_GAME_DIR", "OW_GAME_DIR", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(env_key)
            && !val.is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    for root in &candidates {
        if let Ok(install) = crate::find_install(root)
            && resolve_ref_shader_cache_path(&install.cooked).is_some()
        {
            return Some(install.cooked);
        }
        if resolve_ref_shader_cache_path(root).is_some() {
            return Some(root.clone());
        }
    }
    None
}

// ============================================================================
// MaterialShaderMap & Shader Variant Resolution (`UNVERIFIED`)
// ============================================================================

/// Resolves the best-matching `FMaterialShaderMap` in `ref_cache` for a material slot's
/// [`Sm3MaterialData`]:
/// 1. Restricts lookup to the `base_material_id` family (`FStaticParameterSet::BaseMaterialId`),
///    because distinct master materials (e.g. `Master_World` vs `Master_Rocks`) can share a
///    `material_id` while having different `FUniformExpressionSet` parameter names and texture
///    indices.
/// 2. Within that `base_material_id` family, prefers an exact `(static_switches, static_component_masks)`
///    + `material_id` match; falls back to global `material_id` lookup only when `base_material_id`
///    has no entries in `ref_cache`.
///
/// `UNVERIFIED` against live `Borderlands2.exe`.
pub fn resolve_material_shader_map<'a>(
    ref_cache: &'a RefShaderCacheIndex,
    data: &Sm3MaterialData,
) -> Option<&'a MaterialShaderMapEntry> {
    let base_id = data.base_material_id.or(data.material_id)?;
    let candidates = ref_cache.find_material_maps_by_guid(&base_id);
    if candidates.is_empty() {
        return data
            .material_id
            .and_then(|mat_id| ref_cache.find_material_map_by_material_id(&mat_id));
    }
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }
    // Score each candidate within the same `base_material_id` against the MIC's decoded static
    // switches & component masks first, using `material_id` as a strong tie-breaker (or primary
    // key when the material has no static switches/masks).
    let mut best: Option<(i32, &MaterialShaderMapEntry)> = None;
    for mm in candidates {
        let mut score = 0i32;
        if data.static_switches.is_empty() && data.static_component_masks.is_empty() {
            // Un-permuted instance: prefer exact material_id, then the base material's default map.
            if data.material_id == Some(mm.material_id) {
                score += 50_000;
            }
            if mm.material_id == base_id {
                score += 10_000;
            }
            let overrides = mm
                .static_params
                .switches
                .iter()
                .filter(|s| s.is_override)
                .count()
                + mm
                    .static_params
                    .component_masks
                    .iter()
                    .filter(|m| m.is_override)
                    .count();
            score -= (overrides as i32) * 10;
        } else {
            for (name, val) in &data.static_switches {
                if let Some(sw) = mm
                    .static_params
                    .switches
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(name))
                {
                    if sw.value == *val {
                        score += 1_000;
                    } else {
                        score -= 2_000;
                    }
                } else if *val {
                    score -= 250;
                }
            }
            for sw in &mm.static_params.switches {
                if sw.is_override
                    && !data
                        .static_switches
                        .iter()
                        .any(|(n, _)| n.eq_ignore_ascii_case(&sw.name))
                {
                    score -= 100;
                }
            }
            for (name, mask) in &data.static_component_masks {
                if let Some(cm) = mm
                    .static_params
                    .component_masks
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name))
                {
                    let matches = cm.r == mask.r
                        && cm.g == mask.g
                        && cm.b == mask.b
                        && cm.a == mask.a;
                    if matches {
                        score += 800;
                    } else {
                        score -= 1_600;
                    }
                }
            }
            if data.material_id == Some(mm.material_id) {
                score += 50;
            }
            if mm.material_id == base_id {
                score += 1;
            }
        }
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, mm));
        }
    }
    best.map(|(_, mm)| mm)
}

fn candidate_vf_names(vf_kind: Sm3VertexFactoryKind) -> &'static [&'static str] {
    match vf_kind {
        Sm3VertexFactoryKind::Local => &["FLocalVertexFactory"],
        Sm3VertexFactoryKind::LocalDecal => &["FLocalVertexFactory", "FLocalDecalVertexFactory"],
        Sm3VertexFactoryKind::Terrain => &["FTerrainVertexFactory", "FLocalVertexFactory"],
        Sm3VertexFactoryKind::GpuSkin => &[
            "FGPUSkinVertexFactory",
            "FGPUSkinMorphVertexFactory",
            "FLocalVertexFactory",
        ],
    }
}

fn find_mesh_shader_map_for_vf<'a>(
    shader_map: &'a MaterialShaderMapEntry,
    vf_kind: Sm3VertexFactoryKind,
) -> Option<&'a crate::sm3_wgsl::MeshMaterialShaderMapEntry> {
    candidate_vf_names(vf_kind).iter().find_map(|vf| {
        shader_map
            .mesh_shader_maps
            .iter()
            .find(|m| m.vertex_factory_type == *vf)
    })
}

fn select_basepass_ps_in_mesh(
    mesh: &crate::sm3_wgsl::MeshMaterialShaderMapEntry,
    policy: Sm3LightPolicy,
) -> Option<(&MaterialShaderRef, Sm3LightPolicy)> {
    let find_type = |name: &str| mesh.shaders.iter().find(|s| s.shader_type == name);

    match policy {
        Sm3LightPolicy::DirectionalTextureLm => find_type(
            "TBasePassPixelShaderFDirectionalLightMapTexturePolicySkyLight",
        )
        .or_else(|| {
            find_type("TBasePassPixelShaderFDirectionalLightMapTexturePolicyNoSkyLight")
        })
        .map(|s| (s, Sm3LightPolicy::DirectionalTextureLm))
        .or_else(|| {
            find_type("TBasePassPixelShaderFSimpleLightMapTexturePolicySkyLight")
                .or_else(|| {
                    find_type("TBasePassPixelShaderFSimpleLightMapTexturePolicyNoSkyLight")
                })
                .map(|s| (s, Sm3LightPolicy::DirectionalTextureLm))
        })
        .or_else(|| {
            find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
                .or_else(|| find_type("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight"))
                .map(|s| (s, Sm3LightPolicy::NoLightMap))
        }),
        Sm3LightPolicy::DirectionalVertexLm => find_type(
            "TBasePassPixelShaderFDirectionalVertexLightMapPolicySkyLight",
        )
        .or_else(|| {
            find_type("TBasePassPixelShaderFDirectionalVertexLightMapPolicyNoSkyLight")
        })
        .map(|s| (s, Sm3LightPolicy::DirectionalVertexLm))
        .or_else(|| {
            find_type("TBasePassPixelShaderFSimpleVertexLightMapPolicySkyLight")
                .or_else(|| {
                    find_type("TBasePassPixelShaderFSimpleVertexLightMapPolicyNoSkyLight")
                })
                .map(|s| (s, Sm3LightPolicy::DirectionalVertexLm))
        })
        .or_else(|| {
            find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
                .or_else(|| find_type("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight"))
                .map(|s| (s, Sm3LightPolicy::NoLightMap))
        }),
        Sm3LightPolicy::DirectionalLit => find_type(
            "TBasePassPixelShaderFDirectionalLightLightMapPolicySkyLight",
        )
        .or_else(|| {
            find_type("TBasePassPixelShaderFDirectionalLightLightMapPolicyNoSkyLight")
        })
        .map(|s| (s, Sm3LightPolicy::DirectionalLit))
        .or_else(|| {
            find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
                .or_else(|| find_type("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight"))
                .map(|s| (s, Sm3LightPolicy::NoLightMap))
        }),
        Sm3LightPolicy::NoLightMap => find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
            .or_else(|| find_type("TBasePassPixelShaderFNoLightMapPolicyNoSkyLight"))
            .map(|s| (s, Sm3LightPolicy::NoLightMap)),
    }
}

/// Selects the matching `TBasePassPixelShader` reference for `(vf_kind, policy)` inside
/// `shader_map`, preferring `*SkyLight` and falling back to `*NoSkyLight` across all 4 light
/// policies (and checking candidate vertex factories in priority order, including
/// `FLocalDecalVertexFactory` for [`Sm3VertexFactoryKind::LocalDecal`]), returning
/// `(shader_ref, effective_policy)` (`UNVERIFIED`).
pub fn select_basepass_ps_ref_for_vf(
    shader_map: &MaterialShaderMapEntry,
    vf_kind: Sm3VertexFactoryKind,
    policy: Sm3LightPolicy,
) -> Option<(&MaterialShaderRef, Sm3LightPolicy)> {
    for &vf in candidate_vf_names(vf_kind) {
        if let Some(mesh) = shader_map
            .mesh_shader_maps
            .iter()
            .find(|m| m.vertex_factory_type == vf)
            && let Some(found) = select_basepass_ps_in_mesh(mesh, policy)
        {
            return Some(found);
        }
    }
    None
}

/// Selects the matching `FLocalVertexFactory` `TBasePassPixelShader` reference for `policy`
/// inside `shader_map`, returning `(shader_ref, effective_policy)` (`UNVERIFIED`).
pub fn select_basepass_ps_ref(
    shader_map: &MaterialShaderMapEntry,
    policy: Sm3LightPolicy,
) -> Option<(&MaterialShaderRef, Sm3LightPolicy)> {
    select_basepass_ps_ref_for_vf(shader_map, Sm3VertexFactoryKind::Local, policy)
}

/// Selects the matching additive dominant-directional sun `TLightPixelShader` for
/// `(vf_kind, shadow_mode)` (`UNVERIFIED`).
pub fn select_additive_sun_ps_ref_for_vf(
    shader_map: &MaterialShaderMapEntry,
    vf_kind: Sm3VertexFactoryKind,
    shadow_mode: ShadowMode,
    shadow_tex_ok: bool,
) -> Option<&MaterialShaderRef> {
    if shadow_mode == ShadowMode::Occluded {
        return None;
    }
    for &vf in candidate_vf_names(vf_kind) {
        let Some(mesh) = shader_map
            .mesh_shader_maps
            .iter()
            .find(|m| m.vertex_factory_type == vf)
        else {
            continue;
        };
        let find_type = |name: &str| mesh.shaders.iter().find(|s| s.shader_type == name);

        let found = match shadow_mode {
            ShadowMode::DistanceField if shadow_tex_ok => find_type(
                "TLightPixelShaderFDirectionalLightPolicyFSignedDistanceFieldShadowTexturePolicy",
            )
            .or_else(|| {
                find_type("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy")
            }),
            ShadowMode::Factor if shadow_tex_ok => {
                find_type("TLightPixelShaderFDirectionalLightPolicyFShadowTexturePolicy")
                    .or_else(|| {
                        find_type(
                            "TLightPixelShaderFDirectionalLightPolicyFSignedDistanceFieldShadowTexturePolicy",
                        )
                    })
                    .or_else(|| {
                        find_type(
                            "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
                        )
                    })
            }
            ShadowMode::Vertex => {
                find_type("TLightPixelShaderFDirectionalLightPolicyFShadowVertexBufferPolicy")
                    .or_else(|| {
                        find_type(
                            "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
                        )
                    })
            }
            _ => find_type("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy"),
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Selects the matching `FLocalVertexFactory` additive dominant-directional sun
/// `TLightPixelShader` for a lightmapped batch's [`ShadowMode`] (`UNVERIFIED`).
pub fn select_additive_sun_ps_ref(
    shader_map: &MaterialShaderMapEntry,
    shadow_mode: ShadowMode,
    shadow_tex_ok: bool,
) -> Option<&MaterialShaderRef> {
    select_additive_sun_ps_ref_for_vf(
        shader_map,
        Sm3VertexFactoryKind::Local,
        shadow_mode,
        shadow_tex_ok,
    )
}

/// Selects the cooked `FPointLightPolicy` additive pixel shader for `vf_kind`, when present
/// (`UNVERIFIED`).
pub fn select_point_light_ps_ref(
    shader_map: &MaterialShaderMapEntry,
    vf_kind: Sm3VertexFactoryKind,
) -> Option<&MaterialShaderRef> {
    let mesh = find_mesh_shader_map_for_vf(shader_map, vf_kind)?;
    mesh.shaders
        .iter()
        .find(|s| s.shader_type == "TLightPixelShaderFPointLightPolicyFNoStaticShadowingPolicy")
}

/// Selects the cooked `FSpotLightPolicy` additive pixel shader for `vf_kind`, when present
/// (`UNVERIFIED`).
pub fn select_spot_light_ps_ref(
    shader_map: &MaterialShaderMapEntry,
    vf_kind: Sm3VertexFactoryKind,
) -> Option<&MaterialShaderRef> {
    let mesh = find_mesh_shader_map_for_vf(shader_map, vf_kind)?;
    mesh.shaders
        .iter()
        .find(|s| s.shader_type == "TLightPixelShaderFSpotLightPolicyFNoStaticShadowingPolicy")
}

/// Returns whether `compiled` declares a `SceneColorTexture` sampler binding.
pub fn ps_uses_scene_color(compiled: &CompiledSm3Shader) -> bool {
    compiled.param_map.iter().any(|p| {
        p.reg_set == Sm3ParamRegSet::Sampler && p.name.eq_ignore_ascii_case("SceneColorTexture")
    })
}

/// Returns whether `compiled` declares a `SceneDepthTexture` sampler binding.
pub fn ps_uses_scene_depth(compiled: &CompiledSm3Shader) -> bool {
    compiled.param_map.iter().any(|p| {
        p.reg_set == Sm3ParamRegSet::Sampler && p.name.eq_ignore_ascii_case("SceneDepthTexture")
    })
}

/// Returns whether a compiled fragment shader is compatible with `SceneRenderer`'s single-target
/// HDR pass (`SCENE_HDR_FORMAT` at `@location(0)`, no `oDepth`), permitting `SceneColorTexture`
/// and `SceneDepthTexture` on blended passes (`Translucent`, `Additive`, `Modulate`) where
/// opaque `SceneColorCopy` / `SceneDepthCopy` targets are resolved beforehand (`UNVERIFIED`).
pub fn is_runtime_compatible_ps_for_pass(
    compiled: &CompiledSm3Shader,
    pass: Sm3PassKind,
) -> bool {
    if compiled.stage != Sm3Stage::Fragment {
        return false;
    }
    let has_c0 = compiled
        .outputs
        .iter()
        .any(|o| !o.is_builtin_depth && !o.is_builtin_position && o.wgsl_location == Some(0));
    let has_other_out = compiled
        .outputs
        .iter()
        .any(|o| o.is_builtin_depth || o.wgsl_location != Some(0));
    if !has_c0 || has_other_out {
        return false;
    }
    if compiled.const_buffer_len > MAX_CONST_ARRAY_LEN {
        return false;
    }
    let bindings_valid = compiled.samplers_used.iter().all(|decl| {
        u32::from(decl.slot)
            .checked_mul(2)
            .and_then(|tb| tb.checked_add(1).map(|sb| (tb, sb)))
            .is_some_and(|(tb, sb)| decl.texture_binding == tb && decl.sampler_binding == sb)
    });
    if !bindings_valid {
        return false;
    }
    let allows_scene_copy = matches!(
        pass,
        Sm3PassKind::Translucent | Sm3PassKind::Additive | Sm3PassKind::Modulate
    );
    if !allows_scene_copy && (ps_uses_scene_color(compiled) || ps_uses_scene_depth(compiled)) {
        return false;
    }
    true
}

/// Returns whether a compiled fragment shader is compatible with an opaque/sky HDR pass
/// (rejects `SceneColorTexture` / `SceneDepthTexture` mid-pass reads; see
/// [`is_runtime_compatible_ps_for_pass`] for blended translucent refraction shaders).
pub fn is_runtime_compatible_ps(compiled: &CompiledSm3Shader) -> bool {
    is_runtime_compatible_ps_for_pass(compiled, Sm3PassKind::Opaque)
}

// ============================================================================
// Standardized Instanced Vertex Adapter WGSL Generator (`UNVERIFIED`)
// ============================================================================

/// Role assigned to `COLOR0` in the SM3 vertex adapter, resolved from the paired compiled
/// vertex shader's `FVertexFactory` input->output semantic flow instead of guessing from
/// `has_color0 && has_color1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Sm3Color0Role {
    /// `COLOR0` carries vertex color & alpha (`vcolor` / `OverrideVertexColors` / shoreline mask).
    #[default]
    VColor,
    /// `COLOR0` carries UE3 `TangentToWorld0` (`vec4(wt, 0.0)`).
    WorldTangent,
}

/// Role assigned to `COLOR1` in the SM3 vertex adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Sm3Color1Role {
    /// `COLOR1` carries UE3 `TangentToWorld2` (`vec4(wn, handedness)`).
    #[default]
    WorldNormal,
    /// `COLOR1` carries vertex color & alpha (`vcolor`).
    VColor,
}

/// Resolved inter-stage `COLOR0`/`COLOR1`/`TEXCOORD` vertex-color & tangent-basis mapping for one
/// compiled SM3 pixel shader (`UNVERIFIED` against live `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Sm3AdapterSemantics {
    pub color0: Sm3Color0Role,
    pub color1: Sm3Color1Role,
    /// When the paired vertex shader routes vertex `COLOR0` into a `TEXCOORD<m>` interpolator
    /// (because `COLOR0`/`COLOR1` hold `TangentToWorld0`/`TangentToWorld2`), records `Some(m)`.
    pub vcolor_texcoord: Option<u8>,
}

const TAINT_VCOLOR: u8 = 1;
const TAINT_TANGENT: u8 = 2;
const TAINT_NORMAL: u8 = 4;
const TAINT_OTHER: u8 = 8;

#[inline]
fn src_taint_vec(
    src: &Sm3Src,
    in_taint: &[[u8; 4]; 32],
    r_taint: &[[u8; 4]; 64],
) -> [u8; 4] {
    let idx = src.reg_num as usize;
    let base = match src.reg_type {
        Sm3RegType::Input => in_taint.get(idx).copied().unwrap_or([TAINT_OTHER; 4]),
        Sm3RegType::Temp => r_taint.get(idx).copied().unwrap_or([TAINT_OTHER; 4]),
        _ => [TAINT_OTHER; 4],
    };
    [
        base[(src.swizzle[0] & 3) as usize],
        base[(src.swizzle[1] & 3) as usize],
        base[(src.swizzle[2] & 3) as usize],
        base[(src.swizzle[3] & 3) as usize],
    ]
}

#[inline]
fn or_vec4(a: [u8; 4], b: [u8; 4]) -> [u8; 4] {
    [a[0] | b[0], a[1] | b[1], a[2] | b[2], a[3] | b[3]]
}

#[inline]
fn reduce_or4(v: [u8; 4]) -> u8 {
    v[0] | v[1] | v[2] | v[3]
}

/// Infers exact [`Sm3AdapterSemantics`] (`COLOR0` / `COLOR1` / `TEXCOORD` roles) from a paired
/// compiled D3D9 SM3 vertex shader's `dcl` semantics and per-component register dataflow so vertex
/// colors and shoreline alpha masks in `COLOR0` are never clobbered by world tangents and packed
/// `TEXCOORD` interpolators (e.g. `o0.xy = uv; o0.w = vcolor.a`) are never misclassified as pure
/// `vcolor`.
pub fn infer_adapter_semantics_from_vs(vs_bytecode: &[u8]) -> Sm3AdapterSemantics {
    let Ok(decoded) = decode_sm3(vs_bytecode) else {
        return Sm3AdapterSemantics::default();
    };
    if decoded.stage != Sm3Stage::Vertex {
        return Sm3AdapterSemantics::default();
    }
    let mut in_taint = [[TAINT_OTHER; 4]; 32];
    let mut out_sem: [(Option<(Sm3Semantic, u8)>, u8); 16] = [(None, 0); 16];
    for decl in &decoded.declarations {
        match decl {
            Sm3Decl::Input {
                semantic,
                usage_index,
                reg_type: Sm3RegType::Input,
                reg_num,
                ..
            } => {
                if let Some(slot) = in_taint.get_mut(*reg_num as usize) {
                    match (semantic, usage_index) {
                        // In UE3 `FLocalVertexFactory` D3D9 SM3 vertex shaders, vertex color is
                        // bound to `COLOR1` while `COLOR0` carries `LightMapCoordinate` (`lm_uv`)
                        // on `*LightMapTexturePolicy` shaders; never misclassify `COLOR0` as
                        // vertex color or overwrite `TEXCOORD2` (`lm_uv`)!
                        (Sm3Semantic::Color, 1) => *slot = [TAINT_VCOLOR; 4],
                        (Sm3Semantic::Tangent, 0) => *slot = [TAINT_TANGENT; 4],
                        (Sm3Semantic::Normal, 0) => *slot = [TAINT_NORMAL; 4],
                        _ => *slot = [TAINT_OTHER; 4],
                    }
                }
            }
            Sm3Decl::Output {
                semantic,
                usage_index,
                reg_num,
                ..
            } => {
                if let Some(slot) = out_sem.get_mut(*reg_num as usize) {
                    slot.0 = Some((*semantic, *usage_index));
                }
            }
            _ => {}
        }
    }

    let mut r_taint = [[0u8; 4]; 64];
    let mut o_taint = [[0u8; 4]; 16];
    let mut attr_taint = [[0u8; 4]; 4];
    let mut cf_depth: usize = 0;

    for inst in &decoded.instructions {
        match inst {
            Sm3Inst::If(_) | Sm3Inst::Ifc(..) | Sm3Inst::Rep(_) | Sm3Inst::Loop(..) => {
                cf_depth = cf_depth.saturating_add(1);
                continue;
            }
            Sm3Inst::Endif | Sm3Inst::Endrep | Sm3Inst::Endloop => {
                cf_depth = cf_depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }

        let (dst, combined) = match inst {
            Sm3Inst::Mov(d, a)
            | Sm3Inst::Rcp(d, a)
            | Sm3Inst::Rsq(d, a)
            | Sm3Inst::Exp(d, a)
            | Sm3Inst::Log(d, a)
            | Sm3Inst::Frc(d, a)
            | Sm3Inst::Abs(d, a)
            | Sm3Inst::Dsx(d, a)
            | Sm3Inst::Dsy(d, a)
            | Sm3Inst::Sgn(d, a)
            | Sm3Inst::Mova(d, a) => (d, src_taint_vec(a, &in_taint, &r_taint)),
            Sm3Inst::Nrm(d, a) | Sm3Inst::Lit(d, a) | Sm3Inst::SinCos(d, a) => {
                let t = reduce_or4(src_taint_vec(a, &in_taint, &r_taint));
                (d, [t; 4])
            }
            Sm3Inst::Add(d, a, b)
            | Sm3Inst::Sub(d, a, b)
            | Sm3Inst::Mul(d, a, b)
            | Sm3Inst::Min(d, a, b)
            | Sm3Inst::Max(d, a, b)
            | Sm3Inst::Slt(d, a, b)
            | Sm3Inst::Sge(d, a, b)
            | Sm3Inst::Pow(d, a, b) => (
                d,
                or_vec4(
                    src_taint_vec(a, &in_taint, &r_taint),
                    src_taint_vec(b, &in_taint, &r_taint),
                ),
            ),
            Sm3Inst::Dp3(d, a, b)
            | Sm3Inst::Dp4(d, a, b)
            | Sm3Inst::Dst(d, a, b)
            | Sm3Inst::Crs(d, a, b) => {
                let t = reduce_or4(or_vec4(
                    src_taint_vec(a, &in_taint, &r_taint),
                    src_taint_vec(b, &in_taint, &r_taint),
                ));
                (d, [t; 4])
            }
            Sm3Inst::M4x4(d, a, b)
            | Sm3Inst::M4x3(d, a, b)
            | Sm3Inst::M3x4(d, a, b)
            | Sm3Inst::M3x3(d, a, b)
            | Sm3Inst::M3x2(d, a, b) => {
                let t = reduce_or4(or_vec4(
                    src_taint_vec(a, &in_taint, &r_taint),
                    src_taint_vec(b, &in_taint, &r_taint),
                )) | TAINT_OTHER;
                (d, [t; 4])
            }
            Sm3Inst::Mad(d, a, b, c)
            | Sm3Inst::Lrp(d, a, b, c)
            | Sm3Inst::Cmp(d, a, b, c)
            | Sm3Inst::Cnd(d, a, b, c) => (
                d,
                or_vec4(
                    or_vec4(
                        src_taint_vec(a, &in_taint, &r_taint),
                        src_taint_vec(b, &in_taint, &r_taint),
                    ),
                    src_taint_vec(c, &in_taint, &r_taint),
                ),
            ),
            Sm3Inst::Dp2Add(d, a, b, c) => {
                let t = reduce_or4(or_vec4(
                    or_vec4(
                        src_taint_vec(a, &in_taint, &r_taint),
                        src_taint_vec(b, &in_taint, &r_taint),
                    ),
                    src_taint_vec(c, &in_taint, &r_taint),
                ));
                (d, [t; 4])
            }
            Sm3Inst::Texld { dst, coord, .. }
            | Sm3Inst::Texldl { dst, coord, .. }
            | Sm3Inst::Texldd { dst, coord, .. } => {
                let t = reduce_or4(src_taint_vec(coord, &in_taint, &r_taint)) | TAINT_OTHER;
                (dst, [t; 4])
            }
            _ => continue,
        };
        let idx = dst.reg_num as usize;
        let apply_write = |slot: &mut [u8; 4]| {
            for ch in 0..4 {
                if (dst.write_mask & (1 << ch)) != 0 {
                    if cf_depth == 0 {
                        slot[ch] = combined[ch];
                    } else {
                        slot[ch] |= combined[ch];
                    }
                }
            }
        };
        match dst.reg_type {
            Sm3RegType::Temp => {
                if let Some(slot) = r_taint.get_mut(idx) {
                    apply_write(slot);
                }
            }
            Sm3RegType::Output => {
                if let Some(slot) = o_taint.get_mut(idx) {
                    apply_write(slot);
                }
            }
            Sm3RegType::AttrOut => {
                if let Some(slot) = attr_taint.get_mut(idx) {
                    apply_write(slot);
                }
            }
            _ => {}
        }
    }

    let mut sem = Sm3AdapterSemantics::default();
    let mut color0_taint = reduce_or4(attr_taint[0]);
    let mut color1_taint = reduce_or4(attr_taint[1]);
    for (idx, (decl_opt, _)) in out_sem.iter().enumerate() {
        let Some((s, u)) = *decl_opt else {
            continue;
        };
        let channels = o_taint[idx];
        let t = reduce_or4(channels);
        match (s, u) {
            (Sm3Semantic::Color, 0) => color0_taint |= t,
            (Sm3Semantic::Color, 1) => color1_taint |= t,
            // Only treat a TEXCOORD output as pure vertex color when ALL 4 channels carry
            // exclusively `TAINT_VCOLOR` (no unwritten lanes and zero `TAINT_OTHER`,
            // `TAINT_TANGENT`, or `TAINT_NORMAL` bits).
            (Sm3Semantic::TexCoord, tc) if channels == [TAINT_VCOLOR; 4] => {
                if sem.vcolor_texcoord.is_none() {
                    sem.vcolor_texcoord = Some(tc);
                }
            }
            _ => {}
        }
    }

    if (color0_taint & TAINT_TANGENT) != 0 && (color0_taint & TAINT_VCOLOR) == 0 {
        sem.color0 = Sm3Color0Role::WorldTangent;
    } else {
        sem.color0 = Sm3Color0Role::VColor;
    }
    if (color1_taint & TAINT_VCOLOR) != 0
        && (color1_taint & (TAINT_NORMAL | TAINT_TANGENT)) == 0
    {
        sem.color1 = Sm3Color1Role::VColor;
    } else {
        sem.color1 = Sm3Color1Role::WorldNormal;
    }
    sem
}

/// Resolves [`Sm3AdapterSemantics`] for `ps_ref` by locating its paired vertex shader inside
/// `shader_map` (`vf_kind`) and inspecting its `FVertexFactory` input->output semantic flow.
fn resolve_paired_vs_semantics(
    library: &Sm3ShaderLibrary,
    shader_map: &MaterialShaderMapEntry,
    vf_kind: Sm3VertexFactoryKind,
    ps_ref: &MaterialShaderRef,
) -> Sm3AdapterSemantics {
    let mesh = candidate_vf_names(vf_kind)
        .iter()
        .find_map(|vf| {
            shader_map
                .mesh_shader_maps
                .iter()
                .find(|m| {
                    m.vertex_factory_type == *vf
                        && m.shaders.iter().any(|s| s.shader_id == ps_ref.shader_id)
                })
        })
        .or_else(|| find_mesh_shader_map_for_vf(shader_map, vf_kind));
    let Some(mesh) = mesh else {
        return Sm3AdapterSemantics::default();
    };
    let vs_ref = if let Some(rest) = ps_ref.shader_type.strip_prefix("TBasePassPixelShader") {
        let policy = rest
            .strip_suffix("NoSkyLight")
            .or_else(|| rest.strip_suffix("SkyLight"))
            .unwrap_or(rest);
        let exact_no_density = format!("TBasePassVertexShader{policy}FNoDensityPolicy");
        let prefix = format!("TBasePassVertexShader{policy}");
        mesh.shaders
            .iter()
            .find(|s| s.shader_type == exact_no_density)
            .or_else(|| {
                mesh.shaders
                    .iter()
                    .find(|s| s.shader_type.starts_with(&prefix))
            })
            .or_else(|| {
                mesh.shaders
                    .iter()
                    .find(|s| s.shader_type.starts_with("TBasePassVertexShader"))
            })
    } else {
        let want_vs_name = ps_ref.shader_type.replace("PixelShader", "VertexShader");
        mesh.shaders
            .iter()
            .find(|s| s.shader_type == want_vs_name)
            .or_else(|| {
                mesh.shaders
                    .iter()
                    .find(|s| s.shader_type.starts_with("TBasePassVertexShader"))
            })
    };
    let Some(vs_ref) = vs_ref else {
        return Sm3AdapterSemantics::default();
    };
    let Some(entry) = library.ref_cache.find_shader_by_id(&vs_ref.shader_id) else {
        return Sm3AdapterSemantics::default();
    };
    let bytes = library.ref_cache.shader_bytecode(entry);
    infer_adapter_semantics_from_vs(bytes)
}

/// Generates a compact, Naga-valid WGSL vertex shader adapter matching OpenWillow's instanced
/// `Vertex` + `Instance` + `VertexLight` GPU vertex buffers (`@location(0..15)`) and `@group(2)`
/// `Globals` uniform layout, emitting the EXACT `@location(k)` inter-stage varyings expected by
/// `compiled_ps` (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn generate_adapter_vs_wgsl(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    is_borealis: bool,
) -> String {
    generate_adapter_vs_wgsl_with_semantics(
        compiled_ps,
        mode,
        is_borealis,
        Sm3AdapterSemantics::default(),
    )
}

/// Extra per-instance WGSL varying locations appended by [`wrap_static_sm3_ps_wgsl`] to carry
/// per-instance `LightMapScale[0..1]` (fixing multi-instance batches whose instances carry distinct
/// cooked Lightmass scale vectors) and per-instance `ShadowMode::Occluded` sky/sun occlusion
/// without splitting batches or adding draw calls (`UNVERIFIED` against live `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StaticSm3ExtraLocations {
    pub lm_scale_0_loc: Option<u32>,
    pub lm_scale_1_loc: Option<u32>,
    pub occ_vis_loc: Option<u32>,
    /// Optional inter-stage `@location(k)` carrying per-instance `ShadowMode::Factor`
    /// (`bIsShadowFactorTexture = true` -> `1.0`) vs SDF (`0.0`) dispatch for `AdditiveSunLight`
    /// shaders declaring `DistanceFieldParameters`, so linear shadow-factor components evaluate
    /// identity `[0.0, 1.0, 1.0, 0.0]` even inside mixed batches (`UNVERIFIED`).
    pub shadow_linear_loc: Option<u32>,
}

/// Returns `true` when `compiled` declares BOTH `bEnableDistanceShadowFading` (`Bool`) and
/// `DistanceFadeParameters` (`Float4`) so UE3's whole-scene CSM distance fade can smoothly
/// replace baked static `ShadowTexture` inside the dynamic shadow radius.
pub fn ps_supports_distance_shadow_fading(compiled: &CompiledSm3Shader) -> bool {
    let has_bool = compiled.param_map.iter().any(|p| {
        p.reg_set == Sm3ParamRegSet::Bool
            && p.name.eq_ignore_ascii_case("bEnableDistanceShadowFading")
    });
    let has_params = compiled.param_map.iter().any(|p| {
        p.reg_set == Sm3ParamRegSet::Float4
            && p.name.eq_ignore_ascii_case("DistanceFadeParameters")
    });
    has_bool && has_params
}

/// Adapts compiled BL2 SM3 `LightAttenuationTexture` samples from OpenWillow's linear
/// `vec4(vis, vis, vis, vis)` resolve buffer into UE3's expected `sqrt`-encoded
/// `LightAttenuationTexture` layout (`vec4(1, 1, 1, sqrt(vis))` when `bEnableDistanceShadowFading`
/// + `DistanceFadeParameters` are present so `Square(la).rgb * lerp(Square(la).a, static_sdf, fade)`
/// equals exact linear `lerp(vis, static_sdf, fade)` without squaring penumbras or double-shadowing
/// CSM by stale static SDF inside the CSM radius; or `sqrt(vec4(vis))` when distance fade is absent
/// so `Square(la)` equals exact linear `vis`; `UNVERIFIED` against live `Borderlands2.exe`).
pub fn rewrite_light_attenuation_samples(wgsl: &str, compiled_ps: &CompiledSm3Shader) -> String {
    let Some(la_param) = compiled_ps.param_map.iter().find(|p| {
        p.reg_set == Sm3ParamRegSet::Sampler
            && p.name.eq_ignore_ascii_case("LightAttenuationTexture")
    }) else {
        return wgsl.to_string();
    };
    let slot = la_param.base_index;
    let prefixes = [
        format!("textureSample(t_s{slot}, smp_s{slot},"),
        format!("textureSampleLevel(t_s{slot}, smp_s{slot},"),
        format!("textureSampleBias(t_s{slot}, smp_s{slot},"),
        format!("textureSampleGrad(t_s{slot}, smp_s{slot},"),
    ];
    let bytes = wgsl.as_bytes();
    let mut out = String::with_capacity(wgsl.len() + 256);
    let mut cursor = 0usize;
    let mut replaced = false;

    while cursor < wgsl.len() {
        let rest = &wgsl[cursor..];
        let next_match = prefixes
            .iter()
            .filter_map(|pfx| rest.find(pfx.as_str()).map(|rel| (rel, pfx.len())))
            .min_by_key(|&(rel, _)| rel);
        let Some((rel, pfx_len)) = next_match else {
            out.push_str(rest);
            break;
        };
        let match_start = cursor + rel;
        let open_paren = match rest[rel..rel + pfx_len].find('(') {
            Some(p) => match_start + p,
            None => {
                out.push_str(&wgsl[cursor..match_start + pfx_len]);
                cursor = match_start + pfx_len;
                continue;
            }
        };
        let mut depth = 0usize;
        let mut i = open_paren;
        let mut close_paren = None;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close_paren = Some(i);
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let Some(end_paren) = close_paren else {
            out.push_str(&wgsl[cursor..]);
            break;
        };
        out.push_str(&wgsl[cursor..match_start]);
        out.push_str("_ow_decode_light_atten(");
        out.push_str(&wgsl[match_start..=end_paren]);
        out.push(')');
        cursor = end_paren + 1;
        replaced = true;
    }

    if !replaced {
        return wgsl.to_string();
    }
    let helper = if ps_supports_distance_shadow_fading(compiled_ps) {
        "fn _ow_decode_light_atten(raw: vec4<f32>) -> vec4<f32> {\n\
         \x20   return vec4<f32>(1.0, 1.0, 1.0, sqrt(clamp(raw.w, 0.0, 1.0)));\n\
         }\n"
    } else {
        "fn _ow_decode_light_atten(raw: vec4<f32>) -> vec4<f32> {\n\
         \x20   return sqrt(clamp(raw, vec4<f32>(0.0), vec4<f32>(1.0)));\n\
         }\n"
    };
    if let Some(frag_pos) = out.find("@fragment\n") {
        out.insert_str(frag_pos, helper);
        out
    } else {
        wgsl.to_string()
    }
}

/// Wraps a compiled static-mesh SM3 fragment shader emitted by [`crate::sm3_wgsl::emit_wgsl`] so:
/// 1. `BasePassTextureLm` reads per-instance `LightMapScale[0..1]` (`v.l2.xyz` / `v.l3.xyz`,
///    falling back to `sm3_c.c[..]` when an instance has `LightMode != Texture`), eliminating
///    cross-instance lightmap scale corruption on shared-atlas batches.
/// 2. Any BasePass declaring `AmbientColorAndSkyFactor` gates its `.w` sky-light factor by
///    per-instance `sun_occluded` (`0.0` for indoor `ShadowMode::Occluded` instances, `1.0`
///    outdoors), preventing outdoor `SkyLight` blue wash from bleeding through roofs.
/// 3. `AdditiveSunLight` multiplies `oC0.rgb` by per-instance `!sun_occluded` so occluded indoor
///    instances never receive direct sun even in mixed batches (`UNVERIFIED`).
pub fn wrap_static_sm3_ps_wgsl(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
) -> (String, StaticSm3ExtraLocations) {
    let mut extras = StaticSm3ExtraLocations::default();
    let mut next_loc = compiled_ps
        .inputs
        .iter()
        .filter_map(|i| i.wgsl_location)
        .max()
        .map_or(0, |m| m + 1);
    // Stay strictly below WebGPU's guaranteed 16 inter-stage shader locations.
    const MAX_EXTRA_LOC: u32 = 14;

    let mut wrapped = rewrite_light_attenuation_samples(&compiled_ps.wgsl, compiled_ps);
    let can_inject_inputs = wrapped.contains("struct FsIn {\n")
        || wrapped.contains("@fragment\nfn fs_main() -> FsOut {");
    if !can_inject_inputs {
        return (wrapped, StaticSm3ExtraLocations::default());
    }
    let mut extra_fields = String::new();
    let mut changed = false;

    if !compiled_ps.uses_relative_const && mode == Sm3AdapterMode::BasePassTextureLm {
        if let Some(lm_param) = compiled_ps.param_map.iter().find(|p| {
            p.reg_set == Sm3ParamRegSet::Float4 && p.name.eq_ignore_ascii_case("LightMapScale")
        }) {
            let lm0 = usize::from(lm_param.base_index);
            let tok0 = format!("sm3_c.c[{lm0}u]");
            if next_loc <= MAX_EXTRA_LOC && wrapped.contains(&tok0) {
                let loc0 = next_loc;
                next_loc += 1;
                extras.lm_scale_0_loc = Some(loc0);
                let _ = writeln!(extra_fields, "    @location({loc0}) _ow_lms0: vec4<f32>,");
                let repl0 = format!("select({tok0}, inp._ow_lms0, inp._ow_lms0.w > 0.5)");
                wrapped = wrapped.replace(&tok0, &repl0);
                changed = true;
            }
            if lm_param.num_registers >= 2 {
                let lm1 = lm0 + 1;
                let tok1 = format!("sm3_c.c[{lm1}u]");
                if next_loc <= MAX_EXTRA_LOC && wrapped.contains(&tok1) {
                    let loc1 = next_loc;
                    next_loc += 1;
                    extras.lm_scale_1_loc = Some(loc1);
                    let _ = writeln!(extra_fields, "    @location({loc1}) _ow_lms1: vec4<f32>,");
                    let repl1 = format!("select({tok1}, inp._ow_lms1, inp._ow_lms1.w > 0.5)");
                    wrapped = wrapped.replace(&tok1, &repl1);
                    changed = true;
                }
            }
        }
    }

    if mode == Sm3AdapterMode::AdditiveSunLight {
        const OUT_ANCHOR: &str = "res.oC0 = oC0;";
        if next_loc <= MAX_EXTRA_LOC && wrapped.contains(OUT_ANCHOR) {
            let loc = next_loc;
            next_loc += 1;
            extras.occ_vis_loc = Some(loc);
            let _ = writeln!(extra_fields, "    @location({loc}) _ow_occ_vis: f32,");
            wrapped = wrapped.replacen(
                OUT_ANCHOR,
                "res.oC0 = vec4<f32>(oC0.rgb * clamp(inp._ow_occ_vis, 0.0, 1.0), oC0.a);",
                1,
            );
            changed = true;
        }
        if !compiled_ps.uses_relative_const
            && let Some(df_param) = compiled_ps.param_map.iter().find(|p| {
                p.reg_set == Sm3ParamRegSet::Float4
                    && p.name.eq_ignore_ascii_case("DistanceFieldParameters")
            })
        {
            let df = usize::from(df_param.base_index);
            let tok = format!("sm3_c.c[{df}u]");
            if next_loc <= MAX_EXTRA_LOC && wrapped.contains(&tok) {
                let loc = next_loc;
                extras.shadow_linear_loc = Some(loc);
                let _ = writeln!(extra_fields, "    @location({loc}) _ow_sh_lin: f32,");
                let repl = format!(
                    "select({tok}, vec4<f32>(0.0, 1.0, 1.0, 0.0), inp._ow_sh_lin > 0.5)"
                );
                wrapped = wrapped.replace(&tok, &repl);
                changed = true;
            }
        }
    } else if !compiled_ps.uses_relative_const {
        if let Some(amb_param) = compiled_ps.param_map.iter().find(|p| {
            p.reg_set == Sm3ParamRegSet::Float4
                && p.name.eq_ignore_ascii_case("AmbientColorAndSkyFactor")
        }) {
            let amb = usize::from(amb_param.base_index);
            let tok = format!("sm3_c.c[{amb}u]");
            if next_loc <= MAX_EXTRA_LOC && wrapped.contains(&tok) {
                let loc = next_loc;
                extras.occ_vis_loc = Some(loc);
                let _ = writeln!(extra_fields, "    @location({loc}) _ow_occ_vis: f32,");
                let repl = format!(
                    "vec4<f32>({tok}.xyz, {tok}.w * clamp(inp._ow_occ_vis, 0.0, 1.0))"
                );
                wrapped = wrapped.replace(&tok, &repl);
                changed = true;
            }
        }
    }

    if !changed {
        return (wrapped, StaticSm3ExtraLocations::default());
    }

    if let Some(fs_in_pos) = wrapped.find("struct FsIn {\n") {
        let insert_at = fs_in_pos + "struct FsIn {\n".len();
        wrapped.insert_str(insert_at, &extra_fields);
        (wrapped, extras)
    } else if let Some(fn_pos) = wrapped.find("@fragment\nfn fs_main() -> FsOut {") {
        let replacement = format!(
            "struct FsIn {{\n{extra_fields}}}\n@fragment\nfn fs_main(inp: FsIn) -> FsOut {{"
        );
        wrapped.replace_range(
            fn_pos..fn_pos + "@fragment\nfn fs_main() -> FsOut {".len(),
            &replacement,
        );
        (wrapped, extras)
    } else {
        (wrapped, StaticSm3ExtraLocations::default())
    }
}

/// Like [`generate_adapter_vs_wgsl`], with explicit [`Sm3AdapterSemantics`] inferred from the
/// paired `FVertexFactory` vertex shader so `COLOR0` vertex color/alpha is preserved and true
/// UV-aligned per-vertex tangents (`@location(10) tangent: vec4<f32>`) drive `wt`/`wb`.
pub fn generate_adapter_vs_wgsl_with_semantics(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    is_borealis: bool,
    semantics: Sm3AdapterSemantics,
) -> String {
    generate_adapter_vs_wgsl_with_extras(
        compiled_ps,
        mode,
        is_borealis,
        semantics,
        StaticSm3ExtraLocations::default(),
    )
}

/// Returns `true` when a compiled SM3 pixel shader declares `CameraWorldPos` in its `CTAB` float4
/// parameters, signaling that UE3's paired `TBasePassVertexShader` packs `TranslatedWorldPosition`
/// (`world - camera_pos`) into `TEXCOORD4.xyz` (`clip.w` in `.w`) instead of clip-space `ScreenPosition`
/// (`UNVERIFIED` against live `Borderlands2.exe`; structural match to cooked `TBasePassVertexShader`).
#[inline]
fn ps_uses_camera_world_pos(compiled_ps: &CompiledSm3Shader) -> bool {
    compiled_ps.param_map.iter().any(|p| {
        p.reg_set == Sm3ParamRegSet::Float4 && p.name.eq_ignore_ascii_case("CameraWorldPos")
    })
}

/// Computes UE3's `TranslatedViewProjectionMatrix = view_proj * Translate(+camera_pos)` so that
/// multiplying `vec4(world - camera_pos, 1.0)` reproduces exact clip coordinates `view_proj * vec4(world, 1.0)`
/// while `TexCoord4/7.xyz + CameraWorldPos.xyz` reconstructs exact world-space coordinates (`UNVERIFIED`).
#[inline]
fn translated_view_proj(vp: Mat4, cam: [f32; 3]) -> Mat4 {
    if !cam.iter().all(|v| v.is_finite()) {
        return vp;
    }
    let mut out = vp;
    for r in 0..4 {
        out.cols[3][r] = vp.cols[0][r] * cam[0]
            + vp.cols[1][r] * cam[1]
            + vp.cols[2][r] * cam[2]
            + vp.cols[3][r];
    }
    out
}

/// Like [`generate_adapter_vs_wgsl_with_semantics`], additionally emitting per-instance
/// `LightMapScale[0..1]` and `ShadowMode::Occluded` sky/sun visibility varyings matching
/// [`wrap_static_sm3_ps_wgsl`].
pub fn generate_adapter_vs_wgsl_with_extras(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    is_borealis: bool,
    semantics: Sm3AdapterSemantics,
    extras: StaticSm3ExtraLocations,
) -> String {
    generate_adapter_vs_wgsl_with_extras_and_zones(
        compiled_ps,
        mode,
        is_borealis,
        semantics,
        extras,
        &[],
    )
}

/// Like [`generate_adapter_vs_wgsl_with_extras`], additionally injecting cooked indoor
/// roof-enclosure spheres (`indoor_zones`) for smooth `BasePassTextureLm`/`BasePassVertexLm`
/// `SkyLight` attenuation down to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`] and binary unlightmapped
/// dynamic-mover indoor occlusion (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    is_borealis: bool,
    semantics: Sm3AdapterSemantics,
    extras: StaticSm3ExtraLocations,
    indoor_zones: &[[f32; 4]],
) -> String {
    generate_adapter_vs_wgsl_with_extras_and_zones(
        compiled_ps,
        mode,
        is_borealis,
        semantics,
        extras,
        indoor_zones,
    )
}

/// Like [`generate_adapter_vs_wgsl_with_extras`], additionally checking runtime indoor
/// `ShadowMode::Occluded` bounding spheres (`[cx, cy, cz, r]`) against each instance's world
/// translation (`v.m3.xyz`) so dynamic unlightmapped movers (`LightMode::None`, `ShadowMode::None`)
/// enclosed inside indoor rooms suppress outdoor `SkyLight` and `AdditiveSunLight` (`UNVERIFIED`).
fn generate_adapter_vs_wgsl_with_extras_and_zones(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    is_borealis: bool,
    semantics: Sm3AdapterSemantics,
    extras: StaticSm3ExtraLocations,
    indoor_zones: &[[f32; 4]],
) -> String {
    let bp_tc4_translated_world = ps_uses_camera_world_pos(compiled_ps);
    let mut loc_semantics: BTreeMap<u32, (Sm3Semantic, u8)> = BTreeMap::new();
    for inp in &compiled_ps.inputs {
        if let Some(loc) = inp.wgsl_location {
            loc_semantics
                .entry(loc)
                .or_insert((inp.semantic, inp.usage_index));
        }
    }

    let mut out = String::with_capacity(2560);
    out.push_str(
        "// OpenWillow SM3 Runtime Instanced Vertex Adapter (UNVERIFIED)\n\
         struct Sm3AdapterGlobals {\n\
         \x20   view_proj: mat4x4<f32>,\n\
         \x20   sun_dir: vec4<f32>,\n\
         \x20   sun: vec4<f32>,\n\
         \x20   sky_upper: vec4<f32>,\n\
         \x20   sky_lower: vec4<f32>,\n\
         \x20   params: vec4<f32>,\n\
         \x20   camera_pos: vec4<f32>,\n\
         \x20   fog_color: vec4<f32>,\n\
         \x20   rim_color: vec4<f32>,\n\
         \x20   fog2_color_max: vec4<f32>,\n\
         \x20   fog2_params: vec4<f32>,\n\
         \x20   fog2_extra: vec4<f32>,\n\
         \x20   lightmap_tint: vec4<f32>,\n\
         \x20   shadow_view_proj: mat4x4<f32>,\n\
         \x20   shadow_params: vec4<f32>,\n\
         \x20   celestial_a: vec4<f32>,\n\
         \x20   celestial_b: vec4<f32>,\n\
         \x20   sky_tint: vec4<f32>,\n\
         \x20   tod_spec_sdf: vec4<f32>,\n\
         \x20   sdf_sky_ctrl: vec4<f32>,\n\
         \x20   sky_mat_params: vec4<f32>,\n\
         \x20   cam_fwd_ctrl: vec4<f32>,\n\
         \x20   raw_sky_upper: vec4<f32>,\n\
         \x20   raw_sky_lower: vec4<f32>,\n\
         };\n\
         @group(2) @binding(0) var<uniform> globals: Sm3AdapterGlobals;\n\
         \n\
         struct AdapterVertexIn {\n\
         \x20   @location(0) position: vec3<f32>,\n\
         \x20   @location(1) normal: vec3<f32>,\n\
         \x20   @location(2) uvs: vec4<f32>,\n\
         \x20   @location(3) m0: vec4<f32>,\n\
         \x20   @location(4) m1: vec4<f32>,\n\
         \x20   @location(5) m2: vec4<f32>,\n\
         \x20   @location(6) m3: vec4<f32>,\n\
         \x20   @location(7) n0: vec4<f32>,\n\
         \x20   @location(8) n1: vec4<f32>,\n\
         \x20   @location(9) n2: vec4<f32>,\n\
         \x20   @location(10) tangent: vec4<f32>,\n\
         \x20   @location(11) l0: vec4<f32>,\n\
         \x20   @location(12) l1: vec4<f32>,\n\
         \x20   @location(13) l2: vec4<f32>,\n\
         \x20   @location(14) l3: vec4<f32>,\n\
         \x20   @location(15) samples: vec4<u32>,\n\
         };\n\
         \n\
         struct AdapterVertexOut {\n\
         \x20   @invariant @builtin(position) clip: vec4<f32>,\n",
    );
    for &loc in loc_semantics.keys() {
        let _ = writeln!(out, "    @location({loc}) o{loc}: vec4<f32>,");
    }
    if let Some(loc0) = extras.lm_scale_0_loc {
        let _ = writeln!(out, "    @location({loc0}) o_lms0: vec4<f32>,");
    }
    if let Some(loc1) = extras.lm_scale_1_loc {
        let _ = writeln!(out, "    @location({loc1}) o_lms1: vec4<f32>,");
    }
    if let Some(loc_occ) = extras.occ_vis_loc {
        let _ = writeln!(out, "    @location({loc_occ}) o_occ_vis: f32,");
    }
    if let Some(loc_sh_lin) = extras.shadow_linear_loc {
        let _ = writeln!(out, "    @location({loc_sh_lin}) o_sh_lin: f32,");
    }
    out.push_str(
        "};\n\
         \n\
         @vertex\n\
         fn vs_main(v: AdapterVertexIn) -> AdapterVertexOut {\n\
         \x20   let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);\n\
         \x20   var world = model * vec4<f32>(v.position, 1.0);\n",
    );
    if is_borealis {
        out.push_str(
            "    let sky_t = globals.celestial_b.z;\n\
             \x20   world.z = world.z + 3000.0 * sin(6.2831853 * (2.0e-5 * world.x + 0.1 * sky_t));\n",
        );
    }
    out.push_str(
        "    let clip = globals.view_proj * world;\n\
         \x20   let nmat = mat3x3<f32>(v.n0.xyz, v.n1.xyz, v.n2.xyz);\n\
         \x20   let raw_n = nmat * v.normal;\n\
         \x20   let n_len = length(raw_n);\n\
         \x20   let wn = select(vec3<f32>(0.0, 0.0, 1.0), raw_n / max(n_len, 1e-6), n_len > 1e-6 && n_len < 1e12);\n\
         \x20   let m3 = mat3x3<f32>(v.m0.xyz, v.m1.xyz, v.m2.xyz);\n\
         \x20   let raw_t = m3 * v.tangent.xyz;\n\
         \x20   let orth_t = raw_t - wn * dot(wn, raw_t);\n\
         \x20   let t_len = length(orth_t);\n\
         \x20   let sign_z = select(-1.0, 1.0, wn.z >= 0.0);\n\
         \x20   let fb_denom = sign_z + wn.z;\n\
         \x20   let safe_fb_denom = select(fb_denom, 1.0, abs(fb_denom) < 1e-6);\n\
         \x20   let fa = -1.0 / safe_fb_denom;\n\
         \x20   let fb = wn.x * wn.y * fa;\n\
         \x20   let fb_t = vec3<f32>(1.0 + sign_z * wn.x * wn.x * fa, sign_z * fb, -sign_z * wn.x);\n\
         \x20   let wt = select(fb_t, orth_t / max(t_len, 1e-6), t_len > 1e-6 && t_len < 1e12);\n\
         \x20   let det_sign = select(1.0, -1.0, determinant(m3) < 0.0);\n\
         \x20   let t_sign = select(1.0, -1.0, v.tangent.w < 0.0) * det_sign;\n\
         \x20   let wb = cross(wn, wt) * t_sign;\n\
         \x20   let to_cam = globals.camera_pos.xyz - world.xyz;\n\
         \x20   let ts_cam = vec3<f32>(dot(wt, to_cam), dot(wb, to_cam), dot(wn, to_cam));\n\
         \x20   let ts_up = vec3<f32>(wt.z, wb.z, wn.z);\n\
         \x20   let sun_len = length(globals.sun_dir.xyz);\n\
         \x20   let sun_u = select(vec3<f32>(0.0, 0.0, 1.0), globals.sun_dir.xyz / max(sun_len, 1e-6), sun_len > 1e-6 && sun_len < 1e12);\n\
         \x20   let ts_sun = vec3<f32>(dot(wt, sun_u), dot(wb, sun_u), dot(wn, sun_u));\n\
         \x20   let inst_exp = select(1.0, globals.params.x, globals.params.x > 0.0);\n\
         \x20   let raw_s0 = unpack4x8unorm(v.samples.x).zyx;\n\
         \x20   let raw_s1 = unpack4x8unorm(v.samples.y).zyx;\n\
         \x20   let lin_s0 = select(vec3<f32>(0.0), pow(max(raw_s0, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s0 > vec3<f32>(0.0));\n\
         \x20   let lin_s1 = select(vec3<f32>(0.0), pow(max(raw_s1, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s1 > vec3<f32>(0.0));\n\
         \x20   let vlm0 = lin_s0 * max(v.l2.xyz, vec3<f32>(0.0)) * inst_exp;\n\
         \x20   let vlm1 = lin_s1 * max(v.l3.xyz, vec3<f32>(0.0)) * inst_exp;\n\
         \x20   let vlm0_luma = dot(vlm0, vec3<f32>(0.30, 0.59, 0.11));\n\
         \x20   let vlm1_luma = dot(vlm1, vec3<f32>(0.30, 0.59, 0.11));\n\
         \x20   let vlm_dom_alpha = clamp(vlm1_luma / max(vlm0_luma + vlm1_luma, 1e-6), 0.0, 1.0);\n\
         \x20   let vlm_sum = vlm0 + vlm1;\n\
         \x20   let raw_vc = unpack4x8unorm(v.samples.z).zyxw;\n\
         \x20   let has_vc = (v.samples.w & 1u) != 0u;\n\
         \x20   let vcolor = select(vec4<f32>(1.0, 1.0, 1.0, 1.0), raw_vc, has_vc);\n\
         \x20   let has_s1d = ((v.samples.w >> 1u) & 1u) != 0u;\n\
         \x20   let shadow_1d = select(1.0, f32(v.samples.w >> 16u) * (1.0 / 65535.0), has_s1d);\n\
         \x20   let uv = v.uvs.xy;\n\
         \x20   let light_uv = v.uvs.zw;\n\
         \x20   let lm_uv = light_uv * v.l0.xy + v.l0.zw;\n\
         \x20   let sh_uv = light_uv * v.l1.xy + v.l1.zw;\n\
         \x20   var out: AdapterVertexOut;\n\
         \x20   out.clip = clip;\n",
    );

    for (&loc, &(sem, idx)) in &loc_semantics {
        let expr: &str = if sem == Sm3Semantic::TexCoord && semantics.vcolor_texcoord == Some(idx) {
            "vcolor"
        } else {
            match (sem, idx, mode) {
                (Sm3Semantic::Color, 0, _) if semantics.color0 == Sm3Color0Role::WorldTangent => {
                    "vec4<f32>(wt, 0.0)"
                }
                (Sm3Semantic::Color, 0, _) => "vcolor",
                (Sm3Semantic::Color, 1, _) if semantics.color1 == Sm3Color1Role::VColor => "vcolor",
                (Sm3Semantic::Color, 1, _) => "vec4<f32>(wn, t_sign)",
                (Sm3Semantic::TexCoord, 0, _) => "vec4<f32>(uv.x, uv.y, light_uv.x, light_uv.y)",
                (Sm3Semantic::TexCoord, 1, _) => "vec4<f32>(uv.x, uv.y, light_uv.x, light_uv.y)",
                (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::BasePassTextureLm) => {
                    "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)"
                }
                (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::BasePassVertexLm) => {
                    "vec4<f32>(vlm_sum.x, vlm_sum.y, vlm_sum.z, vlm_dom_alpha)"
                }
                (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::AdditiveSunLight) => {
                    "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)"
                }
                (Sm3Semantic::TexCoord, 2, _) => "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)",
                (Sm3Semantic::TexCoord, 3, _) => "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 1.0)",
                (Sm3Semantic::TexCoord, 4, Sm3AdapterMode::AdditiveSunLight) => {
                    "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 1.0)"
                }
                (Sm3Semantic::TexCoord, 4, _) if bp_tc4_translated_world => {
                    "vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w)"
                }
                (Sm3Semantic::TexCoord, 4, _) => "clip",
                (Sm3Semantic::TexCoord, 5, Sm3AdapterMode::AdditiveSunLight) => {
                    "vec4<f32>(ts_up.x, ts_up.y, ts_up.z, shadow_1d)"
                }
                (Sm3Semantic::TexCoord, 5, _) => "vec4<f32>(ts_up.x, ts_up.y, ts_up.z, 0.0)",
                (Sm3Semantic::TexCoord, 6, Sm3AdapterMode::AdditiveSunLight) => {
                    "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 0.0)"
                }
                (Sm3Semantic::TexCoord, 6, _) => "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 0.0)",
                (Sm3Semantic::TexCoord, 7, Sm3AdapterMode::AdditiveSunLight) => {
                    "vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w)"
                }
                (Sm3Semantic::TexCoord, 7, _) => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
                _ => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
            }
        };
        let _ = writeln!(out, "    out.o{loc} = {expr};");
    }
    if extras.lm_scale_0_loc.is_some() || extras.lm_scale_1_loc.is_some() {
        out.push_str("    let has_tex_lm_flag = select(0.0, 1.0, v.l2.w > 1.5);\n");
        if extras.lm_scale_0_loc.is_some() {
            out.push_str("    out.o_lms0 = vec4<f32>(v.l2.xyz * inst_exp, has_tex_lm_flag);\n");
        }
        if extras.lm_scale_1_loc.is_some() {
            out.push_str("    out.o_lms1 = vec4<f32>(v.l3.xyz * inst_exp, has_tex_lm_flag);\n");
        }
    }
    if extras.occ_vis_loc.is_some() {
        out.push_str("    let inst_sun_occluded = v.l3.w > 2.5 && v.l3.w < 3.5;\n");
        if indoor_zones.is_empty() {
            out.push_str("    out.o_occ_vis = select(1.0, 0.0, inst_sun_occluded);\n");
        } else if matches!(
            mode,
            Sm3AdapterMode::BasePassTextureLm | Sm3AdapterMode::BasePassVertexLm
        ) {
            out.push_str("    var lm_sky_vis = 1.0;\n");
            for z in indoor_zones {
                if z.iter().all(|v| v.is_finite()) && z[3] > 0.0 {
                    let r_outer = z[3].max(200.0);
                    let r_inner = (r_outer - INDOOR_ENCLOSURE_FALLOFF_BAND_UU).max(0.0);
                    let s_in = ow_core::fmt::fmt_f(f64::from(r_inner), 3);
                    let s_out = ow_core::fmt::fmt_f(f64::from(r_outer), 3);
                    let cx = ow_core::fmt::fmt_f(f64::from(z[0]), 3);
                    let cy = ow_core::fmt::fmt_f(f64::from(z[1]), 3);
                    let cz = ow_core::fmt::fmt_f(f64::from(z[2]), 3);
                    let _ = writeln!(
                        out,
                        "    lm_sky_vis = min(lm_sky_vis, smoothstep({s_in}, {s_out}, length(world.xyz - vec3<f32>({cx}, {cy}, {cz}))));"
                    );
                }
            }
            let floor_zenith_s = ow_core::fmt::fmt_f(f64::from(INDOOR_ENCLOSED_SKYLIGHT_FLOOR), 3);
            let floor_wall_s = ow_core::fmt::fmt_f(f64::from(INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR), 3);
            let _ = writeln!(
                out,
                "    let lm_zenith = clamp(wn.z, 0.0, 1.0);\n    let lm_local_floor = mix({floor_wall_s}, {floor_zenith_s}, lm_zenith);\n    let lm_sky_factor = mix(lm_local_floor, 1.0, lm_sky_vis);\n    out.o_occ_vis = select(lm_sky_factor, 0.0, inst_sun_occluded);"
            );
        } else {
            out.push_str(
                "    var inst_indoor_occ = inst_sun_occluded;\n\
                 \x20   let inst_world_pos = select(v.m3.xyz, world.xyz, length(v.m3.xyz) < 1e-3);\n",
            );
            for z in indoor_zones {
                if z.iter().all(|v| v.is_finite()) && z[3] > 0.0 {
                    let cx = ow_core::fmt::fmt_f(f64::from(z[0]), 3);
                    let cy = ow_core::fmt::fmt_f(f64::from(z[1]), 3);
                    let cz = ow_core::fmt::fmt_f(f64::from(z[2]), 3);
                    let cr = ow_core::fmt::fmt_f(f64::from(z[3]), 3);
                    let _ = writeln!(
                        out,
                        "    if (length(inst_world_pos - vec3<f32>({cx}, {cy}, {cz})) <= {cr}) {{ inst_indoor_occ = true; }}"
                    );
                }
            }
            out.push_str("    out.o_occ_vis = select(1.0, 0.0, inst_indoor_occ);\n");
        }
    }
    if extras.shadow_linear_loc.is_some() {
        out.push_str("    out.o_sh_lin = select(0.0, 1.0, v.l3.w > 0.5 && v.l3.w < 1.5);\n");
    }
    out.push_str("    return out;\n}\n");
    out
}

// ============================================================================
// Constant Buffer Layout & Packing (`FUniformExpressionSet` + Engine `CTAB`)
// ============================================================================

/// Computes UE3's `ScreenPositionScaleBias` (`[0.5, -0.5, 0.5, 0.5]` in WebGPU/WGSL pixel-center
/// UV coordinates; `UNVERIFIED` against live `Borderlands2.exe`).
///
/// Unlike D3D9 (which needed a `+0.5 / width`, `+0.5 / height` texel-center shift in `.zw`),
/// WebGPU/WGSL rasterization already places pixel centers at half-integer coordinates so NDC
/// `[-1, 1]` maps cleanly to `[0, 1]` without per-dimension bias. `width` and `height` are
/// retained in the signature (and guarded against zero) so future sub-rect viewport scaling or
/// explicit half-texel offset support can be added without breaking callers.
pub fn compute_screen_position_scale_bias(width: u32, height: u32) -> [f32; 4] {
    if width == 0 || height == 0 {
        return [0.5, -0.5, 0.5, 0.5];
    }
    [0.5, -0.5, 0.5, 0.5]
}

/// Computes UE3's `MinZ_MaxZRatio` for reverse-Z infinite perspective (`d = near / z_view`,
/// `z_view = 1.0 / (d * z + w)` where `z = 1.0 / near` and `w = 0.0`; `UNVERIFIED`).
pub fn compute_min_z_max_z_ratio(near_plane: f32) -> [f32; 4] {
    let near = if near_plane.is_finite() && near_plane > 1e-4 {
        near_plane
    } else {
        crate::camera::NEAR
    };
    [0.0, 1.0, 1.0 / near, 0.0]
}

/// Sanitizes and packs up to `max_lights.min(SM3_MAX_DYNAMIC_LIGHTS)` finite dynamic point/spot
/// lights into the GPU `LightBuffer` format (`LIGHTS_BUFFER_BYTES`), rejecting any non-finite
/// coordinates, radii, colors, directions, or cone angles (`UNVERIFIED`).
pub fn sanitize_and_pack_sm3_dynamic_lights(
    lights: &[crate::lighting::DynamicLight],
    max_lights: usize,
) -> (Vec<u8>, usize) {
    let cap = max_lights.min(SM3_MAX_DYNAMIC_LIGHTS);
    crate::render::pack_dynamic_lights_capped(lights, cap)
}

/// Per-frame scene lighting & camera inputs passed into [`pack_sm3_constants`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy)]
pub struct Sm3FrameUniforms {
    pub view_proj: Mat4,
    /// Inverse view-projection matrix used by `SceneDepthTexture` fluid/refraction shaders.
    pub inv_view_proj: Mat4,
    /// Active HDR scene target dimensions `(width, height)` for `ScreenPositionScaleBias`.
    pub viewport_size: [u32; 2],
    /// Camera near plane (uu) for reverse-Z `MinZ_MaxZRatio`.
    pub near_plane: f32,
    pub camera_pos: [f32; 3],
    pub sun_dir: [f32; 3],
    pub sun_color: [f32; 3],
    pub sky_upper: [f32; 3],
    pub sky_lower: [f32; 3],
    pub raw_sky_upper: [f32; 3],
    pub raw_sky_lower: [f32; 3],
    pub lightmap_tint: [f32; 3],
    pub tod_specular_tint: [f32; 3],
    pub sdf_shadow_params: [f32; 3],
    /// Cooked `PostProcessSettings.RimShader_Color` linear RGB tint bound to `RimShaderColor`.
    pub rim_color: [f32; 3],
    pub exposure: f32,
    pub time_sec: f32,
    /// Whether `bReceiveDynamicShadows` should be enabled in SM3 directional light pixel shaders
    /// (`true` when `light_attenuation_pass` is active for the current frame; **UNVERIFIED**).
    pub receive_dynamic_shadows: bool,
    pub sky_time_of_day_override: Option<f32>,
    pub sky_brightness_override: Option<f32>,
    pub cloud_brightness_override: Option<f32>,
    pub cloud_cap_opacity_override: Option<f32>,
    pub sun_spot_brightness_override: Option<f32>,
    /// Live `DayNightCycle` `Aurora.p_EnableAurara` scalar override (`Some(v)` overrides defaults).
    pub enable_aurora_override: Option<f32>,
    /// Live `DayNightCycle` `Horizion_track_color_multiplier` vector override (`Some(rgb)` overrides defaults).
    pub sky_horizon_color_multiplier_override: Option<[f32; 3]>,
}

/// Linear identity `DistanceFieldParameters` (`[offset = 0.0, scale = 1.0, exponent = 1.0, 0.0]`)
/// so `pow(saturate((d + 0.0) * 1.0), 1.0) == saturate(d)` preserves cooked
/// `bIsShadowFactorTexture = true` linear shadow-factor textures verbatim (`UNVERIFIED` against
/// live `Borderlands2.exe`).
pub const LINEAR_SHADOW_FACTOR_DF_PARAMS: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// Default signed-distance-field `DistanceFieldParameters` fallback when `frame.sdf_shadow_params`
/// contains non-finite or non-positive scale/exponent lanes (`UNVERIFIED`).
pub const DEFAULT_SDF_SHADOW_DF_PARAMS: [f32; 4] = [-0.45, 10.0, 2.0, 0.0];

/// Resolves per-component `DistanceFieldParameters` (`[offset, scale, exponent, 0.0]`) for an SM3
/// directional-light pixel shader from cooked `ShadowMap2D.bIsShadowFactorTexture`
/// (`shadow_factor`) and the frame's cooked SDF parameters (`UNVERIFIED` against live
/// `Borderlands2.exe`).
///
/// - `shadow_factor = true` (`ShadowMode::Factor`): returns [`LINEAR_SHADOW_FACTOR_DF_PARAMS`]
///   (`[0.0, 1.0, 1.0, 0.0]`) so linear shadow-factor textures (`SouthernShelf_P`, `Ice_P`) are
///   never sharpened or crushed by SDF penumbra remapping.
/// - `shadow_factor = false` (`ShadowMode::DistanceField`): sanitizes and forwards
///   `frame_sdf_params` (`[P_x, P_y, P_z, 0.0]`), falling back cleanly per lane on non-finite or
///   non-positive scale/exponent inputs (`100%` bit-identical for valid finite SDF parameters on
///   `Glacial_P` and `Sanctuary_P`).
pub fn resolve_distance_field_parameters(
    shadow_factor: bool,
    frame_sdf_params: [f32; 3],
) -> [f32; 4] {
    if shadow_factor {
        return LINEAR_SHADOW_FACTOR_DF_PARAMS;
    }
    let p_x = if frame_sdf_params[0].is_finite() {
        frame_sdf_params[0]
    } else {
        DEFAULT_SDF_SHADOW_DF_PARAMS[0]
    };
    let p_y = if frame_sdf_params[1].is_finite() && frame_sdf_params[1] > 0.0 {
        frame_sdf_params[1]
    } else {
        DEFAULT_SDF_SHADOW_DF_PARAMS[1]
    };
    let p_z = if frame_sdf_params[2].is_finite() && frame_sdf_params[2] > 0.0 {
        frame_sdf_params[2]
    } else {
        DEFAULT_SDF_SHADOW_DF_PARAMS[2]
    };
    [p_x, p_y, p_z, 0.0]
}

/// Minimum residual zenith `SkyLight` factor preserved on roof-covered / indoor-enclosed
/// upward-facing lightmapped static meshes (`LightMode::Texture` / `LightMode::Vertex` not
/// tagged `ShadowMode::Occluded`) and explicit indoor-zone terrain adapters so raw outdoor
/// cobalt zenith `SkyLight` is strongly suppressed under enclosed ceilings while open-doorway
/// sky bounce and `100%` of baked `LightMapTexture2D` irradiance stay intact (`UNVERIFIED`
/// against live `Borderlands2.exe`).
pub const INDOOR_ENCLOSED_SKYLIGHT_FLOOR: f32 = 0.15;

/// Residual `SkyLight` floor for vertical walls and downward-facing soffits (`wn.z <= 0.0`)
/// inside roof-covered indoor zones, preserving indirect doorway/ground-bounce illumination
/// while upward-facing roof-occluded surfaces (`wn.z -> 1.0`) attenuate down to
/// [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`] (`UNVERIFIED` against live `Borderlands2.exe`).
pub const INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR: f32 = 0.30;

/// Calibrated indoor `SkyLight` floor for [`Sm3TerrainRuntime::build`] on roof-covered terrain
/// floors (`UNVERIFIED` against live `Borderlands2.exe`). Real UE3 `TerrainComponent` has no
/// `DynamicLightEnvironmentComponent` and keeps baked `LightMap2D` + `SkyLight`; `ORACLE-LIVE-3`
/// `Glacial_P` `ref_02` empirical checks show `0.35` starves indoor snow floors in G/B while
/// `0.55` improves `LumaMAE`, `RgbMAE`, `BlkCorr`, and `ShdRat` without regressing outdoor shots.
pub const INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR: f32 = 0.55;

/// Computes the physically motivated hemisphere/roof-occlusion `SkyLight` floor in
/// `[INDOOR_ENCLOSED_SKYLIGHT_FLOOR, INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR]` from world surface
/// normal Z (`world_normal_z`; `UNVERIFIED` against live `Borderlands2.exe`).
///
/// - Upward-facing surfaces (`world_normal_z >= 1.0`) directly facing an enclosed roof/ceiling
///   strongly suppress outdoor zenith cobalt `SkyLight` down to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`].
/// - Vertical walls and downward-facing soffits (`world_normal_z <= 0.0`) preserve subtle
///   indirect doorway/lower-hemisphere bounce at [`INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR`].
/// - Non-finite (`NaN`/`Inf`) inputs sanitize conservatively to `1.0` (zenith floor).
pub fn compute_indoor_hemisphere_skylight_floor(world_normal_z: f32) -> f32 {
    let zenith = if world_normal_z.is_finite() {
        world_normal_z.clamp(0.0, 1.0)
    } else {
        1.0
    };
    INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR
        + zenith * (INDOOR_ENCLOSED_SKYLIGHT_FLOOR - INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR)
}

/// Like [`compute_indoor_skylight_factor`], additionally weighting enclosed roof attenuation by
/// surface hemisphere orientation (`world_normal_z`) so upward-facing surfaces directly under an
/// enclosed ceiling suppress zenith cobalt `SkyLight` to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`] while
/// vertical walls/soffits preserve indirect bounce at [`INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR`] and
/// outdoor surfaces (`enclosure == 0.0`) remain strictly `1.0` (`UNVERIFIED` against live
/// `Borderlands2.exe`).
pub fn compute_indoor_skylight_factor_hemisphere(
    enclosure: f32,
    sun_shadow_occlusion: f32,
    world_normal_z: f32,
    fully_occluded: bool,
) -> f32 {
    if fully_occluded {
        return 0.0;
    }
    let enc = if enclosure.is_finite() {
        enclosure.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let occ = if sun_shadow_occlusion.is_finite() {
        sun_shadow_occlusion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let atten = (enc * occ).clamp(0.0, 1.0);
    if atten <= 0.0 {
        return 1.0;
    }
    let local_floor = compute_indoor_hemisphere_skylight_floor(world_normal_z);
    if atten >= 1.0 {
        local_floor
    } else {
        local_floor + (1.0 - atten) * (1.0 - local_floor)
    }
}

/// Width (uu) of the smooth falloff band inside each cooked indoor occlusion sphere boundary
/// (`r_inner = max(r_outer - INDOOR_ENCLOSURE_FALLOFF_BAND_UU, 0.0)`; `UNVERIFIED`).
const INDOOR_ENCLOSURE_FALLOFF_BAND_UU: f32 = 150.0;

#[inline]
fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    if !edge0.is_finite() || !edge1.is_finite() || !x.is_finite() {
        return 1.0;
    }
    let span = edge1 - edge0;
    if span <= 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Computes a smooth cooked-data-driven indoor enclosure factor in `[0.0, 1.0]` for `world_pos`
/// against `indoor_zones` (`[cx, cy, cz, r_outer]` spheres built by
/// [`compute_indoor_occlusion_zones`] from cooked `ShadowMode::Occluded` vs sun-exposed
/// lightmapped geometry; `UNVERIFIED` against live `Borderlands2.exe`).
///
/// Returns `0.0` outdoors (or for any non-finite coordinate) and ramps smoothly to `1.0` deep
/// inside an enclosed indoor zone (`dist <= max(r_outer - 150, 0)`).
pub fn compute_indoor_enclosure_factor(world_pos: [f32; 3], indoor_zones: &[[f32; 4]]) -> f32 {
    if !world_pos.iter().all(|v| v.is_finite()) || indoor_zones.is_empty() {
        return 0.0;
    }
    let mut sky_vis = 1.0f32;
    for z in indoor_zones {
        if !z.iter().all(|v| v.is_finite()) || z[3] <= 0.0 {
            continue;
        }
        let r_outer = z[3].max(200.0);
        let r_inner = (r_outer - INDOOR_ENCLOSURE_FALLOFF_BAND_UU).max(0.0);
        let dx = f64::from(world_pos[0]) - f64::from(z[0]);
        let dy = f64::from(world_pos[1]) - f64::from(z[1]);
        let dz = f64::from(world_pos[2]) - f64::from(z[2]);
        let dist = ow_core::num::sqrt_f64(dx * dx + dy * dy + dz * dz) as f32;
        sky_vis = sky_vis.min(smoothstep_f32(r_inner, r_outer, dist));
    }
    (1.0 - sky_vis).clamp(0.0, 1.0)
}

/// Computes the conservative `AmbientColorAndSkyFactor.w` `SkyLight` multiplier in `[0.0, 1.0]`
/// from cooked indoor roof-enclosure (`enclosure`) and sun-shadow occlusion
/// (`sun_shadow_occlusion`) without ever touching baked lightmap irradiance (`UNVERIFIED`
/// against live `Borderlands2.exe`).
///
/// - `fully_occluded = true` (`ShadowMode::Occluded` or indoor unlightmapped dynamic mover):
///   returns `0.0` (preserves exact existing occlusion behavior).
/// - Outdoor surfaces (`enclosure == 0.0`, even when in outdoor shadow): returns `1.0` so
///   outdoor meshes and terrain keep `100%` `SkyLight`.
/// - Roof-enclosed indoor surfaces (`enclosure > 0.0`): smoothly attenuates ONLY excessive
///   outdoor `SkyLight` down to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`] proportional to
///   `enclosure * sun_shadow_occlusion`, keeping open-doorway sky bounce and `100%` of baked
///   `LightMapTexture2D` irradiance intact.
/// - Non-finite (`NaN`/`Inf`) inputs are sanitized conservatively to `0.0` enclosure/occlusion.
pub fn compute_indoor_skylight_factor(
    enclosure: f32,
    sun_shadow_occlusion: f32,
    fully_occluded: bool,
) -> f32 {
    if fully_occluded {
        return 0.0;
    }
    let enc = if enclosure.is_finite() {
        enclosure.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let occ = if sun_shadow_occlusion.is_finite() {
        sun_shadow_occlusion.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let atten = (enc * occ).clamp(0.0, 1.0);
    if atten <= 0.0 {
        1.0
    } else if atten >= 1.0 {
        INDOOR_ENCLOSED_SKYLIGHT_FLOOR
    } else {
        INDOOR_ENCLOSED_SKYLIGHT_FLOOR + (1.0 - atten) * (1.0 - INDOOR_ENCLOSED_SKYLIGHT_FLOOR)
    }
}

fn sphere_overlaps_any_indoor_zone(sphere: [f32; 4], indoor_zones: &[[f32; 4]]) -> bool {
    if indoor_zones.is_empty() || !sphere.iter().all(|v| v.is_finite()) {
        return false;
    }
    let sr = sphere[3].max(0.0);
    indoor_zones.iter().any(|z| {
        if !z.iter().all(|v| v.is_finite()) || z[3] <= 0.0 {
            return false;
        }
        let r_outer = z[3].max(200.0);
        let dx = f64::from(sphere[0]) - f64::from(z[0]);
        let dy = f64::from(sphere[1]) - f64::from(z[1]);
        let dz = f64::from(sphere[2]) - f64::from(z[2]);
        let sum_r = f64::from(sr) + f64::from(r_outer);
        dx * dx + dy * dy + dz * dz <= sum_r * sum_r
    })
}

/// Per-draw lighting/batch overrides passed into [`pack_sm3_constants`].
#[derive(Debug, Clone, Copy)]
pub struct Sm3BatchUniforms {
    pub lightmap_scale_0: [f32; 3],
    pub lightmap_scale_1: [f32; 3],
    pub object_center_radius: [f32; 4],
    pub use_raw_sky: bool,
    pub is_sky: bool,
    pub is_borealis: bool,
    /// Whether `DayNightCycle` `Auroura` (`InterpTrackFloatMaterialParam`) drives `p_EnableAurara`
    /// on this batch (`true` for `MaterialInstanceConstant`s like `Master_ArauraBorealis_INST`,
    /// `false` for base `Engine.Material` `Master_ArauraBorealis` whose cooked `p_EnableAurara`
    /// default stays untouched by Matinee material-param tracks in UE3/BL2).
    pub aurora_matinee_target: bool,
    pub two_sided_sign: f32,
    /// When `true`, zeroes `AmbientColorAndSkyFactor.w` so indoor unlightmapped dynamic movers
    /// enclosed by `ShadowMode::Occluded` geometry do not receive outdoor `SkyLight` wash
    /// (`UNVERIFIED` host approximation matching UE3 `DynamicLightEnvironmentComponent`).
    pub sky_occluded: bool,
    /// When `true` (`ShadowMode::Factor`, cooked `ShadowMap2D.bIsShadowFactorTexture = true`),
    /// packs [`LINEAR_SHADOW_FACTOR_DF_PARAMS`] (`[0.0, 1.0, 1.0, 0.0]`) into
    /// `DistanceFieldParameters` so linear shadow-factor textures are evaluated linearly rather
    /// than remapped through signed-distance-field penumbra sharpening (`UNVERIFIED`).
    pub shadow_factor: bool,
    /// Cooked-data-driven indoor roof-enclosure factor in `[0.0, 1.0]` (`0.0` outdoors, `1.0`
    /// deep inside a roof-covered indoor zone). Smoothly attenuates ONLY
    /// `AmbientColorAndSkyFactor.w` down to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`] without touching
    /// baked lightmap irradiance (`UNVERIFIED`).
    pub indoor_sky_enclosure: f32,
}

impl Default for Sm3BatchUniforms {
    fn default() -> Self {
        Self {
            lightmap_scale_0: [1.0, 1.0, 1.0],
            lightmap_scale_1: [1.0, 1.0, 1.0],
            object_center_radius: [0.0, 0.0, 0.0, 100.0],
            use_raw_sky: false,
            is_sky: false,
            is_borealis: false,
            aurora_matinee_target: true,
            two_sided_sign: 1.0,
            sky_occluded: false,
            shadow_factor: false,
            indoor_sky_enclosure: 0.0,
        }
    }
}

struct MaterialParamLookup<'a> {
    data: &'a Sm3MaterialData,
    frame: &'a Sm3FrameUniforms,
    is_sky: bool,
    is_borealis: bool,
    aurora_matinee_target: bool,
}

impl Sm3UniformParamLookup for MaterialParamLookup<'_> {
    fn scalar_param(&self, name: &str) -> Option<f32> {
        let sky_or_aurora = self.is_sky || self.is_borealis;
        if sky_or_aurora {
            if name.eq_ignore_ascii_case("Time_of_Day") {
                // `Mat_SkyTimeOfDay_Master` computes `Periodic(Time_of_Day * 0.01)` (100-unit
                // cycle). `frame.sky_time_of_day_override` comes from `Lighting::sky_time_of_day()`
                // on `SKY_TIME_AXIS = 256.0`, so rescale ONLY the override into [0, 100); cooked
                // material `Time_of_Day` scalars are already in the shader's native domain and are
                // passed through directly (`UNVERIFIED`).
                if let Some(raw_tod) = self.frame.sky_time_of_day_override {
                    if !raw_tod.is_finite() {
                        return Some(0.0);
                    }
                    let col = raw_tod.rem_euclid(crate::material::SKY_TIME_AXIS)
                        / crate::material::SKY_TIME_AXIS;
                    return Some(col * 100.0);
                }
                let mat_tod = self
                    .data
                    .scalars
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case("Time_of_Day"))
                    .map(|&(_, v)| v)?;
                return Some(if mat_tod.is_finite() { mat_tod } else { 0.0 });
            }
            if (name.eq_ignore_ascii_case("p_EnableAurara")
                || name.eq_ignore_ascii_case("p_EnableAurora"))
                && self.aurora_matinee_target
                && let Some(v) = self.frame.enable_aurora_override
            {
                return Some(if v.is_finite() { v } else { 0.0 });
            }
            if name.eq_ignore_ascii_case("sky_brightness")
                && let Some(v) = self.frame.sky_brightness_override
                && v.is_finite()
            {
                return Some(v);
            }
            if (name.eq_ignore_ascii_case("p_CouldBrightness")
                || name.eq_ignore_ascii_case("p_CloudBrightness"))
                && let Some(v) = self.frame.cloud_brightness_override
                && v.is_finite()
            {
                return Some(v);
            }
            if name.eq_ignore_ascii_case("cloud_cap_opacity")
                && let Some(v) = self.frame.cloud_cap_opacity_override
                && v.is_finite()
            {
                return Some(v);
            }
            if name.eq_ignore_ascii_case("Sun_spot_brightness")
                && let Some(v) = self.frame.sun_spot_brightness_override
                && v.is_finite()
            {
                return Some(v);
            }
        }
        self.data
            .scalars
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|&(_, v)| v)
    }

    fn vector_param(&self, name: &str) -> Option<[f32; 4]> {
        if name.eq_ignore_ascii_case("SelectionColor") {
            return Some([0.0, 0.0, 0.0, 1.0]);
        }
        let sky_or_aurora = self.is_sky || self.is_borealis;
        if sky_or_aurora
            && (name.eq_ignore_ascii_case("Horizion_track_color_multiplier")
                || name.eq_ignore_ascii_case("Horizon_track_color_multiplier"))
        {
            // Live `DayNightCycle` override takes strict priority over static cooked defaults.
            if let Some(rgb) = self.frame.sky_horizon_color_multiplier_override
                && rgb.iter().all(|c| c.is_finite())
            {
                return Some([rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0), 1.0]);
            }
        }
        if let Some((_, v)) = self
            .data
            .vectors
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            return Some(*v);
        }
        if sky_or_aurora
            && (name.eq_ignore_ascii_case("Horizion_track_color_multiplier")
                || name.eq_ignore_ascii_case("Horizon_track_color_multiplier"))
        {
            let m = crate::render::SKY_HORIZON_TRACK_COLOR_MULT;
            return Some([m, m, m, 1.0]);
        }
        None
    }
}

/// Returns `Some((has_c, has_i, has_b, total_byte_size))` matching the `Sm3Constants` WGSL struct
/// emitted by [`crate::sm3_wgsl::emit_wgsl`], or `None` if `const_buffer_len` exceeds
/// [`MAX_CONST_ARRAY_LEN`] or byte-size arithmetic overflows.
pub fn sm3_constants_layout(compiled: &CompiledSm3Shader) -> Option<(bool, bool, bool, usize)> {
    if compiled.const_buffer_len > MAX_CONST_ARRAY_LEN {
        return None;
    }
    let has_c = !compiled.const_slots_used.is_empty() || compiled.uses_relative_const;
    let has_i = !compiled.int_regs_used.is_empty();
    let has_b = !compiled.bool_regs_used.is_empty();
    let mut bytes = 0usize;
    if has_c {
        let c_bytes = usize::try_from(compiled.const_buffer_len)
            .ok()?
            .checked_mul(16)?;
        bytes = bytes.checked_add(c_bytes)?;
    }
    if has_i {
        bytes = bytes.checked_add(16 * 16)?;
    }
    if has_b {
        bytes = bytes.checked_add(4 * 16)?;
    }
    Some((has_c, has_i, has_b, bytes))
}

fn parse_indexed_suffix(name: &str, prefix: &str) -> Option<usize> {
    let head = name.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let tail = name.get(prefix.len()..)?;
    if tail.is_empty() {
        return None;
    }
    tail.parse::<usize>().ok()
}

#[inline]
fn nonneg_finite_f32(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

/// Encodes the dominant directional light's linear RGB and peak brightness into UE3's
/// `TimeOfDayLightColor` `(norm_r, norm_g, norm_b, brightness)` layout so compiled BL2 SM3
/// pixel shaders evaluating `TimeOfDayLightColor.rgb * TimeOfDayLightColor.w / 3.0`
/// (`basepass_fog_sky_spec.md` §2.3) receive `sun_color / 3.0` (e.g.
/// `[1.0, 0.98, 0.97] * 3.0 / 3.0` on `Glacial_P` `ref_01`, scaling cleanly down at dusk/night).
#[inline]
fn pack_time_of_day_light_color(sun_color: [f32; 3]) -> [f32; 4] {
    let r = nonneg_finite_f32(sun_color[0]);
    let g = nonneg_finite_f32(sun_color[1]);
    let b = nonneg_finite_f32(sun_color[2]);
    let peak = r.max(g).max(b);
    if peak > 1e-4 {
        let inv = 1.0 / peak;
        [r * inv, g * inv, b * inv, peak]
    } else {
        [0.0, 0.0, 0.0, 0.0]
    }
}

#[inline]
fn write_sm3_c_reg(out: &mut [u8], c_len: usize, idx: usize, val: [f32; 4]) {
    if idx >= c_len {
        return;
    }
    let off = idx * 16;
    if let Some(dst) = out.get_mut(off..off + 16) {
        let clean = [
            if val[0].is_finite() { val[0] } else { 0.0 },
            if val[1].is_finite() { val[1] } else { 0.0 },
            if val[2].is_finite() { val[2] } else { 0.0 },
            if val[3].is_finite() { val[3] } else { 0.0 },
        ];
        dst[0..4].copy_from_slice(&clean[0].to_le_bytes());
        dst[4..8].copy_from_slice(&clean[1].to_le_bytes());
        dst[8..12].copy_from_slice(&clean[2].to_le_bytes());
        dst[12..16].copy_from_slice(&clean[3].to_le_bytes());
    }
}

#[inline]
fn write_sm3_b_reg(out: &mut [u8], b_offset: usize, has_b: bool, idx: usize, val: u32) {
    if !has_b || idx >= 16 {
        return;
    }
    let off = b_offset + idx * 4;
    if let Some(dst) = out.get_mut(off..off + 4) {
        dst.copy_from_slice(&val.to_le_bytes());
    }
}

const SM3_DYN_TIME: u8 = 1 << 0;
const SM3_DYN_CAMERA: u8 = 1 << 1;
const SM3_DYN_LIGHTING: u8 = 1 << 2;
const SM3_DYN_ALL: u8 = SM3_DYN_TIME | SM3_DYN_CAMERA | SM3_DYN_LIGHTING;

fn classify_uniform_expr_flags(expr: &Sm3UniformExpr, sky_or_aurora: bool) -> u8 {
    match expr {
        Sm3UniformExpr::Time | Sm3UniformExpr::RealTime => SM3_DYN_TIME,
        Sm3UniformExpr::ScalarParameter { name, .. } => {
            if sky_or_aurora
                && (name.eq_ignore_ascii_case("Time_of_Day")
                    || name.eq_ignore_ascii_case("p_EnableAurara")
                    || name.eq_ignore_ascii_case("p_EnableAurora")
                    || name.eq_ignore_ascii_case("sky_brightness")
                    || name.eq_ignore_ascii_case("p_CouldBrightness")
                    || name.eq_ignore_ascii_case("p_CloudBrightness")
                    || name.eq_ignore_ascii_case("cloud_cap_opacity")
                    || name.eq_ignore_ascii_case("Sun_spot_brightness"))
            {
                SM3_DYN_LIGHTING
            } else {
                0
            }
        }
        Sm3UniformExpr::VectorParameter { name, .. } => {
            if sky_or_aurora
                && (name.eq_ignore_ascii_case("Horizion_track_color_multiplier")
                    || name.eq_ignore_ascii_case("Horizon_track_color_multiplier"))
            {
                SM3_DYN_LIGHTING
            } else {
                0
            }
        }
        Sm3UniformExpr::Sine { input, .. }
        | Sm3UniformExpr::Periodic(input)
        | Sm3UniformExpr::Frac(input)
        | Sm3UniformExpr::Floor(input)
        | Sm3UniformExpr::Ceil(input)
        | Sm3UniformExpr::Abs(input)
        | Sm3UniformExpr::Saturate(input) => classify_uniform_expr_flags(input, sky_or_aurora),
        Sm3UniformExpr::Fmod(a, b)
        | Sm3UniformExpr::Max(a, b)
        | Sm3UniformExpr::AppendVector { a, b, .. }
        | Sm3UniformExpr::FoldedMath { a, b, .. } => {
            classify_uniform_expr_flags(a, sky_or_aurora)
                | classify_uniform_expr_flags(b, sky_or_aurora)
        }
        Sm3UniformExpr::Clamp { input, min, max } => {
            classify_uniform_expr_flags(input, sky_or_aurora)
                | classify_uniform_expr_flags(min, sky_or_aurora)
                | classify_uniform_expr_flags(max, sky_or_aurora)
        }
        Sm3UniformExpr::Constant { .. }
        | Sm3UniformExpr::Texture { .. }
        | Sm3UniformExpr::TextureParameter { .. }
        | Sm3UniformExpr::FlipBookTextureParameter { .. } => 0,
    }
}

fn sm3_frame_change_mask(prev: &Sm3FrameUniforms, curr: &Sm3FrameUniforms) -> u8 {
    let f32_eq = |a: f32, b: f32| a.to_bits() == b.to_bits();
    let arr3_eq = |a: [f32; 3], b: [f32; 3]| {
        f32_eq(a[0], b[0]) && f32_eq(a[1], b[1]) && f32_eq(a[2], b[2])
    };
    let opt_f32_eq = |a: Option<f32>, b: Option<f32>| match (a, b) {
        (Some(x), Some(y)) => f32_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    let opt_arr3_eq = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| match (a, b) {
        (Some(x), Some(y)) => arr3_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    let mat4_eq = |a: &Mat4, b: &Mat4| {
        a.cols
            .iter()
            .flatten()
            .zip(b.cols.iter().flatten())
            .all(|(&x, &y)| f32_eq(x, y))
    };

    let mut mask = 0u8;
    if !f32_eq(prev.time_sec, curr.time_sec) {
        mask |= SM3_DYN_TIME;
    }
    if !mat4_eq(&prev.view_proj, &curr.view_proj)
        || !mat4_eq(&prev.inv_view_proj, &curr.inv_view_proj)
        || prev.viewport_size != curr.viewport_size
        || !f32_eq(prev.near_plane, curr.near_plane)
        || !arr3_eq(prev.camera_pos, curr.camera_pos)
    {
        mask |= SM3_DYN_CAMERA;
    }
    if !arr3_eq(prev.sun_dir, curr.sun_dir)
        || !arr3_eq(prev.sun_color, curr.sun_color)
        || !arr3_eq(prev.sky_upper, curr.sky_upper)
        || !arr3_eq(prev.sky_lower, curr.sky_lower)
        || !arr3_eq(prev.raw_sky_upper, curr.raw_sky_upper)
        || !arr3_eq(prev.raw_sky_lower, curr.raw_sky_lower)
        || !arr3_eq(prev.lightmap_tint, curr.lightmap_tint)
        || !arr3_eq(prev.tod_specular_tint, curr.tod_specular_tint)
        || !arr3_eq(prev.sdf_shadow_params, curr.sdf_shadow_params)
        || !arr3_eq(prev.rim_color, curr.rim_color)
        || !f32_eq(prev.exposure, curr.exposure)
        || prev.receive_dynamic_shadows != curr.receive_dynamic_shadows
        || !opt_f32_eq(prev.sky_time_of_day_override, curr.sky_time_of_day_override)
        || !opt_f32_eq(prev.sky_brightness_override, curr.sky_brightness_override)
        || !opt_f32_eq(prev.cloud_brightness_override, curr.cloud_brightness_override)
        || !opt_f32_eq(prev.cloud_cap_opacity_override, curr.cloud_cap_opacity_override)
        || !opt_f32_eq(
            prev.sun_spot_brightness_override,
            curr.sun_spot_brightness_override,
        )
        || !opt_f32_eq(prev.enable_aurora_override, curr.enable_aurora_override)
        || !opt_arr3_eq(
            prev.sky_horizon_color_multiplier_override,
            curr.sky_horizon_color_multiplier_override,
        )
    {
        mask |= SM3_DYN_LIGHTING;
    }
    mask
}

/// Static load-time parameter lookup used to pre-evaluate non-time, non-sky-override
/// `FUniformExpressionSet` slots once into the staging buffer.
struct StaticMaterialParamLookup<'a> {
    data: &'a Sm3MaterialData,
    is_sky: bool,
    is_borealis: bool,
}

impl Sm3UniformParamLookup for StaticMaterialParamLookup<'_> {
    fn scalar_param(&self, name: &str) -> Option<f32> {
        let sky_or_aurora = self.is_sky || self.is_borealis;
        if sky_or_aurora && name.eq_ignore_ascii_case("Time_of_Day") {
            let mat_tod = self
                .data
                .scalars
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("Time_of_Day"))
                .map(|&(_, v)| v)?;
            return Some(if mat_tod.is_finite() { mat_tod } else { 0.0 });
        }
        self.data
            .scalars
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|&(_, v)| v)
    }

    fn vector_param(&self, name: &str) -> Option<[f32; 4]> {
        if name.eq_ignore_ascii_case("SelectionColor") {
            return Some([0.0, 0.0, 0.0, 1.0]);
        }
        if let Some((_, v)) = self
            .data
            .vectors
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            return Some(*v);
        }
        let sky_or_aurora = self.is_sky || self.is_borealis;
        if sky_or_aurora
            && (name.eq_ignore_ascii_case("Horizion_track_color_multiplier")
                || name.eq_ignore_ascii_case("Horizon_track_color_multiplier"))
        {
            let m = crate::render::SKY_HORIZON_TRACK_COLOR_MULT;
            return Some([m, m, m, 1.0]);
        }
        None
    }
}

/// Pre-compiled per-slot SM3 constant update instruction (eliminates per-frame `CTAB` string
/// comparisons and heap allocations; `UNVERIFIED` host hot-path optimization).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompiledSm3ParamSlot {
    UniformPixelVector { base: usize, expr_idx: usize },
    UniformPixelScalars { base: usize, group_idx: usize },
    UpperSkyColor { base: usize },
    LowerSkyColor { base: usize },
    GbxDominantLightmapDiffuse { base: usize },
    GbxDominantLightmapSpecular { base: usize },
    LightMapScale { base: usize, count: usize },
    LightColorAndFalloff { base: usize },
    TimeOfDayLightColor { base: usize },
    DistanceFieldParameters { base: usize },
    DistanceFadeDynamic { base: usize },
    RimShaderColor { base: usize },
    CameraWorldPos { base: usize },
    ScreenPositionScaleBias { base: usize },
    WorldIncidentLighting { base: usize },
    ViewProjectionMatrix { base: usize, count: usize },
    InvViewProjectionMatrix { base: usize, count: usize },
    MinZMaxZRatio { base: usize },
    Time { base: usize },
    BoolReceiveDynamicShadows { base: usize },
}

/// Pre-compiled static + dynamic SM3 constant packing plan built once at shader bind time.
#[derive(Debug, Clone, Default)]
struct CompiledSm3ParamPlan {
    c_len: usize,
    has_b: bool,
    b_offset: usize,
    total_bytes: usize,
    dynamic_flags: u8,
    static_c: Vec<(usize, [f32; 4])>,
    dynamic_slots: Vec<CompiledSm3ParamSlot>,
}

impl CompiledSm3ParamPlan {
    fn compile(
        compiled: &CompiledSm3Shader,
        exprs: &Sm3UniformExpressionSet,
        mat: &Sm3MaterialData,
        batch: &Sm3BatchUniforms,
    ) -> Self {
        let Some((has_c, has_i, has_b, total_bytes)) = sm3_constants_layout(compiled) else {
            return Self {
                c_len: 0,
                has_b: false,
                b_offset: 0,
                total_bytes: 0,
                dynamic_flags: 0,
                static_c: Vec::new(),
                dynamic_slots: Vec::new(),
            };
        };
        let c_len = if has_c {
            compiled.const_buffer_len as usize
        } else {
            0
        };
        let b_offset = c_len * 16 + if has_i { 16 * 16 } else { 0 };
        let sky_or_aurora = batch.is_sky || batch.is_borealis;
        let static_lookup = StaticMaterialParamLookup {
            data: mat,
            is_sky: batch.is_sky,
            is_borealis: batch.is_borealis,
        };
        let has_dist_fade = ps_supports_distance_shadow_fading(compiled);

        let mut static_c: Vec<(usize, [f32; 4])> = Vec::new();
        let mut dynamic_slots: Vec<CompiledSm3ParamSlot> = Vec::new();
        let mut dynamic_flags = 0u8;

        for param in &compiled.param_map {
            let base = usize::from(param.base_index);
            let count = usize::from(param.num_registers).max(1);
            match param.reg_set {
                Sm3ParamRegSet::Float4 => {
                    if let Some(vec_idx) = parse_indexed_suffix(&param.name, "UniformPixelVector_") {
                        let flags = exprs
                            .pixel_vectors
                            .get(vec_idx)
                            .map_or(0, |e| classify_uniform_expr_flags(e, sky_or_aurora));
                        if flags == 0 {
                            let val = exprs
                                .pixel_vectors
                                .get(vec_idx)
                                .map(|e| e.eval_vec4(&static_lookup, 0.0, 0.0))
                                .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                            static_c.push((base, val));
                        } else {
                            dynamic_flags |= flags;
                            dynamic_slots.push(CompiledSm3ParamSlot::UniformPixelVector {
                                base,
                                expr_idx: vec_idx,
                            });
                        }
                    } else if let Some(sc_group) =
                        parse_indexed_suffix(&param.name, "UniformPixelScalars_")
                    {
                        let mut flags = 0u8;
                        for lane in 0..4 {
                            if let Some(e) = exprs.pixel_scalars.get(sc_group * 4 + lane) {
                                flags |= classify_uniform_expr_flags(e, sky_or_aurora);
                            }
                        }
                        if flags == 0 {
                            let mut packed = [0.0f32; 4];
                            for lane in 0..4 {
                                if let Some(e) = exprs.pixel_scalars.get(sc_group * 4 + lane) {
                                    packed[lane] = e.eval_scalar(&static_lookup, 0.0, 0.0);
                                }
                            }
                            static_c.push((base, packed));
                        } else {
                            dynamic_flags |= flags;
                            dynamic_slots.push(CompiledSm3ParamSlot::UniformPixelScalars {
                                base,
                                group_idx: sc_group,
                            });
                        }
                    } else if param.name.eq_ignore_ascii_case("DiffuseOverrideParameter")
                        || param.name.eq_ignore_ascii_case("SpecularOverrideParameter")
                    {
                        static_c.push((base, [0.0, 0.0, 0.0, 1.0]));
                    } else if param.name.eq_ignore_ascii_case("UpperSkyColor") {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::UpperSkyColor { base });
                    } else if param.name.eq_ignore_ascii_case("LowerSkyColor") {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::LowerSkyColor { base });
                    } else if param.name.eq_ignore_ascii_case("AmbientColorAndSkyFactor") {
                        let sky_factor = compute_indoor_skylight_factor(
                            batch.indoor_sky_enclosure,
                            1.0,
                            batch.sky_occluded,
                        );
                        static_c.push((base, [0.0, 0.0, 0.0, sky_factor]));
                    } else if param
                        .name
                        .eq_ignore_ascii_case("GBXDominantLightmapDiffuseColor")
                    {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots
                            .push(CompiledSm3ParamSlot::GbxDominantLightmapDiffuse { base });
                    } else if param
                        .name
                        .eq_ignore_ascii_case("GBXDominantLightmapSpecularColor")
                    {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots
                            .push(CompiledSm3ParamSlot::GbxDominantLightmapSpecular { base });
                    } else if param.name.eq_ignore_ascii_case("LightMapScale") {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::LightMapScale { base, count });
                    } else if param.name.eq_ignore_ascii_case("LightColorAndFalloffExponent") {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::LightColorAndFalloff { base });
                    } else if param.name.eq_ignore_ascii_case("TimeOfDayLightColor") {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::TimeOfDayLightColor { base });
                    } else if param.name.eq_ignore_ascii_case("DistanceFieldParameters") {
                        if batch.shadow_factor {
                            static_c.push((base, LINEAR_SHADOW_FACTOR_DF_PARAMS));
                        } else {
                            dynamic_flags |= SM3_DYN_LIGHTING;
                            dynamic_slots
                                .push(CompiledSm3ParamSlot::DistanceFieldParameters { base });
                        }
                    } else if param.name.eq_ignore_ascii_case("DistanceFadeParameters") {
                        let cooked = mat
                            .vectors
                            .iter()
                            .find(|(n, _)| n.eq_ignore_ascii_case("DistanceFadeParameters"))
                            .map(|&(_, v)| v);
                        match cooked {
                            Some(v) if v[0].is_finite() && v[1].is_finite() && v[1] > 0.0 => {
                                static_c.push((base, v));
                            }
                            _ => {
                                dynamic_flags |= SM3_DYN_LIGHTING;
                                dynamic_slots
                                    .push(CompiledSm3ParamSlot::DistanceFadeDynamic { base });
                            }
                        }
                    } else if param.name.eq_ignore_ascii_case("RimShaderColor")
                        || param.name.eq_ignore_ascii_case("RimShader_Color")
                    {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::RimShaderColor { base });
                    } else if param.name.eq_ignore_ascii_case("CameraWorldPos") {
                        dynamic_flags |= SM3_DYN_CAMERA;
                        dynamic_slots.push(CompiledSm3ParamSlot::CameraWorldPos { base });
                    } else if param.name.eq_ignore_ascii_case("ObjectWorldPositionAndRadius") {
                        static_c.push((base, batch.object_center_radius));
                    } else if param.name.eq_ignore_ascii_case("ScreenPositionScaleBias") {
                        dynamic_flags |= SM3_DYN_CAMERA;
                        dynamic_slots.push(CompiledSm3ParamSlot::ScreenPositionScaleBias { base });
                    } else if param.name.eq_ignore_ascii_case("EncodeFloatWScaleBias") {
                        static_c.push((base, [0.0, 8192.0, 0.0, 0.0]));
                    } else if param.name.eq_ignore_ascii_case("NvStereoEnabled") {
                        static_c.push((base, [0.0, 0.0, 0.0, 0.0]));
                    } else if param.name.eq_ignore_ascii_case("TwoSidedSign") {
                        static_c.push((base, [batch.two_sided_sign; 4]));
                    } else if param.name.eq_ignore_ascii_case("DecalNearFarPlaneDistance") {
                        static_c.push((base, [0.0, 1.0, 0.0, 0.0]));
                    } else if param.name.eq_ignore_ascii_case("WorldIncidentLighting") {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots.push(CompiledSm3ParamSlot::WorldIncidentLighting { base });
                    } else if param.name.eq_ignore_ascii_case("ViewProjectionMatrix") {
                        dynamic_flags |= SM3_DYN_CAMERA;
                        dynamic_slots.push(CompiledSm3ParamSlot::ViewProjectionMatrix {
                            base,
                            count: count.min(4),
                        });
                    } else if param.name.eq_ignore_ascii_case("InvViewProjectionMatrix") {
                        dynamic_flags |= SM3_DYN_CAMERA;
                        dynamic_slots.push(CompiledSm3ParamSlot::InvViewProjectionMatrix {
                            base,
                            count: count.min(4),
                        });
                    } else if param.name.eq_ignore_ascii_case("MinZ_MaxZRatio") {
                        dynamic_flags |= SM3_DYN_CAMERA;
                        dynamic_slots.push(CompiledSm3ParamSlot::MinZMaxZRatio { base });
                    } else if param.name.eq_ignore_ascii_case("SpotDirection") {
                        static_c.push((base, [0.0, 0.0, -1.0, 0.0]));
                    } else if param.name.eq_ignore_ascii_case("SpotAngles") {
                        static_c.push((base, [0.0, 1.0, 0.0, 0.0]));
                    } else if param.name.eq_ignore_ascii_case("Time") {
                        dynamic_flags |= SM3_DYN_TIME;
                        dynamic_slots.push(CompiledSm3ParamSlot::Time { base });
                    } else if param.name.eq_ignore_ascii_case("MatInverseGamma") {
                        const INV_GAMMA: f32 = 1.0 / 2.2;
                        static_c.push((base, [INV_GAMMA, INV_GAMMA, INV_GAMMA, 1.0]));
                    } else if param.name.eq_ignore_ascii_case("LocalToWorldMatrix") {
                        let rows: [[f32; 4]; 4] = [
                            [1.0, 0.0, 0.0, 0.0],
                            [0.0, 1.0, 0.0, 0.0],
                            [0.0, 0.0, 1.0, 0.0],
                            [
                                batch.object_center_radius[0],
                                batch.object_center_radius[1],
                                batch.object_center_radius[2],
                                1.0,
                            ],
                        ];
                        for (row_idx, row) in rows.iter().take(count.min(4)).enumerate() {
                            static_c.push((base + row_idx, *row));
                        }
                    } else if param.name.eq_ignore_ascii_case("ObjectOrientation") {
                        static_c.push((base, [0.0, 0.0, 1.0, 0.0]));
                    }
                }
                Sm3ParamRegSet::Bool => {
                    if base < 16
                        && (param.name.eq_ignore_ascii_case("bReceiveDynamicShadows")
                            || (has_dist_fade
                                && param
                                    .name
                                    .eq_ignore_ascii_case("bEnableDistanceShadowFading")))
                    {
                        dynamic_flags |= SM3_DYN_LIGHTING;
                        dynamic_slots
                            .push(CompiledSm3ParamSlot::BoolReceiveDynamicShadows { base });
                    }
                }
                Sm3ParamRegSet::Int4 | Sm3ParamRegSet::Sampler => {}
            }
        }

        Self {
            c_len,
            has_b,
            b_offset,
            total_bytes,
            dynamic_flags,
            static_c,
            dynamic_slots,
        }
    }

    fn write_static(&self, out: &mut [u8]) {
        if self.total_bytes == 0 || out.len() < self.total_bytes {
            return;
        }
        out[..self.total_bytes].fill(0);
        for &(base, val) in &self.static_c {
            write_sm3_c_reg(out, self.c_len, base, val);
        }
    }

    fn pack_dynamic(
        &self,
        exprs: &Sm3UniformExpressionSet,
        mat: &Sm3MaterialData,
        frame: &Sm3FrameUniforms,
        batch: &Sm3BatchUniforms,
        out: &mut [u8],
    ) {
        if self.total_bytes == 0 || out.len() < self.total_bytes || self.dynamic_slots.is_empty() {
            return;
        }
        let lookup = MaterialParamLookup {
            data: mat,
            frame,
            is_sky: batch.is_sky,
            is_borealis: batch.is_borealis,
            aurora_matinee_target: batch.aurora_matinee_target,
        };
        let (sky_u, sky_l) = if batch.use_raw_sky {
            (frame.raw_sky_upper, frame.raw_sky_lower)
        } else {
            (frame.sky_upper, frame.sky_lower)
        };
        let exp = if frame.exposure.is_finite() && frame.exposure > 0.0 {
            frame.exposure
        } else {
            1.0
        };
        let time_sec = if frame.time_sec.is_finite() {
            frame.time_sec
        } else {
            0.0
        };
        for &slot in &self.dynamic_slots {
            match slot {
                CompiledSm3ParamSlot::UniformPixelVector { base, expr_idx } => {
                    let val = exprs
                        .pixel_vectors
                        .get(expr_idx)
                        .map(|e| e.eval_vec4(&lookup, time_sec, time_sec))
                        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                    write_sm3_c_reg(out, self.c_len, base, val);
                }
                CompiledSm3ParamSlot::UniformPixelScalars { base, group_idx } => {
                    let mut packed = [0.0f32; 4];
                    for lane in 0..4 {
                        if let Some(e) = exprs.pixel_scalars.get(group_idx * 4 + lane) {
                            packed[lane] = e.eval_scalar(&lookup, time_sec, time_sec);
                        }
                    }
                    write_sm3_c_reg(out, self.c_len, base, packed);
                }
                CompiledSm3ParamSlot::UpperSkyColor { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(sky_u[0]) * exp,
                            nonneg_finite_f32(sky_u[1]) * exp,
                            nonneg_finite_f32(sky_u[2]) * exp,
                            0.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::LowerSkyColor { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(sky_l[0]) * exp,
                            nonneg_finite_f32(sky_l[1]) * exp,
                            nonneg_finite_f32(sky_l[2]) * exp,
                            0.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::GbxDominantLightmapDiffuse { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.lightmap_tint[0]),
                            nonneg_finite_f32(frame.lightmap_tint[1]),
                            nonneg_finite_f32(frame.lightmap_tint[2]),
                            1.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::GbxDominantLightmapSpecular { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.tod_specular_tint[0]),
                            nonneg_finite_f32(frame.tod_specular_tint[1]),
                            nonneg_finite_f32(frame.tod_specular_tint[2]),
                            1.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::LightMapScale { base, count } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(batch.lightmap_scale_0[0]) * exp,
                            nonneg_finite_f32(batch.lightmap_scale_0[1]) * exp,
                            nonneg_finite_f32(batch.lightmap_scale_0[2]) * exp,
                            1.0,
                        ],
                    );
                    if count >= 2 {
                        write_sm3_c_reg(
                            out,
                            self.c_len,
                            base + 1,
                            [
                                nonneg_finite_f32(batch.lightmap_scale_1[0]) * exp,
                                nonneg_finite_f32(batch.lightmap_scale_1[1]) * exp,
                                nonneg_finite_f32(batch.lightmap_scale_1[2]) * exp,
                                1.0,
                            ],
                        );
                    }
                }
                CompiledSm3ParamSlot::LightColorAndFalloff { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.sun_color[0]) * exp,
                            nonneg_finite_f32(frame.sun_color[1]) * exp,
                            nonneg_finite_f32(frame.sun_color[2]) * exp,
                            1.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::TimeOfDayLightColor { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        pack_time_of_day_light_color(frame.sun_color),
                    );
                }
                CompiledSm3ParamSlot::DistanceFieldParameters { base } => {
                    let df_params = resolve_distance_field_parameters(
                        batch.shadow_factor,
                        frame.sdf_shadow_params,
                    );
                    write_sm3_c_reg(out, self.c_len, base, df_params);
                }
                CompiledSm3ParamSlot::DistanceFadeDynamic { base } => {
                    let fade = if frame.receive_dynamic_shadows {
                        [
                            DEFAULT_CSM_SHADOW_FADE_START_UU,
                            1.0 / DEFAULT_CSM_SHADOW_FADE_RANGE_UU,
                            0.0,
                            0.0,
                        ]
                    } else {
                        [0.0, 0.0, 0.0, 0.0]
                    };
                    write_sm3_c_reg(out, self.c_len, base, fade);
                }
                CompiledSm3ParamSlot::RimShaderColor { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.rim_color[0]),
                            nonneg_finite_f32(frame.rim_color[1]),
                            nonneg_finite_f32(frame.rim_color[2]),
                            1.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::CameraWorldPos { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            frame.camera_pos[0],
                            frame.camera_pos[1],
                            frame.camera_pos[2],
                            1.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::ScreenPositionScaleBias { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        compute_screen_position_scale_bias(
                            frame.viewport_size[0],
                            frame.viewport_size[1],
                        ),
                    );
                }
                CompiledSm3ParamSlot::WorldIncidentLighting { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.sun_color[0]) * exp,
                            nonneg_finite_f32(frame.sun_color[1]) * exp,
                            nonneg_finite_f32(frame.sun_color[2]) * exp,
                            1.0,
                        ],
                    );
                }
                CompiledSm3ParamSlot::ViewProjectionMatrix { base, count } => {
                    let tvp = translated_view_proj(frame.view_proj, frame.camera_pos);
                    for col in 0..count {
                        write_sm3_c_reg(out, self.c_len, base + col, tvp.cols[col]);
                    }
                }
                CompiledSm3ParamSlot::InvViewProjectionMatrix { base, count } => {
                    for col in 0..count {
                        write_sm3_c_reg(out, self.c_len, base + col, frame.inv_view_proj.cols[col]);
                    }
                }
                CompiledSm3ParamSlot::MinZMaxZRatio { base } => {
                    write_sm3_c_reg(
                        out,
                        self.c_len,
                        base,
                        compute_min_z_max_z_ratio(frame.near_plane),
                    );
                }
                CompiledSm3ParamSlot::Time { base } => {
                    write_sm3_c_reg(out, self.c_len, base, [time_sec; 4]);
                }
                CompiledSm3ParamSlot::BoolReceiveDynamicShadows { base } => {
                    write_sm3_b_reg(
                        out,
                        self.b_offset,
                        self.has_b,
                        base,
                        u32::from(frame.receive_dynamic_shadows),
                    );
                }
            }
        }
    }
}

/// Packs a compiled SM3 pixel shader's `Sm3Constants` buffer (`c[]`, optional `i[]`, optional `b[]`)
/// from its `CTAB` bindings, `FUniformExpressionSet`, material parameter overrides, and live frame
/// uniforms (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn pack_sm3_constants(
    compiled: &CompiledSm3Shader,
    exprs: &Sm3UniformExpressionSet,
    mat: &Sm3MaterialData,
    frame: &Sm3FrameUniforms,
    batch: &Sm3BatchUniforms,
    out: &mut [u8],
) {
    let Some((has_c, has_i, has_b, total_bytes)) = sm3_constants_layout(compiled) else {
        return;
    };
    if total_bytes == 0 || out.len() < total_bytes {
        return;
    }
    out[..total_bytes].fill(0);

    let lookup = MaterialParamLookup {
        data: mat,
        frame,
        is_sky: batch.is_sky,
        is_borealis: batch.is_borealis,
        aurora_matinee_target: batch.aurora_matinee_target,
    };
    let c_len = if has_c {
        compiled.const_buffer_len as usize
    } else {
        0
    };
    let b_offset = c_len * 16 + if has_i { 16 * 16 } else { 0 };

    let (sky_u, sky_l) = if batch.use_raw_sky {
        (frame.raw_sky_upper, frame.raw_sky_lower)
    } else {
        (frame.sky_upper, frame.sky_lower)
    };
    let exp = if frame.exposure.is_finite() && frame.exposure > 0.0 {
        frame.exposure
    } else {
        1.0
    };
    let time_sec = if frame.time_sec.is_finite() {
        frame.time_sec
    } else {
        0.0
    };

    let has_dist_fade = ps_supports_distance_shadow_fading(compiled);

    for param in &compiled.param_map {
        let base = usize::from(param.base_index);
        let count = usize::from(param.num_registers).max(1);
        match param.reg_set {
            Sm3ParamRegSet::Float4 => {
                if let Some(vec_idx) = parse_indexed_suffix(&param.name, "UniformPixelVector_") {
                    let val = exprs
                        .pixel_vectors
                        .get(vec_idx)
                        .map(|e| e.eval_vec4(&lookup, time_sec, time_sec))
                        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                    write_sm3_c_reg(out, c_len, base, val);
                } else if let Some(sc_group) =
                    parse_indexed_suffix(&param.name, "UniformPixelScalars_")
                {
                    let mut packed = [0.0f32; 4];
                    for lane in 0..4 {
                        if let Some(e) = exprs.pixel_scalars.get(sc_group * 4 + lane) {
                            packed[lane] = e.eval_scalar(&lookup, time_sec, time_sec);
                        }
                    }
                    write_sm3_c_reg(out, c_len, base, packed);
                } else if param.name.eq_ignore_ascii_case("DiffuseOverrideParameter")
                    || param.name.eq_ignore_ascii_case("SpecularOverrideParameter")
                {
                    write_sm3_c_reg(out, c_len, base, [0.0, 0.0, 0.0, 1.0]);
                } else if param.name.eq_ignore_ascii_case("UpperSkyColor") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(sky_u[0]) * exp,
                            nonneg_finite_f32(sky_u[1]) * exp,
                            nonneg_finite_f32(sky_u[2]) * exp,
                            0.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("LowerSkyColor") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(sky_l[0]) * exp,
                            nonneg_finite_f32(sky_l[1]) * exp,
                            nonneg_finite_f32(sky_l[2]) * exp,
                            0.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("AmbientColorAndSkyFactor") {
                    let sky_factor = compute_indoor_skylight_factor(
                        batch.indoor_sky_enclosure,
                        1.0,
                        batch.sky_occluded,
                    );
                    write_sm3_c_reg(out, c_len, base, [0.0, 0.0, 0.0, sky_factor]);
                } else if param.name.eq_ignore_ascii_case("GBXDominantLightmapDiffuseColor") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.lightmap_tint[0]),
                            nonneg_finite_f32(frame.lightmap_tint[1]),
                            nonneg_finite_f32(frame.lightmap_tint[2]),
                            1.0,
                        ],
                    );
                } else if param
                    .name
                    .eq_ignore_ascii_case("GBXDominantLightmapSpecularColor")
                {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.tod_specular_tint[0]),
                            nonneg_finite_f32(frame.tod_specular_tint[1]),
                            nonneg_finite_f32(frame.tod_specular_tint[2]),
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("LightMapScale") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(batch.lightmap_scale_0[0]) * exp,
                            nonneg_finite_f32(batch.lightmap_scale_0[1]) * exp,
                            nonneg_finite_f32(batch.lightmap_scale_0[2]) * exp,
                            1.0,
                        ],
                    );
                    if count >= 2 {
                        write_sm3_c_reg(
                            out,
                            c_len,
                            base + 1,
                            [
                                nonneg_finite_f32(batch.lightmap_scale_1[0]) * exp,
                                nonneg_finite_f32(batch.lightmap_scale_1[1]) * exp,
                                nonneg_finite_f32(batch.lightmap_scale_1[2]) * exp,
                                1.0,
                            ],
                        );
                    }
                } else if param.name.eq_ignore_ascii_case("LightColorAndFalloffExponent") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.sun_color[0]) * exp,
                            nonneg_finite_f32(frame.sun_color[1]) * exp,
                            nonneg_finite_f32(frame.sun_color[2]) * exp,
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("TimeOfDayLightColor") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        pack_time_of_day_light_color(frame.sun_color),
                    );
                } else if param.name.eq_ignore_ascii_case("DistanceFieldParameters") {
                    let df_params = resolve_distance_field_parameters(
                        batch.shadow_factor,
                        frame.sdf_shadow_params,
                    );
                    write_sm3_c_reg(out, c_len, base, df_params);
                } else if param.name.eq_ignore_ascii_case("DistanceFadeParameters") {
                    let cooked = mat
                        .vectors
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case("DistanceFadeParameters"))
                        .map(|&(_, v)| v);
                    let fade = match cooked {
                        Some(v) if v[0].is_finite() && v[1].is_finite() && v[1] > 0.0 => v,
                        _ if frame.receive_dynamic_shadows => [
                            DEFAULT_CSM_SHADOW_FADE_START_UU,
                            1.0 / DEFAULT_CSM_SHADOW_FADE_RANGE_UU,
                            0.0,
                            0.0,
                        ],
                        _ => [0.0, 0.0, 0.0, 0.0],
                    };
                    write_sm3_c_reg(out, c_len, base, fade);
                } else if param.name.eq_ignore_ascii_case("RimShaderColor")
                    || param.name.eq_ignore_ascii_case("RimShader_Color")
                {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.rim_color[0]),
                            nonneg_finite_f32(frame.rim_color[1]),
                            nonneg_finite_f32(frame.rim_color[2]),
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("CameraWorldPos") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            frame.camera_pos[0],
                            frame.camera_pos[1],
                            frame.camera_pos[2],
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("ObjectWorldPositionAndRadius") {
                    write_sm3_c_reg(out, c_len, base, batch.object_center_radius);
                } else if param.name.eq_ignore_ascii_case("ScreenPositionScaleBias") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        compute_screen_position_scale_bias(
                            frame.viewport_size[0],
                            frame.viewport_size[1],
                        ),
                    );
                } else if param.name.eq_ignore_ascii_case("EncodeFloatWScaleBias") {
                    // Encode constant positive depth 8192 uu -> oC0.w = +1.0 so SceneColor alpha stays opaque.
                    write_sm3_c_reg(out, c_len, base, [0.0, 8192.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("NvStereoEnabled") {
                    write_sm3_c_reg(out, c_len, base, [0.0, 0.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("TwoSidedSign") {
                    write_sm3_c_reg(out, c_len, base, [batch.two_sided_sign; 4]);
                } else if param.name.eq_ignore_ascii_case("DecalNearFarPlaneDistance") {
                    // UE3 decal projection near/far clip plane distances: compiled BL2 decal PS
                    // checks `(-Near + 0.001) >= 0` (`texkill`) and divides by `Far` (`rcp(c.y)`),
                    // so `[0.0, 1.0, 0.0, 0.0]` preserves decal fragments at full unit opacity
                    // (verified structurally against cooked BL2 decal SM3 bytecode; live `UNVERIFIED`).
                    write_sm3_c_reg(out, c_len, base, [0.0, 1.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("WorldIncidentLighting") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        [
                            nonneg_finite_f32(frame.sun_color[0]) * exp,
                            nonneg_finite_f32(frame.sun_color[1]) * exp,
                            nonneg_finite_f32(frame.sun_color[2]) * exp,
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("ViewProjectionMatrix") {
                    let tvp = translated_view_proj(frame.view_proj, frame.camera_pos);
                    for col in 0..count.min(4) {
                        write_sm3_c_reg(out, c_len, base + col, tvp.cols[col]);
                    }
                } else if param.name.eq_ignore_ascii_case("InvViewProjectionMatrix") {
                    for col in 0..count.min(4) {
                        write_sm3_c_reg(out, c_len, base + col, frame.inv_view_proj.cols[col]);
                    }
                } else if param.name.eq_ignore_ascii_case("MinZ_MaxZRatio") {
                    write_sm3_c_reg(
                        out,
                        c_len,
                        base,
                        compute_min_z_max_z_ratio(frame.near_plane),
                    );
                } else if param.name.eq_ignore_ascii_case("SpotDirection") {
                    write_sm3_c_reg(out, c_len, base, [0.0, 0.0, -1.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("SpotAngles") {
                    write_sm3_c_reg(out, c_len, base, [0.0, 1.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("Time") {
                    write_sm3_c_reg(out, c_len, base, [time_sec; 4]);
                } else if param.name.eq_ignore_ascii_case("MatInverseGamma") {
                    // UE3 inverse display gamma (`1 / 2.2`; prevents `pow(x, 0.0) = 1.0` washout; UNVERIFIED).
                    const INV_GAMMA: f32 = 1.0 / 2.2;
                    write_sm3_c_reg(out, c_len, base, [INV_GAMMA, INV_GAMMA, INV_GAMMA, 1.0]);
                } else if param.name.eq_ignore_ascii_case("LocalToWorldMatrix") {
                    // Identity 3x3 + batch world center fallback so world-space transforms never collapse to zero (UNVERIFIED).
                    let rows: [[f32; 4]; 4] = [
                        [1.0, 0.0, 0.0, 0.0],
                        [0.0, 1.0, 0.0, 0.0],
                        [0.0, 0.0, 1.0, 0.0],
                        [
                            batch.object_center_radius[0],
                            batch.object_center_radius[1],
                            batch.object_center_radius[2],
                            1.0,
                        ],
                    ];
                    for (row_idx, row) in rows.iter().take(count.min(4)).enumerate() {
                        write_sm3_c_reg(out, c_len, base + row_idx, *row);
                    }
                } else if param.name.eq_ignore_ascii_case("ObjectOrientation") {
                    // Default unit Z-up object orientation so `normalize(ObjectOrientation)` never NaNs (UNVERIFIED).
                    write_sm3_c_reg(out, c_len, base, [0.0, 0.0, 1.0, 0.0]);
                }
            }
            Sm3ParamRegSet::Bool => {
                if base < 16 {
                    let bv = if (param.name.eq_ignore_ascii_case("bReceiveDynamicShadows")
                        || (has_dist_fade
                            && param.name.eq_ignore_ascii_case("bEnableDistanceShadowFading")))
                        && frame.receive_dynamic_shadows
                    {
                        1
                    } else {
                        0
                    };
                    write_sm3_b_reg(out, b_offset, has_b, base, bv);
                }
            }
            Sm3ParamRegSet::Int4 | Sm3ParamRegSet::Sampler => {}
        }
    }
}

// ============================================================================
// Texture & Sampler Role Resolution for SM3 Pixel Shaders (`UNVERIFIED`)
// ============================================================================

/// Semantic texture binding resolved for one sampler slot `s{slot}` of a compiled SM3 PS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sm3SamplerSource {
    LightMap0,
    LightMap1,
    ShadowMap,
    /// Screen-space directional CSM shadow visibility resolve target (`LightAttenuationTexture`,
    /// `Rgba8Unorm`, linear clamp; **UNVERIFIED** against live `Borderlands2.exe`).
    LightAttenuation,
    /// Opaque HDR scene color + linear depth (in `.a`) copy target bound to translucent/refraction
    /// SM3 shaders (`SceneColorTexture`, `Rgba16Float`, linear clamp; **UNVERIFIED**).
    SceneColor,
    /// Opaque scene depth copy target bound to translucent fluid/refraction SM3 shaders
    /// (`SceneDepthTexture`, `Rgba16Float`, linear clamp; **UNVERIFIED**).
    SceneDepth,
    /// UE3 `FTerrainMaterialResource` weightmap texture (`TWeightMap*`); bound to neutral white
    /// linear when per-vertex terrain layer weights blend individual layer shaders (`UNVERIFIED`).
    TerrainWeightMap,
    MaterialTex2D {
        path: String,
        srgb: bool,
        address_u: TexAddressMode,
        address_v: TexAddressMode,
    },
    /// Real cooked `Engine.TextureCube` resolved via `PixelUE_TextureCube_*` and its 6 face
    /// `Texture2D` paths (`[PosX, NegX, PosY, NegY, PosZ, NegZ]`).
    MaterialTexCube {
        path: String,
        faces: [String; 6],
        srgb: bool,
    },
    FallbackCube,
    Fallback3D,
    FallbackWhiteLinear,
    FallbackGreySrgb,
}

fn is_linear_texture_hint(param_name: Option<&str>, tex_path: &str) -> bool {
    if let Some(p) = param_name {
        let lp = p.to_ascii_lowercase();
        if lp.contains("normal")
            || lp.contains("nrm")
            || lp.contains("mask")
            || lp.contains("noise")
            || lp.contains("caustic")
            || lp.contains("height")
            || lp.contains("alpha")
            || lp.contains("lut")
            || lp.contains("reflect")
        {
            return true;
        }
        if lp.contains("diffuse")
            || lp.contains("dif")
            || lp.contains("emissive")
            || lp.contains("emis")
            || lp.contains("transition_track")
            || lp.contains("cloud")
            || lp.contains("glow")
        {
            return false;
        }
    }
    let short = tex_path.rsplit_once(':').map_or(tex_path, |(_, t)| t);
    let lt = short.to_ascii_lowercase();
    crate::material::is_normal_name(short)
        || lt.contains("worldmap_comp")
        || lt.contains("_msk")
        || lt.contains("_mask")
        || lt.contains("noise")
        || lt.contains("caustic")
        || lt.contains("sky_multi")
        || lt.ends_with(".masks")
}

fn is_clamped_texture_hint(param_name: Option<&str>, tex_path: &str) -> bool {
    if let Some(p) = param_name
        && (p.eq_ignore_ascii_case("Transition_Track") || p.to_ascii_lowercase().contains("lut"))
    {
        return true;
    }
    let lt = tex_path.to_ascii_lowercase();
    lt.contains("transition_track") || lt.contains("colorgrading")
}

/// Resolves the [`Sm3SamplerSource`] for every sampler declared in `compiled.samplers_used`
/// using `compiled.param_map`, `exprs`, and `mat` (`UNVERIFIED`).
pub fn resolve_sampler_sources(
    compiled: &CompiledSm3Shader,
    exprs: &Sm3UniformExpressionSet,
    mat: &Sm3MaterialData,
    slot_fallback_diffuse: Option<&str>,
) -> Vec<(u16, Sm3SamplerDim, Sm3SamplerSource)> {
    let mut out = Vec::with_capacity(compiled.samplers_used.len());
    for decl in &compiled.samplers_used {
        let ctab = compiled.param_map.iter().find(|p| {
            p.reg_set == Sm3ParamRegSet::Sampler
                && decl.slot >= p.base_index
                && decl.slot < p.base_index.saturating_add(p.num_registers.max(1))
        });
        if decl.dim == Sm3SamplerDim::TexCube {
            let source = match ctab {
                Some(p) => {
                    if let Some(cube_idx) = parse_indexed_suffix(&p.name, "PixelTextureCube_")
                        .or_else(|| parse_indexed_suffix(&p.name, "PixelUE_TextureCube_"))
                    {
                        resolve_uniform_texcube_source(exprs.textures_cube.get(cube_idx), mat)
                    } else {
                        Sm3SamplerSource::FallbackCube
                    }
                }
                None => Sm3SamplerSource::FallbackCube,
            };
            out.push((decl.slot, decl.dim, source));
            continue;
        }
        if decl.dim == Sm3SamplerDim::Tex3D {
            out.push((decl.slot, decl.dim, Sm3SamplerSource::Fallback3D));
            continue;
        }
        let source = match ctab {
            Some(p) if p.name.eq_ignore_ascii_case("LightMapTextures") => {
                if decl.slot == p.base_index {
                    Sm3SamplerSource::LightMap0
                } else {
                    Sm3SamplerSource::LightMap1
                }
            }
            Some(p) if p.name.eq_ignore_ascii_case("ShadowTexture") => Sm3SamplerSource::ShadowMap,
            Some(p) if p.name.eq_ignore_ascii_case("LightAttenuationTexture") => {
                Sm3SamplerSource::LightAttenuation
            }
            Some(p) if p.name.eq_ignore_ascii_case("SceneColorTexture") => {
                Sm3SamplerSource::SceneColor
            }
            Some(p) if p.name.eq_ignore_ascii_case("SceneDepthTexture") => {
                Sm3SamplerSource::SceneDepth
            }
            Some(p) if p.name.eq_ignore_ascii_case("NvStereoFixTexture") => {
                Sm3SamplerSource::FallbackWhiteLinear
            }
            Some(p) => {
                if let Some(tex_idx) = parse_indexed_suffix(&p.name, "PixelUE_Texture2D_") {
                    resolve_uniform_tex2d_source(
                        exprs.textures_2d.get(tex_idx),
                        &exprs.textures_2d,
                        mat,
                        slot_fallback_diffuse,
                    )
                } else {
                    Sm3SamplerSource::FallbackWhiteLinear
                }
            }
            None => Sm3SamplerSource::FallbackWhiteLinear,
        };
        out.push((decl.slot, decl.dim, source));
    }
    out
}

fn lookup_cooked_tex_flags(mat: &Sm3MaterialData, path: &str) -> Option<Sm3TextureFlags> {
    if let Some((_, fl)) = mat
        .texture_flags
        .iter()
        .find(|(p, _)| p.eq_ignore_ascii_case(path))
    {
        return Some(*fl);
    }
    let short = path.rsplit_once(':').map_or(path, |(_, t)| t);
    mat.texture_flags
        .iter()
        .find(|(p, _)| {
            let ps = p.rsplit_once(':').map_or(p.as_str(), |(_, t)| t);
            ps.eq_ignore_ascii_case(short)
        })
        .map(|(_, fl)| *fl)
}

fn lookup_cooked_cube_faces<'a>(
    mat: &'a Sm3MaterialData,
    path: &str,
) -> Option<&'a ([String; 6], bool)> {
    if let Some((_, c)) = mat
        .cube_faces
        .iter()
        .find(|(p, _)| p.eq_ignore_ascii_case(path))
    {
        return Some(c);
    }
    let short = path.rsplit_once(':').map_or(path, |(_, t)| t);
    mat.cube_faces
        .iter()
        .find(|(p, _)| {
            let ps = p.rsplit_once(':').map_or(p.as_str(), |(_, t)| t);
            ps.eq_ignore_ascii_case(short)
        })
        .map(|(_, c)| c)
}

fn resolve_uniform_texcube_source(
    expr: Option<&Sm3UniformExpr>,
    mat: &Sm3MaterialData,
) -> Sm3SamplerSource {
    let tex_path: Option<&str> = match expr {
        Some(Sm3UniformExpr::TextureParameter {
            name,
            texture_index,
        }) => {
            let by_name = mat
                .named_textures
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, p)| p.as_str());
            let by_idx = usize::try_from(*texture_index)
                .ok()
                .and_then(|i| mat.cooked_textures.get(i))
                .and_then(Option::as_deref);
            by_name.or(by_idx)
        }
        Some(Sm3UniformExpr::Texture { texture_index })
        | Some(Sm3UniformExpr::FlipBookTextureParameter { texture_index }) => {
            usize::try_from(*texture_index)
                .ok()
                .and_then(|i| mat.cooked_textures.get(i))
                .and_then(Option::as_deref)
        }
        _ => None,
    };
    let Some(path) = tex_path else {
        return Sm3SamplerSource::FallbackCube;
    };
    let Some((faces, srgb)) = lookup_cooked_cube_faces(mat, path) else {
        return Sm3SamplerSource::FallbackCube;
    };
    Sm3SamplerSource::MaterialTexCube {
        path: path.to_string(),
        faces: faces.clone(),
        srgb: *srgb,
    }
}

fn is_terrain_weightmap_tex_expr(expr: &Sm3UniformExpr) -> Option<i32> {
    match expr {
        Sm3UniformExpr::TextureParameter {
            name,
            texture_index,
        } if name
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("TWeightMap")) =>
        {
            Some(*texture_index)
        }
        _ => None,
    }
}

fn resolve_cooked_tex2d_index<'a>(
    texture_index: i32,
    all_exprs: &[Sm3UniformExpr],
    mat: &'a Sm3MaterialData,
) -> Option<&'a str> {
    let raw_idx = usize::try_from(texture_index).ok()?;
    // `TMR:` (`FTerrainMaterialResource`) shaders insert `TWeightMap*` parameter slots inside
    // `uniform_expressions.textures_2d`, shifting subsequent positional `Texture { texture_index }`
    // slots past the non-weightmap cooked textures extracted from the layer's `Engine.Material`.
    let preceding_weightmaps = all_exprs
        .iter()
        .filter_map(is_terrain_weightmap_tex_expr)
        .filter(|&wm_idx| wm_idx < texture_index)
        .count();
    let adjusted_idx = raw_idx.saturating_sub(preceding_weightmaps);
    mat.cooked_textures
        .get(adjusted_idx)
        .and_then(Option::as_deref)
        .or_else(|| mat.cooked_textures.get(raw_idx).and_then(Option::as_deref))
}

fn resolve_uniform_tex2d_source(
    expr: Option<&Sm3UniformExpr>,
    all_exprs: &[Sm3UniformExpr],
    mat: &Sm3MaterialData,
    slot_fallback_diffuse: Option<&str>,
) -> Sm3SamplerSource {
    let (param_name, tex_path): (Option<&str>, Option<&str>) = match expr {
        Some(Sm3UniformExpr::TextureParameter {
            name,
            texture_index,
        }) => {
            if name
                .get(..10)
                .is_some_and(|p| p.eq_ignore_ascii_case("TWeightMap"))
            {
                return Sm3SamplerSource::TerrainWeightMap;
            }
            let by_name = mat
                .named_textures
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, p)| p.as_str());
            let by_idx = resolve_cooked_tex2d_index(*texture_index, all_exprs, mat);
            (Some(name.as_str()), by_name.or(by_idx))
        }
        Some(Sm3UniformExpr::Texture { texture_index })
        | Some(Sm3UniformExpr::FlipBookTextureParameter { texture_index }) => {
            let by_idx = resolve_cooked_tex2d_index(*texture_index, all_exprs, mat);
            (None, by_idx)
        }
        _ => (None, slot_fallback_diffuse),
    };
    let Some(path) = tex_path.or(slot_fallback_diffuse) else {
        return Sm3SamplerSource::FallbackGreySrgb;
    };
    // Prefer cooked `Texture2D.{SRGB, AddressX, AddressY}` flags; fall back to substring
    // heuristics ONLY when cooked flags were unavailable for this texture.
    let (srgb, address_u, address_v) = if let Some(fl) = lookup_cooked_tex_flags(mat, path) {
        (fl.srgb, fl.address_u, fl.address_v)
    } else {
        let linear = is_linear_texture_hint(param_name, path);
        let clamped = is_clamped_texture_hint(param_name, path);
        let mode = if clamped {
            TexAddressMode::Clamp
        } else {
            TexAddressMode::Wrap
        };
        (!linear, mode, mode)
    };
    Sm3SamplerSource::MaterialTex2D {
        path: path.to_string(),
        srgb,
        address_u,
        address_v,
    }
}

// ============================================================================
// Crash-Safe Deduplicated Pipeline Cache & Runtime Scene Execution
// ============================================================================

/// Deduplication key for compiled SM3 `wgpu::RenderPipeline`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Sm3PipelineKey {
    pub shader_id: [u8; 16],
    pub pass: Sm3PassKind,
    pub mode: Sm3AdapterMode,
    pub semantics: Sm3AdapterSemantics,
    pub two_sided: bool,
    pub mirrored: bool,
    pub is_borealis: bool,
    pub target_format: wgpu::TextureFormat,
}

fn texture_format_ord_key(fmt: wgpu::TextureFormat) -> u8 {
    match fmt {
        wgpu::TextureFormat::Rgba16Float => 0,
        wgpu::TextureFormat::Rgba8UnormSrgb => 1,
        wgpu::TextureFormat::Rgba8Unorm => 2,
        wgpu::TextureFormat::Bgra8UnormSrgb => 3,
        wgpu::TextureFormat::Bgra8Unorm => 4,
        _ => 255,
    }
}

impl PartialOrd for Sm3PipelineKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Sm3PipelineKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            self.shader_id,
            self.pass,
            self.mode,
            self.semantics,
            self.two_sided,
            self.mirrored,
            self.is_borealis,
            texture_format_ord_key(self.target_format),
        )
            .cmp(&(
                other.shader_id,
                other.pass,
                other.mode,
                other.semantics,
                other.two_sided,
                other.mirrored,
                other.is_borealis,
                texture_format_ord_key(other.target_format),
            ))
    }
}

/// One compiled, deduplicated SM3 GPU pipeline and its matching bind group layouts.
pub struct CompiledSm3Pipeline {
    pub pipeline: wgpu::RenderPipeline,
    pub uniform_layout: wgpu::BindGroupLayout,
    pub sampler_layout: wgpu::BindGroupLayout,
}

/// Device-scoped deduplicated SM3 pipeline cache compiled safely inside
/// `wgpu::ErrorFilter::Validation` scopes so any unexpected shader issue falls back cleanly.
pub struct Sm3PipelineCache {
    pipelines: DetMap<(Sm3PipelineKey, bool), Option<Arc<CompiledSm3Pipeline>>>,
    pub unique_compiled: usize,
    pub failed_compiles: usize,
}

impl Default for Sm3PipelineCache {
    fn default() -> Self {
        Self::new()
    }
}

impl Sm3PipelineCache {
    pub fn new() -> Self {
        Self {
            pipelines: DetMap::new(),
            unique_compiled: 0,
            failed_compiles: 0,
        }
    }

    /// Returns a cached [`CompiledSm3Pipeline`] for `key`, or compiles it once inside a
    /// validation error scope.
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_build(
        &mut self,
        device: &wgpu::Device,
        globals_layout: &wgpu::BindGroupLayout,
        key: Sm3PipelineKey,
        compiled_ps: &CompiledSm3Shader,
        instance_bytes: u64,
        vertex_light_bytes: u64,
        depth_format: wgpu::TextureFormat,
        front_face_normal: wgpu::FrontFace,
        front_face_mirrored: wgpu::FrontFace,
    ) -> Option<Arc<CompiledSm3Pipeline>> {
        self.get_or_build_with_indoor_zones(
            device,
            globals_layout,
            key,
            compiled_ps,
            instance_bytes,
            vertex_light_bytes,
            depth_format,
            front_face_normal,
            front_face_mirrored,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn get_or_build_with_indoor_zones(
        &mut self,
        device: &wgpu::Device,
        globals_layout: &wgpu::BindGroupLayout,
        key: Sm3PipelineKey,
        compiled_ps: &CompiledSm3Shader,
        instance_bytes: u64,
        vertex_light_bytes: u64,
        depth_format: wgpu::TextureFormat,
        front_face_normal: wgpu::FrontFace,
        front_face_mirrored: wgpu::FrontFace,
        indoor_zones: &[[f32; 4]],
    ) -> Option<Arc<CompiledSm3Pipeline>> {
        let cache_key = (key, !indoor_zones.is_empty());
        if let Some(entry) = self.pipelines.get(&cache_key) {
            return entry.clone();
        }
        let built = build_sm3_pipeline_safe(
            device,
            globals_layout,
            key,
            compiled_ps,
            instance_bytes,
            vertex_light_bytes,
            depth_format,
            front_face_normal,
            front_face_mirrored,
            indoor_zones,
        );
        if built.is_some() {
            self.unique_compiled += 1;
        } else {
            self.failed_compiles += 1;
        }
        let arc = built.map(Arc::new);
        self.pipelines.insert(cache_key, arc.clone());
        arc
    }
}

#[allow(clippy::too_many_arguments)]
fn build_sm3_pipeline_safe(
    device: &wgpu::Device,
    globals_layout: &wgpu::BindGroupLayout,
    key: Sm3PipelineKey,
    compiled_ps: &CompiledSm3Shader,
    instance_bytes: u64,
    vertex_light_bytes: u64,
    depth_format: wgpu::TextureFormat,
    front_face_normal: wgpu::FrontFace,
    front_face_mirrored: wgpu::FrontFace,
    indoor_zones: &[[f32; 4]],
) -> Option<CompiledSm3Pipeline> {
    if !is_runtime_compatible_ps_for_pass(compiled_ps, key.pass) {
        return None;
    }
    let (_, _, _, uniform_bytes) = sm3_constants_layout(compiled_ps)?;
    // Borealis Z-wave vertex displacement must never run in the Opaque Equal-depth pass because
    // `vs_depth_prepass` does not apply Borealis displacement.
    let effective_borealis = key.is_borealis && key.pass != Sm3PassKind::Opaque;
    let (ps_wgsl, extras) = wrap_static_sm3_ps_wgsl(compiled_ps, key.mode);
    let vs_wgsl = generate_adapter_vs_wgsl_with_extras_and_zones(
        compiled_ps,
        key.mode,
        effective_borealis,
        key.semantics,
        extras,
        indoor_zones,
    );

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 adapter vs"),
        source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
    });
    let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 compiled ps"),
        source: wgpu::ShaderSource::Wgsl(ps_wgsl.as_str().into()),
    });

    let uniform_entries: Vec<wgpu::BindGroupLayoutEntry> = if uniform_bytes > 0 {
        vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(uniform_bytes as u64),
            },
            count: None,
        }]
    } else {
        Vec::new()
    };
    let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sm3 ps constants layout"),
        entries: &uniform_entries,
    });

    let mut sampler_entries: Vec<wgpu::BindGroupLayoutEntry> =
        Vec::with_capacity(compiled_ps.samplers_used.len() * 2);
    for decl in &compiled_ps.samplers_used {
        let view_dimension = match decl.dim {
            Sm3SamplerDim::Tex2D => wgpu::TextureViewDimension::D2,
            Sm3SamplerDim::TexCube => wgpu::TextureViewDimension::Cube,
            Sm3SamplerDim::Tex3D => wgpu::TextureViewDimension::D3,
        };
        sampler_entries.push(wgpu::BindGroupLayoutEntry {
            binding: decl.texture_binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        });
        sampler_entries.push(wgpu::BindGroupLayoutEntry {
            binding: decl.sampler_binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    let sampler_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sm3 ps samplers layout"),
        entries: &sampler_entries,
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sm3 runtime pipeline layout"),
        bind_group_layouts: &[
            Some(&uniform_layout),
            Some(&sampler_layout),
            Some(globals_layout),
        ],
        immediate_size: 0,
    });

    let front_face = if key.mirrored {
        front_face_mirrored
    } else {
        front_face_normal
    };
    let cull_mode = (!key.two_sided && key.pass != Sm3PassKind::Sky && !key.is_borealis)
        .then_some(wgpu::Face::Back);
    let blend = match key.pass {
        Sm3PassKind::Sky | Sm3PassKind::Opaque | Sm3PassKind::Masked => wgpu::BlendState::REPLACE,
        Sm3PassKind::Translucent => wgpu::BlendState::ALPHA_BLENDING,
        Sm3PassKind::Additive | Sm3PassKind::AdditiveSun => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        },
        Sm3PassKind::Modulate => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::Zero,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        },
    };
    let (write, compare) = match key.pass {
        Sm3PassKind::Opaque | Sm3PassKind::AdditiveSun => (false, wgpu::CompareFunction::Equal),
        Sm3PassKind::Masked => (true, wgpu::CompareFunction::GreaterEqual),
        Sm3PassKind::Sky => (false, wgpu::CompareFunction::Always),
        _ => (false, wgpu::CompareFunction::GreaterEqual),
    };

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sm3 runtime material pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 12,
                            shader_location: 1,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 24,
                            shader_location: 2,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 40,
                            shader_location: 10,
                        },
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: instance_bytes,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                        7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                        11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: vertex_light_bytes,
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
            format: depth_format,
            depth_write_enabled: Some(write),
            depth_compare: Some(compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: key.target_format,
                blend: Some(blend),
                // Preserve SceneColor.a = 1.0 on opaque/sky/masked/additive-sun passes because
                // UE3 BasePass PS encodes signed SceneDepth into oC0.w (negative < 4096 uu).
                write_mask: match key.pass {
                    Sm3PassKind::Sky
                    | Sm3PassKind::Opaque
                    | Sm3PassKind::Masked
                    | Sm3PassKind::AdditiveSun => wgpu::ColorWrites::COLOR,
                    _ => wgpu::ColorWrites::ALL,
                },
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    if block_on(scope.pop()).is_some() {
        return None;
    }
    Some(CompiledSm3Pipeline {
        pipeline,
        uniform_layout,
        sampler_layout,
    })
}

/// Per-slot texture reference retained when an SM3 shader binds viewport-sized targets
/// (`LightAttenuationTexture`, `SceneColorTexture`, `SceneDepthTexture`) so `SceneRenderer`
/// can rebind individual or all viewport targets cleanly on creation or resize without ever
/// overwriting untouched slots.
#[derive(Clone)]
enum Sm3ViewportSlotRef {
    Fixed(wgpu::TextureView),
    LightAttenuation(wgpu::TextureView),
    SceneColor(wgpu::TextureView),
    SceneDepth(wgpu::TextureView),
}

#[derive(Clone)]
struct Sm3ViewportRebindPlan {
    uses_light_attenuation: bool,
    uses_scene_color: bool,
    uses_scene_depth: bool,
    slots: Vec<(
        u32,
        u32,
        Sm3ViewportSlotRef,
        TexAddressMode,
        TexAddressMode,
    )>,
}

impl Sm3ViewportRebindPlan {
    fn apply_patch(&mut self, patch: &Sm3ViewportPatch<'_>) {
        for (_, _, slot_ref, _, _) in &mut self.slots {
            match slot_ref {
                Sm3ViewportSlotRef::Fixed(_) => {}
                Sm3ViewportSlotRef::LightAttenuation(cur) => {
                    if let Some(v) = patch.light_attenuation {
                        *cur = v.clone();
                    }
                }
                Sm3ViewportSlotRef::SceneColor(cur) => {
                    if let Some(v) = patch.scene_color {
                        *cur = v.clone();
                    }
                }
                Sm3ViewportSlotRef::SceneDepth(cur) => {
                    if let Some(v) = patch.scene_depth {
                        *cur = v.clone();
                    }
                }
            }
        }
    }
}

fn tex_address_mode_idx(mode: TexAddressMode) -> usize {
    match mode {
        TexAddressMode::Wrap => 0,
        TexAddressMode::Clamp => 1,
        TexAddressMode::Mirror => 2,
    }
}

fn select_sampler_for_uv<'a>(
    u: TexAddressMode,
    v: TexAddressMode,
    repeat_sampler: &'a wgpu::Sampler,
    clamp_sampler: &'a wgpu::Sampler,
    samplers_uv: Option<&'a [wgpu::Sampler; 9]>,
) -> &'a wgpu::Sampler {
    if let Some(table) = samplers_uv {
        let idx = tex_address_mode_idx(u) * 3 + tex_address_mode_idx(v);
        if let Some(s) = table.get(idx) {
            return s;
        }
    }
    if u == TexAddressMode::Clamp || v == TexAddressMode::Clamp {
        clamp_sampler
    } else {
        repeat_sampler
    }
}

struct Sm3ViewportPatch<'a> {
    light_attenuation: Option<&'a wgpu::TextureView>,
    scene_color: Option<&'a wgpu::TextureView>,
    scene_depth: Option<&'a wgpu::TextureView>,
}

/// Active viewport-sized resolve/copy views rebound across bound SM3 draw stages on creation
/// or viewport resize.
pub struct Sm3ViewportViews<'a> {
    pub light_attenuation: &'a wgpu::TextureView,
    pub scene_color: &'a wgpu::TextureView,
    pub scene_depth: &'a wgpu::TextureView,
}

/// One bound draw-stage invocation (either BasePass or AdditiveSun) for a single `GpuBatch`.
pub struct Sm3DrawBinding {
    pub pipeline: Arc<CompiledSm3Pipeline>,
    pub uniform_group: wgpu::BindGroup,
    pub sampler_group: wgpu::BindGroup,
    /// Retained per-slot sampler plan when this shader samples viewport-sized targets
    /// (`LightAttenuationTexture`, `SceneColorTexture`, `SceneDepthTexture`).
    viewport_rebind: Option<Sm3ViewportRebindPlan>,
    #[allow(dead_code)]
    compiled_ps: Arc<CompiledSm3Shader>,
    compiled_params: CompiledSm3ParamPlan,
    pending_dirty_flags: u8,
    uniform_expressions: Sm3UniformExpressionSet,
    material_data: Sm3MaterialData,
    batch_uniforms: Sm3BatchUniforms,
    arena_offset: usize,
    uniform_bytes: usize,
}

/// Batch build descriptor passed from [`crate::render::SceneRenderer`] into [`Sm3RuntimeScene::build`].
pub struct Sm3BatchInput<'a> {
    pub batch_index: usize,
    pub material_index: Option<u32>,
    pub slot: Option<&'a MaterialSlot>,
    pub pass: Sm3PassKind,
    pub two_sided: bool,
    pub mirrored: bool,
    pub light_mode: LightMode,
    pub shadow_mode: ShadowMode,
    pub light_ok: bool,
    pub shadow_ok: bool,
    pub has_vertex_light: bool,
    pub lightmap_scale_0: [f32; 3],
    pub lightmap_scale_1: [f32; 3],
    pub object_center_radius: [f32; 4],
    pub is_borealis: bool,
    pub is_decal: bool,
    pub lm0_view: &'a wgpu::TextureView,
    pub lm1_view: &'a wgpu::TextureView,
    pub shadow_view: &'a wgpu::TextureView,
    pub slot_diffuse_path: Option<&'a str>,
}

/// Fallback GPU texture views & samplers borrowed from `SceneRenderer`'s shared resources.
pub struct Sm3FallbackViews<'a> {
    pub grey_srgb: &'a wgpu::TextureView,
    pub white_linear: &'a wgpu::TextureView,
    /// Screen-space directional CSM `LightAttenuationTexture` view (initially `white_linear`
    /// fallback until the viewport resolve target is allocated and rebound).
    pub light_attenuation: &'a wgpu::TextureView,
    /// Opaque HDR `SceneColorCopy` view (initially `grey_srgb` / neutral fallback until the
    /// viewport copy target is allocated and rebound before translucent passes).
    pub scene_color: &'a wgpu::TextureView,
    /// Opaque `SceneDepthCopy` view (initially `white_linear` fallback until the viewport copy
    /// target is allocated and rebound before translucent passes).
    pub scene_depth: &'a wgpu::TextureView,
    pub repeat_sampler: &'a wgpu::Sampler,
    pub clamp_sampler: &'a wgpu::Sampler,
    /// Optional 3×3 `(AddressX, AddressY)` sampler table indexed by `u_idx * 3 + v_idx`
    /// (`Wrap = 0, Clamp = 1, Mirror = 2`) for exact cooked `Texture2D.{AddressX, AddressY}`.
    pub samplers_uv: Option<&'a [wgpu::Sampler; 9]>,
}

impl<'a> Sm3FallbackViews<'a> {
    pub fn sampler_for(&self, u: TexAddressMode, v: TexAddressMode) -> &'a wgpu::Sampler {
        select_sampler_for_uv(u, v, self.repeat_sampler, self.clamp_sampler, self.samplers_uv)
    }
}

/// Maximum number of runtime indoor `ShadowMode::Occluded` sky-occlusion spheres emitted into
/// dynamic-mover and roof-enclosed lightmapped SM3 vertex adapters (`UNVERIFIED` host approximation).
const MAX_INDOOR_OCCLUSION_ZONES: usize = 12;

static SCENE_INDOOR_OCCLUSION_ZONES: Mutex<Vec<[f32; 4]>> = Mutex::new(Vec::new());

/// Publishes the active scene's cooked `ShadowMode::Occluded` indoor enclosure spheres so
/// [`Sm3TerrainRuntime::build`] can apply conservative roof-covered `SkyLight` attenuation
/// (clamped to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`]) without altering its public signature
/// (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn set_scene_indoor_occlusion_zones(zones: &[[f32; 4]]) {
    let clean: Vec<[f32; 4]> = zones
        .iter()
        .copied()
        .filter(|z| z.iter().all(|v| v.is_finite()) && z[3] > 0.0)
        .take(MAX_INDOOR_OCCLUSION_ZONES)
        .collect();
    match SCENE_INDOOR_OCCLUSION_ZONES.lock() {
        Ok(mut guard) => *guard = clean,
        Err(poisoned) => *poisoned.into_inner() = clean,
    }
}

/// Returns the active scene's cooked `ShadowMode::Occluded` indoor enclosure spheres (`UNVERIFIED`).
pub fn current_scene_indoor_occlusion_zones() -> Vec<[f32; 4]> {
    match SCENE_INDOOR_OCCLUSION_ZONES.lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// Computes up to [`MAX_INDOOR_OCCLUSION_ZONES`] compact world-space spheres `[cx, cy, cz, radius]`
/// enclosing strictly interior `ShadowMode::Occluded` static-mesh clusters (`>= 8` compact
/// occluded batches within `600 uu` and zero compact sun-exposed lightmapped batches within
/// `600 uu`), clamping each zone's radius strictly below the nearest sun-exposed batch minus
/// `150 uu` so outdoor movers and outdoor terrain are never affected (`UNVERIFIED`).
pub fn compute_indoor_occlusion_zones(
    occluded_spheres: &[[f32; 4]],
    open_lit_spheres: &[[f32; 4]],
) -> Vec<[f32; 4]> {
    const MAX_COMPACT_R: f32 = 600.0;
    const NEIGHBOR_R: f32 = 600.0;
    const NEIGHBOR_R2: f32 = NEIGHBOR_R * NEIGHBOR_R;
    const MIN_CLUSTER_OCC: usize = 8;
    const OPEN_CLEARANCE: f32 = 150.0;
    const MIN_ZONE_R: f32 = 250.0;
    const MAX_ZONE_R: f32 = 950.0;
    const MERGE_DIST: f32 = 700.0;

    let compact_occ: Vec<[f32; 4]> = occluded_spheres
        .iter()
        .copied()
        .filter(|s| s.iter().all(|v| v.is_finite()) && s[3] > 0.0 && s[3] <= MAX_COMPACT_R)
        .collect();
    let compact_open: Vec<[f32; 4]> = open_lit_spheres
        .iter()
        .copied()
        .filter(|s| s.iter().all(|v| v.is_finite()) && s[3] > 0.0 && s[3] <= MAX_COMPACT_R)
        .collect();

    let mut candidates: Vec<(usize, f32, [f32; 3])> = Vec::new();
    for s in &compact_occ {
        let mut occ_n = 0usize;
        for o in &compact_occ {
            let dx = o[0] - s[0];
            let dy = o[1] - s[1];
            let dz = o[2] - s[2];
            if dx * dx + dy * dy + dz * dz <= NEIGHBOR_R2 {
                occ_n += 1;
            }
        }
        if occ_n < MIN_CLUSTER_OCC {
            continue;
        }
        let mut nearest_open_d2 = f64::INFINITY;
        for op in &compact_open {
            let dx = f64::from(op[0]) - f64::from(s[0]);
            let dy = f64::from(op[1]) - f64::from(s[1]);
            let dz = f64::from(op[2]) - f64::from(s[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 < nearest_open_d2 {
                nearest_open_d2 = d2;
            }
        }
        let nearest_open = if nearest_open_d2.is_finite() {
            ow_core::num::sqrt_f64(nearest_open_d2) as f32
        } else {
            f32::INFINITY
        };
        if nearest_open <= NEIGHBOR_R {
            continue;
        }
        let safe_r = (nearest_open - OPEN_CLEARANCE).clamp(0.0, MAX_ZONE_R);
        if safe_r >= MIN_ZONE_R {
            candidates.push((occ_n, safe_r, [s[0], s[1], s[2]]));
        }
    }

    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.2[0].total_cmp(&b.2[0]))
            .then_with(|| a.2[1].total_cmp(&b.2[1]))
            .then_with(|| a.2[2].total_cmp(&b.2[2]))
    });

    const MERGE_DIST2: f32 = MERGE_DIST * MERGE_DIST;
    let mut zones: Vec<[f32; 4]> = Vec::new();
    for &(_, safe_r, pos) in &candidates {
        if zones.len() >= MAX_INDOOR_OCCLUSION_ZONES {
            break;
        }
        let overlaps_existing = zones.iter().any(|z| {
            let dx = z[0] - pos[0];
            let dy = z[1] - pos[1];
            let dz = z[2] - pos[2];
            dx * dx + dy * dy + dz * dz < MERGE_DIST2
        });
        if overlaps_existing {
            continue;
        }
        zones.push([pos[0], pos[1], pos[2], safe_r]);
    }
    zones
}

/// Returns `true` when an unlightmapped (`LightMode::None`, `ShadowMode::None`) non-decal batch
/// centered at `center` with `radius` is strictly enclosed within indoor `ShadowMode::Occluded`
/// static geometry (`>= 3` nearby occluded static batches and `0` nearby sun-exposed lightmapped
/// static batches within `450 + clamp(radius, 0..=300)` uu; `UNVERIFIED` host approximation matching
/// UE3 `DynamicLightEnvironmentComponent` indoor sky/sun occlusion).
pub fn is_unlightmapped_batch_indoor_occluded(
    center: [f32; 3],
    radius: f32,
    occluded_spheres: &[[f32; 4]],
    open_lit_spheres: &[[f32; 4]],
) -> bool {
    if !center.iter().all(|v| v.is_finite()) || !radius.is_finite() {
        return false;
    }
    if center[0].abs() < 1e-3 && center[1].abs() < 1e-3 && center[2].abs() < 1e-3 {
        return false;
    }
    let search_r = 450.0 + radius.clamp(0.0, 300.0);
    let search_r2 = search_r * search_r;
    let mut occ_near = 0usize;
    for s in occluded_spheres {
        let dx = s[0] - center[0];
        let dy = s[1] - center[1];
        let dz = s[2] - center[2];
        if dx * dx + dy * dy + dz * dz <= search_r2 {
            occ_near += 1;
        }
    }
    if occ_near < 3 {
        return false;
    }
    for s in open_lit_spheres {
        let dx = s[0] - center[0];
        let dy = s[1] - center[1];
        let dz = s[2] - center[2];
        if dx * dx + dy * dy + dz * dz <= search_r2 {
            return false;
        }
    }
    true
}

/// Complete live runtime SM3->WGSL shader binding state attached to a [`crate::render::SceneRenderer`].
///
/// Owns ONE single aligned uniform arena buffer updated in a single `queue.write_buffer` per frame,
/// deduplicated `wgpu::RenderPipeline`s, per-batch BasePass bindings, and per-batch AdditiveSun
/// bindings for lightmapped batches.
pub struct Sm3RuntimeScene {
    pub stats: Sm3BindStats,
    basepass_by_batch: Vec<Option<Sm3DrawBinding>>,
    additive_sun_by_batch: Vec<Option<Sm3DrawBinding>>,
    uniform_arena: Option<wgpu::Buffer>,
    uniform_staging: Vec<u8>,
    last_frame: Option<Sm3FrameUniforms>,
    uploaded_once: bool,
    samplers_uv: Option<[wgpu::Sampler; 9]>,
    _fallback_cube_tex: wgpu::Texture,
    _fallback_3d_tex: wgpu::Texture,
}

impl Sm3RuntimeScene {
    /// Builds live SM3->WGSL pipelines and per-batch bindings for every bindable batch in
    /// `batch_inputs`, reusing `resolve_tex_view` to share/upload `MaterialTex2D` GPU views.
    #[allow(clippy::too_many_arguments)]
    pub fn build<'a, F>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals_layout: &wgpu::BindGroupLayout,
        library: &Sm3ShaderLibrary,
        total_material_slots: usize,
        batch_inputs: &[Sm3BatchInput<'a>],
        fallbacks: &Sm3FallbackViews<'a>,
        instance_bytes: u64,
        vertex_light_bytes: u64,
        depth_format: wgpu::TextureFormat,
        front_face_normal: wgpu::FrontFace,
        front_face_mirrored: wgpu::FrontFace,
        resolve_tex_view: F,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        Self::build_with_cubes(
            device,
            queue,
            globals_layout,
            library,
            total_material_slots,
            batch_inputs,
            fallbacks,
            instance_bytes,
            vertex_light_bytes,
            depth_format,
            front_face_normal,
            front_face_mirrored,
            resolve_tex_view,
            |_, _, _| None,
        )
    }

    /// Like [`Self::build`], also accepting `resolve_cube_view` to upload real cooked
    /// `Engine.TextureCube` (`TextureViewDimension::Cube`) GPU views for `PixelUE_TextureCube_*`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_with_cubes<'a, F, FC>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals_layout: &wgpu::BindGroupLayout,
        library: &Sm3ShaderLibrary,
        total_material_slots: usize,
        batch_inputs: &[Sm3BatchInput<'a>],
        fallbacks: &Sm3FallbackViews<'a>,
        instance_bytes: u64,
        vertex_light_bytes: u64,
        depth_format: wgpu::TextureFormat,
        front_face_normal: wgpu::FrontFace,
        front_face_mirrored: wgpu::FrontFace,
        mut resolve_tex_view: F,
        mut resolve_cube_view: FC,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
        FC: FnMut(&str, &[String; 6], bool) -> Option<wgpu::TextureView>,
    {
        let t0 = Instant::now();
        let (fallback_cube_tex, fallback_cube_view) = create_fallback_cube_texture(device, queue);
        let (fallback_3d_tex, fallback_3d_view) = create_fallback_3d_texture(device, queue);

        let mut pipeline_cache = Sm3PipelineCache::new();
        let mut bound_mat_indices: BTreeSet<u32> = BTreeSet::new();
        let mut fallback_reasons: BTreeMap<u32, Sm3FallbackReason> = BTreeMap::new();
        let mut record_fallback = |mat_idx: Option<u32>, reason: Sm3FallbackReason| {
            if let Some(m) = mat_idx {
                fallback_reasons
                    .entry(m)
                    .and_modify(|prev| {
                        if reason > *prev {
                            *prev = reason;
                        }
                    })
                    .or_insert(reason);
            }
        };
        let mut seen_shader_ids: BTreeSet<[u8; 16]> = BTreeSet::new();
        let mut disk_cached_shaders = 0usize;
        let mut fresh_compiled_shaders = 0usize;
        let mut tex_view_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();
        let mut cube_view_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();
        let mut bound_cube_keys: BTreeSet<(String, bool)> = BTreeSet::new();

        let limits = device.limits();
        let min_align = usize::try_from(limits.min_uniform_buffer_offset_alignment)
            .unwrap_or(256)
            .max(16);
        let max_buffer_size = limits.max_buffer_size;
        let max_uniform_binding_size = u64::from(limits.max_uniform_buffer_binding_size);
        let mut total_arena_bytes = 0usize;

        struct PendingDraw {
            pipeline: Arc<CompiledSm3Pipeline>,
            sampler_group: wgpu::BindGroup,
            viewport_rebind: Option<Sm3ViewportRebindPlan>,
            compiled_ps: Arc<CompiledSm3Shader>,
            uniform_expressions: Sm3UniformExpressionSet,
            material_data: Sm3MaterialData,
            batch_uniforms: Sm3BatchUniforms,
            arena_offset: usize,
            uniform_bytes: usize,
            real_cube_keys: Vec<(String, bool)>,
        }

        struct PendingBatchPair {
            batch_index: usize,
            material_index: Option<u32>,
            uses_scene_copy: bool,
            base: PendingDraw,
            sun: Option<PendingDraw>,
        }

        let mut pending: Vec<PendingBatchPair> = Vec::with_capacity(batch_inputs.len());

        let mut resolve_cached_view = |path: &str, srgb: bool| -> Option<wgpu::TextureView> {
            let key = (path.to_string(), srgb);
            if let Some(existing) = tex_view_cache.get(&key) {
                return existing.clone();
            }
            let view = resolve_tex_view(path, srgb);
            tex_view_cache.insert(key, view.clone());
            view
        };
        let mut resolve_cached_cube =
            |path: &str, faces: &[String; 6], srgb: bool| -> Option<wgpu::TextureView> {
                let key = (path.to_string(), srgb);
                if let Some(existing) = cube_view_cache.get(&key) {
                    return existing.clone();
                }
                let view = resolve_cube_view(path, faces, srgb);
                cube_view_cache.insert(key, view.clone());
                view
            };

        let mut occluded_spheres: Vec<[f32; 4]> = Vec::new();
        let mut open_lit_spheres: Vec<[f32; 4]> = Vec::new();
        for input in batch_inputs {
            if input.is_decal {
                continue;
            }
            let c = input.object_center_radius;
            if !c.iter().all(|v| v.is_finite())
                || (c[0].abs() < 1e-3 && c[1].abs() < 1e-3 && c[2].abs() < 1e-3)
            {
                continue;
            }
            if input.shadow_mode == ShadowMode::Occluded {
                occluded_spheres.push(c);
            } else if input.light_mode != LightMode::None {
                open_lit_spheres.push(c);
            }
        }
        let indoor_zones = compute_indoor_occlusion_zones(&occluded_spheres, &open_lit_spheres);
        set_scene_indoor_occlusion_zones(&indoor_zones);

        for input in batch_inputs {
            let Some(slot) = input.slot else {
                record_fallback(input.material_index, Sm3FallbackReason::NoSm3Data);
                continue;
            };
            let decal_sm3_owned: Option<Sm3MaterialData>;
            let sm3_data: &Sm3MaterialData =
                if let Some(d) = slot.extra.as_deref().and_then(|e| e.sm3.as_deref()) {
                    d
                } else if input.is_decal {
                    decal_sm3_owned = crate::material::lookup_decal_sm3_data(&slot.path);
                    let Some(d) = decal_sm3_owned.as_ref() else {
                        record_fallback(input.material_index, Sm3FallbackReason::NoSm3Data);
                        continue;
                    };
                    d
                } else {
                    record_fallback(input.material_index, Sm3FallbackReason::NoSm3Data);
                    continue;
                };
            let Some(shader_map) = resolve_material_shader_map(&library.ref_cache, sm3_data) else {
                record_fallback(input.material_index, Sm3FallbackReason::NoShaderMap);
                continue;
            };

            let vf_kind = if input.is_decal {
                Sm3VertexFactoryKind::LocalDecal
            } else {
                Sm3VertexFactoryKind::Local
            };

            let is_zero_origin_dynamic = input.object_center_radius[0].abs() < 1e-3
                && input.object_center_radius[1].abs() < 1e-3
                && input.object_center_radius[2].abs() < 1e-3;
            let indoor_unlit_mover = !input.is_decal
                && input.light_mode == LightMode::None
                && input.shadow_mode == ShadowMode::None
                && is_unlightmapped_batch_indoor_occluded(
                    [
                        input.object_center_radius[0],
                        input.object_center_radius[1],
                        input.object_center_radius[2],
                    ],
                    input.object_center_radius[3],
                    &occluded_spheres,
                    &open_lit_spheres,
                );
            let is_unlit = slot.unlit
                || slot.sky.is_some()
                || input.pass == Sm3PassKind::Sky
                || input.pass == Sm3PassKind::Modulate
                || (input.is_decal && input.pass != Sm3PassKind::Masked);
            let is_tex_lm = input.light_mode == LightMode::Texture && input.light_ok;
            let is_vert_lm = input.light_mode == LightMode::Vertex && input.has_vertex_light;
            let mover_zones: &[[f32; 4]] = if !input.is_decal
                && input.light_mode == LightMode::None
                && input.shadow_mode == ShadowMode::None
                && !indoor_zones.is_empty()
                && (is_zero_origin_dynamic
                    || sphere_overlaps_any_indoor_zone(input.object_center_radius, &indoor_zones))
            {
                &indoor_zones
            } else {
                &[]
            };
            let lm_indoor_candidate = !input.is_decal
                && !is_unlit
                && (is_tex_lm || is_vert_lm)
                && !indoor_zones.is_empty()
                && (is_zero_origin_dynamic
                    || sphere_overlaps_any_indoor_zone(input.object_center_radius, &indoor_zones));
            let base_zones: &[[f32; 4]] = if !mover_zones.is_empty() || lm_indoor_candidate {
                &indoor_zones
            } else {
                &[]
            };
            // Lightmapped meshes use cooked `ShadowMap2D`/`ShadowMap1D` for direct sun; only
            // unlightmapped zero-origin dynamic movers gate `AdditiveSun` by `indoor_zones`.
            let sun_zones: &[[f32; 4]] = mover_zones;

            // For unlightmapped lit opaque/masked batches, prefer BasePass NoLightMap +
            // AdditiveSun (`TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy`)
            // when available so they receive screen-space CSM shadows via `LightAttenuationTexture`
            // (`TBasePassPixelShaderFDirectionalLightLightMapPolicySkyLight` does not sample
            // `LightAttenuationTexture`; **UNVERIFIED**). Suppress outdoor `AdditiveSun` on
            // unlightmapped dynamic movers enclosed inside `ShadowMode::Occluded` indoor rooms.
            let unlit_plus_sun = !is_unlit
                && !indoor_unlit_mover
                && !is_tex_lm
                && !is_vert_lm
                && matches!(input.pass, Sm3PassKind::Opaque | Sm3PassKind::Masked)
                && select_basepass_ps_ref_for_vf(shader_map, vf_kind, Sm3LightPolicy::NoLightMap)
                    .is_some()
                && select_additive_sun_ps_ref_for_vf(shader_map, vf_kind, ShadowMode::None, false)
                    .is_some();
            let wanted_policy = if is_unlit || indoor_unlit_mover || unlit_plus_sun {
                Sm3LightPolicy::NoLightMap
            } else if is_tex_lm {
                Sm3LightPolicy::DirectionalTextureLm
            } else if is_vert_lm {
                Sm3LightPolicy::DirectionalVertexLm
            } else {
                Sm3LightPolicy::DirectionalLit
            };
            let Some((ps_ref, eff_policy)) =
                select_basepass_ps_ref_for_vf(shader_map, vf_kind, wanted_policy)
            else {
                record_fallback(input.material_index, Sm3FallbackReason::NoVfOrBasepassPs);
                continue;
            };
            let Ok((compiled_ps, was_cached)) = library.get_or_compile_shader(&ps_ref.shader_id)
            else {
                record_fallback(input.material_index, Sm3FallbackReason::IncompatiblePs);
                continue;
            };
            if seen_shader_ids.insert(ps_ref.shader_id) {
                if was_cached {
                    disk_cached_shaders += 1;
                } else {
                    fresh_compiled_shaders += 1;
                }
            }
            if !is_runtime_compatible_ps_for_pass(&compiled_ps, input.pass) {
                record_fallback(input.material_index, Sm3FallbackReason::IncompatiblePs);
                continue;
            }
            let base_semantics =
                resolve_paired_vs_semantics(library, shader_map, vf_kind, ps_ref);
            let pkey = Sm3PipelineKey {
                shader_id: ps_ref.shader_id,
                pass: input.pass,
                mode: Sm3AdapterMode::from(eff_policy),
                semantics: base_semantics,
                two_sided: input.two_sided,
                mirrored: input.mirrored,
                is_borealis: input.is_borealis && input.pass != Sm3PassKind::Opaque,
                target_format: SCENE_HDR_FORMAT,
            };
            let Some((_, _, _, uniform_bytes)) = sm3_constants_layout(&compiled_ps) else {
                record_fallback(input.material_index, Sm3FallbackReason::IncompatiblePs);
                continue;
            };
            if (uniform_bytes as u64) > max_uniform_binding_size {
                record_fallback(input.material_index, Sm3FallbackReason::IncompatiblePs);
                continue;
            }
            let (arena_offset, next_arena_bytes) = if uniform_bytes > 0 {
                let Some(off) = align_up(total_arena_bytes, min_align) else {
                    record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                    continue;
                };
                let Some(span) = align_up(uniform_bytes, min_align) else {
                    record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                    continue;
                };
                let Some(next) = off.checked_add(span) else {
                    record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                    continue;
                };
                if (next as u64) > max_buffer_size {
                    record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                    continue;
                }
                (off, next)
            } else {
                (0, total_arena_bytes)
            };
            let Some(compiled_pipe) = pipeline_cache.get_or_build_with_indoor_zones(
                device,
                globals_layout,
                pkey,
                &compiled_ps,
                instance_bytes,
                vertex_light_bytes,
                depth_format,
                front_face_normal,
                front_face_mirrored,
                base_zones,
            ) else {
                record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                continue;
            };

            let Some((sampler_group, viewport_rebind, base_cube_keys)) =
                build_sampler_bind_group_safe(
                    device,
                    &compiled_pipe.sampler_layout,
                    &compiled_ps,
                    &shader_map.uniform_expressions,
                    sm3_data,
                    input.slot_diffuse_path,
                    input.lm0_view,
                    input.lm1_view,
                    input.shadow_view,
                    fallbacks,
                    &fallback_cube_view,
                    &fallback_3d_view,
                    &mut resolve_cached_view,
                    &mut resolve_cached_cube,
                )
            else {
                record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                continue;
            };
            let uses_scene_copy = viewport_rebind
                .as_ref()
                .is_some_and(|p| p.uses_scene_color || p.uses_scene_depth);
            let has_lm_policy = matches!(
                eff_policy,
                Sm3LightPolicy::DirectionalTextureLm | Sm3LightPolicy::DirectionalVertexLm
            );
            let aurora_matinee_target = !input.is_borealis
                || !slot
                    .path
                    .to_ascii_lowercase()
                    .ends_with(".master_arauraborealis");
            let fallback_indoor_enclosure = if lm_indoor_candidate
                && compiled_ps.uses_relative_const
                && !is_zero_origin_dynamic
            {
                compute_indoor_enclosure_factor(
                    [
                        input.object_center_radius[0],
                        input.object_center_radius[1],
                        input.object_center_radius[2],
                    ],
                    &indoor_zones,
                )
            } else {
                0.0
            };
            let batch_uniforms = Sm3BatchUniforms {
                lightmap_scale_0: input.lightmap_scale_0,
                lightmap_scale_1: input.lightmap_scale_1,
                object_center_radius: input.object_center_radius,
                use_raw_sky: has_lm_policy,
                is_sky: input.pass == Sm3PassKind::Sky,
                is_borealis: input.is_borealis,
                aurora_matinee_target,
                two_sided_sign: 1.0,
                sky_occluded: indoor_unlit_mover,
                shadow_factor: !unlit_plus_sun
                    && input.shadow_ok
                    && input.shadow_mode == ShadowMode::Factor,
                indoor_sky_enclosure: fallback_indoor_enclosure,
            };
            let base_draw = PendingDraw {
                pipeline: compiled_pipe,
                sampler_group,
                viewport_rebind,
                compiled_ps,
                uniform_expressions: shader_map.uniform_expressions.clone(),
                material_data: sm3_data.clone(),
                batch_uniforms,
                arena_offset,
                uniform_bytes,
                real_cube_keys: base_cube_keys,
            };

            let mut sun_draw: Option<(PendingDraw, usize)> = None;
            if (has_lm_policy || unlit_plus_sun)
                && matches!(input.pass, Sm3PassKind::Opaque | Sm3PassKind::Masked)
                && let Some(sun_ref) = select_additive_sun_ps_ref_for_vf(
                    shader_map,
                    vf_kind,
                    if unlit_plus_sun {
                        ShadowMode::None
                    } else {
                        input.shadow_mode
                    },
                    if unlit_plus_sun {
                        false
                    } else {
                        input.shadow_ok
                    },
                )
                && let Ok((sun_ps, sun_cached)) = library.get_or_compile_shader(&sun_ref.shader_id)
            {
                if seen_shader_ids.insert(sun_ref.shader_id) {
                    if sun_cached {
                        disk_cached_shaders += 1;
                    } else {
                        fresh_compiled_shaders += 1;
                    }
                }
                let sun_semantics =
                    resolve_paired_vs_semantics(library, shader_map, vf_kind, sun_ref);
                let sun_pkey = Sm3PipelineKey {
                    shader_id: sun_ref.shader_id,
                    pass: Sm3PassKind::AdditiveSun,
                    mode: Sm3AdapterMode::AdditiveSunLight,
                    semantics: sun_semantics,
                    two_sided: input.two_sided,
                    mirrored: input.mirrored,
                    is_borealis: false,
                    target_format: SCENE_HDR_FORMAT,
                };
                if let Some((_, _, _, sun_ub)) = sm3_constants_layout(&sun_ps)
                    && (sun_ub as u64) <= max_uniform_binding_size
                    && let Some((sun_off, next_sun_arena)) = (if sun_ub > 0 {
                        align_up(next_arena_bytes, min_align).and_then(|off| {
                            align_up(sun_ub, min_align)
                                .and_then(|span| off.checked_add(span))
                                .filter(|&next| (next as u64) <= max_buffer_size)
                                .map(|next| (off, next))
                        })
                    } else {
                        Some((0, next_arena_bytes))
                    })
                    && let Some(sun_pipe) = pipeline_cache.get_or_build_with_indoor_zones(
                        device,
                        globals_layout,
                        sun_pkey,
                        &sun_ps,
                        instance_bytes,
                        vertex_light_bytes,
                        depth_format,
                        front_face_normal,
                        front_face_mirrored,
                        sun_zones,
                    )
                    && let Some((sun_smp, sun_la_rebind, sun_cube_keys)) =
                        build_sampler_bind_group_safe(
                            device,
                            &sun_pipe.sampler_layout,
                            &sun_ps,
                            &shader_map.uniform_expressions,
                            sm3_data,
                            input.slot_diffuse_path,
                            input.lm0_view,
                            input.lm1_view,
                            input.shadow_view,
                            fallbacks,
                            &fallback_cube_view,
                            &fallback_3d_view,
                            &mut resolve_cached_view,
                            &mut resolve_cached_cube,
                        )
                {
                    sun_draw = Some((
                        PendingDraw {
                            pipeline: sun_pipe,
                            sampler_group: sun_smp,
                            viewport_rebind: sun_la_rebind,
                            compiled_ps: sun_ps,
                            uniform_expressions: shader_map.uniform_expressions.clone(),
                            material_data: sm3_data.clone(),
                            batch_uniforms,
                            arena_offset: sun_off,
                            uniform_bytes: sun_ub,
                            real_cube_keys: sun_cube_keys,
                        },
                        next_sun_arena,
                    ));
                }
            }

            // Atomic commit for `unlit_plus_sun`: never emit a `NoLightMap` basepass without its
            // paired `AdditiveSun` pass (otherwise the batch would drop all directional sunlight;
            // skip and fall back cleanly to Wave 8 instead).
            if unlit_plus_sun && sun_draw.is_none() {
                record_fallback(input.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                continue;
            }

            total_arena_bytes = sun_draw
                .as_ref()
                .map_or(next_arena_bytes, |(_, next_sun)| *next_sun);
            pending.push(PendingBatchPair {
                batch_index: input.batch_index,
                material_index: input.material_index,
                uses_scene_copy,
                base: base_draw,
                sun: sun_draw.map(|(sun_item, _)| sun_item),
            });
        }

        let uniform_arena = if total_arena_bytes > 0 && (total_arena_bytes as u64) <= max_buffer_size
        {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sm3 runtime constants arena"),
                size: total_arena_bytes as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let err = crate::executor::block_on(scope.pop());
            if err.is_none() { Some(buf) } else { None }
        } else {
            None
        };
        if total_arena_bytes > 0 && uniform_arena.is_none() {
            // Arena creation failed validation or exceeded device limits -> clean Wave 8 fallback.
            for pair in &pending {
                record_fallback(pair.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
            }
            total_arena_bytes = 0;
            pending.clear();
        }

        let max_batch = batch_inputs
            .iter()
            .filter_map(|b| b.batch_index.checked_add(1))
            .max()
            .unwrap_or(0);
        let mut basepass_by_batch: Vec<Option<Sm3DrawBinding>> =
            (0..max_batch).map(|_| None).collect();
        let mut additive_sun_by_batch: Vec<Option<Sm3DrawBinding>> =
            (0..max_batch).map(|_| None).collect();

        let make_binding = |item: PendingDraw| -> Option<Sm3DrawBinding> {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let uniform_group = if item.uniform_bytes > 0
                && let Some(ref arena) = uniform_arena
            {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 ps constants"),
                    layout: &item.pipeline.uniform_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: arena,
                            offset: item.arena_offset as u64,
                            size: std::num::NonZeroU64::new(item.uniform_bytes as u64),
                        }),
                    }],
                })
            } else {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 ps constants empty"),
                    layout: &item.pipeline.uniform_layout,
                    entries: &[],
                })
            };
            if crate::executor::block_on(scope.pop()).is_some() {
                return None;
            }
            let compiled_params = CompiledSm3ParamPlan::compile(
                &item.compiled_ps,
                &item.uniform_expressions,
                &item.material_data,
                &item.batch_uniforms,
            );
            let pending_dirty_flags = compiled_params.dynamic_flags;
            Some(Sm3DrawBinding {
                pipeline: item.pipeline,
                uniform_group,
                sampler_group: item.sampler_group,
                viewport_rebind: item.viewport_rebind,
                compiled_ps: item.compiled_ps,
                compiled_params,
                pending_dirty_flags,
                uniform_expressions: item.uniform_expressions,
                material_data: item.material_data,
                batch_uniforms: item.batch_uniforms,
                arena_offset: item.arena_offset,
                uniform_bytes: item.uniform_bytes,
            })
        };

        let mut final_bound_batches = 0usize;
        let mut final_additive_sun_batches = 0usize;
        let mut final_scene_copy_batches = 0usize;
        let mut final_real_cube_binds = 0usize;
        for pair in pending {
            if pair.batch_index >= max_batch {
                record_fallback(pair.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                continue;
            }
            let base_cube_keys = pair.base.real_cube_keys.clone();
            let sun_cube_keys = pair
                .sun
                .as_ref()
                .map_or_else(Vec::new, |s| s.real_cube_keys.clone());
            let Some(base_binding) = make_binding(pair.base) else {
                record_fallback(pair.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                continue;
            };
            let sun_binding = match pair.sun {
                Some(sun_item) => {
                    let Some(built) = make_binding(sun_item) else {
                        // Atomic pair commit: never leave a paired BasePass without its AdditiveSun.
                        record_fallback(
                            pair.material_index,
                            Sm3FallbackReason::PipelineOrSamplerErr,
                        );
                        continue;
                    };
                    Some(built)
                }
                None => None,
            };
            let has_sun = sun_binding.is_some();
            if let (Some(bp_slot), Some(sun_slot)) = (
                basepass_by_batch.get_mut(pair.batch_index),
                additive_sun_by_batch.get_mut(pair.batch_index),
            ) {
                *bp_slot = Some(base_binding);
                *sun_slot = sun_binding;
            } else {
                record_fallback(pair.material_index, Sm3FallbackReason::PipelineOrSamplerErr);
                continue;
            }
            final_bound_batches += 1;
            final_real_cube_binds += base_cube_keys.len() + sun_cube_keys.len();
            for key in base_cube_keys.into_iter().chain(sun_cube_keys) {
                bound_cube_keys.insert(key);
            }
            if has_sun {
                final_additive_sun_batches += 1;
            }
            if pair.uses_scene_copy {
                final_scene_copy_batches += 1;
            }
            if let Some(m) = pair.material_index {
                bound_mat_indices.insert(m);
            }
        }

        let bound_materials = bound_mat_indices.len();
        let fallback_materials = total_material_slots.saturating_sub(bound_materials);
        let fallback_breakdown = compute_fallback_breakdown(
            total_material_slots,
            &bound_mat_indices,
            &fallback_reasons,
        );
        let stats = Sm3BindStats {
            bound_materials,
            total_materials: total_material_slots,
            bound_batches: final_bound_batches,
            total_batches: batch_inputs.len(),
            additive_sun_batches: final_additive_sun_batches,
            scene_copy_batches: final_scene_copy_batches,
            bound_cube_textures: bound_cube_keys.len(),
            real_cube_sampler_binds: final_real_cube_binds,
            unique_pipelines: pipeline_cache.unique_compiled,
            disk_cached_shaders,
            fresh_compiled_shaders,
            fallback_materials,
            fallback_breakdown,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        eprintln!("{}", stats.log_line());

        let mut uniform_staging = vec![0u8; total_arena_bytes];
        for binding in basepass_by_batch
            .iter()
            .chain(additive_sun_by_batch.iter())
            .flatten()
        {
            if binding.uniform_bytes == 0 {
                continue;
            }
            if let Some(end) = binding.arena_offset.checked_add(binding.uniform_bytes)
                && end <= uniform_staging.len()
            {
                binding
                    .compiled_params
                    .write_static(&mut uniform_staging[binding.arena_offset..end]);
            }
        }

        Self {
            stats,
            basepass_by_batch,
            additive_sun_by_batch,
            uniform_arena,
            uniform_staging,
            last_frame: None,
            uploaded_once: false,
            samplers_uv: fallbacks.samplers_uv.cloned(),
            _fallback_cube_tex: fallback_cube_tex,
            _fallback_3d_tex: fallback_3d_tex,
        }
    }

    /// Updates all bound SM3 pixel shader constant blocks for the current frame in ONE single
    /// `queue.write_buffer` upload, skipping static-only and unchanged bindings.
    pub fn update_uniforms(&mut self, queue: &wgpu::Queue, frame: &Sm3FrameUniforms) {
        self.update_uniforms_visible(queue, frame, |_| true);
    }

    /// Updates bound SM3 pixel shader constant blocks whose inputs (`time`/`camera`/`lighting`)
    /// changed AND whose batch passes `is_visible(batch_index)` in ONE `queue.write_buffer`
    /// upload, accumulating dirty flags on skipped culled batches so they refresh cleanly as soon
    /// as they become visible (`UNVERIFIED` host hot-path optimization).
    pub fn update_uniforms_visible<F>(
        &mut self,
        queue: &wgpu::Queue,
        frame: &Sm3FrameUniforms,
        is_visible: F,
    ) where
        F: Fn(usize) -> bool,
    {
        let Some(ref arena) = self.uniform_arena else {
            return;
        };
        let changed = match self.last_frame.as_ref() {
            Some(prev) => sm3_frame_change_mask(prev, frame),
            None => SM3_DYN_ALL,
        };
        self.last_frame = Some(*frame);

        let mut any_written = !self.uploaded_once;
        for (batch_idx, slot) in self.basepass_by_batch.iter_mut().enumerate() {
            let Some(binding) = slot.as_mut() else {
                continue;
            };
            if binding.uniform_bytes == 0 {
                continue;
            }
            binding.pending_dirty_flags |= changed & binding.compiled_params.dynamic_flags;
            if binding.pending_dirty_flags != 0 && is_visible(batch_idx) {
                if let Some(end) = binding.arena_offset.checked_add(binding.uniform_bytes)
                    && end <= self.uniform_staging.len()
                {
                    binding.compiled_params.pack_dynamic(
                        &binding.uniform_expressions,
                        &binding.material_data,
                        frame,
                        &binding.batch_uniforms,
                        &mut self.uniform_staging[binding.arena_offset..end],
                    );
                    any_written = true;
                }
                binding.pending_dirty_flags = 0;
            }
        }
        for (batch_idx, slot) in self.additive_sun_by_batch.iter_mut().enumerate() {
            let Some(binding) = slot.as_mut() else {
                continue;
            };
            if binding.uniform_bytes == 0 {
                continue;
            }
            binding.pending_dirty_flags |= changed & binding.compiled_params.dynamic_flags;
            if binding.pending_dirty_flags != 0 && is_visible(batch_idx) {
                if let Some(end) = binding.arena_offset.checked_add(binding.uniform_bytes)
                    && end <= self.uniform_staging.len()
                {
                    binding.compiled_params.pack_dynamic(
                        &binding.uniform_expressions,
                        &binding.material_data,
                        frame,
                        &binding.batch_uniforms,
                        &mut self.uniform_staging[binding.arena_offset..end],
                    );
                    any_written = true;
                }
                binding.pending_dirty_flags = 0;
            }
        }
        if any_written {
            queue.write_buffer(arena, 0, &self.uniform_staging);
            self.uploaded_once = true;
        }
    }

    /// Returns `true` when `batch_index`'s bound BasePass SM3 shader samples `SceneColorTexture`
    /// or `SceneDepthTexture` (so Pass 5 `scene_color_depth_copy_pass` can skip when no visible
    /// blended batch needs a scene copy).
    pub fn batch_uses_scene_copy(&self, batch_index: usize) -> bool {
        self.basepass(batch_index).is_some_and(|b| {
            b.viewport_rebind
                .as_ref()
                .is_some_and(|p| p.uses_scene_color || p.uses_scene_depth)
        })
    }

    /// Returns the BasePass SM3 binding for `batch_index`, if bound.
    pub fn basepass(&self, batch_index: usize) -> Option<&Sm3DrawBinding> {
        self.basepass_by_batch
            .get(batch_index)
            .and_then(Option::as_ref)
    }

    /// Returns the additive dominant-directional sun SM3 binding for `batch_index`, if bound.
    pub fn additive_sun(&self, batch_index: usize) -> Option<&Sm3DrawBinding> {
        self.additive_sun_by_batch
            .get(batch_index)
            .and_then(Option::as_ref)
    }

    /// Number of bound SM3 draw stages (BasePass + AdditiveSun) whose compiled pixel shader
    /// samples `LightAttenuationTexture`.
    pub fn light_attenuation_binding_count(&self) -> usize {
        self.basepass_by_batch
            .iter()
            .chain(self.additive_sun_by_batch.iter())
            .flatten()
            .filter(|b| {
                b.viewport_rebind
                    .as_ref()
                    .is_some_and(|p| p.uses_light_attenuation)
            })
            .count()
    }

    /// Number of bound SM3 draw stages whose compiled pixel shader samples `SceneColorTexture`
    /// or `SceneDepthTexture` (translucent refraction, soft fogsheets, water, shields).
    pub fn scene_copy_binding_count(&self) -> usize {
        self.basepass_by_batch
            .iter()
            .chain(self.additive_sun_by_batch.iter())
            .flatten()
            .filter(|b| {
                b.viewport_rebind
                    .as_ref()
                    .is_some_and(|p| p.uses_scene_color || p.uses_scene_depth)
            })
            .count()
    }

    /// Rebinds `LightAttenuationTexture` across every bound SM3 draw stage that requests it
    /// while strictly preserving any previously bound `SceneColorTexture` / `SceneDepthTexture`
    /// views on stages that sample both.
    pub fn rebind_light_attenuation(
        &mut self,
        device: &wgpu::Device,
        light_attenuation_view: &wgpu::TextureView,
        repeat_sampler: &wgpu::Sampler,
        clamp_sampler: &wgpu::Sampler,
    ) -> bool {
        let patch = Sm3ViewportPatch {
            light_attenuation: Some(light_attenuation_view),
            scene_color: None,
            scene_depth: None,
        };
        self.rebind_viewport_targets_patch(device, &patch, repeat_sampler, clamp_sampler)
    }

    /// Rebinds `LightAttenuationTexture`, `SceneColorTexture`, and `SceneDepthTexture` across
    /// every bound SM3 draw stage that requests them (called on initial viewport allocation and
    /// again on viewport resize).
    ///
    /// Wrapped in a balanced `wgpu::ErrorFilter::Validation` scope so any unexpected validation
    /// failure preserves the previous valid bind groups with zero panics.
    pub fn rebind_viewport_targets(
        &mut self,
        device: &wgpu::Device,
        views: &Sm3ViewportViews<'_>,
        repeat_sampler: &wgpu::Sampler,
        clamp_sampler: &wgpu::Sampler,
    ) -> bool {
        let patch = Sm3ViewportPatch {
            light_attenuation: Some(views.light_attenuation),
            scene_color: Some(views.scene_color),
            scene_depth: Some(views.scene_depth),
        };
        self.rebind_viewport_targets_patch(device, &patch, repeat_sampler, clamp_sampler)
    }

    fn rebind_viewport_targets_patch(
        &mut self,
        device: &wgpu::Device,
        patch: &Sm3ViewportPatch<'_>,
        repeat_sampler: &wgpu::Sampler,
        clamp_sampler: &wgpu::Sampler,
    ) -> bool {
        let mut rebuilt: Vec<(bool, usize, wgpu::BindGroup)> = Vec::new();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        for (is_sun, slice) in [
            (false, self.basepass_by_batch.as_slice()),
            (true, self.additive_sun_by_batch.as_slice()),
        ] {
            for (idx, maybe_binding) in slice.iter().enumerate() {
                let Some(binding) = maybe_binding.as_ref() else {
                    continue;
                };
                let Some(plan) = binding.viewport_rebind.as_ref() else {
                    continue;
                };
                let touches_la = patch.light_attenuation.is_some() && plan.uses_light_attenuation;
                let touches_sc = patch.scene_color.is_some() && plan.uses_scene_color;
                let touches_sd = patch.scene_depth.is_some() && plan.uses_scene_depth;
                if !touches_la && !touches_sc && !touches_sd {
                    continue;
                }
                let group = rebuild_viewport_bind_group(
                    device,
                    &binding.pipeline.sampler_layout,
                    plan,
                    patch,
                    repeat_sampler,
                    clamp_sampler,
                    self.samplers_uv.as_ref(),
                );
                rebuilt.push((is_sun, idx, group));
            }
        }
        let err = crate::executor::block_on(scope.pop());
        if let Some(e) = err {
            eprintln!("sm3 runtime: rebind_viewport_targets validation error: {e}");
            return false;
        }
        for (is_sun, idx, group) in rebuilt {
            let slot = if is_sun {
                self.additive_sun_by_batch.get_mut(idx)
            } else {
                self.basepass_by_batch.get_mut(idx)
            };
            if let Some(Some(binding)) = slot {
                binding.sampler_group = group;
                if let Some(plan) = binding.viewport_rebind.as_mut() {
                    plan.apply_patch(patch);
                }
            }
        }
        true
    }
}

fn rebuild_viewport_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    plan: &Sm3ViewportRebindPlan,
    patch: &Sm3ViewportPatch<'_>,
    repeat_sampler: &wgpu::Sampler,
    clamp_sampler: &wgpu::Sampler,
    samplers_uv: Option<&[wgpu::Sampler; 9]>,
) -> wgpu::BindGroup {
    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = Vec::with_capacity(plan.slots.len() * 2);
    for (tex_binding, smp_binding, slot_ref, addr_u, addr_v) in &plan.slots {
        let view = match slot_ref {
            Sm3ViewportSlotRef::Fixed(v) => v,
            Sm3ViewportSlotRef::LightAttenuation(cur) => patch.light_attenuation.unwrap_or(cur),
            Sm3ViewportSlotRef::SceneColor(cur) => patch.scene_color.unwrap_or(cur),
            Sm3ViewportSlotRef::SceneDepth(cur) => patch.scene_depth.unwrap_or(cur),
        };
        let sampler = select_sampler_for_uv(*addr_u, *addr_v, repeat_sampler, clamp_sampler, samplers_uv);
        entries.push(wgpu::BindGroupEntry {
            binding: *tex_binding,
            resource: wgpu::BindingResource::TextureView(view),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: *smp_binding,
            resource: wgpu::BindingResource::Sampler(sampler),
        });
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sm3 ps samplers (viewport targets)"),
        layout,
        entries: &entries,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_sampler_bind_group_safe<F, FC>(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    compiled_ps: &CompiledSm3Shader,
    exprs: &Sm3UniformExpressionSet,
    mat: &Sm3MaterialData,
    slot_fallback_diffuse: Option<&str>,
    lm0_view: &wgpu::TextureView,
    lm1_view: &wgpu::TextureView,
    shadow_view: &wgpu::TextureView,
    fallbacks: &Sm3FallbackViews<'_>,
    cube_fallback: &wgpu::TextureView,
    tex3d_fallback: &wgpu::TextureView,
    resolve_tex: &mut F,
    resolve_cube: &mut FC,
) -> Option<(wgpu::BindGroup, Option<Sm3ViewportRebindPlan>, Vec<(String, bool)>)>
where
    F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    FC: FnMut(&str, &[String; 6], bool) -> Option<wgpu::TextureView>,
{
    let sources = resolve_sampler_sources(compiled_ps, exprs, mat, slot_fallback_diffuse);
    if sources.len() != compiled_ps.samplers_used.len() {
        return None;
    }
    let uses_light_attenuation = sources
        .iter()
        .any(|(_, _, s)| matches!(s, Sm3SamplerSource::LightAttenuation));
    let uses_scene_color = sources
        .iter()
        .any(|(_, _, s)| matches!(s, Sm3SamplerSource::SceneColor));
    let uses_scene_depth = sources
        .iter()
        .any(|(_, _, s)| matches!(s, Sm3SamplerSource::SceneDepth));
    let needs_viewport_rebind = uses_light_attenuation || uses_scene_color || uses_scene_depth;
    let mut owned_views: Vec<Option<wgpu::TextureView>> = Vec::with_capacity(sources.len());
    let mut addr_modes: Vec<(TexAddressMode, TexAddressMode)> = Vec::with_capacity(sources.len());
    let mut bound_cube_keys: Vec<(String, bool)> = Vec::new();
    for (_, _, src) in &sources {
        match src {
            Sm3SamplerSource::MaterialTex2D {
                path,
                srgb,
                address_u,
                address_v,
            } => {
                owned_views.push(resolve_tex(path, *srgb));
                addr_modes.push((*address_u, *address_v));
            }
            Sm3SamplerSource::MaterialTexCube { path, faces, srgb } => {
                let cube = resolve_cube(path, faces, *srgb);
                if cube.is_some() {
                    bound_cube_keys.push((path.clone(), *srgb));
                }
                owned_views.push(cube);
                addr_modes.push((TexAddressMode::Clamp, TexAddressMode::Clamp));
            }
            Sm3SamplerSource::LightMap0
            | Sm3SamplerSource::LightMap1
            | Sm3SamplerSource::ShadowMap
            | Sm3SamplerSource::LightAttenuation
            | Sm3SamplerSource::SceneColor
            | Sm3SamplerSource::SceneDepth
            | Sm3SamplerSource::TerrainWeightMap
            | Sm3SamplerSource::FallbackWhiteLinear
            | Sm3SamplerSource::FallbackCube
            | Sm3SamplerSource::Fallback3D => {
                owned_views.push(None);
                addr_modes.push((TexAddressMode::Clamp, TexAddressMode::Clamp));
            }
            Sm3SamplerSource::FallbackGreySrgb => {
                owned_views.push(None);
                addr_modes.push((TexAddressMode::Wrap, TexAddressMode::Wrap));
            }
        }
    }

    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = Vec::with_capacity(sources.len() * 2);
    let mut rebind_slots: Option<
        Vec<(
            u32,
            u32,
            Sm3ViewportSlotRef,
            TexAddressMode,
            TexAddressMode,
        )>,
    > = needs_viewport_rebind.then(|| Vec::with_capacity(sources.len()));
    for (i, ((decl, (_, _, src)), &(addr_u, addr_v))) in compiled_ps
        .samplers_used
        .iter()
        .zip(&sources)
        .zip(&addr_modes)
        .enumerate()
    {
        let view: &wgpu::TextureView = match src {
            Sm3SamplerSource::LightMap0 => lm0_view,
            Sm3SamplerSource::LightMap1 => lm1_view,
            Sm3SamplerSource::ShadowMap => shadow_view,
            Sm3SamplerSource::LightAttenuation => fallbacks.light_attenuation,
            Sm3SamplerSource::SceneColor => fallbacks.scene_color,
            Sm3SamplerSource::SceneDepth => fallbacks.scene_depth,
            Sm3SamplerSource::TerrainWeightMap => fallbacks.white_linear,
            Sm3SamplerSource::MaterialTex2D { srgb, .. } => owned_views
                .get(i)
                .and_then(Option::as_ref)
                .unwrap_or(if *srgb {
                    fallbacks.grey_srgb
                } else {
                    fallbacks.white_linear
                }),
            Sm3SamplerSource::MaterialTexCube { .. } => owned_views
                .get(i)
                .and_then(Option::as_ref)
                .unwrap_or(cube_fallback),
            Sm3SamplerSource::FallbackCube => cube_fallback,
            Sm3SamplerSource::Fallback3D => tex3d_fallback,
            Sm3SamplerSource::FallbackWhiteLinear => fallbacks.white_linear,
            Sm3SamplerSource::FallbackGreySrgb => fallbacks.grey_srgb,
        };
        if let Some(plan) = rebind_slots.as_mut() {
            let slot_ref = match src {
                Sm3SamplerSource::LightAttenuation => {
                    Sm3ViewportSlotRef::LightAttenuation(view.clone())
                }
                Sm3SamplerSource::SceneColor => Sm3ViewportSlotRef::SceneColor(view.clone()),
                Sm3SamplerSource::SceneDepth => Sm3ViewportSlotRef::SceneDepth(view.clone()),
                _ => Sm3ViewportSlotRef::Fixed(view.clone()),
            };
            plan.push((
                decl.texture_binding,
                decl.sampler_binding,
                slot_ref,
                addr_u,
                addr_v,
            ));
        }
        let sampler = fallbacks.sampler_for(addr_u, addr_v);
        entries.push(wgpu::BindGroupEntry {
            binding: decl.texture_binding,
            resource: wgpu::BindingResource::TextureView(view),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: decl.sampler_binding,
            resource: wgpu::BindingResource::Sampler(sampler),
        });
    }

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sm3 ps samplers"),
        layout,
        entries: &entries,
    });
    let err = crate::executor::block_on(scope.pop());
    if err.is_none() {
        let plan = rebind_slots.map(|slots| Sm3ViewportRebindPlan {
            uses_light_attenuation,
            uses_scene_color,
            uses_scene_depth,
            slots,
        });
        Some((group, plan, bound_cube_keys))
    } else {
        None
    }
}

fn create_fallback_cube_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sm3 fallback cube"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    const FALLBACK_CUBE_PIXELS: [u8; 24] = [
        128, 128, 128, 255, 128, 128, 128, 255, 128, 128, 128, 255, 128, 128, 128, 255, 128, 128,
        128, 255, 128, 128, 128, 255,
    ];
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &FALLBACK_CUBE_PIXELS,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 6,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    });
    (tex, view)
}

fn create_fallback_3d_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sm3 fallback 3d"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[128, 128, 128, 255],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    });
    (tex, view)
}

fn align_up(value: usize, align: usize) -> Option<usize> {
    let a = align.max(1);
    let rem = value % a;
    if rem == 0 {
        Some(value)
    } else {
        value.checked_add(a - rem)
    }
}

// ============================================================================
// Terrain SM3 -> WGSL Runtime (`FTerrainVertexFactory`, `UNVERIFIED`)
// ============================================================================

/// Bytes of the per-layer terrain SM3 vertex-adapter uniform block (`@group(2) @binding(0)`):
/// `view_proj` (64) + `camera_pos_layer` (16) + `sun_dir_unused` (16) + `uv_scale_pan` (16)
/// + `uv_rot_flags` (16) + `lm_uv_scale_bias` (16) + `sh_uv_scale_bias` (16) = 160 bytes.
pub const TERRAIN_SM3_GLOBALS_BYTES: u64 = 160;

/// Packs the per-layer terrain SM3 vertex-adapter uniform block (`160` bytes), sanitizing any
/// non-finite floating-point values (`UNVERIFIED`).
pub fn pack_terrain_sm3_globals(
    view_proj: &Mat4,
    camera_pos: [f32; 3],
    sun_dir: [f32; 3],
    uv_scale: [f32; 2],
    uv_pan: [f32; 2],
    uv_rot_deg: f32,
    active_layer_slot: u32,
) -> [u8; TERRAIN_SM3_GLOBALS_BYTES as usize] {
    pack_terrain_sm3_globals_with_lm(
        view_proj,
        camera_pos,
        sun_dir,
        uv_scale,
        uv_pan,
        uv_rot_deg,
        active_layer_slot,
        [1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0, 0.0],
    )
}

/// Like [`pack_terrain_sm3_globals`], also packing terrain lightmap & shadowmap UV scale/bias
/// (`lm_uv = patch_uv * lm_uv_scale_bias.xy + lm_uv_scale_bias.zw`).
#[allow(clippy::too_many_arguments)]
pub fn pack_terrain_sm3_globals_with_lm(
    view_proj: &Mat4,
    camera_pos: [f32; 3],
    sun_dir: [f32; 3],
    uv_scale: [f32; 2],
    uv_pan: [f32; 2],
    uv_rot_deg: f32,
    active_layer_slot: u32,
    lm_uv_scale_bias: [f32; 4],
    sh_uv_scale_bias: [f32; 4],
) -> [u8; TERRAIN_SM3_GLOBALS_BYTES as usize] {
    let fin = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
    let mut out = [0u8; TERRAIN_SM3_GLOBALS_BYTES as usize];
    let mut pos = 0usize;
    let mut push = |v: f32| {
        if let Some(dst) = out.get_mut(pos..pos + 4) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        pos += 4;
    };
    let vp_ok = view_proj.cols.iter().flatten().all(|v| v.is_finite());
    let vp = if vp_ok { *view_proj } else { Mat4::IDENTITY };
    for col in &vp.cols {
        for &v in col {
            push(v);
        }
    }
    push(fin(camera_pos[0], 0.0));
    push(fin(camera_pos[1], 0.0));
    push(fin(camera_pos[2], 0.0));
    push(active_layer_slot as f32);

    push(fin(sun_dir[0], 0.0));
    push(fin(sun_dir[1], 0.0));
    push(fin(sun_dir[2], 1.0));
    push(0.0);

    push(fin(uv_scale[0], 1.0));
    push(fin(uv_scale[1], 1.0));
    push(fin(uv_pan[0], 0.0));
    push(fin(uv_pan[1], 0.0));

    let rad = f64::from(fin(uv_rot_deg, 0.0)) * (std::f64::consts::PI / 180.0);
    let c = ow_core::num::cos_f64(rad) as f32;
    let s = ow_core::num::sin_f64(rad) as f32;
    push(fin(c, 1.0));
    push(fin(s, 0.0));
    push(0.0);
    push(0.0);

    push(fin(lm_uv_scale_bias[0], 1.0));
    push(fin(lm_uv_scale_bias[1], 1.0));
    push(fin(lm_uv_scale_bias[2], 0.0));
    push(fin(lm_uv_scale_bias[3], 0.0));

    push(fin(sh_uv_scale_bias[0], 1.0));
    push(fin(sh_uv_scale_bias[1], 1.0));
    push(fin(sh_uv_scale_bias[2], 0.0));
    push(fin(sh_uv_scale_bias[3], 0.0));

    let _ = pos;
    out
}

/// Wraps a compiled SM3 fragment shader emitted by [`crate::sm3_wgsl::emit_wgsl`] so its linear
/// HDR `oC0.rgb` output is multiplied by a per-vertex terrain layer blend weight passed at
/// `@location(weight_loc)`. Returns `Some((wrapped_wgsl, weight_loc))` or `None` if the shader
/// lacks the expected single-target `oC0` output structure (`UNVERIFIED`).
pub fn wrap_terrain_layer_ps_wgsl(compiled_ps: &CompiledSm3Shader) -> Option<(String, u32)> {
    let (wgsl, weight_loc, _) =
        wrap_terrain_layer_ps_wgsl_with_sky_vis(compiled_ps, Sm3AdapterMode::BasePassTextureLm, false)?;
    Some((wgsl, weight_loc))
}

/// Like [`wrap_terrain_layer_ps_wgsl`], optionally injecting a per-vertex `@location(sky_vis_loc)`
/// `_ow_sky_vis` varying that scales ONLY `AmbientColorAndSkyFactor.w` (leaving baked lightmap
/// irradiance untouched) when cooked indoor roof-enclosure zones are active (`UNVERIFIED`).
pub fn wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    enable_indoor_sky_vis: bool,
) -> Option<(String, u32, Option<u32>)> {
    wrap_terrain_layer_ps_wgsl_with_sky_vis(compiled_ps, mode, enable_indoor_sky_vis)
}

fn wrap_terrain_layer_ps_wgsl_with_sky_vis(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    enable_indoor_sky_vis: bool,
) -> Option<(String, u32, Option<u32>)> {
    if !is_runtime_compatible_ps(compiled_ps) {
        return None;
    }
    const OUT_ANCHOR: &str = "res.oC0 = oC0;";
    if !compiled_ps.wgsl.contains(OUT_ANCHOR) {
        return None;
    }
    let next_loc = compiled_ps
        .inputs
        .iter()
        .filter_map(|i| i.wgsl_location)
        .max()
        .map_or(0, |m| m + 1);
    let mut wrapped = rewrite_light_attenuation_samples(&compiled_ps.wgsl, compiled_ps);
    let mut extra_fields = format!("    @location({next_loc}) _ow_layer_w: f32,\n");
    let mut sky_vis_loc: Option<u32> = None;

    const MAX_EXTRA_LOC: u32 = 14;
    if enable_indoor_sky_vis
        && mode != Sm3AdapterMode::AdditiveSunLight
        && !compiled_ps.uses_relative_const
        && next_loc + 1 <= MAX_EXTRA_LOC
        && let Some(amb_param) = compiled_ps.param_map.iter().find(|p| {
            p.reg_set == Sm3ParamRegSet::Float4
                && p.name.eq_ignore_ascii_case("AmbientColorAndSkyFactor")
        })
    {
        let amb = usize::from(amb_param.base_index);
        let tok = format!("sm3_c.c[{amb}u]");
        if wrapped.contains(&tok) {
            let sloc = next_loc + 1;
            sky_vis_loc = Some(sloc);
            let _ = writeln!(extra_fields, "    @location({sloc}) _ow_sky_vis: f32,");
            let repl = format!(
                "vec4<f32>({tok}.xyz, {tok}.w * clamp(inp._ow_sky_vis, 0.0, 1.0))"
            );
            wrapped = wrapped.replace(&tok, &repl);
        }
    }

    if let Some(fs_in_pos) = wrapped.find("struct FsIn {\n") {
        let insert_at = fs_in_pos + "struct FsIn {\n".len();
        wrapped.insert_str(insert_at, &extra_fields);
    } else if let Some(fn_pos) = wrapped.find("@fragment\nfn fs_main() -> FsOut {") {
        let replacement = format!(
            "struct FsIn {{\n{extra_fields}}}\n\
             @fragment\nfn fs_main(inp: FsIn) -> FsOut {{"
        );
        wrapped.replace_range(
            fn_pos..fn_pos + "@fragment\nfn fs_main() -> FsOut {".len(),
            &replacement,
        );
    } else {
        return None;
    }
    wrapped = wrapped.replacen(
        OUT_ANCHOR,
        "res.oC0 = vec4<f32>(oC0.rgb * clamp(inp._ow_layer_w, 0.0, 1.0), oC0.a);",
        1,
    );
    Some((wrapped, next_loc, sky_vis_loc))
}

/// Generates a Naga-valid WGSL vertex shader adapter matching OpenWillow's `TerrainVertex` buffer
/// (`TERRAIN_VERTEX_BYTES = 80`: `@location(0) position`, `@location(1) normal`, `@location(2) uv`,
/// `@location(3) weights`, `@location(4) layer_indices`, `@location(5) tangent`) and `@group(2)`
/// `Sm3TerrainAdapterGlobals`, emitting the exact `@location(k)` varyings expected by BL2's
/// compiled `FTerrainVertexFactory` (or fallback `FLocalVertexFactory`) SM3 pixel shader plus
/// optional per-layer blend weight at `weight_location` (`UNVERIFIED` against live
/// `Borderlands2.exe`).
pub fn generate_terrain_adapter_vs_wgsl(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    weight_location: Option<u32>,
) -> String {
    generate_terrain_adapter_vs_wgsl_with_semantics(
        compiled_ps,
        mode,
        weight_location,
        Sm3AdapterSemantics::default(),
    )
}

/// Like [`generate_terrain_adapter_vs_wgsl`], with explicit [`Sm3AdapterSemantics`] resolved from
/// the paired compiled `FTerrainVertexFactory` vertex shader and true UV-aligned per-vertex
/// tangents (`@location(5) tangent: vec4<f32>`).
pub fn generate_terrain_adapter_vs_wgsl_with_semantics(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    weight_location: Option<u32>,
    semantics: Sm3AdapterSemantics,
) -> String {
    generate_terrain_adapter_vs_wgsl_with_zones(
        compiled_ps,
        mode,
        weight_location,
        None,
        semantics,
        &[],
    )
}

/// Like [`generate_terrain_adapter_vs_wgsl_with_semantics`], additionally emitting smooth
/// per-vertex `o_sky_vis` roof-enclosure attenuation clamped to [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`]
/// against cooked `indoor_zones` (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn generate_terrain_adapter_vs_wgsl_with_indoor_zones(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    weight_location: Option<u32>,
    sky_vis_location: Option<u32>,
    semantics: Sm3AdapterSemantics,
    indoor_zones: &[[f32; 4]],
) -> String {
    generate_terrain_adapter_vs_wgsl_with_zones(
        compiled_ps,
        mode,
        weight_location,
        sky_vis_location,
        semantics,
        indoor_zones,
    )
}

fn generate_terrain_adapter_vs_wgsl_with_zones(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    weight_location: Option<u32>,
    sky_vis_location: Option<u32>,
    semantics: Sm3AdapterSemantics,
    indoor_zones: &[[f32; 4]],
) -> String {
    generate_terrain_adapter_vs_wgsl_with_zones_and_floor(
        compiled_ps,
        mode,
        weight_location,
        sky_vis_location,
        semantics,
        indoor_zones,
        INDOOR_ENCLOSED_SKYLIGHT_FLOOR,
    )
}

fn generate_terrain_adapter_vs_wgsl_with_zones_and_floor(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    weight_location: Option<u32>,
    sky_vis_location: Option<u32>,
    semantics: Sm3AdapterSemantics,
    indoor_zones: &[[f32; 4]],
    skylight_floor: f32,
) -> String {
    let bp_tc4_translated_world = ps_uses_camera_world_pos(compiled_ps);
    let mut loc_semantics: BTreeMap<u32, (Sm3Semantic, u8)> = BTreeMap::new();
    for inp in &compiled_ps.inputs {
        if let Some(loc) = inp.wgsl_location {
            loc_semantics
                .entry(loc)
                .or_insert((inp.semantic, inp.usage_index));
        }
    }

    let mut out = String::with_capacity(2048);
    out.push_str(
        "// OpenWillow SM3 Runtime FTerrainVertexFactory Adapter (UNVERIFIED)\n\
         struct Sm3TerrainAdapterGlobals {\n\
         \x20   view_proj: mat4x4<f32>,\n\
         \x20   camera_pos_layer: vec4<f32>,\n\
         \x20   sun_dir_unused: vec4<f32>,\n\
         \x20   uv_scale_pan: vec4<f32>,\n\
         \x20   uv_rot_flags: vec4<f32>,\n\
         \x20   lm_uv_scale_bias: vec4<f32>,\n\
         \x20   sh_uv_scale_bias: vec4<f32>,\n\
         };\n\
         @group(2) @binding(0) var<uniform> t_globals: Sm3TerrainAdapterGlobals;\n\
         \n\
         struct TerrainAdapterVertexIn {\n\
         \x20   @location(0) position: vec3<f32>,\n\
         \x20   @location(1) normal: vec3<f32>,\n\
         \x20   @location(2) uv: vec2<f32>,\n\
         \x20   @location(3) weights: vec4<f32>,\n\
         \x20   @location(4) layer_indices: vec4<u32>,\n\
         \x20   @location(5) tangent: vec4<f32>,\n\
         };\n\
         \n\
         struct TerrainAdapterVertexOut {\n\
         \x20   @invariant @builtin(position) clip: vec4<f32>,\n",
    );
    for &loc in loc_semantics.keys() {
        let _ = writeln!(out, "    @location({loc}) o{loc}: vec4<f32>,");
    }
    if let Some(wloc) = weight_location {
        let _ = writeln!(out, "    @location({wloc}) o_layer_w: f32,");
    }
    if let Some(sloc) = sky_vis_location {
        let _ = writeln!(out, "    @location({sloc}) o_sky_vis: f32,");
    }
    out.push_str(
        "};\n\
         \n\
         @vertex\n\
         fn vs_main(v: TerrainAdapterVertexIn) -> TerrainAdapterVertexOut {\n\
         \x20   let world = vec4<f32>(v.position, 1.0);\n\
         \x20   let clip = t_globals.view_proj * world;\n\
         \x20   let n_len = length(v.normal);\n\
         \x20   let wn = select(vec3<f32>(0.0, 0.0, 1.0), v.normal / max(n_len, 1e-6), n_len > 1e-6 && n_len < 1e12);\n\
         \x20   let t_ortho = v.tangent.xyz - wn * dot(v.tangent.xyz, wn);\n\
         \x20   let t_len = length(t_ortho);\n\
         \x20   let fb_sign = select(-1.0, 1.0, wn.z >= 0.0);\n\
         \x20   let fb_denom = fb_sign + wn.z;\n\
         \x20   let safe_fb_denom = select(fb_denom, 1.0, abs(fb_denom) < 1e-6);\n\
         \x20   let fb_a = -1.0 / safe_fb_denom;\n\
         \x20   let fb_b = wn.x * wn.y * fb_a;\n\
         \x20   let fb_raw = vec3<f32>(1.0 + fb_sign * wn.x * wn.x * fb_a, fb_sign * fb_b, -fb_sign * wn.x);\n\
         \x20   let fb_len = length(fb_raw);\n\
         \x20   let fb_t = select(vec3<f32>(1.0, 0.0, 0.0), fb_raw / max(fb_len, 1e-6), fb_len > 1e-6 && fb_len < 1e12);\n\
         \x20   let wt = select(fb_t, t_ortho / max(t_len, 1e-6), t_len > 1e-5 && t_len < 1e12);\n\
         \x20   let handedness = select(-1.0, 1.0, v.tangent.w >= 0.0);\n\
         \x20   let wb = cross(wn, wt) * handedness;\n\
         \x20   let to_cam = t_globals.camera_pos_layer.xyz - world.xyz;\n\
         \x20   let ts_cam = vec3<f32>(dot(wt, to_cam), dot(wb, to_cam), dot(wn, to_cam));\n\
         \x20   let ts_up = vec3<f32>(wt.z, wb.z, wn.z);\n\
         \x20   let sun_len = length(t_globals.sun_dir_unused.xyz);\n\
         \x20   let sun_u = select(vec3<f32>(0.0, 0.0, 1.0), t_globals.sun_dir_unused.xyz / max(sun_len, 1e-6), sun_len > 1e-6 && sun_len < 1e12);\n\
         \x20   let ts_sun = vec3<f32>(dot(wt, sun_u), dot(wb, sun_u), dot(wn, sun_u));\n\
         \x20   let scaled_uv = v.uv * t_globals.uv_scale_pan.xy;\n\
         \x20   let rx = scaled_uv.x * t_globals.uv_rot_flags.x - scaled_uv.y * t_globals.uv_rot_flags.y;\n\
         \x20   let ry = scaled_uv.x * t_globals.uv_rot_flags.y + scaled_uv.y * t_globals.uv_rot_flags.x;\n\
         \x20   let luv = vec2<f32>(rx, ry) + t_globals.uv_scale_pan.zw;\n\
         \x20   let lm_uv = v.uv * t_globals.lm_uv_scale_bias.xy + t_globals.lm_uv_scale_bias.zw;\n\
         \x20   let sh_uv = v.uv * t_globals.sh_uv_scale_bias.xy + t_globals.sh_uv_scale_bias.zw;\n\
         \x20   let target_slot = u32(max(t_globals.camera_pos_layer.w + 0.5, 0.0));\n\
         \x20   let w_clamped = max(v.weights, vec4<f32>(0.0));\n\
         \x20   let w_sum = w_clamped.x + w_clamped.y + w_clamped.z + w_clamped.w;\n\
         \x20   let w_norm = select(vec4<f32>(1.0, 0.0, 0.0, 0.0), w_clamped / max(w_sum, 1e-6), w_sum > 1e-6 && w_sum < 1e12);\n\
         \x20   var layer_w = 0.0;\n\
         \x20   if (v.layer_indices.x == target_slot) { layer_w = layer_w + w_norm.x; }\n\
         \x20   if (v.layer_indices.y == target_slot) { layer_w = layer_w + w_norm.y; }\n\
         \x20   if (v.layer_indices.z == target_slot) { layer_w = layer_w + w_norm.z; }\n\
         \x20   if (v.layer_indices.w == target_slot) { layer_w = layer_w + w_norm.w; }\n\
         \x20   var out: TerrainAdapterVertexOut;\n\
         \x20   out.clip = clip;\n",
    );

    for (&loc, &(sem, idx)) in &loc_semantics {
        let expr: &str = match (sem, idx, mode) {
            (Sm3Semantic::Color, 0, _) if semantics.color0 == Sm3Color0Role::WorldTangent => {
                "vec4<f32>(wt, 0.0)"
            }
            (Sm3Semantic::Color, 0, _) => "vec4<f32>(1.0, 1.0, 1.0, 1.0)",
            (Sm3Semantic::Color, 1, _) if semantics.color1 == Sm3Color1Role::VColor => {
                "vec4<f32>(1.0, 1.0, 1.0, 1.0)"
            }
            (Sm3Semantic::Color, 1, _) => "vec4<f32>(wn, handedness)",
            (Sm3Semantic::TexCoord, tc, _) if semantics.vcolor_texcoord == Some(tc) => {
                "vec4<f32>(1.0, 1.0, 1.0, 1.0)"
            }
            (Sm3Semantic::TexCoord, 0, _) => "vec4<f32>(luv.x, luv.y, v.uv.x, v.uv.y)",
            (Sm3Semantic::TexCoord, 1, _) => "vec4<f32>(luv.x, luv.y, v.uv.x, v.uv.y)",
            (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::BasePassTextureLm)
            | (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)"
            }
            (Sm3Semantic::TexCoord, 2, _) => "vec4<f32>(v.uv.x, v.uv.y, v.uv.x, v.uv.y)",
            (Sm3Semantic::TexCoord, 3, _) => "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 1.0)",
            (Sm3Semantic::TexCoord, 4, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 1.0)"
            }
            (Sm3Semantic::TexCoord, 4, _) if bp_tc4_translated_world => {
                "vec4<f32>(world.x - t_globals.camera_pos_layer.x, world.y - t_globals.camera_pos_layer.y, world.z - t_globals.camera_pos_layer.z, clip.w)"
            }
            (Sm3Semantic::TexCoord, 4, _) => "clip",
            (Sm3Semantic::TexCoord, 5, _) => "vec4<f32>(ts_up.x, ts_up.y, ts_up.z, 1.0)",
            (Sm3Semantic::TexCoord, 6, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 0.0)"
            }
            (Sm3Semantic::TexCoord, 6, _) => "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 0.0)",
            (Sm3Semantic::TexCoord, 7, _) => {
                "vec4<f32>(world.x - t_globals.camera_pos_layer.x, world.y - t_globals.camera_pos_layer.y, world.z - t_globals.camera_pos_layer.z, clip.w)"
            }
            _ => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
        };
        let _ = writeln!(out, "    out.o{loc} = {expr};");
    }
    if weight_location.is_some() {
        out.push_str("    out.o_layer_w = layer_w;\n");
    }
    if sky_vis_location.is_some() {
        out.push_str("    var t_sky_vis = 1.0;\n");
        for z in indoor_zones {
            if z.iter().all(|v| v.is_finite()) && z[3] > 0.0 {
                let r_outer = z[3].max(200.0);
                let r_inner = (r_outer - INDOOR_ENCLOSURE_FALLOFF_BAND_UU).max(0.0);
                let s_in = ow_core::fmt::fmt_f(f64::from(r_inner), 3);
                let s_out = ow_core::fmt::fmt_f(f64::from(r_outer), 3);
                let cx = ow_core::fmt::fmt_f(f64::from(z[0]), 3);
                let cy = ow_core::fmt::fmt_f(f64::from(z[1]), 3);
                let cz = ow_core::fmt::fmt_f(f64::from(z[2]), 3);
                let _ = writeln!(
                    out,
                    "    t_sky_vis = min(t_sky_vis, smoothstep({s_in}, {s_out}, length(world.xyz - vec3<f32>({cx}, {cy}, {cz}))));"
                );
            }
        }
        let floor_clamped = if skylight_floor.is_finite() {
            skylight_floor.clamp(0.0, 1.0)
        } else {
            INDOOR_ENCLOSED_SKYLIGHT_FLOOR
        };
        let floor_s = ow_core::fmt::fmt_f(f64::from(floor_clamped), 3);
        let _ = writeln!(out, "    out.o_sky_vis = mix({floor_s}, 1.0, t_sky_vis);");
    }
    out.push_str("    return out;\n}\n");
    out
}

/// Summary statistics for [`Sm3TerrainRuntime`] binding across a map's terrain meshes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sm3TerrainBindStats {
    pub bound_meshes: usize,
    pub total_meshes: usize,
    pub bound_layers: usize,
    pub total_layers: usize,
    pub additive_sun_layers: usize,
    pub lightmapped_meshes: usize,
    pub unique_pipelines: usize,
    pub fallback_meshes: usize,
}

/// Input descriptor for one terrain layer when building [`Sm3TerrainRuntime`].
pub struct Sm3TerrainLayerInput<'a> {
    pub slot: u32,
    pub material_path: Option<&'a str>,
    pub terrain_material_path: Option<&'a str>,
    pub diffuse_path: Option<&'a str>,
    pub sm3_data: Option<&'a Sm3MaterialData>,
    pub uv_scale: [f32; 2],
    pub uv_pan: [f32; 2],
    pub uv_rotation_deg: f32,
    pub diffuse_view: &'a wgpu::TextureView,
    pub normal_view: &'a wgpu::TextureView,
    pub lm0_view: Option<&'a wgpu::TextureView>,
    pub lm1_view: Option<&'a wgpu::TextureView>,
    pub shadow_view: Option<&'a wgpu::TextureView>,
    /// `bIsShadowFactorTexture` from `ShadowMap2D` (`false` = SDF shadow map, `true` = linear factor).
    pub shadow_factor: bool,
    pub lightmap_scale_0: [f32; 3],
    pub lightmap_scale_1: [f32; 3],
    pub lm_uv_scale_bias: [f32; 4],
    pub sh_uv_scale_bias: [f32; 4],
}

struct Sm3TerrainStageBinding {
    pipeline: Arc<CompiledSm3Pipeline>,
    uniform_group: wgpu::BindGroup,
    sampler_group: wgpu::BindGroup,
    viewport_rebind: Option<Sm3ViewportRebindPlan>,
    #[allow(dead_code)]
    compiled_ps: Arc<CompiledSm3Shader>,
    compiled_params: CompiledSm3ParamPlan,
    pending_dirty_flags: u8,
    uniform_expressions: Sm3UniformExpressionSet,
    material_data: Sm3MaterialData,
    arena_offset: usize,
    uniform_bytes: usize,
}

struct Sm3TerrainLayerBinding {
    slot: u32,
    uv_scale: [f32; 2],
    uv_pan: [f32; 2],
    uv_rotation_deg: f32,
    lm_uv_scale_bias: [f32; 4],
    sh_uv_scale_bias: [f32; 4],
    batch_uniforms: Sm3BatchUniforms,
    has_lightmap: bool,
    globals_buffer: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    basepass: Sm3TerrainStageBinding,
    additive_sun: Option<Sm3TerrainStageBinding>,
}

/// Complete live runtime `FTerrainVertexFactory` SM3->WGSL shader binding state attached to a
/// [`crate::terrain_draw::TerrainRenderer`] (`UNVERIFIED` against live `Borderlands2.exe`).
///
/// Atomic per-mesh fallback guarantee: a terrain mesh is bound ONLY when every one of its active
/// layers compiles and validates cleanly (including paired `AdditiveSun` when `NoLightMap` is
/// selected); otherwise that mesh stays `None` and renders via Wave 8's `TERRAIN_SHADER`.
pub struct Sm3TerrainRuntime {
    pub stats: Sm3TerrainBindStats,
    meshes: Vec<Option<Vec<Sm3TerrainLayerBinding>>>,
    uniform_arena: Option<wgpu::Buffer>,
    uniform_staging: Vec<u8>,
    last_frame: Option<Sm3FrameUniforms>,
    uploaded_once: bool,
    samplers_uv: Option<[wgpu::Sampler; 9]>,
    _fallback_cube_tex: wgpu::Texture,
    _fallback_3d_tex: wgpu::Texture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TerrainPipelineKey {
    shader_id: [u8; 16],
    mode: Sm3AdapterMode,
    semantics: Sm3AdapterSemantics,
    additive_blend: bool,
    target_format: wgpu::TextureFormat,
}

impl PartialOrd for TerrainPipelineKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TerrainPipelineKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            self.shader_id,
            self.mode,
            self.semantics,
            self.additive_blend,
            texture_format_ord_key(self.target_format),
        )
            .cmp(&(
                other.shader_id,
                other.mode,
                other.semantics,
                other.additive_blend,
                texture_format_ord_key(other.target_format),
            ))
    }
}

#[allow(clippy::too_many_arguments)]
fn build_terrain_sm3_pipeline_safe(
    device: &wgpu::Device,
    terrain_globals_layout: &wgpu::BindGroupLayout,
    key: TerrainPipelineKey,
    compiled_ps: &CompiledSm3Shader,
    terrain_vertex_bytes: u64,
    depth_format: wgpu::TextureFormat,
    front_face: wgpu::FrontFace,
    indoor_zones: &[[f32; 4]],
    skylight_floor: f32,
) -> Option<CompiledSm3Pipeline> {
    let (_, _, _, uniform_bytes) = sm3_constants_layout(compiled_ps)?;
    let (wrapped_ps_wgsl, weight_loc, sky_vis_loc) =
        wrap_terrain_layer_ps_wgsl_with_sky_vis(compiled_ps, key.mode, !indoor_zones.is_empty())?;
    let vs_wgsl = generate_terrain_adapter_vs_wgsl_with_zones_and_floor(
        compiled_ps,
        key.mode,
        Some(weight_loc),
        sky_vis_loc,
        key.semantics,
        indoor_zones,
        skylight_floor,
    );

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 terrain adapter vs"),
        source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
    });
    let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 terrain compiled ps"),
        source: wgpu::ShaderSource::Wgsl(wrapped_ps_wgsl.into()),
    });

    let uniform_entries: Vec<wgpu::BindGroupLayoutEntry> = if uniform_bytes > 0 {
        vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(uniform_bytes as u64),
            },
            count: None,
        }]
    } else {
        Vec::new()
    };
    let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sm3 terrain ps constants layout"),
        entries: &uniform_entries,
    });

    let mut sampler_entries: Vec<wgpu::BindGroupLayoutEntry> =
        Vec::with_capacity(compiled_ps.samplers_used.len() * 2);
    for decl in &compiled_ps.samplers_used {
        let view_dimension = match decl.dim {
            Sm3SamplerDim::Tex2D => wgpu::TextureViewDimension::D2,
            Sm3SamplerDim::TexCube => wgpu::TextureViewDimension::Cube,
            Sm3SamplerDim::Tex3D => wgpu::TextureViewDimension::D3,
        };
        sampler_entries.push(wgpu::BindGroupLayoutEntry {
            binding: decl.texture_binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        });
        sampler_entries.push(wgpu::BindGroupLayoutEntry {
            binding: decl.sampler_binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    let sampler_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sm3 terrain ps samplers layout"),
        entries: &sampler_entries,
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sm3 terrain pipeline layout"),
        bind_group_layouts: &[
            Some(&uniform_layout),
            Some(&sampler_layout),
            Some(terrain_globals_layout),
        ],
        immediate_size: 0,
    });

    let (blend, write_depth, depth_compare) = if key.additive_blend {
        (
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            false,
            wgpu::CompareFunction::Equal,
        )
    } else {
        (
            wgpu::BlendState::REPLACE,
            true,
            wgpu::CompareFunction::GreaterEqual,
        )
    };

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sm3 terrain material pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: terrain_vertex_bytes,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3,
                    1 => Float32x3,
                    2 => Float32x2,
                    3 => Float32x4,
                    4 => Uint32x4,
                    5 => Float32x4
                ],
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(write_depth),
            depth_compare: Some(depth_compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: key.target_format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    if block_on(scope.pop()).is_some() {
        return None;
    }
    Some(CompiledSm3Pipeline {
        pipeline,
        uniform_layout,
        sampler_layout,
    })
}

impl Sm3TerrainRuntime {
    /// Builds live `FTerrainVertexFactory` SM3->WGSL pipelines and per-layer bindings for every
    /// terrain mesh in `mesh_layers` (`UNVERIFIED` against live `Borderlands2.exe`).
    #[allow(clippy::too_many_arguments)]
    pub fn build<'a, F>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        library: &Sm3ShaderLibrary,
        target_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        front_face: wgpu::FrontFace,
        terrain_vertex_bytes: u64,
        mesh_layers: &[Vec<Sm3TerrainLayerInput<'a>>],
        fallbacks: &Sm3FallbackViews<'a>,
        resolve_tex_view: F,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let indoor_zones = current_scene_indoor_occlusion_zones();
        Self::build_with_indoor_zones_and_floor(
            device,
            queue,
            library,
            target_format,
            depth_format,
            front_face,
            terrain_vertex_bytes,
            mesh_layers,
            fallbacks,
            &indoor_zones,
            INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR,
            resolve_tex_view,
        )
    }

    /// Like [`Self::build`], accepting explicit cooked indoor roof-enclosure spheres
    /// (`terrain_indoor_zones`) that smoothly attenuate ONLY `AmbientColorAndSkyFactor.w` down to
    /// [`INDOOR_ENCLOSED_SKYLIGHT_FLOOR`] on roof-covered indoor terrain floors while keeping
    /// baked `LightMapTexture2D` irradiance and outdoor terrain `100%` untouched (`UNVERIFIED`).
    #[allow(clippy::too_many_arguments)]
    pub fn build_with_indoor_zones<'a, F>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        library: &Sm3ShaderLibrary,
        target_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        front_face: wgpu::FrontFace,
        terrain_vertex_bytes: u64,
        mesh_layers: &[Vec<Sm3TerrainLayerInput<'a>>],
        fallbacks: &Sm3FallbackViews<'a>,
        terrain_indoor_zones: &[[f32; 4]],
        resolve_tex_view: F,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        Self::build_with_indoor_zones_and_floor(
            device,
            queue,
            library,
            target_format,
            depth_format,
            front_face,
            terrain_vertex_bytes,
            mesh_layers,
            fallbacks,
            terrain_indoor_zones,
            INDOOR_ENCLOSED_SKYLIGHT_FLOOR,
            resolve_tex_view,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_with_indoor_zones_and_floor<'a, F>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        library: &Sm3ShaderLibrary,
        target_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        front_face: wgpu::FrontFace,
        terrain_vertex_bytes: u64,
        mesh_layers: &[Vec<Sm3TerrainLayerInput<'a>>],
        fallbacks: &Sm3FallbackViews<'a>,
        terrain_indoor_zones: &[[f32; 4]],
        skylight_floor: f32,
        mut resolve_tex_view: F,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let (fallback_cube_tex, fallback_cube_view) = create_fallback_cube_texture(device, queue);
        let (fallback_3d_tex, fallback_3d_view) = create_fallback_3d_texture(device, queue);
        let terrain_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sm3 terrain globals layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(TERRAIN_SM3_GLOBALS_BYTES),
                    },
                    count: None,
                }],
            });

        let limits = device.limits();
        let min_align = usize::try_from(limits.min_uniform_buffer_offset_alignment)
            .unwrap_or(256)
            .max(16);
        let max_buffer_size = limits.max_buffer_size;
        let max_uniform_binding_size = u64::from(limits.max_uniform_buffer_binding_size);

        let mut pipe_cache: DetMap<TerrainPipelineKey, Option<Arc<CompiledSm3Pipeline>>> =
            DetMap::new();
        // Conservative cooked-data-driven roof-enclosure attenuation on terrain BasePass:
        // unlike #1358's full zeroing (0.0), `generate_terrain_adapter_vs_wgsl_with_zones`
        // clamps `o_sky_vis` to `[INDOOR_ENCLOSED_SKYLIGHT_FLOOR, 1.0]` and scales ONLY
        // `AmbientColorAndSkyFactor.w`, preserving 100% of baked `LightMapTexture2D` irradiance
        // and leaving outdoor terrain at `1.0` (`UNVERIFIED` against live `Borderlands2.exe`).
        let mut unique_pipelines = 0usize;
        let mut tex_view_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();
        let mut total_arena_bytes = 0usize;

        let mut resolve_cached_view = |path: &str, srgb: bool| -> Option<wgpu::TextureView> {
            let key = (path.to_string(), srgb);
            if let Some(existing) = tex_view_cache.get(&key) {
                return existing.clone();
            }
            let view = resolve_tex_view(path, srgb);
            tex_view_cache.insert(key, view.clone());
            view
        };

        struct PendingStage {
            pipeline: Arc<CompiledSm3Pipeline>,
            sampler_group: wgpu::BindGroup,
            viewport_rebind: Option<Sm3ViewportRebindPlan>,
            compiled_ps: Arc<CompiledSm3Shader>,
            uniform_expressions: Sm3UniformExpressionSet,
            material_data: Sm3MaterialData,
            arena_offset: usize,
            uniform_bytes: usize,
        }
        struct PendingLayer {
            slot: u32,
            uv_scale: [f32; 2],
            uv_pan: [f32; 2],
            uv_rotation_deg: f32,
            lm_uv_scale_bias: [f32; 4],
            sh_uv_scale_bias: [f32; 4],
            batch_uniforms: Sm3BatchUniforms,
            has_lightmap: bool,
            basepass: PendingStage,
            additive_sun: Option<PendingStage>,
        }

        let mut pending_meshes: Vec<Option<Vec<PendingLayer>>> =
            Vec::with_capacity(mesh_layers.len());
        let mut bound_meshes = 0usize;
        let mut bound_layers = 0usize;
        let mut total_layers = 0usize;
        let mut additive_sun_layers = 0usize;

        for layers in mesh_layers {
            total_layers += layers.len();
            if layers.is_empty() {
                pending_meshes.push(None);
                continue;
            }
            let mut mesh_arena_cursor = total_arena_bytes;
            let mut built_layers: Vec<PendingLayer> = Vec::with_capacity(layers.len());
            let mut all_ok = true;

            for (idx_in_mesh, layer) in layers.iter().enumerate() {
                let mat_short = layer
                    .material_path
                    .and_then(|p| p.rsplit('.').next())
                    .map(|s| s.rsplit_once(':').map_or(s, |(_, t)| t));
                let tmat_short = layer
                    .terrain_material_path
                    .and_then(|p| p.rsplit('.').next())
                    .map(|s| s.rsplit_once(':').map_or(s, |(_, t)| t));
                let has_tex_lm = layer.lm0_view.is_some() && layer.lm1_view.is_some();
                let mut shader_map = layer
                    .sm3_data
                    .and_then(|d| resolve_material_shader_map(&library.ref_cache, d))
                    .or_else(|| {
                        library
                            .ref_cache
                            .find_terrain_material_map(mat_short, tmat_short)
                    });
                // When a terrain mesh has a cooked `FLightMap2D` (`has_tex_lm`) and the direct
                // `FLocalVertexFactory` material map (e.g. `Mat_PatchySnow`, `Mat_Junk`) lacks a
                // `LightMapTexture` policy (falling back to `NoLightMap`), upgrade to the cooked
                // `TMR:` `FTerrainVertexFactory` shader map so every lightmapped terrain layer
                // samples its real baked `LightMapTexture2D` (`UNVERIFIED`).
                if has_tex_lm
                    && shader_map.is_some_and(|sm| {
                        select_basepass_ps_ref_for_vf(
                            sm,
                            Sm3VertexFactoryKind::Terrain,
                            Sm3LightPolicy::DirectionalTextureLm,
                        )
                        .is_none_or(|(_, p)| !matches!(p, Sm3LightPolicy::DirectionalTextureLm))
                    })
                    && let Some(tmr) = library
                        .ref_cache
                        .find_terrain_tmr_material_map(mat_short, tmat_short)
                    && select_basepass_ps_ref_for_vf(
                        tmr,
                        Sm3VertexFactoryKind::Terrain,
                        Sm3LightPolicy::DirectionalTextureLm,
                    )
                    .is_some_and(|(_, p)| matches!(p, Sm3LightPolicy::DirectionalTextureLm))
                {
                    shader_map = Some(tmr);
                }
                let Some(shader_map) = shader_map else {
                    all_ok = false;
                    break;
                };
                let has_shadow = layer.shadow_view.is_some();
                let unlit_plus_sun = !has_tex_lm
                    && select_basepass_ps_ref_for_vf(
                        shader_map,
                        Sm3VertexFactoryKind::Terrain,
                        Sm3LightPolicy::NoLightMap,
                    )
                    .is_some()
                    && select_additive_sun_ps_ref_for_vf(
                        shader_map,
                        Sm3VertexFactoryKind::Terrain,
                        ShadowMode::None,
                        false,
                    )
                    .is_some();
                let wanted_policy = if has_tex_lm {
                    Sm3LightPolicy::DirectionalTextureLm
                } else if unlit_plus_sun {
                    Sm3LightPolicy::NoLightMap
                } else {
                    Sm3LightPolicy::DirectionalLit
                };
                let Some((ps_ref, eff_policy)) = select_basepass_ps_ref_for_vf(
                    shader_map,
                    Sm3VertexFactoryKind::Terrain,
                    wanted_policy,
                ) else {
                    all_ok = false;
                    break;
                };
                let has_lightmap = matches!(eff_policy, Sm3LightPolicy::DirectionalTextureLm);
                let Ok((compiled_ps, _)) = library.get_or_compile_shader(&ps_ref.shader_id) else {
                    all_ok = false;
                    break;
                };
                let Some((_, _, _, uniform_bytes)) = sm3_constants_layout(&compiled_ps) else {
                    all_ok = false;
                    break;
                };
                if (uniform_bytes as u64) > max_uniform_binding_size {
                    all_ok = false;
                    break;
                }
                let (arena_offset, next_cursor) = if uniform_bytes > 0 {
                    let Some(off) = align_up(mesh_arena_cursor, min_align) else {
                        all_ok = false;
                        break;
                    };
                    let Some(span) = align_up(uniform_bytes, min_align) else {
                        all_ok = false;
                        break;
                    };
                    let Some(next) = off.checked_add(span) else {
                        all_ok = false;
                        break;
                    };
                    if (next as u64) > max_buffer_size {
                        all_ok = false;
                        break;
                    }
                    (off, next)
                } else {
                    (0, mesh_arena_cursor)
                };

                let base_semantics = resolve_paired_vs_semantics(
                    library,
                    shader_map,
                    Sm3VertexFactoryKind::Terrain,
                    ps_ref,
                );
                let pkey = TerrainPipelineKey {
                    shader_id: ps_ref.shader_id,
                    mode: Sm3AdapterMode::from(eff_policy),
                    semantics: base_semantics,
                    additive_blend: idx_in_mesh > 0,
                    target_format,
                };
                let pipe_opt = if let Some(cached) = pipe_cache.get(&pkey) {
                    cached.clone()
                } else {
                    let built = build_terrain_sm3_pipeline_safe(
                        device,
                        &terrain_globals_layout,
                        pkey,
                        &compiled_ps,
                        terrain_vertex_bytes,
                        depth_format,
                        front_face,
                        terrain_indoor_zones,
                        skylight_floor,
                    )
                    .map(Arc::new);
                    if built.is_some() {
                        unique_pipelines += 1;
                    }
                    pipe_cache.insert(pkey, built.clone());
                    built
                };
                let Some(compiled_pipe) = pipe_opt else {
                    all_ok = false;
                    break;
                };

                let default_mat = Sm3MaterialData::default();
                let mat_data = layer.sm3_data.unwrap_or(&default_mat);
                let mut resolve_terrain_tex =
                    |path: &str, srgb: bool| -> Option<wgpu::TextureView> {
                        if let Some(v) = resolve_cached_view(path, srgb) {
                            return Some(v);
                        }
                        if srgb {
                            Some(layer.diffuse_view.clone())
                        } else {
                            Some(layer.normal_view.clone())
                        }
                    };
                let mut no_cube = |_: &str, _: &[String; 6], _: bool| None;
                let layer_fallbacks = Sm3FallbackViews {
                    grey_srgb: layer.diffuse_view,
                    white_linear: fallbacks.white_linear,
                    light_attenuation: fallbacks.light_attenuation,
                    scene_color: fallbacks.scene_color,
                    scene_depth: fallbacks.scene_depth,
                    repeat_sampler: fallbacks.repeat_sampler,
                    clamp_sampler: fallbacks.clamp_sampler,
                    samplers_uv: fallbacks.samplers_uv,
                };
                let lm0_v = layer.lm0_view.unwrap_or(fallbacks.white_linear);
                let lm1_v = layer.lm1_view.unwrap_or(fallbacks.white_linear);
                let sh_v = layer.shadow_view.unwrap_or(fallbacks.white_linear);
                let Some((sampler_group, viewport_rebind, _)) = build_sampler_bind_group_safe(
                    device,
                    &compiled_pipe.sampler_layout,
                    &compiled_ps,
                    &shader_map.uniform_expressions,
                    mat_data,
                    layer.diffuse_path,
                    lm0_v,
                    lm1_v,
                    sh_v,
                    &layer_fallbacks,
                    &fallback_cube_view,
                    &fallback_3d_view,
                    &mut resolve_terrain_tex,
                    &mut no_cube,
                ) else {
                    all_ok = false;
                    break;
                };

                let base_stage = PendingStage {
                    pipeline: compiled_pipe,
                    sampler_group,
                    viewport_rebind,
                    compiled_ps,
                    uniform_expressions: shader_map.uniform_expressions.clone(),
                    material_data: mat_data.clone(),
                    arena_offset,
                    uniform_bytes,
                };

                let mut sun_stage: Option<(PendingStage, usize)> = None;
                let want_sun = matches!(
                    eff_policy,
                    Sm3LightPolicy::DirectionalTextureLm | Sm3LightPolicy::NoLightMap
                );
                let sun_shadow_mode = if has_shadow {
                    if layer.shadow_factor {
                        ShadowMode::Factor
                    } else {
                        ShadowMode::DistanceField
                    }
                } else {
                    ShadowMode::None
                };
                if want_sun
                    && let Some(sun_ref) = select_additive_sun_ps_ref_for_vf(
                        shader_map,
                        Sm3VertexFactoryKind::Terrain,
                        sun_shadow_mode,
                        has_shadow,
                    )
                    && let Ok((sun_ps, _)) = library.get_or_compile_shader(&sun_ref.shader_id)
                    && let Some((_, _, _, sun_ub)) = sm3_constants_layout(&sun_ps)
                    && (sun_ub as u64) <= max_uniform_binding_size
                    && let Some((sun_off, sun_next)) = (if sun_ub > 0 {
                        align_up(next_cursor, min_align).and_then(|off| {
                            align_up(sun_ub, min_align)
                                .and_then(|span| off.checked_add(span))
                                .filter(|&next| (next as u64) <= max_buffer_size)
                                .map(|next| (off, next))
                        })
                    } else {
                        Some((0, next_cursor))
                    })
                {
                    let sun_semantics = resolve_paired_vs_semantics(
                        library,
                        shader_map,
                        Sm3VertexFactoryKind::Terrain,
                        sun_ref,
                    );
                    let sun_key = TerrainPipelineKey {
                        shader_id: sun_ref.shader_id,
                        mode: Sm3AdapterMode::AdditiveSunLight,
                        semantics: sun_semantics,
                        additive_blend: true,
                        target_format,
                    };
                    let sun_pipe_opt = if let Some(cached) = pipe_cache.get(&sun_key) {
                        cached.clone()
                    } else {
                        let built = build_terrain_sm3_pipeline_safe(
                            device,
                            &terrain_globals_layout,
                            sun_key,
                            &sun_ps,
                            terrain_vertex_bytes,
                            depth_format,
                            front_face,
                            &[],
                            skylight_floor,
                        )
                        .map(Arc::new);
                        if built.is_some() {
                            unique_pipelines += 1;
                        }
                        pipe_cache.insert(sun_key, built.clone());
                        built
                    };
                    if let Some(sun_pipe) = sun_pipe_opt
                        && let Some((sun_smp, sun_rebind, _)) = build_sampler_bind_group_safe(
                            device,
                            &sun_pipe.sampler_layout,
                            &sun_ps,
                            &shader_map.uniform_expressions,
                            mat_data,
                            layer.diffuse_path,
                            lm0_v,
                            lm1_v,
                            sh_v,
                            &layer_fallbacks,
                            &fallback_cube_view,
                            &fallback_3d_view,
                            &mut resolve_terrain_tex,
                            &mut no_cube,
                        )
                    {
                        sun_stage = Some((
                            PendingStage {
                                pipeline: sun_pipe,
                                sampler_group: sun_smp,
                                viewport_rebind: sun_rebind,
                                compiled_ps: sun_ps,
                                uniform_expressions: shader_map.uniform_expressions.clone(),
                                material_data: mat_data.clone(),
                                arena_offset: sun_off,
                                uniform_bytes: sun_ub,
                            },
                            sun_next,
                        ));
                    }
                }

                // Atomic commit: if NoLightMap or DirectionalTextureLm expects AdditiveSun, never
                // leave a terrain layer without sunlight.
                if want_sun && sun_stage.is_none() {
                    all_ok = false;
                    break;
                }

                mesh_arena_cursor = sun_stage.as_ref().map_or(next_cursor, |(_, n)| *n);
                let batch_uniforms = Sm3BatchUniforms {
                    lightmap_scale_0: layer.lightmap_scale_0,
                    lightmap_scale_1: layer.lightmap_scale_1,
                    use_raw_sky: has_lightmap,
                    shadow_factor: has_shadow && layer.shadow_factor,
                    ..Default::default()
                };
                built_layers.push(PendingLayer {
                    slot: layer.slot,
                    uv_scale: layer.uv_scale,
                    uv_pan: layer.uv_pan,
                    uv_rotation_deg: layer.uv_rotation_deg,
                    lm_uv_scale_bias: layer.lm_uv_scale_bias,
                    sh_uv_scale_bias: layer.sh_uv_scale_bias,
                    batch_uniforms,
                    has_lightmap,
                    basepass: base_stage,
                    additive_sun: sun_stage.map(|(s, _)| s),
                });
            }

            if all_ok && !built_layers.is_empty() {
                total_arena_bytes = mesh_arena_cursor;
                bound_meshes += 1;
                bound_layers += built_layers.len();
                additive_sun_layers += built_layers
                    .iter()
                    .filter(|l| l.additive_sun.is_some())
                    .count();
                pending_meshes.push(Some(built_layers));
            } else {
                pending_meshes.push(None);
            }
        }

        let uniform_arena =
            if total_arena_bytes > 0 && (total_arena_bytes as u64) <= max_buffer_size {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sm3 terrain constants arena"),
                    size: total_arena_bytes as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if block_on(scope.pop()).is_none() {
                    Some(buf)
                } else {
                    None
                }
            } else {
                None
            };
        if total_arena_bytes > 0 && uniform_arena.is_none() {
            total_arena_bytes = 0;
            pending_meshes.iter_mut().for_each(|m| *m = None);
            bound_meshes = 0;
            bound_layers = 0;
            additive_sun_layers = 0;
        }

        let make_stage = |st: PendingStage,
                          batch_uniforms: &Sm3BatchUniforms|
         -> Option<Sm3TerrainStageBinding> {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let uniform_group = if st.uniform_bytes > 0
                && let Some(ref arena) = uniform_arena
            {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 terrain ps constants"),
                    layout: &st.pipeline.uniform_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: arena,
                            offset: st.arena_offset as u64,
                            size: std::num::NonZeroU64::new(st.uniform_bytes as u64),
                        }),
                    }],
                })
            } else {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 terrain ps constants empty"),
                    layout: &st.pipeline.uniform_layout,
                    entries: &[],
                })
            };
            if block_on(scope.pop()).is_some() {
                return None;
            }
            let compiled_params = CompiledSm3ParamPlan::compile(
                &st.compiled_ps,
                &st.uniform_expressions,
                &st.material_data,
                batch_uniforms,
            );
            let pending_dirty_flags = compiled_params.dynamic_flags;
            Some(Sm3TerrainStageBinding {
                pipeline: st.pipeline,
                uniform_group,
                sampler_group: st.sampler_group,
                viewport_rebind: st.viewport_rebind,
                compiled_ps: st.compiled_ps,
                compiled_params,
                pending_dirty_flags,
                uniform_expressions: st.uniform_expressions,
                material_data: st.material_data,
                arena_offset: st.arena_offset,
                uniform_bytes: st.uniform_bytes,
            })
        };

        let mut final_meshes: Vec<Option<Vec<Sm3TerrainLayerBinding>>> =
            Vec::with_capacity(pending_meshes.len());
        let mut final_bound_meshes = 0usize;
        let mut final_bound_layers = 0usize;
        let mut final_sun_layers = 0usize;

        for maybe_layers in pending_meshes {
            let Some(pl_list) = maybe_layers else {
                final_meshes.push(None);
                continue;
            };
            let mut out_layers = Vec::with_capacity(pl_list.len());
            let mut ok = true;
            for pl in pl_list {
                let Some(bp) = make_stage(pl.basepass, &pl.batch_uniforms) else {
                    ok = false;
                    break;
                };
                let sun = match pl.additive_sun {
                    Some(s) => {
                        let Some(built) = make_stage(s, &pl.batch_uniforms) else {
                            ok = false;
                            break;
                        };
                        Some(built)
                    }
                    None => None,
                };
                let g_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sm3 terrain layer globals"),
                    size: TERRAIN_SM3_GLOBALS_BYTES,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 terrain layer globals group"),
                    layout: &terrain_globals_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: globals_buffer.as_entire_binding(),
                    }],
                });
                if block_on(g_scope.pop()).is_some() {
                    ok = false;
                    break;
                }
                out_layers.push(Sm3TerrainLayerBinding {
                    slot: pl.slot,
                    uv_scale: pl.uv_scale,
                    uv_pan: pl.uv_pan,
                    uv_rotation_deg: pl.uv_rotation_deg,
                    lm_uv_scale_bias: pl.lm_uv_scale_bias,
                    sh_uv_scale_bias: pl.sh_uv_scale_bias,
                    batch_uniforms: pl.batch_uniforms,
                    has_lightmap: pl.has_lightmap,
                    globals_buffer,
                    globals_group,
                    basepass: bp,
                    additive_sun: sun,
                });
            }
            if ok && !out_layers.is_empty() {
                final_bound_meshes += 1;
                final_bound_layers += out_layers.len();
                final_sun_layers += out_layers
                    .iter()
                    .filter(|l| l.additive_sun.is_some())
                    .count();
                final_meshes.push(Some(out_layers));
            } else {
                final_meshes.push(None);
            }
        }
        let _ = (bound_meshes, bound_layers, additive_sun_layers);

        let final_lightmapped_meshes = final_meshes
            .iter()
            .flatten()
            .filter(|layers| layers.iter().any(|l| l.has_lightmap))
            .count();
        let stats = Sm3TerrainBindStats {
            bound_meshes: final_bound_meshes,
            total_meshes: mesh_layers.len(),
            bound_layers: final_bound_layers,
            total_layers,
            additive_sun_layers: final_sun_layers,
            lightmapped_meshes: final_lightmapped_meshes,
            unique_pipelines,
            fallback_meshes: mesh_layers.len().saturating_sub(final_bound_meshes),
        };

        let mut uniform_staging = vec![0u8; total_arena_bytes];
        for layers in final_meshes.iter().flatten() {
            for layer in layers {
                for st in std::iter::once(&layer.basepass).chain(layer.additive_sun.iter()) {
                    if st.uniform_bytes == 0 {
                        continue;
                    }
                    if let Some(end) = st.arena_offset.checked_add(st.uniform_bytes)
                        && end <= uniform_staging.len()
                    {
                        st.compiled_params
                            .write_static(&mut uniform_staging[st.arena_offset..end]);
                    }
                }
            }
        }

        Self {
            stats,
            meshes: final_meshes,
            uniform_arena,
            uniform_staging,
            last_frame: None,
            uploaded_once: false,
            samplers_uv: fallbacks.samplers_uv.cloned(),
            _fallback_cube_tex: fallback_cube_tex,
            _fallback_3d_tex: fallback_3d_tex,
        }
    }

    /// Returns whether terrain mesh `mesh_index` is atomically bound to SM3 shaders.
    pub fn has_mesh(&self, mesh_index: usize) -> bool {
        self.meshes
            .get(mesh_index)
            .is_some_and(|m| m.as_ref().is_some_and(|l| !l.is_empty()))
    }

    /// Updates all bound terrain SM3 layer vertex-adapter uniforms and PS constant blocks.
    pub fn update_uniforms(&mut self, queue: &wgpu::Queue, frame: &Sm3FrameUniforms) {
        let changed = match self.last_frame.as_ref() {
            Some(prev) => sm3_frame_change_mask(prev, frame),
            None => SM3_DYN_ALL,
        };
        self.last_frame = Some(*frame);
        let mut any_ps_written = !self.uploaded_once;
        let globals_changed =
            !self.uploaded_once || (changed & (SM3_DYN_CAMERA | SM3_DYN_LIGHTING)) != 0;

        for layers in self.meshes.iter_mut().flatten() {
            for layer in layers.iter_mut() {
                if globals_changed {
                    let g_bytes = pack_terrain_sm3_globals_with_lm(
                        &frame.view_proj,
                        frame.camera_pos,
                        frame.sun_dir,
                        layer.uv_scale,
                        layer.uv_pan,
                        layer.uv_rotation_deg,
                        layer.slot,
                        layer.lm_uv_scale_bias,
                        layer.sh_uv_scale_bias,
                    );
                    queue.write_buffer(&layer.globals_buffer, 0, &g_bytes);
                }
                let batch_uniforms = &layer.batch_uniforms;
                for st in std::iter::once(&mut layer.basepass).chain(layer.additive_sun.iter_mut())
                {
                    if st.uniform_bytes == 0 {
                        continue;
                    }
                    st.pending_dirty_flags |= changed & st.compiled_params.dynamic_flags;
                    if st.pending_dirty_flags != 0 {
                        if let Some(end) = st.arena_offset.checked_add(st.uniform_bytes)
                            && end <= self.uniform_staging.len()
                        {
                            st.compiled_params.pack_dynamic(
                                &st.uniform_expressions,
                                &st.material_data,
                                frame,
                                batch_uniforms,
                                &mut self.uniform_staging[st.arena_offset..end],
                            );
                            any_ps_written = true;
                        }
                        st.pending_dirty_flags = 0;
                    }
                }
            }
        }
        if any_ps_written && let Some(ref arena) = self.uniform_arena {
            queue.write_buffer(arena, 0, &self.uniform_staging);
        }
        self.uploaded_once = true;
    }

    /// Returns per-slot `Some([bool; 4])` lightmap-bound flags for a bound terrain mesh `mesh_idx`,
    /// indicating which layer slots actually compiled a `LightMapTexture` SM3 shader (so
    /// `fs_dynamic_lights` only skips `is_static_baked` point lights on layers that truly sample a
    /// baked lightmap), or `None` when `mesh_idx` is not bound to SM3.
    pub fn mesh_layer_has_lightmap(&self, mesh_idx: usize) -> Option<[bool; 4]> {
        let layers = self.meshes.get(mesh_idx)?.as_ref()?;
        let mut out = [false; 4];
        for layer in layers {
            let slot = layer.slot as usize;
            if slot < out.len() {
                out[slot] = layer.has_lightmap;
            }
        }
        Some(out)
    }

    /// Rebinds `LightAttenuationTexture` across every bound terrain SM3 pass that samples it,
    /// preserving any other retained viewport slots.
    pub fn rebind_light_attenuation(
        &mut self,
        device: &wgpu::Device,
        light_attenuation_view: &wgpu::TextureView,
        repeat_sampler: &wgpu::Sampler,
        clamp_sampler: &wgpu::Sampler,
    ) -> bool {
        let patch = Sm3ViewportPatch {
            light_attenuation: Some(light_attenuation_view),
            scene_color: None,
            scene_depth: None,
        };
        let mut rebuilt: Vec<(usize, usize, bool, wgpu::BindGroup)> = Vec::new();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        for (mi, maybe_layers) in self.meshes.iter().enumerate() {
            let Some(layers) = maybe_layers.as_ref() else {
                continue;
            };
            for (li, layer) in layers.iter().enumerate() {
                for (is_sun, st) in [(false, Some(&layer.basepass)), (true, layer.additive_sun.as_ref())] {
                    let Some(st) = st else { continue };
                    let Some(plan) = st.viewport_rebind.as_ref() else { continue };
                    if !plan.uses_light_attenuation {
                        continue;
                    }
                    let group = rebuild_viewport_bind_group(
                        device,
                        &st.pipeline.sampler_layout,
                        plan,
                        &patch,
                        repeat_sampler,
                        clamp_sampler,
                        self.samplers_uv.as_ref(),
                    );
                    rebuilt.push((mi, li, is_sun, group));
                }
            }
        }
        if let Some(e) = block_on(scope.pop()) {
            eprintln!("sm3 terrain runtime: rebind_light_attenuation validation error: {e}");
            return false;
        }
        for (mi, li, is_sun, group) in rebuilt {
            if let Some(Some(layers)) = self.meshes.get_mut(mi)
                && let Some(layer) = layers.get_mut(li)
            {
                if is_sun {
                    if let Some(ref mut sun) = layer.additive_sun {
                        sun.sampler_group = group;
                        if let Some(plan) = sun.viewport_rebind.as_mut() {
                            plan.apply_patch(&patch);
                        }
                    }
                } else {
                    layer.basepass.sampler_group = group;
                    if let Some(plan) = layer.basepass.viewport_rebind.as_mut() {
                        plan.apply_patch(&patch);
                    }
                }
            }
        }
        true
    }

    /// Draws all SM3 layers (BasePass + AdditiveSun) for terrain mesh `mesh_index` over the
    /// already-bound vertex/index buffers and visible chunk ranges. Returns `true` if drawn via
    /// SM3, or `false` if the caller should fall back to Wave 8's `TERRAIN_SHADER`.
    pub fn draw_mesh<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        mesh_index: usize,
        chunk_ranges: &[std::ops::Range<u32>],
        sun_active: bool,
    ) -> bool {
        let Some(Some(layers)) = self.meshes.get(mesh_index) else {
            return false;
        };
        if layers.is_empty() || chunk_ranges.is_empty() {
            return true;
        }
        for layer in layers {
            pass.set_pipeline(&layer.basepass.pipeline.pipeline);
            pass.set_bind_group(0, &layer.basepass.uniform_group, &[]);
            pass.set_bind_group(1, &layer.basepass.sampler_group, &[]);
            pass.set_bind_group(2, &layer.globals_group, &[]);
            for range in chunk_ranges {
                pass.draw_indexed(range.clone(), 0, 0..1);
            }
            if sun_active
                && let Some(ref sun) = layer.additive_sun
            {
                pass.set_pipeline(&sun.pipeline.pipeline);
                pass.set_bind_group(0, &sun.uniform_group, &[]);
                pass.set_bind_group(1, &sun.sampler_group, &[]);
                pass.set_bind_group(2, &layer.globals_group, &[]);
                for range in chunk_ranges {
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }
            }
        }
        true
    }

    /// Like [`Self::draw_mesh`], accepting `(index_range, active_layer_mask)` per visible terrain
    /// chunk so additive layers (`layer_idx > 0`, plus `additive_sun` on every layer) whose blend
    /// weight is `0` across a chunk are skipped cleanly while `layer_idx == 0`'s `BlendState::REPLACE`
    /// BasePass always clears the sky dome behind every visible terrain chunk (`UNVERIFIED` host
    /// hot-path optimization).
    pub fn draw_mesh_masked<'pass>(
        &'pass self,
        pass: &mut wgpu::RenderPass<'pass>,
        mesh_index: usize,
        chunks: &[(std::ops::Range<u32>, u8)],
        sun_active: bool,
    ) -> bool {
        let Some(Some(layers)) = self.meshes.get(mesh_index) else {
            return false;
        };
        if layers.is_empty() || chunks.is_empty() {
            return true;
        }
        for (layer_idx, layer) in layers.iter().enumerate() {
            let layer_bit = 1u8 << (layer.slot.min(7));
            let any_active = chunks.iter().any(|&(_, mask)| (mask & layer_bit) != 0);
            // Layer 0 (`idx_in_mesh == 0`) uses `BlendState::REPLACE` (`additive_blend: false`)
            // to overwrite the pre-drawn sky dome in HDR SceneColor with `layer0 * w0` (or `0`
            // where `w0 == 0`). Skipping layer 0 on chunks where only layers 1..3 have non-zero
            // weight leaves the bright sky dome intact so subsequent additive layers add on top
            // of the sky (blowing out snow ripples and washing out cast shadows).
            let must_clear_scene = layer_idx == 0;
            if must_clear_scene || any_active {
                pass.set_pipeline(&layer.basepass.pipeline.pipeline);
                pass.set_bind_group(0, &layer.basepass.uniform_group, &[]);
                pass.set_bind_group(1, &layer.basepass.sampler_group, &[]);
                pass.set_bind_group(2, &layer.globals_group, &[]);
                for (range, mask) in chunks {
                    if terrain_layer_draws_chunk_basepass(layer_idx, *mask, layer_bit) {
                        pass.draw_indexed(range.clone(), 0, 0..1);
                    }
                }
            }
            if sun_active
                && any_active
                && let Some(ref sun) = layer.additive_sun
            {
                pass.set_pipeline(&sun.pipeline.pipeline);
                pass.set_bind_group(0, &sun.uniform_group, &[]);
                pass.set_bind_group(1, &sun.sampler_group, &[]);
                pass.set_bind_group(2, &layer.globals_group, &[]);
                for (range, mask) in chunks {
                    if (*mask & layer_bit) != 0 {
                        pass.draw_indexed(range.clone(), 0, 0..1);
                    }
                }
            }
        }
        true
    }
}

/// Returns `true` when SM3 terrain layer `layer_idx` must execute its BasePass for a visible chunk
/// with `chunk_mask`. Layer `0` (`BlendState::REPLACE`) always runs so the HDR target overwrites
/// the pre-drawn sky dome even when `w0 == 0` across the chunk; additive layers (`layer_idx > 0`)
/// only run when their layer bit is active in `chunk_mask`.
#[inline]
fn terrain_layer_draws_chunk_basepass(layer_idx: usize, chunk_mask: u8, layer_bit: u8) -> bool {
    layer_idx == 0 || (chunk_mask & layer_bit) != 0
}

// ============================================================================
// Skinned Mesh SM3 -> WGSL Runtime (`FGPUSkinVertexFactory`, `UNVERIFIED`)
// ============================================================================

/// Generates a Naga-valid WGSL vertex shader adapter matching `crate::anim::gpu`'s skinned
/// output vertex layout (`OUT_VERTEX_BYTES = 48`: `@location(0) position: vec4<f32>`,
/// `@location(1) normal: vec4<f32>`, `@location(2) tangent: vec4<f32>`; `UV_VERTEX_BYTES = 16`:
/// `@location(3) uv0: vec2<f32>`, `@location(4) uv1: vec2<f32>`) and `@group(2)` `Globals`,
/// emitting the exact `@location(k)` varyings expected by BL2's compiled `FGPUSkinVertexFactory`
/// SM3 pixel shader (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn generate_skinned_adapter_vs_wgsl(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
) -> String {
    let has_color0 = compiled_ps
        .inputs
        .iter()
        .any(|i| i.semantic == Sm3Semantic::Color && i.usage_index == 0);
    let has_color1 = compiled_ps
        .inputs
        .iter()
        .any(|i| i.semantic == Sm3Semantic::Color && i.usage_index == 1);
    let semantics = Sm3AdapterSemantics {
        color0: if has_color0 && has_color1 {
            Sm3Color0Role::WorldTangent
        } else {
            Sm3Color0Role::VColor
        },
        color1: Sm3Color1Role::WorldNormal,
        vcolor_texcoord: None,
    };
    generate_skinned_adapter_vs_wgsl_with_semantics(compiled_ps, mode, semantics)
}

/// Like [`generate_skinned_adapter_vs_wgsl`], using explicit [`Sm3AdapterSemantics`] resolved from
/// the paired `FGPUSkinVertexFactory` vertex shader and preserving per-vertex tangent `handedness`
/// in `COLOR1.w` (`vec4<f32>(wn, handedness)`) so mirrored skeletal UV halves compute valid
/// normal-map bitangents (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn generate_skinned_adapter_vs_wgsl_with_semantics(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    semantics: Sm3AdapterSemantics,
) -> String {
    let bp_tc4_translated_world = ps_uses_camera_world_pos(compiled_ps);
    let mut loc_semantics: BTreeMap<u32, (Sm3Semantic, u8)> = BTreeMap::new();
    for inp in &compiled_ps.inputs {
        if let Some(loc) = inp.wgsl_location {
            loc_semantics
                .entry(loc)
                .or_insert((inp.semantic, inp.usage_index));
        }
    }

    let mut out = String::with_capacity(2048);
    out.push_str(
        "// OpenWillow SM3 Runtime FGPUSkinVertexFactory Adapter (UNVERIFIED)\n\
         struct Sm3SkinnedAdapterGlobals {\n\
         \x20   view_proj: mat4x4<f32>,\n\
         \x20   sun_dir: vec4<f32>,\n\
         \x20   sun: vec4<f32>,\n\
         \x20   sky_upper: vec4<f32>,\n\
         \x20   sky_lower: vec4<f32>,\n\
         \x20   params: vec4<f32>,\n\
         \x20   camera_pos: vec4<f32>,\n\
         \x20   fog_color: vec4<f32>,\n\
         \x20   rim_color: vec4<f32>,\n\
         \x20   fog2_color_max: vec4<f32>,\n\
         \x20   fog2_params: vec4<f32>,\n\
         \x20   fog2_extra: vec4<f32>,\n\
         \x20   lightmap_tint: vec4<f32>,\n\
         \x20   shadow_view_proj: mat4x4<f32>,\n\
         \x20   shadow_params: vec4<f32>,\n\
         \x20   celestial_a: vec4<f32>,\n\
         \x20   celestial_b: vec4<f32>,\n\
         \x20   sky_tint: vec4<f32>,\n\
         \x20   tod_spec_sdf: vec4<f32>,\n\
         \x20   sdf_sky_ctrl: vec4<f32>,\n\
         \x20   sky_mat_params: vec4<f32>,\n\
         \x20   cam_fwd_ctrl: vec4<f32>,\n\
         \x20   raw_sky_upper: vec4<f32>,\n\
         \x20   raw_sky_lower: vec4<f32>,\n\
         };\n\
         @group(2) @binding(0) var<uniform> globals: Sm3SkinnedAdapterGlobals;\n\
         \n\
         struct SkinnedAdapterVertexIn {\n\
         \x20   @location(0) position: vec4<f32>,\n\
         \x20   @location(1) normal: vec4<f32>,\n\
         \x20   @location(2) tangent: vec4<f32>,\n\
         \x20   @location(3) uv0: vec2<f32>,\n\
         \x20   @location(4) uv1: vec2<f32>,\n\
         };\n\
         \n\
         struct SkinnedAdapterVertexOut {\n\
         \x20   @invariant @builtin(position) clip: vec4<f32>,\n",
    );
    for &loc in loc_semantics.keys() {
        let _ = writeln!(out, "    @location({loc}) o{loc}: vec4<f32>,");
    }
    out.push_str(
        "};\n\
         \n\
         @vertex\n\
         fn vs_main(v: SkinnedAdapterVertexIn) -> SkinnedAdapterVertexOut {\n\
         \x20   let world = vec4<f32>(v.position.xyz, 1.0);\n\
         \x20   let clip = globals.view_proj * world;\n\
         \x20   let n_len = length(v.normal.xyz);\n\
         \x20   let wn = select(vec3<f32>(0.0, 0.0, 1.0), v.normal.xyz / max(n_len, 1e-6), n_len > 1e-6 && n_len < 1e12);\n\
         \x20   let t_ortho = v.tangent.xyz - wn * dot(v.tangent.xyz, wn);\n\
         \x20   let t_len = length(t_ortho);\n\
         \x20   let fb_sign = select(-1.0, 1.0, wn.z >= 0.0);\n\
         \x20   let fb_denom = fb_sign + wn.z;\n\
         \x20   let safe_fb_denom = select(fb_denom, 1.0, abs(fb_denom) < 1e-6);\n\
         \x20   let fb_a = -1.0 / safe_fb_denom;\n\
         \x20   let fb_b = wn.x * wn.y * fb_a;\n\
         \x20   let fb_raw = vec3<f32>(1.0 + fb_sign * wn.x * wn.x * fb_a, fb_sign * fb_b, -fb_sign * wn.x);\n\
         \x20   let fb_len = length(fb_raw);\n\
         \x20   let fallback_t = select(vec3<f32>(1.0, 0.0, 0.0), fb_raw / max(fb_len, 1e-6), fb_len > 1e-6 && fb_len < 1e12);\n\
         \x20   let wt = select(fallback_t, t_ortho / max(t_len, 1e-6), t_len > 1e-5 && t_len < 1e12);\n\
         \x20   let handedness = select(-1.0, 1.0, v.tangent.w >= 0.0);\n\
         \x20   let wb = cross(wn, wt) * handedness;\n\
         \x20   let to_cam = globals.camera_pos.xyz - world.xyz;\n\
         \x20   let ts_cam = vec3<f32>(dot(wt, to_cam), dot(wb, to_cam), dot(wn, to_cam));\n\
         \x20   let ts_up = vec3<f32>(wt.z, wb.z, wn.z);\n\
         \x20   let sun_len = length(globals.sun_dir.xyz);\n\
         \x20   let sun_u = select(vec3<f32>(0.0, 0.0, 1.0), globals.sun_dir.xyz / max(sun_len, 1e-6), sun_len > 1e-6 && sun_len < 1e12);\n\
         \x20   let ts_sun = vec3<f32>(dot(wt, sun_u), dot(wb, sun_u), dot(wn, sun_u));\n\
         \x20   var out: SkinnedAdapterVertexOut;\n\
         \x20   out.clip = clip;\n",
    );
    for (&loc, &(sem, idx)) in &loc_semantics {
        let expr: &str = match (sem, idx, mode) {
            (Sm3Semantic::Color, 0, _) if semantics.color0 == Sm3Color0Role::WorldTangent => {
                "vec4<f32>(wt, 0.0)"
            }
            (Sm3Semantic::Color, 0, _) => "vec4<f32>(1.0, 1.0, 1.0, 1.0)",
            (Sm3Semantic::Color, 1, _) if semantics.color1 == Sm3Color1Role::VColor => {
                "vec4<f32>(1.0, 1.0, 1.0, 1.0)"
            }
            (Sm3Semantic::Color, 1, _) => "vec4<f32>(wn, handedness)",
            (Sm3Semantic::TexCoord, m, _) if semantics.vcolor_texcoord == Some(m) => {
                "vec4<f32>(1.0, 1.0, 1.0, 1.0)"
            }
            (Sm3Semantic::TexCoord, 0, _) => "vec4<f32>(v.uv0.x, v.uv0.y, v.uv1.x, v.uv1.y)",
            (Sm3Semantic::TexCoord, 1, _) => "vec4<f32>(v.uv1.x, v.uv1.y, v.uv0.x, v.uv0.y)",
            (Sm3Semantic::TexCoord, 2, _) => "vec4<f32>(v.uv0.x, v.uv0.y, v.uv1.x, v.uv1.y)",
            (Sm3Semantic::TexCoord, 3, _) => "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 1.0)",
            (Sm3Semantic::TexCoord, 4, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 1.0)"
            }
            (Sm3Semantic::TexCoord, 4, _) if bp_tc4_translated_world => {
                "vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w)"
            }
            (Sm3Semantic::TexCoord, 4, _) => "clip",
            (Sm3Semantic::TexCoord, 5, _) => "vec4<f32>(ts_up.x, ts_up.y, ts_up.z, 1.0)",
            (Sm3Semantic::TexCoord, 6, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 0.0)"
            }
            (Sm3Semantic::TexCoord, 6, _) => "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 0.0)",
            (Sm3Semantic::TexCoord, 7, _) => {
                "vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w)"
            }
            _ => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
        };
        let _ = writeln!(out, "    out.o{loc} = {expr};");
    }
    out.push_str("    return out;\n}\n");
    out
}

/// Summary statistics for [`Sm3SkinnedRuntime`] section bindings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sm3SkinnedBindStats {
    pub bound_sections: usize,
    pub total_sections: usize,
    pub gpu_skin_vf_sections: usize,
    pub additive_sun_sections: usize,
    pub unique_pipelines: usize,
    pub fallback_sections: usize,
}

/// Input descriptor for one skeletal mesh material section when building [`Sm3SkinnedRuntime`].
pub struct Sm3SkinnedSectionInput<'a> {
    pub section_index: usize,
    pub sm3_data: Option<&'a Sm3MaterialData>,
    pub pass: Sm3PassKind,
    pub two_sided: bool,
    pub unlit: bool,
    pub fallback_diffuse_path: Option<&'a str>,
    pub object_center_radius: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SkinnedPipelineKey {
    shader_id: [u8; 16],
    pass: Sm3PassKind,
    mode: Sm3AdapterMode,
    semantics: Sm3AdapterSemantics,
    two_sided: bool,
    target_format: wgpu::TextureFormat,
}

impl PartialOrd for SkinnedPipelineKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SkinnedPipelineKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            self.shader_id,
            self.pass,
            self.mode,
            self.semantics,
            self.two_sided,
            texture_format_ord_key(self.target_format),
        )
            .cmp(&(
                other.shader_id,
                other.pass,
                other.mode,
                other.semantics,
                other.two_sided,
                texture_format_ord_key(other.target_format),
            ))
    }
}

#[allow(clippy::too_many_arguments)]
fn build_skinned_sm3_pipeline_safe(
    device: &wgpu::Device,
    globals_layout: &wgpu::BindGroupLayout,
    key: SkinnedPipelineKey,
    compiled_ps: &CompiledSm3Shader,
    depth_format: wgpu::TextureFormat,
    front_face: wgpu::FrontFace,
) -> Option<CompiledSm3Pipeline> {
    if !is_runtime_compatible_ps_for_pass(compiled_ps, key.pass) {
        return None;
    }
    let (_, _, _, uniform_bytes) = sm3_constants_layout(compiled_ps)?;
    let vs_wgsl = generate_skinned_adapter_vs_wgsl_with_semantics(compiled_ps, key.mode, key.semantics);

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 skinned adapter vs"),
        source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
    });
    let fs_wgsl = rewrite_light_attenuation_samples(&compiled_ps.wgsl, compiled_ps);
    let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 skinned compiled ps"),
        source: wgpu::ShaderSource::Wgsl(fs_wgsl.into()),
    });

    let uniform_entries: Vec<wgpu::BindGroupLayoutEntry> = if uniform_bytes > 0 {
        vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(uniform_bytes as u64),
            },
            count: None,
        }]
    } else {
        Vec::new()
    };
    let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sm3 skinned ps constants layout"),
        entries: &uniform_entries,
    });

    let mut sampler_entries: Vec<wgpu::BindGroupLayoutEntry> =
        Vec::with_capacity(compiled_ps.samplers_used.len() * 2);
    for decl in &compiled_ps.samplers_used {
        let view_dimension = match decl.dim {
            Sm3SamplerDim::Tex2D => wgpu::TextureViewDimension::D2,
            Sm3SamplerDim::TexCube => wgpu::TextureViewDimension::Cube,
            Sm3SamplerDim::Tex3D => wgpu::TextureViewDimension::D3,
        };
        sampler_entries.push(wgpu::BindGroupLayoutEntry {
            binding: decl.texture_binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        });
        sampler_entries.push(wgpu::BindGroupLayoutEntry {
            binding: decl.sampler_binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    let sampler_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sm3 skinned ps samplers layout"),
        entries: &sampler_entries,
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sm3 skinned pipeline layout"),
        bind_group_layouts: &[
            Some(&uniform_layout),
            Some(&sampler_layout),
            Some(globals_layout),
        ],
        immediate_size: 0,
    });

    let cull_mode = (!key.two_sided).then_some(wgpu::Face::Back);
    let (blend, write_depth, depth_compare) = match key.pass {
        Sm3PassKind::AdditiveSun => (
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            false,
            wgpu::CompareFunction::Equal,
        ),
        Sm3PassKind::Translucent => (
            wgpu::BlendState::ALPHA_BLENDING,
            false,
            wgpu::CompareFunction::GreaterEqual,
        ),
        Sm3PassKind::Additive => (
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            false,
            wgpu::CompareFunction::GreaterEqual,
        ),
        Sm3PassKind::Modulate => (
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Dst,
                    dst_factor: wgpu::BlendFactor::Zero,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            false,
            wgpu::CompareFunction::GreaterEqual,
        ),
        _ => (
            wgpu::BlendState::REPLACE,
            true,
            wgpu::CompareFunction::GreaterEqual,
        ),
    };

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sm3 skinned material pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: crate::anim::gpu::OUT_VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4, 1 => Float32x4, 2 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x2, 4 => Float32x2
                    ],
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
            format: depth_format,
            depth_write_enabled: Some(write_depth),
            depth_compare: Some(depth_compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: key.target_format,
                blend: Some(blend),
                write_mask: match key.pass {
                    Sm3PassKind::Opaque
                    | Sm3PassKind::Masked
                    | Sm3PassKind::Sky
                    | Sm3PassKind::AdditiveSun => wgpu::ColorWrites::COLOR,
                    _ => wgpu::ColorWrites::ALL,
                },
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    if block_on(scope.pop()).is_some() {
        return None;
    }
    Some(CompiledSm3Pipeline {
        pipeline,
        uniform_layout,
        sampler_layout,
    })
}

/// Complete live runtime `FGPUSkinVertexFactory` SM3->WGSL shader binding state for skeletal
/// characters, creatures, NPCs, and first-person weapons (`UNVERIFIED` against live
/// `Borderlands2.exe`).
///
/// Atomic per-section fallback guarantee: any section whose SM3 shader or paired `AdditiveSun`
/// fails compilation or validation stays `None`, allowing the caller to fall back cleanly to Wave
/// 8's skinned WGSL pipeline.
pub struct Sm3SkinnedRuntime {
    pub stats: Sm3SkinnedBindStats,
    basepass_by_section: Vec<Option<Sm3DrawBinding>>,
    additive_sun_by_section: Vec<Option<Sm3DrawBinding>>,
    uniform_arena: Option<wgpu::Buffer>,
    uniform_staging: Vec<u8>,
    last_frame: Option<Sm3FrameUniforms>,
    uploaded_once: bool,
    samplers_uv: Option<[wgpu::Sampler; 9]>,
    _fallback_cube_tex: wgpu::Texture,
    _fallback_3d_tex: wgpu::Texture,
}

impl Sm3SkinnedRuntime {
    /// Builds live `FGPUSkinVertexFactory` SM3->WGSL pipelines and per-section bindings for
    /// `sections`, sharing `globals_layout` with [`crate::render::SceneRenderer`].
    #[allow(clippy::too_many_arguments)]
    pub fn build<'a, F>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals_layout: &wgpu::BindGroupLayout,
        library: &Sm3ShaderLibrary,
        target_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        front_face: wgpu::FrontFace,
        sections: &[Sm3SkinnedSectionInput<'a>],
        fallbacks: &Sm3FallbackViews<'a>,
        mut resolve_tex_view: F,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let (fallback_cube_tex, fallback_cube_view) = create_fallback_cube_texture(device, queue);
        let (fallback_3d_tex, fallback_3d_view) = create_fallback_3d_texture(device, queue);

        let limits = device.limits();
        let min_align = usize::try_from(limits.min_uniform_buffer_offset_alignment)
            .unwrap_or(256)
            .max(16);
        let max_buffer_size = limits.max_buffer_size;
        let max_uniform_binding_size = u64::from(limits.max_uniform_buffer_binding_size);

        let mut pipe_cache: DetMap<SkinnedPipelineKey, Option<Arc<CompiledSm3Pipeline>>> =
            DetMap::new();
        let mut unique_pipelines = 0usize;
        let mut tex_view_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();
        let mut total_arena_bytes = 0usize;

        let mut resolve_cached_view = |path: &str, srgb: bool| -> Option<wgpu::TextureView> {
            let key = (path.to_string(), srgb);
            if let Some(existing) = tex_view_cache.get(&key) {
                return existing.clone();
            }
            let view = resolve_tex_view(path, srgb);
            tex_view_cache.insert(key, view.clone());
            view
        };

        struct PendingSkinDraw {
            pipeline: Arc<CompiledSm3Pipeline>,
            sampler_group: wgpu::BindGroup,
            viewport_rebind: Option<Sm3ViewportRebindPlan>,
            compiled_ps: Arc<CompiledSm3Shader>,
            uniform_expressions: Sm3UniformExpressionSet,
            material_data: Sm3MaterialData,
            batch_uniforms: Sm3BatchUniforms,
            arena_offset: usize,
            uniform_bytes: usize,
        }

        struct PendingSkinSection {
            section_index: usize,
            used_gpu_skin_vf: bool,
            base: PendingSkinDraw,
            sun: Option<PendingSkinDraw>,
        }

        let mut pending: Vec<PendingSkinSection> = Vec::with_capacity(sections.len());
        let indoor_zones = current_scene_indoor_occlusion_zones();

        for input in sections {
            let Some(sm3_data) = input.sm3_data else {
                continue;
            };
            let Some(shader_map) = resolve_material_shader_map(&library.ref_cache, sm3_data) else {
                continue;
            };
            let used_gpu_skin_vf = shader_map.mesh_shader_maps.iter().any(|m| {
                m.vertex_factory_type == "FGPUSkinVertexFactory"
                    || m.vertex_factory_type == "FGPUSkinMorphVertexFactory"
            });
            let unlit_plus_sun = !input.unlit
                && matches!(input.pass, Sm3PassKind::Opaque | Sm3PassKind::Masked)
                && select_basepass_ps_ref_for_vf(
                    shader_map,
                    Sm3VertexFactoryKind::GpuSkin,
                    Sm3LightPolicy::NoLightMap,
                )
                .is_some()
                && select_additive_sun_ps_ref_for_vf(
                    shader_map,
                    Sm3VertexFactoryKind::GpuSkin,
                    ShadowMode::None,
                    false,
                )
                .is_some();
            let wanted_policy = if input.unlit || unlit_plus_sun {
                Sm3LightPolicy::NoLightMap
            } else {
                Sm3LightPolicy::DirectionalLit
            };
            let Some((ps_ref, eff_policy)) = select_basepass_ps_ref_for_vf(
                shader_map,
                Sm3VertexFactoryKind::GpuSkin,
                wanted_policy,
            ) else {
                continue;
            };
            let Ok((compiled_ps, _)) = library.get_or_compile_shader(&ps_ref.shader_id) else {
                continue;
            };
            let Some((_, _, _, uniform_bytes)) = sm3_constants_layout(&compiled_ps) else {
                continue;
            };
            if (uniform_bytes as u64) > max_uniform_binding_size {
                continue;
            }
            let (arena_offset, next_arena) = if uniform_bytes > 0 {
                let Some(off) = align_up(total_arena_bytes, min_align) else {
                    continue;
                };
                let Some(span) = align_up(uniform_bytes, min_align) else {
                    continue;
                };
                let Some(next) = off.checked_add(span) else {
                    continue;
                };
                if (next as u64) > max_buffer_size {
                    continue;
                }
                (off, next)
            } else {
                (0, total_arena_bytes)
            };

            let base_semantics = resolve_paired_vs_semantics(
                library,
                shader_map,
                Sm3VertexFactoryKind::GpuSkin,
                &ps_ref,
            );
            let pkey = SkinnedPipelineKey {
                shader_id: ps_ref.shader_id,
                pass: input.pass,
                mode: Sm3AdapterMode::from(eff_policy),
                semantics: base_semantics,
                two_sided: input.two_sided,
                target_format,
            };
            let pipe_opt = if let Some(cached) = pipe_cache.get(&pkey) {
                cached.clone()
            } else {
                let built = build_skinned_sm3_pipeline_safe(
                    device,
                    globals_layout,
                    pkey,
                    &compiled_ps,
                    depth_format,
                    front_face,
                )
                .map(Arc::new);
                if built.is_some() {
                    unique_pipelines += 1;
                }
                pipe_cache.insert(pkey, built.clone());
                built
            };
            let Some(compiled_pipe) = pipe_opt else {
                continue;
            };
            let mut no_cube = |_: &str, _: &[String; 6], _: bool| None;
            let Some((sampler_group, viewport_rebind, _)) = build_sampler_bind_group_safe(
                device,
                &compiled_pipe.sampler_layout,
                &compiled_ps,
                &shader_map.uniform_expressions,
                sm3_data,
                input.fallback_diffuse_path,
                fallbacks.white_linear,
                fallbacks.white_linear,
                fallbacks.white_linear,
                fallbacks,
                &fallback_cube_view,
                &fallback_3d_view,
                &mut resolve_cached_view,
                &mut no_cube,
            ) else {
                continue;
            };
            let is_zero_origin = input.object_center_radius[0].abs() < 1e-3
                && input.object_center_radius[1].abs() < 1e-3
                && input.object_center_radius[2].abs() < 1e-3;
            let skinned_enclosure = if !input.unlit && !is_zero_origin && !indoor_zones.is_empty() {
                compute_indoor_enclosure_factor(
                    [
                        input.object_center_radius[0],
                        input.object_center_radius[1],
                        input.object_center_radius[2],
                    ],
                    &indoor_zones,
                )
            } else {
                0.0
            };
            let batch_uniforms = Sm3BatchUniforms {
                object_center_radius: input.object_center_radius,
                indoor_sky_enclosure: skinned_enclosure,
                ..Default::default()
            };
            let base_draw = PendingSkinDraw {
                pipeline: compiled_pipe,
                sampler_group,
                viewport_rebind,
                compiled_ps,
                uniform_expressions: shader_map.uniform_expressions.clone(),
                material_data: sm3_data.clone(),
                batch_uniforms,
                arena_offset,
                uniform_bytes,
            };

            let mut sun_draw: Option<(PendingSkinDraw, usize)> = None;
            if unlit_plus_sun
                && let Some(sun_ref) = select_additive_sun_ps_ref_for_vf(
                    shader_map,
                    Sm3VertexFactoryKind::GpuSkin,
                    ShadowMode::None,
                    false,
                )
                && let Ok((sun_ps, _)) = library.get_or_compile_shader(&sun_ref.shader_id)
                && let Some((_, _, _, sun_ub)) = sm3_constants_layout(&sun_ps)
                && (sun_ub as u64) <= max_uniform_binding_size
                && let Some((sun_off, sun_next)) = (if sun_ub > 0 {
                    align_up(next_arena, min_align).and_then(|off| {
                        align_up(sun_ub, min_align)
                            .and_then(|span| off.checked_add(span))
                            .filter(|&next| (next as u64) <= max_buffer_size)
                            .map(|next| (off, next))
                    })
                } else {
                    Some((0, next_arena))
                })
            {
                let sun_semantics = resolve_paired_vs_semantics(
                    library,
                    shader_map,
                    Sm3VertexFactoryKind::GpuSkin,
                    &sun_ref,
                );
                let sun_key = SkinnedPipelineKey {
                    shader_id: sun_ref.shader_id,
                    pass: Sm3PassKind::AdditiveSun,
                    mode: Sm3AdapterMode::AdditiveSunLight,
                    semantics: sun_semantics,
                    two_sided: input.two_sided,
                    target_format,
                };
                let sun_pipe_opt = if let Some(cached) = pipe_cache.get(&sun_key) {
                    cached.clone()
                } else {
                    let built = build_skinned_sm3_pipeline_safe(
                        device,
                        globals_layout,
                        sun_key,
                        &sun_ps,
                        depth_format,
                        front_face,
                    )
                    .map(Arc::new);
                    if built.is_some() {
                        unique_pipelines += 1;
                    }
                    pipe_cache.insert(sun_key, built.clone());
                    built
                };
                if let Some(sun_pipe) = sun_pipe_opt
                    && let Some((sun_smp, sun_rebind, _)) = build_sampler_bind_group_safe(
                        device,
                        &sun_pipe.sampler_layout,
                        &sun_ps,
                        &shader_map.uniform_expressions,
                        sm3_data,
                        input.fallback_diffuse_path,
                        fallbacks.white_linear,
                        fallbacks.white_linear,
                        fallbacks.white_linear,
                        fallbacks,
                        &fallback_cube_view,
                        &fallback_3d_view,
                        &mut resolve_cached_view,
                        &mut no_cube,
                    )
                {
                    sun_draw = Some((
                        PendingSkinDraw {
                            pipeline: sun_pipe,
                            sampler_group: sun_smp,
                            viewport_rebind: sun_rebind,
                            compiled_ps: sun_ps,
                            uniform_expressions: shader_map.uniform_expressions.clone(),
                            material_data: sm3_data.clone(),
                            batch_uniforms,
                            arena_offset: sun_off,
                            uniform_bytes: sun_ub,
                        },
                        sun_next,
                    ));
                }
            }

            if unlit_plus_sun && sun_draw.is_none() {
                continue;
            }
            total_arena_bytes = sun_draw.as_ref().map_or(next_arena, |(_, n)| *n);
            pending.push(PendingSkinSection {
                section_index: input.section_index,
                used_gpu_skin_vf,
                base: base_draw,
                sun: sun_draw.map(|(sd, _)| sd),
            });
        }

        let uniform_arena =
            if total_arena_bytes > 0 && (total_arena_bytes as u64) <= max_buffer_size {
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sm3 skinned constants arena"),
                    size: total_arena_bytes as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if block_on(scope.pop()).is_none() {
                    Some(buf)
                } else {
                    None
                }
            } else {
                None
            };
        if total_arena_bytes > 0 && uniform_arena.is_none() {
            total_arena_bytes = 0;
            pending.clear();
        }

        let max_sec = sections
            .iter()
            .filter_map(|s| s.section_index.checked_add(1))
            .max()
            .unwrap_or(0);
        let mut basepass_by_section: Vec<Option<Sm3DrawBinding>> =
            (0..max_sec).map(|_| None).collect();
        let mut additive_sun_by_section: Vec<Option<Sm3DrawBinding>> =
            (0..max_sec).map(|_| None).collect();

        let make_skin_binding = |item: PendingSkinDraw| -> Option<Sm3DrawBinding> {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let uniform_group = if item.uniform_bytes > 0
                && let Some(ref arena) = uniform_arena
            {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 skinned ps constants"),
                    layout: &item.pipeline.uniform_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: arena,
                            offset: item.arena_offset as u64,
                            size: std::num::NonZeroU64::new(item.uniform_bytes as u64),
                        }),
                    }],
                })
            } else {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 skinned ps constants empty"),
                    layout: &item.pipeline.uniform_layout,
                    entries: &[],
                })
            };
            if block_on(scope.pop()).is_some() {
                return None;
            }
            let compiled_params = CompiledSm3ParamPlan::compile(
                &item.compiled_ps,
                &item.uniform_expressions,
                &item.material_data,
                &item.batch_uniforms,
            );
            let pending_dirty_flags = compiled_params.dynamic_flags;
            Some(Sm3DrawBinding {
                pipeline: item.pipeline,
                uniform_group,
                sampler_group: item.sampler_group,
                viewport_rebind: item.viewport_rebind,
                compiled_ps: item.compiled_ps,
                compiled_params,
                pending_dirty_flags,
                uniform_expressions: item.uniform_expressions,
                material_data: item.material_data,
                batch_uniforms: item.batch_uniforms,
                arena_offset: item.arena_offset,
                uniform_bytes: item.uniform_bytes,
            })
        };

        let mut final_bound_sections = 0usize;
        let mut final_gpu_skin_vf_sections = 0usize;
        let mut final_additive_sun_sections = 0usize;
        for sec in pending {
            if sec.section_index >= max_sec {
                continue;
            }
            let Some(base_binding) = make_skin_binding(sec.base) else {
                continue;
            };
            let sun_binding = match sec.sun {
                Some(sun_item) => {
                    let Some(built) = make_skin_binding(sun_item) else {
                        // Atomic pair commit: never leave a skinned NoLightMap basepass without its AdditiveSun.
                        continue;
                    };
                    Some(built)
                }
                None => None,
            };
            let has_sun = sun_binding.is_some();
            if let (Some(bp_slot), Some(sun_slot)) = (
                basepass_by_section.get_mut(sec.section_index),
                additive_sun_by_section.get_mut(sec.section_index),
            ) {
                *bp_slot = Some(base_binding);
                *sun_slot = sun_binding;
            } else {
                continue;
            }
            final_bound_sections += 1;
            if sec.used_gpu_skin_vf {
                final_gpu_skin_vf_sections += 1;
            }
            if has_sun {
                final_additive_sun_sections += 1;
            }
        }

        let stats = Sm3SkinnedBindStats {
            bound_sections: final_bound_sections,
            total_sections: sections.len(),
            gpu_skin_vf_sections: final_gpu_skin_vf_sections,
            additive_sun_sections: final_additive_sun_sections,
            unique_pipelines,
            fallback_sections: sections.len().saturating_sub(final_bound_sections),
        };

        let mut uniform_staging = vec![0u8; total_arena_bytes];
        for binding in basepass_by_section
            .iter()
            .chain(additive_sun_by_section.iter())
            .flatten()
        {
            if binding.uniform_bytes == 0 {
                continue;
            }
            if let Some(end) = binding.arena_offset.checked_add(binding.uniform_bytes)
                && end <= uniform_staging.len()
            {
                binding
                    .compiled_params
                    .write_static(&mut uniform_staging[binding.arena_offset..end]);
            }
        }

        Self {
            stats,
            basepass_by_section,
            additive_sun_by_section,
            uniform_arena,
            uniform_staging,
            last_frame: None,
            uploaded_once: false,
            samplers_uv: fallbacks.samplers_uv.cloned(),
            _fallback_cube_tex: fallback_cube_tex,
            _fallback_3d_tex: fallback_3d_tex,
        }
    }

    /// Updates all bound skinned SM3 pixel shader constant blocks for the current frame.
    pub fn update_uniforms(&mut self, queue: &wgpu::Queue, frame: &Sm3FrameUniforms) {
        let Some(ref arena) = self.uniform_arena else {
            return;
        };
        let changed = match self.last_frame.as_ref() {
            Some(prev) => sm3_frame_change_mask(prev, frame),
            None => SM3_DYN_ALL,
        };
        self.last_frame = Some(*frame);

        let mut any_written = !self.uploaded_once;
        for binding in self
            .basepass_by_section
            .iter_mut()
            .chain(self.additive_sun_by_section.iter_mut())
            .flatten()
        {
            if binding.uniform_bytes == 0 {
                continue;
            }
            binding.pending_dirty_flags |= changed & binding.compiled_params.dynamic_flags;
            if binding.pending_dirty_flags != 0 {
                if let Some(end) = binding.arena_offset.checked_add(binding.uniform_bytes)
                    && end <= self.uniform_staging.len()
                {
                    binding.compiled_params.pack_dynamic(
                        &binding.uniform_expressions,
                        &binding.material_data,
                        frame,
                        &binding.batch_uniforms,
                        &mut self.uniform_staging[binding.arena_offset..end],
                    );
                    any_written = true;
                }
                binding.pending_dirty_flags = 0;
            }
        }
        if any_written {
            queue.write_buffer(arena, 0, &self.uniform_staging);
            self.uploaded_once = true;
        }
    }

    /// Rebinds `LightAttenuationTexture` / `SceneColorTexture` / `SceneDepthTexture` across
    /// bound skinned SM3 stages on viewport allocation or resize.
    pub fn rebind_viewport_targets(
        &mut self,
        device: &wgpu::Device,
        views: &Sm3ViewportViews<'_>,
        repeat_sampler: &wgpu::Sampler,
        clamp_sampler: &wgpu::Sampler,
    ) -> bool {
        let patch = Sm3ViewportPatch {
            light_attenuation: Some(views.light_attenuation),
            scene_color: Some(views.scene_color),
            scene_depth: Some(views.scene_depth),
        };
        let mut rebuilt: Vec<(bool, usize, wgpu::BindGroup)> = Vec::new();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        for (is_sun, slice) in [
            (false, self.basepass_by_section.as_slice()),
            (true, self.additive_sun_by_section.as_slice()),
        ] {
            for (idx, maybe_binding) in slice.iter().enumerate() {
                let Some(binding) = maybe_binding.as_ref() else {
                    continue;
                };
                let Some(plan) = binding.viewport_rebind.as_ref() else {
                    continue;
                };
                let group = rebuild_viewport_bind_group(
                    device,
                    &binding.pipeline.sampler_layout,
                    plan,
                    &patch,
                    repeat_sampler,
                    clamp_sampler,
                    self.samplers_uv.as_ref(),
                );
                rebuilt.push((is_sun, idx, group));
            }
        }
        if let Some(e) = block_on(scope.pop()) {
            eprintln!("sm3 skinned runtime: rebind_viewport_targets validation error: {e}");
            return false;
        }
        for (is_sun, idx, group) in rebuilt {
            let slot = if is_sun {
                self.additive_sun_by_section.get_mut(idx)
            } else {
                self.basepass_by_section.get_mut(idx)
            };
            if let Some(Some(binding)) = slot {
                binding.sampler_group = group;
                if let Some(plan) = binding.viewport_rebind.as_mut() {
                    plan.apply_patch(&patch);
                }
            }
        }
        true
    }

    /// Returns whether `section_index` is bound to a compiled SM3 shader.
    pub fn has_section(&self, section_index: usize) -> bool {
        self.basepass_by_section
            .get(section_index)
            .is_some_and(Option::is_some)
    }

    /// Draws `section_index` using its bound `FGPUSkinVertexFactory` SM3 BasePass (+ optional
    /// AdditiveSun) onto `pass`. Returns `true` if drawn via SM3, or `false` if the caller should
    /// fall back to Wave 8's skinned pipeline.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_section(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        section_index: usize,
        globals_group: &wgpu::BindGroup,
        skinned_vertices: wgpu::BufferSlice<'_>,
        uv_vertices: wgpu::BufferSlice<'_>,
        indices: wgpu::BufferSlice<'_>,
        index_range: std::ops::Range<u32>,
        sun_active: bool,
    ) -> bool {
        let Some(Some(base)) = self.basepass_by_section.get(section_index) else {
            return false;
        };
        pass.set_pipeline(&base.pipeline.pipeline);
        pass.set_bind_group(0, &base.uniform_group, &[]);
        pass.set_bind_group(1, &base.sampler_group, &[]);
        pass.set_bind_group(2, globals_group, &[]);
        pass.set_vertex_buffer(0, skinned_vertices);
        pass.set_vertex_buffer(1, uv_vertices);
        pass.set_index_buffer(indices, wgpu::IndexFormat::Uint32);
        pass.draw_indexed(index_range.clone(), 0, 0..1);
        if sun_active
            && let Some(Some(sun)) = self.additive_sun_by_section.get(section_index)
        {
            pass.set_pipeline(&sun.pipeline.pipeline);
            pass.set_bind_group(0, &sun.uniform_group, &[]);
            pass.set_bind_group(1, &sun.sampler_group, &[]);
            pass.draw_indexed(index_range, 0, 0..1);
        }
        true
    }
}

// ============================================================================
// Synthetic Unit Tests (`AGENTS.md` Rule 9: 100% synthetic fixtures)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sm3_wgsl::{
        SM3_END_TOKEN, SM3_PS_VERSION, Sm3FoldedMathOp, Sm3InputSemantic, Sm3OutputSemantic,
        Sm3ParamBinding, Sm3SamplerDecl, compile_sm3_to_wgsl,
    };

    fn create_headless_device() -> (wgpu::Device, wgpu::Queue) {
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
        .expect("headless wgpu adapter");
        block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("headless wgpu device")
    }

    fn build_synthetic_ps_bytecode() -> Vec<u8> {
        let op = |code: u16, len: usize| u32::from(code) | ((len as u32) << 24);
        let reg = |ty: u8, num: u16| {
            0x8000_0000
                | (u32::from(ty & 7) << 28)
                | (u32::from((ty >> 3) & 3) << 11)
                | u32::from(num & 0x7FF)
        };
        let dst = |ty: u8, num: u16, mask: u8| reg(ty, num) | (u32::from(mask & 0xF) << 16);
        let src = |ty: u8, num: u16| reg(ty, num) | (0xE4 << 16);
        let dcl_usage = |usage: u8, idx: u8| 0x8000_0000 | u32::from(usage) | (u32::from(idx) << 16);
        let dcl_smp_2d = 0x8000_0000 | (2u32 << 27);

        let words: Vec<u32> = vec![
            SM3_PS_VERSION,
            op(31, 2),
            dcl_usage(5, 0),
            dst(1, 0, 0x3),
            op(31, 2),
            dcl_usage(5, 2),
            dst(1, 1, 0x3),
            op(31, 2),
            dcl_usage(5, 5),
            dst(1, 2, 0x7),
            op(31, 2),
            dcl_smp_2d,
            dst(10, 0, 0xF),
            op(31, 2),
            dcl_smp_2d,
            dst(10, 1, 0xF),
            op(66, 3),
            dst(0, 0, 0xF),
            src(1, 0),
            src(10, 0),
            op(66, 3),
            dst(0, 1, 0xF),
            src(1, 1),
            src(10, 1),
            op(5, 3),
            dst(0, 0, 0xF),
            src(0, 0),
            src(2, 0),
            op(4, 4),
            dst(8, 0, 0xF),
            src(0, 0),
            src(0, 1),
            src(2, 1),
            SM3_END_TOKEN,
        ];
        let mut bytes = Vec::with_capacity(words.len() * 4);
        for w in words {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        bytes
    }

    fn make_test_globals_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("test globals layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        })
    }

    #[test]
    fn uniform_expression_and_ctab_packing_evaluates_overrides_and_engine_params() {
        let mut compiled = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        compiled.const_buffer_len = 8;
        compiled.const_slots_used = vec![0, 1, 2, 3, 4, 5, 6, 7];
        compiled.param_map = vec![
            Sm3ParamBinding {
                name: "UniformPixelVector_0".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "UniformPixelScalars_0".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 1,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "DiffuseOverrideParameter".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 2,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "UpperSkyColor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 3,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "GBXDominantLightmapDiffuseColor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 4,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "LightMapScale".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 5,
                num_registers: 2,
            },
            Sm3ParamBinding {
                name: "AmbientColorAndSkyFactor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 7,
                num_registers: 1,
            },
        ];

        let exprs = Sm3UniformExpressionSet {
            pixel_vectors: vec![Sm3UniformExpr::VectorParameter {
                name: "p_Tint".into(),
                default: [0.1, 0.2, 0.3, 1.0],
            }],
            pixel_scalars: vec![
                Sm3UniformExpr::ScalarParameter {
                    name: "p_Scale".into(),
                    default: 1.0,
                },
                Sm3UniformExpr::FoldedMath {
                    a: Box::new(Sm3UniformExpr::ScalarParameter {
                        name: "p_Scale".into(),
                        default: 1.0,
                    }),
                    b: Box::new(Sm3UniformExpr::Constant {
                        value: [2.0, 0.0, 0.0, 0.0],
                        value_type: 15,
                    }),
                    op: Sm3FoldedMathOp::Mul,
                },
                Sm3UniformExpr::Periodic(Box::new(Sm3UniformExpr::Constant {
                    value: [1.75, 0.0, 0.0, 0.0],
                    value_type: 15,
                })),
            ],
            ..Default::default()
        };
        let mat = Sm3MaterialData {
            vectors: vec![("p_Tint".into(), [0.5, 0.6, 0.7, 1.0])],
            scalars: vec![("p_Scale".into(), 3.0)],
            ..Default::default()
        };
        let frame = Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: [10.0, 20.0, 30.0],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [2.0, 1.8, 1.5],
            sky_upper: [0.2, 0.4, 0.8],
            sky_lower: [0.1, 0.1, 0.1],
            raw_sky_upper: [0.15, 0.3, 0.6],
            raw_sky_lower: [0.05, 0.05, 0.05],
            lightmap_tint: [0.9, 0.95, 1.1],
            tod_specular_tint: [1.0, 1.0, 1.0],
            sdf_shadow_params: [-0.3, 4.0, 1.0],
            rim_color: [0.2, 0.25, 0.3],
            exposure: 1.0,
            time_sec: 1.0,
            receive_dynamic_shadows: true,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
        };
        let batch = Sm3BatchUniforms {
            lightmap_scale_0: [1.25, 1.25, 1.25],
            lightmap_scale_1: [2.5, 2.5, 2.5],
            use_raw_sky: true,
            ..Default::default()
        };

        let (_, _, _, byte_len) =
            sm3_constants_layout(&compiled).expect("valid synthetic constants layout");
        assert_eq!(byte_len, 8 * 16);
        let mut buf = vec![0u8; byte_len];
        pack_sm3_constants(&compiled, &exprs, &mat, &frame, &batch, &mut buf);

        let read_vec4 = |slot: usize| -> [f32; 4] {
            let off = slot * 16;
            [
                f32::from_le_bytes(buf[off..off + 4].try_into().unwrap()),
                f32::from_le_bytes(buf[off + 4..off + 8].try_into().unwrap()),
                f32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap()),
                f32::from_le_bytes(buf[off + 12..off + 16].try_into().unwrap()),
            ]
        };
        assert_eq!(read_vec4(0), [0.5, 0.6, 0.7, 1.0]);
        assert_eq!(read_vec4(1), [3.0, 6.0, 0.75, 0.0]);
        assert_eq!(read_vec4(2), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(read_vec4(3), [0.15, 0.3, 0.6, 0.0]);
        assert_eq!(read_vec4(4), [0.9, 0.95, 1.1, 1.0]);
        assert_eq!(read_vec4(5), [1.25, 1.25, 1.25, 1.0]);
        assert_eq!(read_vec4(6), [2.5, 2.5, 2.5, 1.0]);
        assert_eq!(read_vec4(7), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn adapter_vs_and_pipeline_compile_and_deduplicate_on_headless_wgpu() {
        let (device, _queue) = create_headless_device();
        let globals_layout = make_test_globals_layout(&device);
        let compiled_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();

        let mut cache = Sm3PipelineCache::new();
        let shader_id = [0xAA; 16];
        let key = Sm3PipelineKey {
            shader_id,
            pass: Sm3PassKind::Opaque,
            mode: Sm3AdapterMode::BasePassTextureLm,
            semantics: Sm3AdapterSemantics::default(),
            two_sided: false,
            mirrored: false,
            is_borealis: false,
            target_format: SCENE_HDR_FORMAT,
        };
        let p1 = cache
            .get_or_build(
                &device,
                &globals_layout,
                key,
                &compiled_ps,
                176,
                16,
                wgpu::TextureFormat::Depth32Float,
                wgpu::FrontFace::Ccw,
                wgpu::FrontFace::Cw,
            )
            .expect("synthetic SM3 pipeline must compile with zero wgpu validation errors");
        let p2 = cache
            .get_or_build(
                &device,
                &globals_layout,
                key,
                &compiled_ps,
                176,
                16,
                wgpu::TextureFormat::Depth32Float,
                wgpu::FrontFace::Ccw,
                wgpu::FrontFace::Cw,
            )
            .expect("second lookup must hit pipeline cache");
        assert!(Arc::ptr_eq(&p1, &p2));
        assert_eq!(cache.unique_compiled, 1);
        assert_eq!(cache.failed_compiles, 0);

        for mode in [
            Sm3AdapterMode::BasePassNoLm,
            Sm3AdapterMode::BasePassTextureLm,
            Sm3AdapterMode::BasePassVertexLm,
            Sm3AdapterMode::BasePassDirectionalLit,
            Sm3AdapterMode::AdditiveSunLight,
        ] {
            let k2 = Sm3PipelineKey { mode, ..key };
            assert!(
                cache
                    .get_or_build(
                        &device,
                        &globals_layout,
                        k2,
                        &compiled_ps,
                        176,
                        16,
                        wgpu::TextureFormat::Depth32Float,
                        wgpu::FrontFace::Ccw,
                        wgpu::FrontFace::Cw,
                    )
                    .is_some(),
                "mode {mode:?} must compile cleanly"
            );
        }
    }

    #[test]
    fn incompatible_or_invalid_shader_falls_back_safely_without_panicking() {
        let (device, _queue) = create_headless_device();
        let globals_layout = make_test_globals_layout(&device);

        let mut scene_color_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        scene_color_ps.param_map.push(Sm3ParamBinding {
            name: "SceneColorTexture".into(),
            reg_set: Sm3ParamRegSet::Sampler,
            base_index: 0,
            num_registers: 1,
        });
        assert!(!is_runtime_compatible_ps(&scene_color_ps));

        let broken_ps = CompiledSm3Shader {
            stage: Sm3Stage::Fragment,
            wgsl: "@fragment fn fs_main() -> @location(0) vec4<f32> { return UNDEFINED_IDENT; }"
                .into(),
            inputs: vec![Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 0,
                reg: 0,
                write_mask: 0x3,
                wgsl_location: Some(0),
            }],
            outputs: vec![Sm3OutputSemantic {
                semantic: Sm3Semantic::Color,
                usage_index: 0,
                reg: 0,
                is_builtin_position: false,
                is_builtin_depth: false,
                wgsl_location: Some(0),
            }],
            const_slots_used: vec![],
            inline_defs: vec![],
            samplers_used: vec![],
            bool_regs_used: vec![],
            int_regs_used: vec![],
            param_map: vec![],
            const_buffer_len: 1,
            uses_relative_const: false,
            instruction_count: 1,
        };
        let mut cache = Sm3PipelineCache::new();
        let key = Sm3PipelineKey {
            shader_id: [0xBB; 16],
            pass: Sm3PassKind::Opaque,
            mode: Sm3AdapterMode::BasePassNoLm,
            semantics: Sm3AdapterSemantics::default(),
            two_sided: false,
            mirrored: false,
            is_borealis: false,
            target_format: SCENE_HDR_FORMAT,
        };
        assert!(
            cache
                .get_or_build(
                    &device,
                    &globals_layout,
                    key,
                    &broken_ps,
                    176,
                    16,
                    wgpu::TextureFormat::Depth32Float,
                    wgpu::FrontFace::Ccw,
                    wgpu::FrontFace::Cw,
                )
                .is_none()
        );
        assert_eq!(cache.failed_compiles, 1);

        let mut smp_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        smp_ps.samplers_used = vec![
            Sm3SamplerDecl {
                slot: 0,
                dim: Sm3SamplerDim::Tex2D,
                texture_binding: 0,
                sampler_binding: 1,
            },
            Sm3SamplerDecl {
                slot: 1,
                dim: Sm3SamplerDim::Tex2D,
                texture_binding: 2,
                sampler_binding: 3,
            },
            Sm3SamplerDecl {
                slot: 2,
                dim: Sm3SamplerDim::Tex2D,
                texture_binding: 4,
                sampler_binding: 5,
            },
            Sm3SamplerDecl {
                slot: 3,
                dim: Sm3SamplerDim::TexCube,
                texture_binding: 6,
                sampler_binding: 7,
            },
        ];
        smp_ps.param_map = vec![
            Sm3ParamBinding {
                name: "LightMapTextures".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 0,
                num_registers: 2,
            },
            Sm3ParamBinding {
                name: "PixelUE_Texture2D_0".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 2,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "PixelTextureCube_0".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 3,
                num_registers: 1,
            },
        ];
        let exprs = Sm3UniformExpressionSet {
            textures_2d: vec![Sm3UniformExpr::TextureParameter {
                name: "p_Normal".into(),
                texture_index: 0,
            }],
            ..Default::default()
        };
        let mat = Sm3MaterialData {
            named_textures: vec![("p_Normal".into(), "Synth.Tex.Rock_Nrm".into())],
            ..Default::default()
        };
        let resolved = resolve_sampler_sources(&smp_ps, &exprs, &mat, None);
        assert_eq!(resolved[0].2, Sm3SamplerSource::LightMap0);
        assert_eq!(resolved[1].2, Sm3SamplerSource::LightMap1);
        assert_eq!(
            resolved[2].2,
            Sm3SamplerSource::MaterialTex2D {
                path: "Synth.Tex.Rock_Nrm".into(),
                srgb: false,
                address_u: TexAddressMode::Wrap,
                address_v: TexAddressMode::Wrap,
            }
        );
        assert_eq!(resolved[3].2, Sm3SamplerSource::FallbackCube);
    }

    #[test]
    fn sky_time_of_day_override_rescales_without_double_rescaling_material_scalar() {
        let mat = Sm3MaterialData {
            scalars: vec![("Time_of_Day".into(), 42.5)],
            ..Default::default()
        };
        let base_frame = Sm3FrameUniforms {
            view_proj: Mat4 {
                cols: [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            },
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: [0.0; 3],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [1.0; 3],
            sky_upper: [0.5; 3],
            sky_lower: [0.2; 3],
            raw_sky_upper: [0.5; 3],
            raw_sky_lower: [0.2; 3],
            lightmap_tint: [1.0; 3],
            tod_specular_tint: [1.0; 3],
            sdf_shadow_params: [0.0; 3],
            rim_color: [0.0; 3],
            exposure: 1.0,
            time_sec: 0.0,
            receive_dynamic_shadows: false,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
        };

        // 1. Override == None -> pass material scalar through directly (NO 256->100 double-rescale).
        let lookup_none = MaterialParamLookup {
            data: &mat,
            frame: &base_frame,
            is_sky: true,
            is_borealis: false,
            aurora_matinee_target: true,
        };
        assert_eq!(lookup_none.scalar_param("Time_of_Day"), Some(42.5));

        // 2. Override == Some(128.0) on SKY_TIME_AXIS (256) -> rescales to 50.0 on 100-unit period.
        let mut frame_override = base_frame;
        frame_override.sky_time_of_day_override = Some(128.0);
        let lookup_override = MaterialParamLookup {
            data: &mat,
            frame: &frame_override,
            is_sky: true,
            is_borealis: false,
            aurora_matinee_target: true,
        };
        assert_eq!(lookup_override.scalar_param("Time_of_Day"), Some(50.0));

        // 3. Non-finite override or material scalar -> safely sanitized to 0.0.
        let mut frame_nan = base_frame;
        frame_nan.sky_time_of_day_override = Some(f32::NAN);
        let lookup_nan = MaterialParamLookup {
            data: &mat,
            frame: &frame_nan,
            is_sky: true,
            is_borealis: false,
            aurora_matinee_target: true,
        };
        assert_eq!(lookup_nan.scalar_param("Time_of_Day"), Some(0.0));

        let mat_nan = Sm3MaterialData {
            scalars: vec![("Time_of_Day".into(), f32::INFINITY)],
            ..Default::default()
        };
        let lookup_mat_inf = MaterialParamLookup {
            data: &mat_nan,
            frame: &base_frame,
            is_sky: true,
            is_borealis: false,
            aurora_matinee_target: true,
        };
        assert_eq!(lookup_mat_inf.scalar_param("Time_of_Day"), Some(0.0));

        // 4. Checked layout & align_up overflow guards.
        let mut huge_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        huge_ps.const_buffer_len = MAX_CONST_ARRAY_LEN + 1;
        assert!(sm3_constants_layout(&huge_ps).is_none());
        assert!(!is_runtime_compatible_ps(&huge_ps));
        assert_eq!(align_up(usize::MAX - 1, 256), None);
        assert_eq!(align_up(257, 256), Some(512));
    }

    #[test]
    fn light_attenuation_sampler_resolves_and_rebinds_cleanly_on_resize() {
        let (device, queue) = create_headless_device();
        let globals_layout = make_test_globals_layout(&device);
        let mut compiled_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        compiled_ps.param_map = vec![
            Sm3ParamBinding {
                name: "LightAttenuationTexture".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "NvStereoFixTexture".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 1,
                num_registers: 1,
            },
        ];
        let exprs = Sm3UniformExpressionSet::default();
        let mat = Sm3MaterialData::default();
        let resolved = resolve_sampler_sources(&compiled_ps, &exprs, &mat, None);
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].2, Sm3SamplerSource::LightAttenuation);
        assert_eq!(resolved[1].2, Sm3SamplerSource::FallbackWhiteLinear);

        let mut cache = Sm3PipelineCache::new();
        let key = Sm3PipelineKey {
            shader_id: [0xCC; 16],
            pass: Sm3PassKind::AdditiveSun,
            mode: Sm3AdapterMode::AdditiveSunLight,
            semantics: Sm3AdapterSemantics::default(),
            two_sided: false,
            mirrored: false,
            is_borealis: false,
            target_format: SCENE_HDR_FORMAT,
        };
        let pipe = cache
            .get_or_build(
                &device,
                &globals_layout,
                key,
                &compiled_ps,
                176,
                16,
                wgpu::TextureFormat::Depth32Float,
                wgpu::FrontFace::Ccw,
                wgpu::FrontFace::Cw,
            )
            .expect("synthetic LightAttenuation pipeline must compile");

        let make_rgba8_view = |w: u32, h: u32| -> (wgpu::Texture, wgpu::TextureView) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("synth light attenuation"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            (tex, view)
        };
        let (_t0, v_white) = make_rgba8_view(1, 1);
        let (_t1, v_64) = make_rgba8_view(64, 64);
        let (_t2, v_128) = make_rgba8_view(128, 72);
        let smp_repeat = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let smp_clamp = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let (cube_t, cube_v) = create_fallback_cube_texture(&device, &queue);
        let (tex3d_t, tex3d_v) = create_fallback_3d_texture(&device, &queue);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &v_white,
            white_linear: &v_white,
            light_attenuation: &v_white,
            scene_color: &v_white,
            scene_depth: &v_white,
            repeat_sampler: &smp_repeat,
            clamp_sampler: &smp_clamp,
            samplers_uv: None,
        };
        let (sampler_group, rebind_plan, _) = build_sampler_bind_group_safe(
            &device,
            &pipe.sampler_layout,
            &compiled_ps,
            &exprs,
            &mat,
            None,
            &v_white,
            &v_white,
            &v_white,
            &fallbacks,
            &cube_v,
            &tex3d_v,
            &mut |_, _| None,
            &mut |_, _, _| None,
        )
        .expect("initial LightAttenuation sampler bind group must build");
        assert!(rebind_plan.is_some());

        let (_, _, _, uniform_bytes) = sm3_constants_layout(&compiled_ps).unwrap();
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("synth uniform"),
            size: (uniform_bytes.max(16)) as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("synth uniform group"),
            layout: &pipe.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });
        let mut scene = Sm3RuntimeScene {
            stats: Sm3BindStats::default(),
            basepass_by_batch: vec![],
            additive_sun_by_batch: vec![Some(Sm3DrawBinding {
                pipeline: pipe,
                uniform_group,
                sampler_group,
                viewport_rebind: rebind_plan,
                compiled_ps: Arc::new(compiled_ps),
                compiled_params: CompiledSm3ParamPlan::default(),
                pending_dirty_flags: SM3_DYN_ALL,
                uniform_expressions: exprs.clone(),
                material_data: mat.clone(),
                batch_uniforms: Sm3BatchUniforms::default(),
                arena_offset: 0,
                uniform_bytes: 0,
            })],
            uniform_arena: None,
            uniform_staging: Vec::new(),
            last_frame: None,
            uploaded_once: false,
            samplers_uv: None,
            _fallback_cube_tex: cube_t,
            _fallback_3d_tex: tex3d_t,
        };
        assert_eq!(scene.light_attenuation_binding_count(), 1);
        assert!(scene.rebind_light_attenuation(&device, &v_64, &smp_repeat, &smp_clamp));
        assert!(scene.rebind_light_attenuation(&device, &v_128, &smp_repeat, &smp_clamp));

        // Verify SM3 is enabled by default and `bReceiveDynamicShadows` + AdditiveSunLight
        // varyings (`TexCoord4=ts_sun`, `TexCoord6=ts_cam`, `TexCoord7=vec4(world.xyz, clip.w)`)
        // pack and emit cleanly.
        assert!(SM3_SHADERS_DEFAULT_ENABLED);
        let mut sun_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        sun_ps.const_buffer_len = 2;
        sun_ps.const_slots_used = vec![0, 1];
        sun_ps.bool_regs_used = vec![0, 1];
        sun_ps.inputs = vec![
            Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 4,
                reg: 0,
                write_mask: 0xF,
                wgsl_location: Some(0),
            },
            Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 6,
                reg: 1,
                write_mask: 0xF,
                wgsl_location: Some(1),
            },
            Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 7,
                reg: 2,
                write_mask: 0xF,
                wgsl_location: Some(2),
            },
        ];
        sun_ps.param_map = vec![
            Sm3ParamBinding {
                name: "bReceiveDynamicShadows".into(),
                reg_set: Sm3ParamRegSet::Bool,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "bEnableDistanceShadowFading".into(),
                reg_set: Sm3ParamRegSet::Bool,
                base_index: 1,
                num_registers: 1,
            },
        ];
        let adapter_vs = generate_adapter_vs_wgsl(&sun_ps, Sm3AdapterMode::AdditiveSunLight, false);
        assert!(adapter_vs.contains("out.o0 = vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 1.0);"));
        assert!(adapter_vs.contains("out.o1 = vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 0.0);"));
        assert!(adapter_vs.contains(
            "out.o2 = vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w);"
        ));

        let (_, _, has_b, total_bytes) = sm3_constants_layout(&sun_ps).unwrap();
        assert!(has_b);
        assert_eq!(total_bytes, 2 * 16 + 4 * 16);
        let mut frame = Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: [0.0; 3],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [1.0; 3],
            sky_upper: [0.5; 3],
            sky_lower: [0.2; 3],
            raw_sky_upper: [0.5; 3],
            raw_sky_lower: [0.2; 3],
            lightmap_tint: [1.0; 3],
            tod_specular_tint: [1.0; 3],
            sdf_shadow_params: [0.0; 3],
            rim_color: [0.0; 3],
            exposure: 1.0,
            time_sec: 0.0,
            receive_dynamic_shadows: true,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
        };
        let mut buf = vec![0u8; total_bytes];
        pack_sm3_constants(&sun_ps, &exprs, &mat, &frame, &Sm3BatchUniforms::default(), &mut buf);
        assert_eq!(u32::from_le_bytes(buf[32..36].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(buf[36..40].try_into().unwrap()), 0);
        frame.receive_dynamic_shadows = false;
        pack_sm3_constants(&sun_ps, &exprs, &mat, &frame, &Sm3BatchUniforms::default(), &mut buf);
        assert_eq!(u32::from_le_bytes(buf[32..36].try_into().unwrap()), 0);
    }

    #[test]
    fn sm3_env_flag_defaults_enabled_and_honors_opt_out_values() {
        assert!(SM3_SHADERS_DEFAULT_ENABLED);
        assert!(parse_sm3_shaders_env_value(None));
        for on_val in ["1", "on", "ON", "true", " True ", "yes", "unknown_value"] {
            assert!(
                parse_sm3_shaders_env_value(Some(on_val)),
                "expected {on_val:?} to evaluate true"
            );
        }
        for off_val in ["0", "off", "OFF", "false", " False ", "no", "NO"] {
            assert!(
                !parse_sm3_shaders_env_value(Some(off_val)),
                "expected {off_val:?} to evaluate false"
            );
        }
    }

    #[test]
    fn terrain_vertex_factory_adapter_and_layer_wrapper_validate_on_headless_wgpu() {
        let (device, _queue) = create_headless_device();
        let compiled_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();

        let (wrapped_wgsl, weight_loc) =
            wrap_terrain_layer_ps_wgsl(&compiled_ps).expect("terrain PS wrapper must succeed");
        assert!(wrapped_wgsl.contains("_ow_layer_w"));
        assert!(wrapped_wgsl.contains("clamp(inp._ow_layer_w, 0.0, 1.0)"));

        let vs_wgsl = generate_terrain_adapter_vs_wgsl(
            &compiled_ps,
            Sm3AdapterMode::BasePassNoLm,
            Some(weight_loc),
        );
        assert!(vs_wgsl.contains("out.o_layer_w = layer_w;"));

        // Sanitize non-finite terrain globals cleanly without panicking.
        let packed_nan = pack_terrain_sm3_globals(
            &Mat4 {
                cols: [[f32::NAN; 4]; 4],
            },
            [f32::INFINITY, 1.0, f32::NEG_INFINITY],
            [0.0, f32::NAN, 1.0],
            [f32::NAN, 2.0],
            [f32::INFINITY, 0.5],
            f32::NAN,
            2,
        );
        for chunk in packed_nan.chunks_exact(4) {
            let v = f32::from_le_bytes(chunk.try_into().unwrap());
            assert!(v.is_finite(), "terrain globals must never emit non-finite float");
        }

        let terrain_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("test terrain globals"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(TERRAIN_SM3_GLOBALS_BYTES),
                    },
                    count: None,
                }],
            });

        for (mode, additive) in [
            (Sm3AdapterMode::BasePassNoLm, false),
            (Sm3AdapterMode::BasePassNoLm, true),
            (Sm3AdapterMode::BasePassDirectionalLit, false),
            (Sm3AdapterMode::AdditiveSunLight, true),
        ] {
            let key = TerrainPipelineKey {
                shader_id: [0x11; 16],
                mode,
                semantics: Sm3AdapterSemantics::default(),
                additive_blend: additive,
                target_format: SCENE_HDR_FORMAT,
            };
            assert!(
                build_terrain_sm3_pipeline_safe(
                    &device,
                    &terrain_globals_layout,
                    key,
                    &compiled_ps,
                    crate::terrain_draw::TERRAIN_VERTEX_BYTES as u64,
                    wgpu::TextureFormat::Depth32Float,
                    wgpu::FrontFace::Ccw,
                    &[],
                    INDOOR_ENCLOSED_SKYLIGHT_FLOOR,
                )
                .is_some(),
                "terrain SM3 pipeline ({mode:?}, additive={additive}) must pass Naga/wgpu validation"
            );
        }

        // Atomic fallback: broken WGSL fails validation safely and returns None.
        let mut broken = compiled_ps.clone();
        broken.wgsl = broken.wgsl.replace("oC0 = ", "UNDEFINED_VAR = ");
        let bad_key = TerrainPipelineKey {
            shader_id: [0x22; 16],
            mode: Sm3AdapterMode::BasePassNoLm,
            semantics: Sm3AdapterSemantics::default(),
            additive_blend: false,
            target_format: SCENE_HDR_FORMAT,
        };
        assert!(
            build_terrain_sm3_pipeline_safe(
                &device,
                &terrain_globals_layout,
                bad_key,
                &broken,
                crate::terrain_draw::TERRAIN_VERTEX_BYTES as u64,
                wgpu::TextureFormat::Depth32Float,
                wgpu::FrontFace::Ccw,
                &[],
                INDOOR_ENCLOSED_SKYLIGHT_FLOOR,
            )
            .is_none()
        );
    }

    #[test]
    fn skinned_vertex_factory_adapter_and_pipeline_validate_on_headless_wgpu() {
        let (device, _queue) = create_headless_device();
        let globals_layout = make_test_globals_layout(&device);
        let compiled_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();

        let vs = generate_skinned_adapter_vs_wgsl(&compiled_ps, Sm3AdapterMode::AdditiveSunLight);
        assert!(vs.contains("@location(2) tangent: vec4<f32>"));
        assert!(vs.contains("@location(3) uv0: vec2<f32>"));
        assert!(vs.contains("@location(4) uv1: vec2<f32>"));

        for (pass, mode) in [
            (Sm3PassKind::Opaque, Sm3AdapterMode::BasePassNoLm),
            (Sm3PassKind::Opaque, Sm3AdapterMode::BasePassDirectionalLit),
            (Sm3PassKind::AdditiveSun, Sm3AdapterMode::AdditiveSunLight),
            (Sm3PassKind::Translucent, Sm3AdapterMode::BasePassNoLm),
        ] {
            let key = SkinnedPipelineKey {
                shader_id: [0x33; 16],
                pass,
                mode,
                semantics: Sm3AdapterSemantics::default(),
                two_sided: false,
                target_format: SCENE_HDR_FORMAT,
            };
            assert!(
                build_skinned_sm3_pipeline_safe(
                    &device,
                    &globals_layout,
                    key,
                    &compiled_ps,
                    wgpu::TextureFormat::Depth32Float,
                    wgpu::FrontFace::Ccw,
                )
                .is_some(),
                "skinned SM3 pipeline ({pass:?}, {mode:?}) must pass Naga/wgpu validation"
            );
        }

        // Verify vertex factory selection across Local, Terrain, and GpuSkin (including Point/Spot).
        let mk_ref = |ty: &str, id: u8| MaterialShaderRef {
            shader_type: ty.into(),
            shader_id: [id; 16],
        };
        let mm = MaterialShaderMapEntry {
            base_material_id: [1; 16],
            material_id: [2; 16],
            friendly_name: "Synth_MultiVF".into(),
            material_shaders: vec![],
            mesh_shader_maps: vec![
                crate::sm3_wgsl::MeshMaterialShaderMapEntry {
                    vertex_factory_type: "FTerrainVertexFactory".into(),
                    shaders: vec![
                        mk_ref("TBasePassPixelShaderFNoLightMapPolicySkyLight", 10),
                        mk_ref("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy", 11),
                        mk_ref("TLightPixelShaderFPointLightPolicyFNoStaticShadowingPolicy", 12),
                    ],
                },
                crate::sm3_wgsl::MeshMaterialShaderMapEntry {
                    vertex_factory_type: "FGPUSkinVertexFactory".into(),
                    shaders: vec![
                        mk_ref("TBasePassPixelShaderFNoLightMapPolicySkyLight", 20),
                        mk_ref("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy", 21),
                        mk_ref("TLightPixelShaderFSpotLightPolicyFNoStaticShadowingPolicy", 22),
                    ],
                },
            ],
            static_params: Default::default(),
            uniform_expressions: Default::default(),
        };
        assert_eq!(
            select_basepass_ps_ref_for_vf(&mm, Sm3VertexFactoryKind::Terrain, Sm3LightPolicy::NoLightMap)
                .unwrap()
                .0
                .shader_id,
            [10; 16]
        );
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&mm, Sm3VertexFactoryKind::Terrain, ShadowMode::None, false)
                .unwrap()
                .shader_id,
            [11; 16]
        );
        assert_eq!(
            select_point_light_ps_ref(&mm, Sm3VertexFactoryKind::Terrain)
                .unwrap()
                .shader_id,
            [12; 16]
        );
        assert_eq!(
            select_basepass_ps_ref_for_vf(&mm, Sm3VertexFactoryKind::GpuSkin, Sm3LightPolicy::NoLightMap)
                .unwrap()
                .0
                .shader_id,
            [20; 16]
        );
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&mm, Sm3VertexFactoryKind::GpuSkin, ShadowMode::None, false)
                .unwrap()
                .shader_id,
            [21; 16]
        );
        assert_eq!(
            select_spot_light_ps_ref(&mm, Sm3VertexFactoryKind::GpuSkin)
                .unwrap()
                .shader_id,
            [22; 16]
        );
    }

    #[test]
    fn dynamic_point_and_spot_lights_sanitization_and_cap_32() {
        use crate::lighting::{DynamicLight, DynamicLightKind};

        let mut lights: Vec<DynamicLight> = Vec::new();
        for i in 0..40 {
            lights.push(DynamicLight {
                path: format!("Synth.Light_{i:02}"),
                level: "Synth".into(),
                kind: if i % 2 == 0 {
                    DynamicLightKind::Point
                } else {
                    DynamicLightKind::Spot
                },
                position: [i as f32 * 2000.0, 0.0, 100.0],
                direction: [0.0, 0.0, -1.0],
                color: [1.0, 0.8, 0.5],
                brightness: 2.0 + (i as f32) * 0.1,
                radius: 400.0,
                falloff_exponent: 2.0,
                inner_cone_deg: 20.0,
                outer_cone_deg: 45.0,
                is_static_baked: false,
            });
        }
        // Inject invalid NaN / Inf / zero-radius / negative-radius / negative-brightness /
        // zero-spot-direction entries plus an equal-cone (`inner_cone_deg == outer_cone_deg`) spot.
        lights.push(DynamicLight {
            position: [f32::NAN, 0.0, 0.0],
            ..lights[0].clone()
        });
        lights.push(DynamicLight {
            radius: 0.0,
            ..lights[0].clone()
        });
        lights.push(DynamicLight {
            radius: -120.0,
            ..lights[0].clone()
        });
        lights.push(DynamicLight {
            brightness: -4.0,
            ..lights[0].clone()
        });
        lights.push(DynamicLight {
            kind: DynamicLightKind::Spot,
            direction: [0.0, 0.0, 0.0],
            ..lights[1].clone()
        });
        lights.push(DynamicLight {
            kind: DynamicLightKind::Spot,
            inner_cone_deg: 35.0,
            outer_cone_deg: 35.0,
            ..lights[1].clone()
        });

        let (bytes, active) = sanitize_and_pack_sm3_dynamic_lights(&lights, 64);
        assert_eq!(active, SM3_MAX_DYNAMIC_LIGHTS);
        assert_eq!(bytes.len(), crate::render::LIGHTS_BUFFER_BYTES as usize);
        let packed_count = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
        assert_eq!(packed_count, SM3_MAX_DYNAMIC_LIGHTS);

        // Verify all packed light floats are finite.
        for slot in 0..active {
            let base = 16 + slot * 64;
            for f_idx in 0..16 {
                let f = f32::from_le_bytes(
                    bytes[base + f_idx * 4..base + f_idx * 4 + 4]
                        .try_into()
                        .unwrap(),
                );
                assert!(f.is_finite(), "slot {slot} float {f_idx} must be finite");
            }
        }

        // Focused small-slice test: verify negative-brightness, negative-radius, zero-radius,
        // NaN-position, and zero-direction spot lights are rejected while an equal-cone
        // (`inner_cone_deg == outer_cone_deg`) spot light is accepted with finite cone cosines.
        let edge_lights = vec![
            DynamicLight {
                brightness: -2.5,
                ..lights[0].clone()
            },
            DynamicLight {
                radius: -50.0,
                ..lights[0].clone()
            },
            DynamicLight {
                radius: 0.0,
                ..lights[0].clone()
            },
            DynamicLight {
                position: [f32::INFINITY, 0.0, 0.0],
                ..lights[0].clone()
            },
            DynamicLight {
                kind: DynamicLightKind::Spot,
                direction: [0.0, 0.0, 0.0],
                ..lights[1].clone()
            },
            DynamicLight {
                kind: DynamicLightKind::Spot,
                position: [100.0, 200.0, 300.0],
                direction: [0.0, 0.0, -1.0],
                brightness: 3.0,
                radius: 500.0,
                inner_cone_deg: 30.0,
                outer_cone_deg: 30.0,
                ..lights[1].clone()
            },
        ];
        let (edge_bytes, edge_active) = sanitize_and_pack_sm3_dynamic_lights(&edge_lights, 32);
        assert_eq!(
            edge_active, 1,
            "only the valid equal-cone spot light should survive sanitization"
        );
        let base = 16;
        let cos_outer = f32::from_le_bytes(edge_bytes[base + 11 * 4..base + 12 * 4].try_into().unwrap());
        let cos_inner = f32::from_le_bytes(edge_bytes[base + 12 * 4..base + 13 * 4].try_into().unwrap());
        assert!(cos_outer.is_finite() && cos_inner.is_finite());
        assert!(
            cos_inner >= cos_outer,
            "equal-cone spot must keep cos_inner ({cos_inner}) >= cos_outer ({cos_outer})"
        );
    }

    #[test]
    fn scene_color_and_depth_copy_bindings_resize_and_screen_position_math() {
        let (device, queue) = create_headless_device();
        let globals_layout = make_test_globals_layout(&device);

        // ScreenPositionScaleBias & MinZ_MaxZRatio math checks.
        assert_eq!(
            compute_screen_position_scale_bias(1280, 720),
            [0.5, -0.5, 0.5, 0.5]
        );
        assert_eq!(
            compute_screen_position_scale_bias(0, 0),
            [0.5, -0.5, 0.5, 0.5]
        );
        let mz = compute_min_z_max_z_ratio(10.0);
        assert!((mz[2] - 0.1).abs() < 1e-6 && mz[3] == 0.0);
        let mz_nan = compute_min_z_max_z_ratio(f32::NAN);
        assert!(mz_nan.iter().all(|v| v.is_finite()) && mz_nan[2] > 0.0);

        // Translucent PS declaring SceneColorTexture + SceneDepthTexture + InvViewProjectionMatrix.
        let mut trans_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        trans_ps.const_buffer_len = 8;
        trans_ps.const_slots_used = vec![0, 1, 2, 3, 4, 5, 6, 7];
        trans_ps.param_map = vec![
            Sm3ParamBinding {
                name: "SceneColorTexture".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "SceneDepthTexture".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 1,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "ScreenPositionScaleBias".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "MinZ_MaxZRatio".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 1,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "InvViewProjectionMatrix".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 2,
                num_registers: 4,
            },
        ];
        assert!(ps_uses_scene_color(&trans_ps));
        assert!(ps_uses_scene_depth(&trans_ps));
        assert!(!is_runtime_compatible_ps_for_pass(&trans_ps, Sm3PassKind::Opaque));
        assert!(is_runtime_compatible_ps_for_pass(&trans_ps, Sm3PassKind::Translucent));
        assert!(is_runtime_compatible_ps_for_pass(&trans_ps, Sm3PassKind::Additive));

        let sources = resolve_sampler_sources(
            &trans_ps,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            None,
        );
        assert_eq!(sources[0].2, Sm3SamplerSource::SceneColor);
        assert_eq!(sources[1].2, Sm3SamplerSource::SceneDepth);

        // Pack constants and verify ScreenPositionScaleBias + MinZ_MaxZRatio + InvViewProjectionMatrix.
        let mut buf = vec![0u8; 8 * 16];
        let frame = Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: 10.0,
            camera_pos: [0.0; 3],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [1.0; 3],
            sky_upper: [0.5; 3],
            sky_lower: [0.2; 3],
            raw_sky_upper: [0.5; 3],
            raw_sky_lower: [0.2; 3],
            lightmap_tint: [1.0; 3],
            tod_specular_tint: [1.0; 3],
            sdf_shadow_params: [0.0; 3],
            rim_color: [0.0; 3],
            exposure: 1.0,
            time_sec: 0.0,
            receive_dynamic_shadows: false,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
        };
        pack_sm3_constants(
            &trans_ps,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            &frame,
            &Sm3BatchUniforms::default(),
            &mut buf,
        );
        let read_v4 = |slot: usize| -> [f32; 4] {
            let o = slot * 16;
            [
                f32::from_le_bytes(buf[o..o + 4].try_into().unwrap()),
                f32::from_le_bytes(buf[o + 4..o + 8].try_into().unwrap()),
                f32::from_le_bytes(buf[o + 8..o + 12].try_into().unwrap()),
                f32::from_le_bytes(buf[o + 12..o + 16].try_into().unwrap()),
            ]
        };
        assert_eq!(read_v4(0), [0.5, -0.5, 0.5, 0.5]);
        assert!((read_v4(1)[2] - 0.1).abs() < 1e-6);
        assert_eq!(read_v4(2), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(read_v4(5), [0.0, 0.0, 0.0, 1.0]);

        // Build pipeline & test viewport resize rebinding of SceneColorCopy + SceneDepthCopy!
        let mut cache = Sm3PipelineCache::new();
        let pipe = cache
            .get_or_build(
                &device,
                &globals_layout,
                Sm3PipelineKey {
                    shader_id: [0xDD; 16],
                    pass: Sm3PassKind::Translucent,
                    mode: Sm3AdapterMode::BasePassNoLm,
                    semantics: Sm3AdapterSemantics::default(),
                    two_sided: false,
                    mirrored: false,
                    is_borealis: false,
                    target_format: SCENE_HDR_FORMAT,
                },
                &trans_ps,
                176,
                16,
                wgpu::TextureFormat::Depth32Float,
                wgpu::FrontFace::Ccw,
                wgpu::FrontFace::Cw,
            )
            .expect("translucent SceneColor/SceneDepth SM3 pipeline must compile");

        let make_hdr_view = |w: u32, h: u32| -> (wgpu::Texture, wgpu::TextureView) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("synth scene copy"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: SCENE_HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            (tex, view)
        };
        let (_t0, v_init) = make_hdr_view(1, 1);
        let (_t1, v_sc_64) = make_hdr_view(64, 64);
        let (_t2, v_sd_64) = make_hdr_view(64, 64);
        let (_t3, v_sc_128) = make_hdr_view(128, 72);
        let (_t4, v_sd_128) = make_hdr_view(128, 72);
        let smp_r = device.create_sampler(&Default::default());
        let smp_c = device.create_sampler(&Default::default());
        let (cube_t, cube_v) = create_fallback_cube_texture(&device, &queue);
        let (t3d_t, t3d_v) = create_fallback_3d_texture(&device, &queue);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &v_init,
            white_linear: &v_init,
            light_attenuation: &v_init,
            scene_color: &v_init,
            scene_depth: &v_init,
            repeat_sampler: &smp_r,
            clamp_sampler: &smp_c,
            samplers_uv: None,
        };
        let (sampler_group, plan, _) = build_sampler_bind_group_safe(
            &device,
            &pipe.sampler_layout,
            &trans_ps,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            None,
            &v_init,
            &v_init,
            &v_init,
            &fallbacks,
            &cube_v,
            &t3d_v,
            &mut |_, _| None,
            &mut |_, _, _| None,
        )
        .expect("initial SceneColor/SceneDepth bind group must build");
        assert!(plan.as_ref().is_some_and(|p| p.uses_scene_color && p.uses_scene_depth));

        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("synth trans uniform"),
            size: (8 * 16) as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("synth trans ugroup"),
            layout: &pipe.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });
        let mut scene = Sm3RuntimeScene {
            stats: Sm3BindStats::default(),
            basepass_by_batch: vec![Some(Sm3DrawBinding {
                pipeline: pipe,
                uniform_group,
                sampler_group,
                viewport_rebind: plan,
                compiled_ps: Arc::new(trans_ps),
                compiled_params: CompiledSm3ParamPlan::default(),
                pending_dirty_flags: SM3_DYN_ALL,
                uniform_expressions: Default::default(),
                material_data: Default::default(),
                batch_uniforms: Default::default(),
                arena_offset: 0,
                uniform_bytes: 8 * 16,
            })],
            additive_sun_by_batch: vec![None],
            uniform_arena: None,
            uniform_staging: Vec::new(),
            last_frame: None,
            uploaded_once: false,
            samplers_uv: None,
            _fallback_cube_tex: cube_t,
            _fallback_3d_tex: t3d_t,
        };
        assert_eq!(scene.scene_copy_binding_count(), 1);
        assert!(scene.rebind_viewport_targets(
            &device,
            &Sm3ViewportViews {
                light_attenuation: &v_init,
                scene_color: &v_sc_64,
                scene_depth: &v_sd_64,
            },
            &smp_r,
            &smp_c,
        ));
        assert!(scene.rebind_viewport_targets(
            &device,
            &Sm3ViewportViews {
                light_attenuation: &v_init,
                scene_color: &v_sc_128,
                scene_depth: &v_sd_128,
            },
            &smp_r,
            &smp_c,
        ));
    }

    #[test]
    fn rebind_light_attenuation_preserves_distinct_scene_color_view() {
        let (device, queue) = create_headless_device();
        let globals_layout = make_test_globals_layout(&device);

        // Synthetic translucent PS declaring BOTH `LightAttenuationTexture` (s0) and
        // `SceneColorTexture` (s1).
        let mut dual_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        dual_ps.param_map = vec![
            Sm3ParamBinding {
                name: "LightAttenuationTexture".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "SceneColorTexture".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 1,
                num_registers: 1,
            },
        ];

        let mut cache = Sm3PipelineCache::new();
        let pipe = cache
            .get_or_build(
                &device,
                &globals_layout,
                Sm3PipelineKey {
                    shader_id: [0xEE; 16],
                    pass: Sm3PassKind::Translucent,
                    mode: Sm3AdapterMode::BasePassNoLm,
                    semantics: Sm3AdapterSemantics::default(),
                    two_sided: false,
                    mirrored: false,
                    is_borealis: false,
                    target_format: SCENE_HDR_FORMAT,
                },
                &dual_ps,
                176,
                16,
                wgpu::TextureFormat::Depth32Float,
                wgpu::FrontFace::Ccw,
                wgpu::FrontFace::Cw,
            )
            .expect("dual LA+SceneColor pipeline must compile");

        let make_1x1_rgba8 = |rgba: [u8; 4]| -> (wgpu::Texture, wgpu::TextureView) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("synth 1x1 rgba8"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                tex.as_image_copy(),
                &rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            let view = tex.create_view(&Default::default());
            (tex, view)
        };

        let (_t_init, v_init) = make_1x1_rgba8([255, 255, 255, 255]);
        let (_t_la_a, v_la_a) = make_1x1_rgba8([0, 255, 0, 255]);
        let (_t_sc, v_sc) = make_1x1_rgba8([255, 128, 0, 255]);
        let (_t_sd, v_sd) = make_1x1_rgba8([32, 64, 96, 255]);
        let (_t_la_b, v_la_b) = make_1x1_rgba8([64, 0, 255, 255]);

        let smp_r = device.create_sampler(&Default::default());
        let smp_c = device.create_sampler(&Default::default());
        let (cube_t, cube_v) = create_fallback_cube_texture(&device, &queue);
        let (t3d_t, t3d_v) = create_fallback_3d_texture(&device, &queue);
        let fallbacks = Sm3FallbackViews {
            grey_srgb: &v_init,
            white_linear: &v_init,
            light_attenuation: &v_init,
            scene_color: &v_init,
            scene_depth: &v_init,
            repeat_sampler: &smp_r,
            clamp_sampler: &smp_c,
            samplers_uv: None,
        };
        let (sampler_group, plan, _) = build_sampler_bind_group_safe(
            &device,
            &pipe.sampler_layout,
            &dual_ps,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            None,
            &v_init,
            &v_init,
            &v_init,
            &fallbacks,
            &cube_v,
            &t3d_v,
            &mut |_, _| None,
            &mut |_, _, _| None,
        )
        .expect("initial dual LA+SceneColor bind group must build");
        assert!(
            plan.as_ref()
                .is_some_and(|p| p.uses_light_attenuation && p.uses_scene_color)
        );

        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("synth dual uniform"),
            size: (dual_ps.const_buffer_len.max(1) * 16) as u64,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("synth dual ugroup"),
            layout: &pipe.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });

        let mut scene = Sm3RuntimeScene {
            stats: Sm3BindStats::default(),
            basepass_by_batch: vec![Some(Sm3DrawBinding {
                pipeline: pipe.clone(),
                uniform_group,
                sampler_group,
                viewport_rebind: plan,
                compiled_ps: Arc::new(dual_ps),
                compiled_params: CompiledSm3ParamPlan::default(),
                pending_dirty_flags: SM3_DYN_ALL,
                uniform_expressions: Default::default(),
                material_data: Default::default(),
                batch_uniforms: Default::default(),
                arena_offset: 0,
                uniform_bytes: 0,
            })],
            additive_sun_by_batch: vec![None],
            uniform_arena: None,
            uniform_staging: Vec::new(),
            last_frame: None,
            uploaded_once: false,
            samplers_uv: None,
            _fallback_cube_tex: cube_t,
            _fallback_3d_tex: t3d_t,
        };

        // Probe shader using the exact sampler bind group layout: outputs
        // (LA.r, LA.g, SceneColor.r, SceneColor.g) to verify both views remain distinct on GPU.
        let probe_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sm3 dual viewport probe"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
@group(0) @binding(0) var t_la: texture_2d<f32>;
@group(0) @binding(1) var s_la: sampler;
@group(0) @binding(2) var t_sc: texture_2d<f32>;
@group(0) @binding(3) var s_sc: sampler;

@vertex fn vs(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    return vec4<f32>(x, y, 0.0, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> {
    let la = textureSampleLevel(t_la, s_la, vec2<f32>(0.5, 0.5), 0.0);
    let sc = textureSampleLevel(t_sc, s_sc, vec2<f32>(0.5, 0.5), 0.0);
    return vec4<f32>(la.r, la.g, sc.r, sc.g);
}
"#
                .into(),
            ),
        });
        let probe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sm3 dual viewport probe layout"),
            bind_group_layouts: &[Some(&pipe.sampler_layout)],
            immediate_size: 0,
        });
        let probe_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sm3 dual viewport probe pipe"),
            layout: Some(&probe_layout),
            vertex: wgpu::VertexState {
                module: &probe_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &probe_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sm3 dual probe out"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sm3 dual probe readback"),
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let sample_probe = |bg: &wgpu::BindGroup| -> [u8; 4] {
            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("sm3 dual probe pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&probe_pipe);
                rp.set_bind_group(0, bg, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                out_tex.as_image_copy(),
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
            queue.submit(std::iter::once(enc.finish()));
            let slice = readback.slice(..4);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let px = [mapped[0], mapped[1], mapped[2], mapped[3]];
            drop(mapped);
            readback.unmap();
            px
        };

        // 1. Bind distinct LightAttenuation (0,255,0) and SceneColor (255,128,0).
        assert!(scene.rebind_viewport_targets(
            &device,
            &Sm3ViewportViews {
                light_attenuation: &v_la_a,
                scene_color: &v_sc,
                scene_depth: &v_sd,
            },
            &smp_r,
            &smp_c,
        ));
        let px1 = sample_probe(&scene.basepass(0).unwrap().sampler_group);
        assert_eq!(px1, [0, 255, 255, 128]);

        // 2. Now call standalone `rebind_light_attenuation` with (64,0,255):
        // LightAttenuation must update to (64,0) while SceneColor MUST remain (255,128)!
        assert!(scene.rebind_light_attenuation(&device, &v_la_b, &smp_r, &smp_c));
        let px2 = sample_probe(&scene.basepass(0).unwrap().sampler_group);
        assert_eq!(
            px2,
            [64, 0, 255, 128],
            "rebind_light_attenuation must preserve SceneColorTexture instead of aliasing it to LightAttenuationTexture"
        );
    }

    #[test]
    fn cooked_texcube_and_tex2d_flags_and_daynight_and_rim_constants_resolve() {
        // 1. P0-D1 & P0-D4: cooked TextureCube faces + cooked Texture2D.{SRGB, AddressX, AddressY}
        // take priority over substring heuristics.
        let mut ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        ps.samplers_used = vec![
            Sm3SamplerDecl {
                slot: 0,
                dim: Sm3SamplerDim::Tex2D,
                texture_binding: 0,
                sampler_binding: 1,
            },
            Sm3SamplerDecl {
                slot: 1,
                dim: Sm3SamplerDim::TexCube,
                texture_binding: 2,
                sampler_binding: 3,
            },
        ];
        ps.param_map = vec![
            Sm3ParamBinding {
                name: "PixelUE_Texture2D_0".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "PixelUE_TextureCube_0".into(),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: 1,
                num_registers: 1,
            },
        ];
        let exprs = Sm3UniformExpressionSet {
            textures_2d: vec![Sm3UniformExpr::TextureParameter {
                name: "p_Diffuse".into(),
                texture_index: 0,
            }],
            textures_cube: vec![Sm3UniformExpr::TextureParameter {
                name: "p_CubeEnv".into(),
                texture_index: 1,
            }],
            ..Default::default()
        };
        let cube_faces = [
            "Synth:FacePosX".to_string(),
            "Synth:FaceNegX".to_string(),
            "Synth:FacePosY".to_string(),
            "Synth:FaceNegY".to_string(),
            "Synth:FacePosZ".to_string(),
            "Synth:FaceNegZ".to_string(),
        ];
        let mat = Sm3MaterialData {
            named_textures: vec![
                ("p_Diffuse".into(), "Synth:NormalName_ButLinearFalseOverride".into()),
                ("p_CubeEnv".into(), "Synth:EnvCube".into()),
            ],
            texture_flags: vec![(
                "Synth:NormalName_ButLinearFalseOverride".into(),
                crate::draw::Sm3TextureFlags {
                    srgb: false,
                    address_u: TexAddressMode::Wrap,
                    address_v: TexAddressMode::Clamp,
                },
            )],
            cube_faces: vec![("Synth:EnvCube".into(), (cube_faces.clone(), true))],
            scalars: vec![("p_EnableAurara".into(), 0.25)],
            vectors: vec![("Horizion_track_color_multiplier".into(), [0.1, 0.2, 0.3, 1.0])],
            ..Default::default()
        };
        let resolved = resolve_sampler_sources(&ps, &exprs, &mat, None);
        assert_eq!(
            resolved[0].2,
            Sm3SamplerSource::MaterialTex2D {
                path: "Synth:NormalName_ButLinearFalseOverride".into(),
                srgb: false,
                address_u: TexAddressMode::Wrap,
                address_v: TexAddressMode::Clamp,
            }
        );
        assert_eq!(
            resolved[1].2,
            Sm3SamplerSource::MaterialTexCube {
                path: "Synth:EnvCube".into(),
                faces: cube_faces,
                srgb: true,
            }
        );

        // 2. P0-D4: live DayNightCycle overrides take priority over static defaults on BOTH
        // sky and borealis batches.
        let frame = Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: [0.0; 3],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [2.0, 1.5, 1.0],
            sky_upper: [0.4, 0.6, 0.9],
            sky_lower: [0.1, 0.1, 0.1],
            raw_sky_upper: [0.4, 0.6, 0.9],
            raw_sky_lower: [0.1, 0.1, 0.1],
            lightmap_tint: [1.0; 3],
            tod_specular_tint: [1.0; 3],
            sdf_shadow_params: [0.0; 3],
            rim_color: [0.3, 0.5, 0.7],
            exposure: 0.5,
            time_sec: 0.0,
            receive_dynamic_shadows: false,
            sky_time_of_day_override: None,
            sky_brightness_override: Some(1.75),
            cloud_brightness_override: Some(0.9),
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: Some(0.85),
            sky_horizon_color_multiplier_override: Some([0.4, 0.5, 0.6]),
        };
        let lookup_borealis = MaterialParamLookup {
            data: &mat,
            frame: &frame,
            is_sky: false,
            is_borealis: true,
            aurora_matinee_target: true,
        };
        assert_eq!(lookup_borealis.scalar_param("p_EnableAurara"), Some(0.85));
        assert_eq!(
            lookup_borealis.vector_param("Horizion_track_color_multiplier"),
            Some([0.4, 0.5, 0.6, 1.0])
        );
        // Base `Master_ArauraBorealis` (`aurora_matinee_target = false`) preserves its cooked
        // `p_EnableAurara` default instead of being zeroed by `Master_ArauraBorealis_INST` tracks.
        let mat_base_aurora = Sm3MaterialData {
            scalars: vec![("p_EnableAurara".into(), 1.0)],
            ..Default::default()
        };
        let mut frame_zero_aurora = frame;
        frame_zero_aurora.enable_aurora_override = Some(0.0);
        let lookup_base_aurora = MaterialParamLookup {
            data: &mat_base_aurora,
            frame: &frame_zero_aurora,
            is_sky: false,
            is_borealis: true,
            aurora_matinee_target: false,
        };
        assert_eq!(lookup_base_aurora.scalar_param("p_EnableAurara"), Some(1.0));

        // 3. P0-D6: RimShaderColor and WorldIncidentLighting (incident sun color, not unit sun_dir).
        let mut c_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        c_ps.const_buffer_len = 2;
        c_ps.const_slots_used = vec![0, 1];
        c_ps.param_map = vec![
            Sm3ParamBinding {
                name: "RimShaderColor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "WorldIncidentLighting".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 1,
                num_registers: 1,
            },
        ];
        let mut cbuf = vec![0u8; 32];
        pack_sm3_constants(
            &c_ps,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            &frame,
            &Sm3BatchUniforms::default(),
            &mut cbuf,
        );
        let read_v4 = |slot: usize| -> [f32; 4] {
            let o = slot * 16;
            [
                f32::from_le_bytes(cbuf[o..o + 4].try_into().unwrap()),
                f32::from_le_bytes(cbuf[o + 4..o + 8].try_into().unwrap()),
                f32::from_le_bytes(cbuf[o + 8..o + 12].try_into().unwrap()),
                f32::from_le_bytes(cbuf[o + 12..o + 16].try_into().unwrap()),
            ]
        };
        assert_eq!(read_v4(0), [0.3, 0.5, 0.7, 1.0]);
        assert_eq!(read_v4(1), [1.0, 0.75, 0.5, 1.0]);
    }

    #[test]
    fn p0_d3_infer_adapter_semantics_rejects_partial_vcolor_packing_and_accepts_pure_vcolor() {
        const SM3_VS_VERSION: u32 = 0xFFFE_0300;
        let op = |code: u16, len: usize| u32::from(code) | ((len as u32) << 24);
        let reg = |ty: u8, num: u16| {
            0x8000_0000
                | (u32::from(ty & 7) << 28)
                | (u32::from((ty >> 3) & 3) << 11)
                | u32::from(num & 0x7FF)
        };
        let dst = |ty: u8, num: u16, mask: u8| reg(ty, num) | (u32::from(mask & 0xF) << 16);
        let src = |ty: u8, num: u16, swz: u32| reg(ty, num) | ((swz & 0xFF) << 16);
        let dcl_usage = |usage: u8, idx: u8| 0x8000_0000 | u32::from(usage) | (u32::from(idx) << 16);
        let to_bytes = |words: &[u32]| -> Vec<u8> {
            let mut out = Vec::with_capacity(words.len() * 4);
            for &w in words {
                out.extend_from_slice(&w.to_le_bytes());
            }
            out
        };

        // Case 1: Packed TEXCOORD0 (`o0.xy = v0 (TEXCOORD0); o0.w = v1.w (COLOR1)`) +
        // partial `o1.xy = v1.xy` + `texldl o2, v1, s0` MUST NOT set `vcolor_texcoord`,
        // while `COLOR0` (`dp3` of `v2 (TANGENT0)` with `c0`) -> `WorldTangent` and
        // `COLOR1` (`dp3` of `v3 (NORMAL0)` with `c1`) -> `WorldNormal`.
        // Reg types: Temp=0, Input=1, Const=2, Output=6, Sampler=10.
        // Semantics: Normal=3, TexCoord=5, Tangent=6, Color=10.
        let packed_words = vec![
            SM3_VS_VERSION,
            op(31, 2), dcl_usage(5, 0), dst(1, 0, 0xF), // v0: TEXCOORD0
            op(31, 2), dcl_usage(10, 1), dst(1, 1, 0xF), // v1: COLOR1 (vcolor)
            op(31, 2), dcl_usage(6, 0), dst(1, 2, 0xF), // v2: TANGENT0
            op(31, 2), dcl_usage(3, 0), dst(1, 3, 0xF), // v3: NORMAL0
            op(31, 2), dcl_usage(5, 0), dst(6, 0, 0xF), // o0: TEXCOORD0
            op(31, 2), dcl_usage(5, 1), dst(6, 1, 0xF), // o1: TEXCOORD1
            op(31, 2), dcl_usage(5, 2), dst(6, 2, 0xF), // o2: TEXCOORD2
            op(31, 2), dcl_usage(10, 0), dst(6, 4, 0xF), // o4: COLOR0
            op(31, 2), dcl_usage(10, 1), dst(6, 5, 0xF), // o5: COLOR1
            // mov o0.xy, v0
            op(1, 2), dst(6, 0, 0x3), src(1, 0, 0xE4),
            // mov o0.w, v1.w
            op(1, 2), dst(6, 0, 0x8), src(1, 1, 0xFF),
            // mov o1.xy, v1.xy (unwritten .zw -> must not classify as full vcolor)
            op(1, 2), dst(6, 1, 0x3), src(1, 1, 0xE4),
            // texldl o2, v1, s0 (texture sample taints TAINT_OTHER)
            op(95, 3), dst(6, 2, 0xF), src(1, 1, 0xE4), src(10, 0, 0xE4),
            // dp3 o4.x, v2, c0 (WorldTangent in COLOR0)
            op(8, 3), dst(6, 4, 0x1), src(1, 2, 0xE4), src(2, 0, 0xE4),
            // dp3 o5.x, v3, c1 (WorldNormal in COLOR1)
            op(8, 3), dst(6, 5, 0x1), src(1, 3, 0xE4), src(2, 1, 0xE4),
            0x0000_FFFF,
        ];
        let sem_packed = infer_adapter_semantics_from_vs(&to_bytes(&packed_words));
        assert_eq!(sem_packed.vcolor_texcoord, None);
        assert_eq!(sem_packed.color0, Sm3Color0Role::WorldTangent);
        assert_eq!(sem_packed.color1, Sm3Color1Role::WorldNormal);

        // Case 2: Pure `mov o3, v1` (even after an earlier overwritten `mov o3, c0`) MUST set
        // `vcolor_texcoord == Some(3)`.
        let pure_words = vec![
            SM3_VS_VERSION,
            op(31, 2), dcl_usage(10, 1), dst(1, 1, 0xF), // v1: COLOR1 (vcolor)
            op(31, 2), dcl_usage(5, 3), dst(6, 3, 0xF), // o3: TEXCOORD3
            // mov o3, c0 (overwritten below)
            op(1, 2), dst(6, 3, 0xF), src(2, 0, 0xE4),
            // mov o3, v1.zyxw (all 4 channels pure TAINT_VCOLOR)
            op(1, 2), dst(6, 3, 0xF), src(1, 1, 0xC6),
            0x0000_FFFF,
        ];
        let sem_pure = infer_adapter_semantics_from_vs(&to_bytes(&pure_words));
        assert_eq!(sem_pure.vcolor_texcoord, Some(3));
    }

    #[test]
    fn a1_3_static_sm3_per_instance_lightmap_scale_and_occluded_sky_sun_guard() {
        // 1. BasePassTextureLm with LightMapScale[0..2] + AmbientColorAndSkyFactor wraps cleanly
        //    for per-instance LightMapScale and per-instance ShadowMode::Occluded sky suppression.
        let mut bp = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        bp.const_buffer_len = 18;
        bp.const_slots_used = vec![8, 9, 17];
        bp.param_map = vec![
            Sm3ParamBinding {
                name: "LightMapScale".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 8,
                num_registers: 2,
            },
            Sm3ParamBinding {
                name: "AmbientColorAndSkyFactor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 17,
                num_registers: 1,
            },
        ];
        bp.wgsl = "\
struct Sm3Constants { c: array<vec4<f32>, 18>, }\n\
@group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;\n\
struct FsIn {\n\
    @location(0) v0: vec4<f32>,\n\
}\n\
struct FsOut {\n\
    @location(0) oC0: vec4<f32>,\n\
}\n\
@fragment\n\
fn fs_main(inp: FsIn) -> FsOut {\n\
    let lm = sm3_c.c[8u] + sm3_c.c[9u];\n\
    let sky = (sm3_c.c[17u]).wwww;\n\
    var oC0: vec4<f32> = lm + sky + inp.v0;\n\
    var res: FsOut;\n\
    res.oC0 = oC0;\n\
    return res;\n\
}\n"
        .to_string();
        bp.inputs = vec![crate::sm3_wgsl::Sm3InputSemantic {
            semantic: Sm3Semantic::TexCoord,
            usage_index: 0,
            reg: 0,
            write_mask: 0xF,
            wgsl_location: Some(0),
        }];

        let (ps_wgsl, extras) = wrap_static_sm3_ps_wgsl(&bp, Sm3AdapterMode::BasePassTextureLm);
        assert_eq!(extras.lm_scale_0_loc, Some(1));
        assert_eq!(extras.lm_scale_1_loc, Some(2));
        assert_eq!(extras.occ_vis_loc, Some(3));
        assert!(ps_wgsl.contains("@location(1) _ow_lms0: vec4<f32>"));
        assert!(ps_wgsl.contains("@location(2) _ow_lms1: vec4<f32>"));
        assert!(ps_wgsl.contains("@location(3) _ow_occ_vis: f32"));
        assert!(ps_wgsl.contains("select(sm3_c.c[8u], inp._ow_lms0, inp._ow_lms0.w > 0.5)"));
        assert!(ps_wgsl.contains("select(sm3_c.c[9u], inp._ow_lms1, inp._ow_lms1.w > 0.5)"));
        assert!(ps_wgsl.contains("sm3_c.c[17u].w * clamp(inp._ow_occ_vis, 0.0, 1.0)"));

        let vs_wgsl = generate_adapter_vs_wgsl_with_extras(
            &bp,
            Sm3AdapterMode::BasePassTextureLm,
            false,
            Sm3AdapterSemantics::default(),
            extras,
        );
        assert!(vs_wgsl.contains("@location(1) o_lms0: vec4<f32>"));
        assert!(vs_wgsl.contains("@location(2) o_lms1: vec4<f32>"));
        assert!(vs_wgsl.contains("@location(3) o_occ_vis: f32"));
        assert!(vs_wgsl.contains("let inst_sun_occluded = v.l3.w > 2.5 && v.l3.w < 3.5;"));

        // 2. AdditiveSunLight wraps `res.oC0 = oC0;` with per-instance `!sun_occluded`.
        let (sun_ps_wgsl, sun_extras) =
            wrap_static_sm3_ps_wgsl(&bp, Sm3AdapterMode::AdditiveSunLight);
        assert_eq!(sun_extras.lm_scale_0_loc, None);
        assert_eq!(sun_extras.lm_scale_1_loc, None);
        assert_eq!(sun_extras.occ_vis_loc, Some(1));
        assert!(sun_ps_wgsl.contains("oC0.rgb * clamp(inp._ow_occ_vis, 0.0, 1.0)"));

        // 3. Validate both wrapped WGSL modules cleanly on GPU.
        let (device, _queue) = create_headless_device();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("a1_3_wrapped_vs"),
            source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
        });
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("a1_3_wrapped_ps"),
            source: wgpu::ShaderSource::Wgsl(ps_wgsl.into()),
        });
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("a1_3_wrapped_sun_ps"),
            source: wgpu::ShaderSource::Wgsl(sun_ps_wgsl.into()),
        });
        assert!(
            block_on(scope.pop()).is_none(),
            "wrapped static SM3 VS/PS shaders must pass wgpu Naga validation"
        );
    }

    #[test]
    fn translated_world_pos_and_vertex_lm_alpha_dom_contract() {
        // 1. BasePass declaring `CameraWorldPos` packs `TranslatedWorldPosition` (`world - cam`)
        //    into `TexCoord4.xyz` and `clip.w` into `.w` across static, terrain, and skinned VS.
        let mut bp_world_pos = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        bp_world_pos.inputs = vec![
            crate::sm3_wgsl::Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 4,
                reg: 0,
                write_mask: 0xF,
                wgsl_location: Some(0),
            },
            crate::sm3_wgsl::Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 2,
                reg: 1,
                write_mask: 0xF,
                wgsl_location: Some(1),
            },
        ];
        bp_world_pos.param_map = vec![Sm3ParamBinding {
            name: "CameraWorldPos".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 10,
            num_registers: 1,
        }];

        let static_vs = generate_adapter_vs_wgsl(
            &bp_world_pos,
            Sm3AdapterMode::BasePassVertexLm,
            false,
        );
        assert!(static_vs.contains(
            "out.o0 = vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w);"
        ));
        assert!(static_vs.contains(
            "let vlm_dom_alpha = clamp(vlm1_luma / max(vlm0_luma + vlm1_luma, 1e-6), 0.0, 1.0);"
        ));
        assert!(static_vs.contains("out.o1 = vec4<f32>(vlm_sum.x, vlm_sum.y, vlm_sum.z, vlm_dom_alpha);"));

        let terrain_vs = generate_terrain_adapter_vs_wgsl(
            &bp_world_pos,
            Sm3AdapterMode::BasePassTextureLm,
            None,
        );
        assert!(terrain_vs.contains(
            "out.o0 = vec4<f32>(world.x - t_globals.camera_pos_layer.x, world.y - t_globals.camera_pos_layer.y, world.z - t_globals.camera_pos_layer.z, clip.w);"
        ));

        let skinned_vs =
            generate_skinned_adapter_vs_wgsl(&bp_world_pos, Sm3AdapterMode::BasePassNoLm);
        assert!(skinned_vs.contains(
            "out.o0 = vec4<f32>(world.x - globals.camera_pos.x, world.y - globals.camera_pos.y, world.z - globals.camera_pos.z, clip.w);"
        ));

        // 2. Without `CameraWorldPos`, BasePass `TexCoord4` stays clip-space `ScreenPosition`.
        bp_world_pos.param_map.clear();
        let static_clip_vs = generate_adapter_vs_wgsl(
            &bp_world_pos,
            Sm3AdapterMode::BasePassTextureLm,
            false,
        );
        assert!(static_clip_vs.contains("out.o0 = clip;"));

        // 3. `ViewProjectionMatrix` in `pack_sm3_constants` encodes `TranslatedViewProjectionMatrix`
        //    so `tvp * vec4(world - cam, 1.0) == vp * vec4(world, 1.0)`.
        let vp = Mat4 {
            cols: [
                [1.5, 0.25, 0.0, 0.0],
                [-0.5, 2.0, 0.1, 0.0],
                [0.0, -0.3, 1.0, 1.0],
                [10.0, -20.0, 5.0, 12.0],
            ],
        };
        let cam = [100.0f32, -40.0, 25.0];
        let world = [142.0f32, 18.0, 77.0];
        let mut sun_ps = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        sun_ps.const_buffer_len = 4;
        sun_ps.const_slots_used = vec![0, 1, 2, 3];
        sun_ps.param_map = vec![Sm3ParamBinding {
            name: "ViewProjectionMatrix".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 0,
            num_registers: 4,
        }];
        let mut frame = Sm3FrameUniforms {
            view_proj: vp,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: cam,
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [1.0; 3],
            sky_upper: [0.2; 3],
            sky_lower: [0.1; 3],
            raw_sky_upper: [0.2; 3],
            raw_sky_lower: [0.1; 3],
            lightmap_tint: [1.0; 3],
            tod_specular_tint: [1.0; 3],
            sdf_shadow_params: [-0.45, 10.0, 2.0],
            rim_color: [0.0; 3],
            exposure: 1.0,
            time_sec: 0.0,
            receive_dynamic_shadows: false,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
        };
        let mut buf = vec![0u8; 4 * 16];
        pack_sm3_constants(
            &sun_ps,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            &frame,
            &Sm3BatchUniforms::default(),
            &mut buf,
        );
        let mut tvp = Mat4::IDENTITY;
        for c in 0..4 {
            for r in 0..4 {
                let off = (c * 4 + r) * 4;
                tvp.cols[c][r] = f32::from_le_bytes([
                    buf[off],
                    buf[off + 1],
                    buf[off + 2],
                    buf[off + 3],
                ]);
            }
        }
        let mul_v4 = |m: Mat4, p: [f32; 4]| -> [f32; 4] {
            let mut out = [0.0f32; 4];
            for r in 0..4 {
                out[r] = m.cols[0][r] * p[0]
                    + m.cols[1][r] * p[1]
                    + m.cols[2][r] * p[2]
                    + m.cols[3][r] * p[3];
            }
            out
        };
        let expected = mul_v4(vp, [world[0], world[1], world[2], 1.0]);
        let translated = mul_v4(
            tvp,
            [world[0] - cam[0], world[1] - cam[1], world[2] - cam[2], 1.0],
        );
        for k in 0..4 {
            assert!(
                (expected[k] - translated[k]).abs() < 1e-3,
                "TranslatedViewProjectionMatrix lane {k}: expected {}, got {}",
                expected[k],
                translated[k]
            );
        }
        // Non-finite camera_pos falls back safely to untranslated `view_proj`.
        frame.camera_pos = [f32::NAN, 0.0, 0.0];
        let fallback_tvp = translated_view_proj(vp, frame.camera_pos);
        assert_eq!(fallback_tvp.cols, vp.cols);
    }

    #[test]
    fn time_of_day_light_color_packs_sun_rgb_and_peak_brightness_and_compiled_plan_matches_pack() {
        // 1. Glacial_P ref_01 sunlit dominant light: rgb * w / 3.0 == sun_color / 3.0.
        let glacial_tod = pack_time_of_day_light_color([3.0, 2.95, 2.92]);
        assert!((glacial_tod[3] - 3.0).abs() < 1e-5);
        assert!((glacial_tod[0] * glacial_tod[3] / 3.0 - 1.0).abs() < 1e-5);
        assert!((glacial_tod[1] * glacial_tod[3] / 3.0 - 2.95 / 3.0).abs() < 1e-5);
        assert!((glacial_tod[2] * glacial_tod[3] / 3.0 - 2.92 / 3.0).abs() < 1e-5);

        // Dim dusk/night scales down proportionally; zero/non-finite sanitizes to [0; 4].
        let dusk = pack_time_of_day_light_color([0.15, 0.25, 0.50]);
        assert!((dusk[3] - 0.50).abs() < 1e-5);
        assert!((dusk[0] * dusk[3] - 0.15).abs() < 1e-5);
        assert_eq!(pack_time_of_day_light_color([0.0, 0.0, 0.0]), [0.0; 4]);
        assert_eq!(pack_time_of_day_light_color([f32::NAN, -1.0, 0.0]), [0.0; 4]);

        // 2. CompiledSm3ParamPlan matches pack_sm3_constants byte-for-byte across static + dynamic slots.
        let mut compiled = compile_sm3_to_wgsl(&build_synthetic_ps_bytecode()).unwrap();
        compiled.const_buffer_len = 8;
        compiled.const_slots_used = (0..8).collect();
        compiled.bool_regs_used = vec![0];
        compiled.param_map = vec![
            Sm3ParamBinding {
                name: "UniformPixelVector_0".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 0,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "UniformPixelScalars_0".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 1,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "TimeOfDayLightColor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 2,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "CameraWorldPos".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 3,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "DiffuseOverrideParameter".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 4,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "Time".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 5,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "UpperSkyColor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 6,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "bReceiveDynamicShadows".into(),
                reg_set: Sm3ParamRegSet::Bool,
                base_index: 0,
                num_registers: 1,
            },
        ];
        let exprs = Sm3UniformExpressionSet {
            pixel_vectors: vec![Sm3UniformExpr::VectorParameter {
                name: "p_Color".into(),
                default: [0.2, 0.4, 0.6, 1.0],
            }],
            pixel_scalars: vec![Sm3UniformExpr::Time],
            ..Default::default()
        };
        let mat = Sm3MaterialData {
            vectors: vec![("p_Color".into(), [0.7, 0.8, 0.9, 1.0])],
            ..Default::default()
        };
        let batch = Sm3BatchUniforms::default();
        let frame = Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: crate::camera::NEAR,
            camera_pos: [12.0, -34.0, 56.0],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [3.0, 2.95, 2.92],
            sky_upper: [0.13, 0.30, 0.67],
            sky_lower: [0.05, 0.08, 0.14],
            raw_sky_upper: [0.13, 0.30, 0.67],
            raw_sky_lower: [0.05, 0.08, 0.14],
            lightmap_tint: [0.106, 0.234, 0.526],
            tod_specular_tint: [1.0, 1.0, 1.0],
            sdf_shadow_params: [-0.45, 10.0, 2.0],
            rim_color: [0.0; 3],
            exposure: 1.0,
            time_sec: 4.25,
            receive_dynamic_shadows: true,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
            enable_aurora_override: None,
            sky_horizon_color_multiplier_override: None,
        };
        let (_, _, _, total_bytes) = sm3_constants_layout(&compiled).unwrap();
        let mut ref_buf = vec![0u8; total_bytes];
        pack_sm3_constants(&compiled, &exprs, &mat, &frame, &batch, &mut ref_buf);

        let plan = CompiledSm3ParamPlan::compile(&compiled, &exprs, &mat, &batch);
        assert_eq!(plan.dynamic_flags, SM3_DYN_ALL);
        let mut plan_buf = vec![0u8; total_bytes];
        plan.write_static(&mut plan_buf);
        plan.pack_dynamic(&exprs, &mat, &frame, &batch, &mut plan_buf);
        assert_eq!(
            plan_buf, ref_buf,
            "CompiledSm3ParamPlan must match pack_sm3_constants byte-for-byte"
        );
    }

    #[test]
    fn terrain_draw_mesh_masked_always_runs_layer0_replace_basepass() {
        // Layer 0 uses BlendState::REPLACE to overwrite the pre-drawn sky dome in SceneColor;
        // even when a chunk has zero weight on slot 0 (e.g. pure layer-1 snow: mask = 0b0010),
        // layer 0 BasePass MUST still run so additive layers 1..3 do not add on top of sky.
        assert!(terrain_layer_draws_chunk_basepass(0, 0b0010, 0b0001));
        assert!(terrain_layer_draws_chunk_basepass(0, 0b0100, 0b0001));
        assert!(terrain_layer_draws_chunk_basepass(0, 0b0000, 0b0001));
        assert!(terrain_layer_draws_chunk_basepass(0, 0b0001, 0b0001));

        // Additive layers (layer_idx > 0) skip chunks where their layer bit is absent.
        assert!(!terrain_layer_draws_chunk_basepass(1, 0b0001, 0b0010));
        assert!(terrain_layer_draws_chunk_basepass(1, 0b0010, 0b0010));
        assert!(!terrain_layer_draws_chunk_basepass(2, 0b0011, 0b0100));
        assert!(terrain_layer_draws_chunk_basepass(2, 0b0100, 0b0100));
    }
}
