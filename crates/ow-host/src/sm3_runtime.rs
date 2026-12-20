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

use crate::draw::{LightMode, MaterialSlot, ShadowMode, Sm3MaterialData, VERTEX_BYTES};
use crate::executor::block_on;
use crate::frame::Mat4;
use crate::postprocess::SCENE_HDR_FORMAT;
use crate::sm3_wgsl::{
    CompiledSm3Shader, MAX_CONST_ARRAY_LEN, MaterialShaderMapEntry, MaterialShaderRef,
    RefShaderCacheIndex, Sm3DiskCache, Sm3ParamRegSet, Sm3SamplerDim, Sm3Semantic, Sm3Stage,
    Sm3UniformExpr, Sm3UniformExpressionSet, Sm3UniformParamLookup, sm3_bytecode_cache_key,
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

/// Summary statistics emitted when `Sm3RuntimeScene` binds a loaded map's materials.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sm3BindStats {
    pub bound_materials: usize,
    pub total_materials: usize,
    pub bound_batches: usize,
    pub total_batches: usize,
    pub additive_sun_batches: usize,
    pub unique_pipelines: usize,
    pub disk_cached_shaders: usize,
    pub fresh_compiled_shaders: usize,
    pub fallback_materials: usize,
    pub elapsed_ms: u64,
}

impl Sm3BindStats {
    /// Formats the standardized map-load binding summary line.
    pub fn log_line(&self) -> String {
        format!(
            "sm3 runtime: bound {}/{} materials ({} unique pipelines, cached={}, fallback={}) in {} ms",
            self.bound_materials,
            self.total_materials,
            self.unique_pipelines,
            self.disk_cached_shaders,
            self.fallback_materials,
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

/// Selects the matching `FLocalVertexFactory` `TBasePassPixelShader` reference for `policy`
/// inside `shader_map`, returning `(shader_ref, effective_policy)` (`UNVERIFIED`).
pub fn select_basepass_ps_ref(
    shader_map: &MaterialShaderMapEntry,
    policy: Sm3LightPolicy,
) -> Option<(&MaterialShaderRef, Sm3LightPolicy)> {
    let mesh = shader_map
        .mesh_shader_maps
        .iter()
        .find(|m| m.vertex_factory_type == "FLocalVertexFactory")?;
    let find_type = |name: &str| mesh.shaders.iter().find(|s| s.shader_type == name);

    match policy {
        Sm3LightPolicy::DirectionalTextureLm => find_type(
            "TBasePassPixelShaderFDirectionalLightMapTexturePolicySkyLight",
        )
        .map(|s| (s, Sm3LightPolicy::DirectionalTextureLm))
        .or_else(|| {
            find_type("TBasePassPixelShaderFSimpleLightMapTexturePolicySkyLight")
                .map(|s| (s, Sm3LightPolicy::DirectionalTextureLm))
        })
        .or_else(|| {
            find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
                .map(|s| (s, Sm3LightPolicy::NoLightMap))
        }),
        Sm3LightPolicy::DirectionalVertexLm => find_type(
            "TBasePassPixelShaderFDirectionalVertexLightMapPolicySkyLight",
        )
        .map(|s| (s, Sm3LightPolicy::DirectionalVertexLm))
        .or_else(|| {
            find_type("TBasePassPixelShaderFSimpleVertexLightMapPolicySkyLight")
                .map(|s| (s, Sm3LightPolicy::DirectionalVertexLm))
        })
        .or_else(|| {
            find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
                .map(|s| (s, Sm3LightPolicy::NoLightMap))
        }),
        Sm3LightPolicy::DirectionalLit => find_type(
            "TBasePassPixelShaderFDirectionalLightLightMapPolicySkyLight",
        )
        .map(|s| (s, Sm3LightPolicy::DirectionalLit))
        .or_else(|| {
            find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
                .map(|s| (s, Sm3LightPolicy::NoLightMap))
        }),
        Sm3LightPolicy::NoLightMap => find_type("TBasePassPixelShaderFNoLightMapPolicySkyLight")
            .map(|s| (s, Sm3LightPolicy::NoLightMap)),
    }
}

/// Selects the matching `FLocalVertexFactory` additive dominant-directional sun
/// `TLightPixelShader` for a lightmapped batch's [`ShadowMode`] (`UNVERIFIED`).
pub fn select_additive_sun_ps_ref(
    shader_map: &MaterialShaderMapEntry,
    shadow_mode: ShadowMode,
    shadow_tex_ok: bool,
) -> Option<&MaterialShaderRef> {
    if shadow_mode == ShadowMode::Occluded {
        return None;
    }
    let mesh = shader_map
        .mesh_shader_maps
        .iter()
        .find(|m| m.vertex_factory_type == "FLocalVertexFactory")?;
    let find_type = |name: &str| mesh.shaders.iter().find(|s| s.shader_type == name);

    match shadow_mode {
        ShadowMode::DistanceField if shadow_tex_ok => find_type(
            "TLightPixelShaderFDirectionalLightPolicyFSignedDistanceFieldShadowTexturePolicy",
        )
        .or_else(|| {
            find_type("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy")
        }),
        ShadowMode::Factor if shadow_tex_ok => {
            find_type("TLightPixelShaderFDirectionalLightPolicyFShadowTexturePolicy").or_else(|| {
                find_type("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy")
            })
        }
        ShadowMode::Vertex => {
            find_type("TLightPixelShaderFDirectionalLightPolicyFShadowVertexBufferPolicy").or_else(
                || find_type("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy"),
            )
        }
        _ => find_type("TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy"),
    }
}

/// Returns whether a compiled fragment shader is compatible with `SceneRenderer`'s single-target
/// HDR pass (`SCENE_HDR_FORMAT` at `@location(0)`, no `oDepth`, no unbound `SceneColorTexture`).
pub fn is_runtime_compatible_ps(compiled: &CompiledSm3Shader) -> bool {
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
    let uses_scene_color = compiled.param_map.iter().any(|p| {
        p.reg_set == Sm3ParamRegSet::Sampler
            && (p.name.eq_ignore_ascii_case("SceneColorTexture")
                || p.name.eq_ignore_ascii_case("SceneDepthTexture"))
    });
    !uses_scene_color
}

// ============================================================================
// Standardized Instanced Vertex Adapter WGSL Generator (`UNVERIFIED`)
// ============================================================================

/// Generates a compact, Naga-valid WGSL vertex shader adapter matching OpenWillow's instanced
/// `Vertex` + `Instance` + `VertexLight` GPU vertex buffers (`@location(0..15)`) and `@group(2)`
/// `Globals` uniform layout, emitting the EXACT `@location(k)` inter-stage varyings expected by
/// `compiled_ps` (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn generate_adapter_vs_wgsl(
    compiled_ps: &CompiledSm3Shader,
    mode: Sm3AdapterMode,
    is_borealis: bool,
) -> String {
    let mut loc_semantics: BTreeMap<u32, (Sm3Semantic, u8)> = BTreeMap::new();
    let mut has_color0 = false;
    let mut has_color1 = false;
    for inp in &compiled_ps.inputs {
        if inp.semantic == Sm3Semantic::Color && inp.usage_index == 0 {
            has_color0 = true;
        }
        if inp.semantic == Sm3Semantic::Color && inp.usage_index == 1 {
            has_color1 = true;
        }
        if let Some(loc) = inp.wgsl_location {
            loc_semantics
                .entry(loc)
                .or_insert((inp.semantic, inp.usage_index));
        }
    }
    let color0_is_tangent = has_color0 && has_color1;

    let mut out = String::with_capacity(2048);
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
         \x20   @location(2) uv: vec2<f32>,\n\
         \x20   @location(3) m0: vec4<f32>,\n\
         \x20   @location(4) m1: vec4<f32>,\n\
         \x20   @location(5) m2: vec4<f32>,\n\
         \x20   @location(6) m3: vec4<f32>,\n\
         \x20   @location(7) n0: vec4<f32>,\n\
         \x20   @location(8) n1: vec4<f32>,\n\
         \x20   @location(9) n2: vec4<f32>,\n\
         \x20   @location(10) light_uv: vec2<f32>,\n\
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
         \x20   let wn = select(vec3<f32>(0.0, 0.0, 1.0), raw_n / max(n_len, 1e-6), n_len > 1e-6);\n\
         \x20   let ref_up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(wn.z) > 0.99);\n\
         \x20   let wt = normalize(cross(ref_up, wn));\n\
         \x20   let wb = cross(wn, wt);\n\
         \x20   let to_cam = globals.camera_pos.xyz - world.xyz;\n\
         \x20   let ts_cam = vec3<f32>(dot(wt, to_cam), dot(wb, to_cam), dot(wn, to_cam));\n\
         \x20   let ts_up = vec3<f32>(wt.z, wb.z, wn.z);\n\
         \x20   let sun_len = length(globals.sun_dir.xyz);\n\
         \x20   let sun_u = select(vec3<f32>(0.0, 0.0, 1.0), globals.sun_dir.xyz / max(sun_len, 1e-6), sun_len > 1e-6);\n\
         \x20   let ts_sun = vec3<f32>(dot(wt, sun_u), dot(wb, sun_u), dot(wn, sun_u));\n\
         \x20   let raw_s0 = unpack4x8unorm(v.samples.x).zyx;\n\
         \x20   let raw_s1 = unpack4x8unorm(v.samples.y).zyx;\n\
         \x20   let lin_s0 = select(vec3<f32>(0.0), pow(max(raw_s0, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s0 > vec3<f32>(0.0));\n\
         \x20   let lin_s1 = select(vec3<f32>(0.0), pow(max(raw_s1, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s1 > vec3<f32>(0.0));\n\
         \x20   let vlm0 = lin_s0 * v.l2.xyz;\n\
         \x20   let vlm1 = lin_s1 * v.l3.xyz;\n\
         \x20   let vlm_dom_luma = dot(vlm1, vec3<f32>(0.30, 0.59, 0.11));\n\
         \x20   let vlm_sum = vlm0 + vlm1;\n\
         \x20   let raw_vc = unpack4x8unorm(v.samples.z).zyxw;\n\
         \x20   let has_vc = (v.samples.w & 1u) != 0u;\n\
         \x20   let vcolor = select(vec4<f32>(1.0, 1.0, 1.0, 1.0), raw_vc, has_vc);\n\
         \x20   let has_s1d = ((v.samples.w >> 1u) & 1u) != 0u;\n\
         \x20   let shadow_1d = select(1.0, f32(v.samples.w >> 16u) * (1.0 / 65535.0), has_s1d);\n\
         \x20   let lm_uv = v.light_uv * v.l0.xy + v.l0.zw;\n\
         \x20   let sh_uv = v.light_uv * v.l1.xy + v.l1.zw;\n\
         \x20   var out: AdapterVertexOut;\n\
         \x20   out.clip = clip;\n",
    );

    for (&loc, &(sem, idx)) in &loc_semantics {
        let expr: &str = match (sem, idx, mode) {
            (Sm3Semantic::Color, 0, _) if color0_is_tangent => "vec4<f32>(wt, 0.0)",
            (Sm3Semantic::Color, 0, _) => "vcolor",
            (Sm3Semantic::Color, 1, _) => "vec4<f32>(wn, 1.0)",
            (Sm3Semantic::TexCoord, 0, _) => "vec4<f32>(v.uv.x, v.uv.y, v.light_uv.x, v.light_uv.y)",
            (Sm3Semantic::TexCoord, 1, _) => "vec4<f32>(v.uv.x, v.uv.y, v.light_uv.x, v.light_uv.y)",
            (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::BasePassTextureLm) => {
                "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)"
            }
            (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::BasePassVertexLm) => {
                "vec4<f32>(vlm_sum.x, vlm_sum.y, vlm_sum.z, vlm_dom_luma)"
            }
            (Sm3Semantic::TexCoord, 2, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)"
            }
            (Sm3Semantic::TexCoord, 2, _) => "vec4<f32>(lm_uv.x, lm_uv.y, sh_uv.x, sh_uv.y)",
            (Sm3Semantic::TexCoord, 3, _) => "vec4<f32>(ts_cam.x, ts_cam.y, ts_cam.z, 1.0)",
            (Sm3Semantic::TexCoord, 4, Sm3AdapterMode::AdditiveSunLight) => {
                "vec4<f32>(ts_sun.x, ts_sun.y, ts_sun.z, 1.0)"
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
                "vec4<f32>(world.x, world.y, world.z, clip.w)"
            }
            (Sm3Semantic::TexCoord, 7, _) => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
            _ => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
        };
        let _ = writeln!(out, "    out.o{loc} = {expr};");
    }
    out.push_str("    return out;\n}\n");
    out
}

// ============================================================================
// Constant Buffer Layout & Packing (`FUniformExpressionSet` + Engine `CTAB`)
// ============================================================================

/// Per-frame scene lighting & camera inputs passed into [`pack_sm3_constants`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy)]
pub struct Sm3FrameUniforms {
    pub view_proj: Mat4,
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
}

/// Per-draw lighting/batch overrides passed into [`pack_sm3_constants`].
#[derive(Debug, Clone, Copy)]
pub struct Sm3BatchUniforms {
    pub lightmap_scale_0: [f32; 3],
    pub lightmap_scale_1: [f32; 3],
    pub object_center_radius: [f32; 4],
    pub use_raw_sky: bool,
    pub is_sky: bool,
    pub two_sided_sign: f32,
}

impl Default for Sm3BatchUniforms {
    fn default() -> Self {
        Self {
            lightmap_scale_0: [1.0, 1.0, 1.0],
            lightmap_scale_1: [1.0, 1.0, 1.0],
            object_center_radius: [0.0, 0.0, 0.0, 100.0],
            use_raw_sky: false,
            is_sky: false,
            two_sided_sign: 1.0,
        }
    }
}

struct MaterialParamLookup<'a> {
    data: &'a Sm3MaterialData,
    frame: &'a Sm3FrameUniforms,
    is_sky: bool,
}

impl Sm3UniformParamLookup for MaterialParamLookup<'_> {
    fn scalar_param(&self, name: &str) -> Option<f32> {
        if self.is_sky {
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
            if name.eq_ignore_ascii_case("sky_brightness")
                && let Some(v) = self.frame.sky_brightness_override
            {
                return Some(v);
            }
            if name.eq_ignore_ascii_case("p_CouldBrightness")
                && let Some(v) = self.frame.cloud_brightness_override
            {
                return Some(v);
            }
            if name.eq_ignore_ascii_case("cloud_cap_opacity")
                && let Some(v) = self.frame.cloud_cap_opacity_override
            {
                return Some(v);
            }
            if name.eq_ignore_ascii_case("Sun_spot_brightness")
                && let Some(v) = self.frame.sun_spot_brightness_override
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
        if let Some((_, v)) = self
            .data
            .vectors
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            return Some(*v);
        }
        if self.is_sky && name.eq_ignore_ascii_case("Horizion_track_color_multiplier") {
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
    if name.len() <= prefix.len() {
        return None;
    }
    if !name[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return None;
    }
    name[prefix.len()..].parse::<usize>().ok()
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
    };
    let c_len = if has_c {
        compiled.const_buffer_len as usize
    } else {
        0
    };
    let mut c_regs: Vec<[f32; 4]> = vec![[0.0; 4]; c_len];
    let mut b_regs: [u32; 16] = [0; 16];

    let set_c = |regs: &mut [[f32; 4]], idx: usize, val: [f32; 4]| {
        if let Some(slot) = regs.get_mut(idx) {
            *slot = [
                if val[0].is_finite() { val[0] } else { 0.0 },
                if val[1].is_finite() { val[1] } else { 0.0 },
                if val[2].is_finite() { val[2] } else { 0.0 },
                if val[3].is_finite() { val[3] } else { 0.0 },
            ];
        }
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

    for param in &compiled.param_map {
        let base = usize::from(param.base_index);
        let count = usize::from(param.num_registers).max(1);
        match param.reg_set {
            Sm3ParamRegSet::Float4 => {
                if let Some(vec_idx) = parse_indexed_suffix(&param.name, "UniformPixelVector_") {
                    let val = exprs
                        .pixel_vectors
                        .get(vec_idx)
                        .map(|e| e.eval_vec4(&lookup, frame.time_sec, frame.time_sec))
                        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                    set_c(&mut c_regs, base, val);
                } else if let Some(sc_group) =
                    parse_indexed_suffix(&param.name, "UniformPixelScalars_")
                {
                    let mut packed = [0.0f32; 4];
                    for lane in 0..4 {
                        if let Some(e) = exprs.pixel_scalars.get(sc_group * 4 + lane) {
                            packed[lane] = e.eval_scalar(&lookup, frame.time_sec, frame.time_sec);
                        }
                    }
                    set_c(&mut c_regs, base, packed);
                } else if param.name.eq_ignore_ascii_case("DiffuseOverrideParameter")
                    || param.name.eq_ignore_ascii_case("SpecularOverrideParameter")
                {
                    set_c(&mut c_regs, base, [0.0, 0.0, 0.0, 1.0]);
                } else if param.name.eq_ignore_ascii_case("UpperSkyColor") {
                    set_c(
                        &mut c_regs,
                        base,
                        [sky_u[0] * exp, sky_u[1] * exp, sky_u[2] * exp, 0.0],
                    );
                } else if param.name.eq_ignore_ascii_case("LowerSkyColor") {
                    set_c(
                        &mut c_regs,
                        base,
                        [sky_l[0] * exp, sky_l[1] * exp, sky_l[2] * exp, 0.0],
                    );
                } else if param.name.eq_ignore_ascii_case("AmbientColorAndSkyFactor") {
                    set_c(&mut c_regs, base, [0.0, 0.0, 0.0, 1.0]);
                } else if param.name.eq_ignore_ascii_case("GBXDominantLightmapDiffuseColor") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.lightmap_tint[0],
                            frame.lightmap_tint[1],
                            frame.lightmap_tint[2],
                            1.0,
                        ],
                    );
                } else if param
                    .name
                    .eq_ignore_ascii_case("GBXDominantLightmapSpecularColor")
                {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.tod_specular_tint[0],
                            frame.tod_specular_tint[1],
                            frame.tod_specular_tint[2],
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("LightMapScale") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            batch.lightmap_scale_0[0] * exp,
                            batch.lightmap_scale_0[1] * exp,
                            batch.lightmap_scale_0[2] * exp,
                            1.0,
                        ],
                    );
                    if count >= 2 {
                        set_c(
                            &mut c_regs,
                            base + 1,
                            [
                                batch.lightmap_scale_1[0] * exp,
                                batch.lightmap_scale_1[1] * exp,
                                batch.lightmap_scale_1[2] * exp,
                                1.0,
                            ],
                        );
                    }
                } else if param.name.eq_ignore_ascii_case("LightColorAndFalloffExponent") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.sun_color[0] * exp,
                            frame.sun_color[1] * exp,
                            frame.sun_color[2] * exp,
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("TimeOfDayLightColor") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.lightmap_tint[0],
                            frame.lightmap_tint[1],
                            frame.lightmap_tint[2],
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("DistanceFieldParameters") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.sdf_shadow_params[0],
                            frame.sdf_shadow_params[1],
                            frame.sdf_shadow_params[2],
                            0.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("DistanceFadeParameters") {
                    set_c(&mut c_regs, base, [0.0, 0.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("CameraWorldPos") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.camera_pos[0],
                            frame.camera_pos[1],
                            frame.camera_pos[2],
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("ObjectWorldPositionAndRadius") {
                    set_c(&mut c_regs, base, batch.object_center_radius);
                } else if param.name.eq_ignore_ascii_case("ScreenPositionScaleBias") {
                    set_c(&mut c_regs, base, [0.5, -0.5, 0.5, 0.5]);
                } else if param.name.eq_ignore_ascii_case("EncodeFloatWScaleBias") {
                    // Encode constant positive depth 8192 uu -> oC0.w = +1.0 so SceneColor alpha stays opaque.
                    set_c(&mut c_regs, base, [0.0, 8192.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("NvStereoEnabled") {
                    set_c(&mut c_regs, base, [0.0, 0.0, 0.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("TwoSidedSign") {
                    set_c(&mut c_regs, base, [batch.two_sided_sign; 4]);
                } else if param.name.eq_ignore_ascii_case("DecalNearFarPlaneDistance") {
                    set_c(&mut c_regs, base, [1.0, 1.0, 1.0, 1.0]);
                } else if param.name.eq_ignore_ascii_case("WorldIncidentLighting") {
                    set_c(
                        &mut c_regs,
                        base,
                        [
                            frame.sun_dir[0],
                            frame.sun_dir[1],
                            frame.sun_dir[2],
                            1.0,
                        ],
                    );
                } else if param.name.eq_ignore_ascii_case("ViewProjectionMatrix") {
                    for col in 0..count.min(4) {
                        set_c(&mut c_regs, base + col, frame.view_proj.cols[col]);
                    }
                } else if param.name.eq_ignore_ascii_case("MinZ_MaxZRatio") {
                    set_c(&mut c_regs, base, [0.0, 1.0, 1.0, 0.0]);
                } else if param.name.eq_ignore_ascii_case("Time") {
                    set_c(&mut c_regs, base, [frame.time_sec; 4]);
                }
            }
            Sm3ParamRegSet::Bool => {
                if base < b_regs.len() {
                    b_regs[base] = if param.name.eq_ignore_ascii_case("bReceiveDynamicShadows")
                        && frame.receive_dynamic_shadows
                    {
                        1
                    } else {
                        0
                    };
                }
            }
            Sm3ParamRegSet::Int4 | Sm3ParamRegSet::Sampler => {}
        }
    }

    let mut cursor = 0usize;
    if has_c {
        for reg in &c_regs {
            for f in reg {
                out[cursor..cursor + 4].copy_from_slice(&f.to_le_bytes());
                cursor += 4;
            }
        }
    }
    if has_i {
        cursor += 16 * 16;
    }
    if has_b {
        for &bv in &b_regs {
            out[cursor..cursor + 4].copy_from_slice(&bv.to_le_bytes());
            cursor += 4;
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
    MaterialTex2D {
        path: String,
        srgb: bool,
        clamped: bool,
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
        if decl.dim == Sm3SamplerDim::TexCube {
            out.push((decl.slot, decl.dim, Sm3SamplerSource::FallbackCube));
            continue;
        }
        if decl.dim == Sm3SamplerDim::Tex3D {
            out.push((decl.slot, decl.dim, Sm3SamplerSource::Fallback3D));
            continue;
        }
        let ctab = compiled.param_map.iter().find(|p| {
            p.reg_set == Sm3ParamRegSet::Sampler
                && decl.slot >= p.base_index
                && decl.slot < p.base_index.saturating_add(p.num_registers.max(1))
        });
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
            Some(p) if p.name.eq_ignore_ascii_case("NvStereoFixTexture") => {
                Sm3SamplerSource::FallbackWhiteLinear
            }
            Some(p) => {
                if let Some(tex_idx) = parse_indexed_suffix(&p.name, "PixelUE_Texture2D_") {
                    resolve_uniform_tex2d_source(
                        exprs.textures_2d.get(tex_idx),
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

fn resolve_uniform_tex2d_source(
    expr: Option<&Sm3UniformExpr>,
    mat: &Sm3MaterialData,
    slot_fallback_diffuse: Option<&str>,
) -> Sm3SamplerSource {
    let (param_name, tex_path): (Option<&str>, Option<&str>) = match expr {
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
            (Some(name.as_str()), by_name.or(by_idx))
        }
        Some(Sm3UniformExpr::Texture { texture_index })
        | Some(Sm3UniformExpr::FlipBookTextureParameter { texture_index }) => {
            let by_idx = usize::try_from(*texture_index)
                .ok()
                .and_then(|i| mat.cooked_textures.get(i))
                .and_then(Option::as_deref);
            (None, by_idx)
        }
        _ => (None, slot_fallback_diffuse),
    };
    let Some(path) = tex_path.or(slot_fallback_diffuse) else {
        return Sm3SamplerSource::FallbackGreySrgb;
    };
    let linear = is_linear_texture_hint(param_name, path);
    let clamped = is_clamped_texture_hint(param_name, path);
    Sm3SamplerSource::MaterialTex2D {
        path: path.to_string(),
        srgb: !linear,
        clamped,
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
            self.two_sided,
            self.mirrored,
            self.is_borealis,
            texture_format_ord_key(self.target_format),
        )
            .cmp(&(
                other.shader_id,
                other.pass,
                other.mode,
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
    pipelines: DetMap<Sm3PipelineKey, Option<Arc<CompiledSm3Pipeline>>>,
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
        if let Some(entry) = self.pipelines.get(&key) {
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
        );
        if built.is_some() {
            self.unique_compiled += 1;
        } else {
            self.failed_compiles += 1;
        }
        let arc = built.map(Arc::new);
        self.pipelines.insert(key, arc.clone());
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
) -> Option<CompiledSm3Pipeline> {
    if !is_runtime_compatible_ps(compiled_ps) {
        return None;
    }
    let (_, _, _, uniform_bytes) = sm3_constants_layout(compiled_ps)?;
    // Borealis Z-wave vertex displacement must never run in the Opaque Equal-depth pass because
    // `vs_depth_prepass` does not apply Borealis displacement.
    let effective_borealis = key.is_borealis && key.pass != Sm3PassKind::Opaque;
    let vs_wgsl = generate_adapter_vs_wgsl(compiled_ps, key.mode, effective_borealis);

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 adapter vs"),
        source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
    });
    let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sm3 compiled ps"),
        source: wgpu::ShaderSource::Wgsl(compiled_ps.wgsl.as_str().into()),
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
    let cull_mode = (!key.two_sided && key.pass != Sm3PassKind::Sky).then_some(wgpu::Face::Back);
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
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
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

/// One bound draw-stage invocation (either BasePass or AdditiveSun) for a single `GpuBatch`.
pub struct Sm3DrawBinding {
    pub pipeline: Arc<CompiledSm3Pipeline>,
    pub uniform_group: wgpu::BindGroup,
    pub sampler_group: wgpu::BindGroup,
    /// Retained per-slot sampler plan when this shader samples `LightAttenuationTexture`,
    /// allowing `SceneRenderer` to rebind the viewport-sized resolve target cleanly on creation
    /// or resize (`None` view = substitute current `light_attenuation_view`).
    light_attenuation_rebind: Option<Vec<(u32, u32, Option<wgpu::TextureView>, bool)>>,
    compiled_ps: Arc<CompiledSm3Shader>,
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
    pub repeat_sampler: &'a wgpu::Sampler,
    pub clamp_sampler: &'a wgpu::Sampler,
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
        mut resolve_tex_view: F,
    ) -> Self
    where
        F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
    {
        let t0 = Instant::now();
        let (fallback_cube_tex, fallback_cube_view) = create_fallback_cube_texture(device, queue);
        let (fallback_3d_tex, fallback_3d_view) = create_fallback_3d_texture(device, queue);

        let mut pipeline_cache = Sm3PipelineCache::new();
        let mut bound_mat_indices: BTreeSet<u32> = BTreeSet::new();
        let mut seen_shader_ids: BTreeSet<[u8; 16]> = BTreeSet::new();
        let mut disk_cached_shaders = 0usize;
        let mut fresh_compiled_shaders = 0usize;
        let mut tex_view_cache: DetMap<(String, bool), Option<wgpu::TextureView>> = DetMap::new();

        let limits = device.limits();
        let min_align = usize::try_from(limits.min_uniform_buffer_offset_alignment)
            .unwrap_or(256)
            .max(16);
        let max_buffer_size = limits.max_buffer_size;
        let max_uniform_binding_size = u64::from(limits.max_uniform_buffer_binding_size);
        let mut total_arena_bytes = 0usize;

        struct PendingDraw {
            batch_index: usize,
            is_additive_sun: bool,
            pipeline: Arc<CompiledSm3Pipeline>,
            sampler_group: wgpu::BindGroup,
            light_attenuation_rebind: Option<Vec<(u32, u32, Option<wgpu::TextureView>, bool)>>,
            compiled_ps: Arc<CompiledSm3Shader>,
            uniform_expressions: Sm3UniformExpressionSet,
            material_data: Sm3MaterialData,
            batch_uniforms: Sm3BatchUniforms,
            arena_offset: usize,
            uniform_bytes: usize,
        }

        let mut pending: Vec<PendingDraw> = Vec::with_capacity(batch_inputs.len());
        let mut bound_batches = 0usize;
        let mut additive_sun_batches = 0usize;

        let mut resolve_cached_view = |path: &str, srgb: bool| -> Option<wgpu::TextureView> {
            let key = (path.to_string(), srgb);
            if let Some(existing) = tex_view_cache.get(&key) {
                return existing.clone();
            }
            let view = resolve_tex_view(path, srgb);
            tex_view_cache.insert(key, view.clone());
            view
        };

        for input in batch_inputs {
            if input.is_decal {
                continue;
            }
            let Some(slot) = input.slot else {
                continue;
            };
            let Some(sm3_data) = slot.extra.as_deref().and_then(|e| e.sm3.as_deref()) else {
                continue;
            };
            let Some(shader_map) = resolve_material_shader_map(&library.ref_cache, sm3_data) else {
                continue;
            };

            let is_unlit = slot.unlit
                || slot.sky.is_some()
                || input.pass == Sm3PassKind::Sky
                || input.pass == Sm3PassKind::Modulate;
            // For unlightmapped lit opaque/masked batches, prefer BasePass NoLightMap +
            // AdditiveSun (`TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy`)
            // when available so they receive screen-space CSM shadows via `LightAttenuationTexture`
            // (`TBasePassPixelShaderFDirectionalLightLightMapPolicySkyLight` does not sample
            // `LightAttenuationTexture`; **UNVERIFIED**).
            let is_tex_lm = input.light_mode == LightMode::Texture && input.light_ok;
            let is_vert_lm = input.light_mode == LightMode::Vertex && input.has_vertex_light;
            let unlit_plus_sun = !is_unlit
                && !is_tex_lm
                && !is_vert_lm
                && matches!(input.pass, Sm3PassKind::Opaque | Sm3PassKind::Masked)
                && select_basepass_ps_ref(shader_map, Sm3LightPolicy::NoLightMap).is_some()
                && select_additive_sun_ps_ref(shader_map, ShadowMode::None, false).is_some();
            let wanted_policy = if is_unlit || unlit_plus_sun {
                Sm3LightPolicy::NoLightMap
            } else if is_tex_lm {
                Sm3LightPolicy::DirectionalTextureLm
            } else if is_vert_lm {
                Sm3LightPolicy::DirectionalVertexLm
            } else {
                Sm3LightPolicy::DirectionalLit
            };
            let Some((ps_ref, eff_policy)) = select_basepass_ps_ref(shader_map, wanted_policy)
            else {
                continue;
            };
            let Ok((compiled_ps, was_cached)) = library.get_or_compile_shader(&ps_ref.shader_id)
            else {
                continue;
            };
            if seen_shader_ids.insert(ps_ref.shader_id) {
                if was_cached {
                    disk_cached_shaders += 1;
                } else {
                    fresh_compiled_shaders += 1;
                }
            }
            let pkey = Sm3PipelineKey {
                shader_id: ps_ref.shader_id,
                pass: input.pass,
                mode: Sm3AdapterMode::from(eff_policy),
                two_sided: input.two_sided,
                mirrored: input.mirrored,
                is_borealis: input.is_borealis && input.pass != Sm3PassKind::Opaque,
                target_format: SCENE_HDR_FORMAT,
            };
            let Some((_, _, _, uniform_bytes)) = sm3_constants_layout(&compiled_ps) else {
                continue;
            };
            if (uniform_bytes as u64) > max_uniform_binding_size {
                continue;
            }
            let (arena_offset, next_arena_bytes) = if uniform_bytes > 0 {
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
            let Some(compiled_pipe) = pipeline_cache.get_or_build(
                device,
                globals_layout,
                pkey,
                &compiled_ps,
                instance_bytes,
                vertex_light_bytes,
                depth_format,
                front_face_normal,
                front_face_mirrored,
            ) else {
                continue;
            };

            let Some((sampler_group, light_attenuation_rebind)) = build_sampler_bind_group_safe(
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
            ) else {
                continue;
            };
            let use_raw_sky = matches!(
                eff_policy,
                Sm3LightPolicy::DirectionalTextureLm | Sm3LightPolicy::DirectionalVertexLm
            );
            let batch_uniforms = Sm3BatchUniforms {
                lightmap_scale_0: input.lightmap_scale_0,
                lightmap_scale_1: input.lightmap_scale_1,
                object_center_radius: input.object_center_radius,
                use_raw_sky,
                is_sky: input.pass == Sm3PassKind::Sky,
                two_sided_sign: 1.0,
            };
            let base_draw = PendingDraw {
                batch_index: input.batch_index,
                is_additive_sun: false,
                pipeline: compiled_pipe,
                sampler_group,
                light_attenuation_rebind,
                compiled_ps,
                uniform_expressions: shader_map.uniform_expressions.clone(),
                material_data: sm3_data.clone(),
                batch_uniforms,
                arena_offset,
                uniform_bytes,
            };

            let mut sun_draw: Option<(PendingDraw, usize)> = None;
            if (use_raw_sky || unlit_plus_sun)
                && matches!(input.pass, Sm3PassKind::Opaque | Sm3PassKind::Masked)
                && let Some(sun_ref) = select_additive_sun_ps_ref(
                    shader_map,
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
                let sun_pkey = Sm3PipelineKey {
                    shader_id: sun_ref.shader_id,
                    pass: Sm3PassKind::AdditiveSun,
                    mode: Sm3AdapterMode::AdditiveSunLight,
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
                    && let Some(sun_pipe) = pipeline_cache.get_or_build(
                        device,
                        globals_layout,
                        sun_pkey,
                        &sun_ps,
                        instance_bytes,
                        vertex_light_bytes,
                        depth_format,
                        front_face_normal,
                        front_face_mirrored,
                    )
                    && let Some((sun_smp, sun_la_rebind)) = build_sampler_bind_group_safe(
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
                    )
                {
                    sun_draw = Some((
                        PendingDraw {
                            batch_index: input.batch_index,
                            is_additive_sun: true,
                            pipeline: sun_pipe,
                            sampler_group: sun_smp,
                            light_attenuation_rebind: sun_la_rebind,
                            compiled_ps: sun_ps,
                            uniform_expressions: shader_map.uniform_expressions.clone(),
                            material_data: sm3_data.clone(),
                            batch_uniforms,
                            arena_offset: sun_off,
                            uniform_bytes: sun_ub,
                        },
                        next_sun_arena,
                    ));
                }
            }

            // Atomic commit for `unlit_plus_sun`: never emit a `NoLightMap` basepass without its
            // paired `AdditiveSun` pass (otherwise the batch would drop all directional sunlight;
            // skip and fall back cleanly to Wave 8 instead).
            if unlit_plus_sun && sun_draw.is_none() {
                continue;
            }

            total_arena_bytes = sun_draw
                .as_ref()
                .map_or(next_arena_bytes, |(_, next_sun)| *next_sun);
            pending.push(base_draw);
            bound_batches += 1;
            if let Some(m) = input.material_index {
                bound_mat_indices.insert(m);
            }
            if let Some((sun_item, _)) = sun_draw {
                pending.push(sun_item);
                additive_sun_batches += 1;
            }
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
            total_arena_bytes = 0;
            pending.clear();
            bound_batches = 0;
            additive_sun_batches = 0;
            bound_mat_indices.clear();
        }

        let max_batch = batch_inputs
            .iter()
            .map(|b| b.batch_index + 1)
            .max()
            .unwrap_or(0);
        let mut basepass_by_batch: Vec<Option<Sm3DrawBinding>> =
            (0..max_batch).map(|_| None).collect();
        let mut additive_sun_by_batch: Vec<Option<Sm3DrawBinding>> =
            (0..max_batch).map(|_| None).collect();

        for item in pending {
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
            let bg_err = crate::executor::block_on(scope.pop());
            if bg_err.is_some() {
                continue;
            }
            let binding = Sm3DrawBinding {
                pipeline: item.pipeline,
                uniform_group,
                sampler_group: item.sampler_group,
                light_attenuation_rebind: item.light_attenuation_rebind,
                compiled_ps: item.compiled_ps,
                uniform_expressions: item.uniform_expressions,
                material_data: item.material_data,
                batch_uniforms: item.batch_uniforms,
                arena_offset: item.arena_offset,
                uniform_bytes: item.uniform_bytes,
            };
            if item.is_additive_sun {
                additive_sun_by_batch[item.batch_index] = Some(binding);
            } else {
                basepass_by_batch[item.batch_index] = Some(binding);
            }
        }

        let bound_materials = bound_mat_indices.len();
        let fallback_materials = total_material_slots.saturating_sub(bound_materials);
        let stats = Sm3BindStats {
            bound_materials,
            total_materials: total_material_slots,
            bound_batches,
            total_batches: batch_inputs.len(),
            additive_sun_batches,
            unique_pipelines: pipeline_cache.unique_compiled,
            disk_cached_shaders,
            fresh_compiled_shaders,
            fallback_materials,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        eprintln!("{}", stats.log_line());

        Self {
            stats,
            basepass_by_batch,
            additive_sun_by_batch,
            uniform_arena,
            uniform_staging: vec![0u8; total_arena_bytes],
            _fallback_cube_tex: fallback_cube_tex,
            _fallback_3d_tex: fallback_3d_tex,
        }
    }

    /// Updates all bound SM3 pixel shader constant blocks for the current frame in ONE single
    /// `queue.write_buffer` upload.
    pub fn update_uniforms(&mut self, queue: &wgpu::Queue, frame: &Sm3FrameUniforms) {
        let Some(ref arena) = self.uniform_arena else {
            return;
        };
        for binding in self
            .basepass_by_batch
            .iter()
            .chain(self.additive_sun_by_batch.iter())
            .flatten()
        {
            if binding.uniform_bytes == 0 {
                continue;
            }
            if let Some(end) = binding.arena_offset.checked_add(binding.uniform_bytes)
                && end <= self.uniform_staging.len()
            {
                pack_sm3_constants(
                    &binding.compiled_ps,
                    &binding.uniform_expressions,
                    &binding.material_data,
                    frame,
                    &binding.batch_uniforms,
                    &mut self.uniform_staging[binding.arena_offset..end],
                );
            }
        }
        queue.write_buffer(arena, 0, &self.uniform_staging);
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
            .filter(|b| b.light_attenuation_rebind.is_some())
            .count()
    }

    /// Rebinds `LightAttenuationTexture` across every bound SM3 draw stage that requests it
    /// (called once on initial viewport allocation and again on viewport resize).
    ///
    /// Wrapped in a balanced `wgpu::ErrorFilter::Validation` scope so any unexpected validation
    /// failure preserves the previous valid bind groups (white fallback) with zero panics.
    pub fn rebind_light_attenuation(
        &mut self,
        device: &wgpu::Device,
        light_attenuation_view: &wgpu::TextureView,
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
                let Some(plan) = binding.light_attenuation_rebind.as_ref() else {
                    continue;
                };
                let mut entries: Vec<wgpu::BindGroupEntry<'_>> =
                    Vec::with_capacity(plan.len() * 2);
                for (tex_binding, smp_binding, saved_view, clamped) in plan {
                    let view = saved_view.as_ref().unwrap_or(light_attenuation_view);
                    let sampler = if *clamped {
                        clamp_sampler
                    } else {
                        repeat_sampler
                    };
                    entries.push(wgpu::BindGroupEntry {
                        binding: *tex_binding,
                        resource: wgpu::BindingResource::TextureView(view),
                    });
                    entries.push(wgpu::BindGroupEntry {
                        binding: *smp_binding,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    });
                }
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sm3 ps samplers (light attenuation)"),
                    layout: &binding.pipeline.sampler_layout,
                    entries: &entries,
                });
                rebuilt.push((is_sun, idx, group));
            }
        }
        let err = crate::executor::block_on(scope.pop());
        if let Some(e) = err {
            eprintln!("sm3 runtime: rebind_light_attenuation validation error: {e}");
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
            }
        }
        true
    }
}

#[allow(clippy::too_many_arguments)]
fn build_sampler_bind_group_safe<F>(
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
) -> Option<(
    wgpu::BindGroup,
    Option<Vec<(u32, u32, Option<wgpu::TextureView>, bool)>>,
)>
where
    F: FnMut(&str, bool) -> Option<wgpu::TextureView>,
{
    let sources = resolve_sampler_sources(compiled_ps, exprs, mat, slot_fallback_diffuse);
    if sources.len() != compiled_ps.samplers_used.len() {
        return None;
    }
    let uses_light_attenuation = sources
        .iter()
        .any(|(_, _, s)| matches!(s, Sm3SamplerSource::LightAttenuation));
    let mut owned_views: Vec<Option<wgpu::TextureView>> = Vec::with_capacity(sources.len());
    let mut is_clamped: Vec<bool> = Vec::with_capacity(sources.len());
    for (_, _, src) in &sources {
        match src {
            Sm3SamplerSource::MaterialTex2D {
                path,
                srgb,
                clamped,
            } => {
                owned_views.push(resolve_tex(path, *srgb));
                is_clamped.push(*clamped);
            }
            Sm3SamplerSource::LightMap0
            | Sm3SamplerSource::LightMap1
            | Sm3SamplerSource::ShadowMap
            | Sm3SamplerSource::LightAttenuation
            | Sm3SamplerSource::FallbackWhiteLinear
            | Sm3SamplerSource::FallbackCube
            | Sm3SamplerSource::Fallback3D => {
                owned_views.push(None);
                is_clamped.push(true);
            }
            Sm3SamplerSource::FallbackGreySrgb => {
                owned_views.push(None);
                is_clamped.push(false);
            }
        }
    }

    let mut entries: Vec<wgpu::BindGroupEntry<'_>> = Vec::with_capacity(sources.len() * 2);
    let mut rebind_plan: Option<Vec<(u32, u32, Option<wgpu::TextureView>, bool)>> =
        uses_light_attenuation.then(|| Vec::with_capacity(sources.len()));
    for (i, ((decl, (_, _, src)), clamped)) in compiled_ps
        .samplers_used
        .iter()
        .zip(&sources)
        .zip(&is_clamped)
        .enumerate()
    {
        let view: &wgpu::TextureView = match src {
            Sm3SamplerSource::LightMap0 => lm0_view,
            Sm3SamplerSource::LightMap1 => lm1_view,
            Sm3SamplerSource::ShadowMap => shadow_view,
            Sm3SamplerSource::LightAttenuation => fallbacks.light_attenuation,
            Sm3SamplerSource::MaterialTex2D { srgb, .. } => owned_views[i]
                .as_ref()
                .unwrap_or(if *srgb {
                    fallbacks.grey_srgb
                } else {
                    fallbacks.white_linear
                }),
            Sm3SamplerSource::FallbackCube => cube_fallback,
            Sm3SamplerSource::Fallback3D => tex3d_fallback,
            Sm3SamplerSource::FallbackWhiteLinear => fallbacks.white_linear,
            Sm3SamplerSource::FallbackGreySrgb => fallbacks.grey_srgb,
        };
        if let Some(plan) = rebind_plan.as_mut() {
            let saved_view = if matches!(src, Sm3SamplerSource::LightAttenuation) {
                None
            } else {
                Some(view.clone())
            };
            plan.push((
                decl.texture_binding,
                decl.sampler_binding,
                saved_view,
                *clamped,
            ));
        }
        let sampler = if *clamped {
            fallbacks.clamp_sampler
        } else {
            fallbacks.repeat_sampler
        };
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
        Some((group, rebind_plan))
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
    let pixels: [u8; 24] = [128, 128, 128, 255].repeat(6).try_into().unwrap();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels,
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
            exposure: 1.0,
            time_sec: 1.0,
            receive_dynamic_shadows: true,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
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
                clamped: false,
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
            exposure: 1.0,
            time_sec: 0.0,
            receive_dynamic_shadows: false,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
        };

        // 1. Override == None -> pass material scalar through directly (NO 256->100 double-rescale).
        let lookup_none = MaterialParamLookup {
            data: &mat,
            frame: &base_frame,
            is_sky: true,
        };
        assert_eq!(lookup_none.scalar_param("Time_of_Day"), Some(42.5));

        // 2. Override == Some(128.0) on SKY_TIME_AXIS (256) -> rescales to 50.0 on 100-unit period.
        let mut frame_override = base_frame;
        frame_override.sky_time_of_day_override = Some(128.0);
        let lookup_override = MaterialParamLookup {
            data: &mat,
            frame: &frame_override,
            is_sky: true,
        };
        assert_eq!(lookup_override.scalar_param("Time_of_Day"), Some(50.0));

        // 3. Non-finite override or material scalar -> safely sanitized to 0.0.
        let mut frame_nan = base_frame;
        frame_nan.sky_time_of_day_override = Some(f32::NAN);
        let lookup_nan = MaterialParamLookup {
            data: &mat,
            frame: &frame_nan,
            is_sky: true,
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
            repeat_sampler: &smp_repeat,
            clamp_sampler: &smp_clamp,
        };
        let (sampler_group, rebind_plan) = build_sampler_bind_group_safe(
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
                light_attenuation_rebind: rebind_plan,
                compiled_ps: Arc::new(compiled_ps),
                uniform_expressions: exprs.clone(),
                material_data: mat.clone(),
                batch_uniforms: Sm3BatchUniforms::default(),
                arena_offset: 0,
                uniform_bytes: 0,
            })],
            uniform_arena: None,
            uniform_staging: Vec::new(),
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
        assert!(adapter_vs.contains("out.o2 = vec4<f32>(world.x, world.y, world.z, clip.w);"));

        let (_, _, has_b, total_bytes) = sm3_constants_layout(&sun_ps).unwrap();
        assert!(has_b);
        assert_eq!(total_bytes, 2 * 16 + 4 * 16);
        let mut frame = Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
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
            exposure: 1.0,
            time_sec: 0.0,
            receive_dynamic_shadows: true,
            sky_time_of_day_override: None,
            sky_brightness_override: None,
            cloud_brightness_override: None,
            cloud_cap_opacity_override: None,
            sun_spot_brightness_override: None,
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
}
