//! Owner: lane H2-DRAW (extended by V1-WHITE-BOXES-AND-MATERIALS). What the renderer draws, built from a [`Scene`]
//! with no GPU: the meshes to upload (LOD 0 vertices and indices), the textures to decode, and the instance batches,
//! one per mesh section, material slot, lighting slot, sidedness and mirroring, each holding the world matrices of its
//! placements.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-16-51-*`, `docs/decisions/2026-12/2026-12-07-15-*`.
//!
//! **Helper-mesh visual hiding** (`hidden_visual_mesh`, ported from `tools/prepare_level.py`; UNVERIFIED host visual
//! approximations). Collision in `ow-assets::scene` stays independent of visual hiding: `Blocking_Cube`, unassigned or
//! `Mat_Collision` `CollisionCube` placements, the three oversized `BoxLrg` blocking volumes, the three oversized
//! concrete-override `Sanctuary_P` `CollisionCube` helpers, unrecovered opaque `Cloud` and `WorldTransition` helper
//! planes, and placements whose effective materials are exclusively `Mat_Collision` / `EditorOnly` are excluded from
//! draw batches and counted in [`PlanStats::hidden_helpers`].
//!
//! **World transforms** come from the boundary module ([`crate::frame`], lane H3): an attached placement is
//! [`frame::component_to_world`] of its component pose and its actor pose; a collection placement is
//! [`frame::Affine::from_ue3_matrix`] of the tail matrix, scaled by the kept `Scale3D` times scale. A placement whose
//! transform the boundary refuses (a non-finite value) is counted, not drawn. A mirroring transform
//! ([`frame::Affine::mirrors`]) goes to its own batch, drawn with the other front face. Each instance carries its
//! normal matrix too ([`normal_matrix`]): the inverse transpose of the transform's 3x3, so that a non-uniform scale
//! (Sanctuary has many) turns a slanted face's normal correctly.
//!
//! **The diffuse texture** of a material is picked by parameter name with the rule of `tools/prepare_level.py`
//! (`material_parameters`, `CHANNELS` and `ALIASES`, `channel_for_parameter`, `parameter_priority`, and the
//! channel loop of `Scene.material`): the chain's named texture parameters, a child's replacing its parent's of
//! the same name and the base material's sample-parameter expressions giving the defaults; then, among those whose
//! name maps to the diffuse channel, the first one, replaced by a later one that is not a `Common_Textures.Stub`
//! texture where the current one is, or by one of higher priority. A candidate that does not decode is skipped, as
//! the tool's loop skips a texture whose decode raises: the plan keeps each material's candidates in the tool's order
//! ([`DiffuseCandidate`]) and the renderer takes the best one that decodes ([`pick_from`]), which is the tool's pick
//! among the decodable ones (the loop keeps the first of the best-ranked). The tool's inferences for materials with
//! no named diffuse (a sole unnamed `_Dif` sample, cooked texture resources, inspected fallbacks and recipes) are not
//! ported: such a material is drawn untextured, and [`PlanStats`] counts why. Two more differences: an explicit null override in a child does not hide
//! its parent's texture here (the scene records no null entries), and the tool also accepts the
//! `MaterialExpressionTextureSampleParameter2D_<n>` names, which only its unnamed inference uses.
//!
//! **Sidedness** is the base material's `TwoSided`; a material whose chain gives none (or a section with no material)
//! is drawn two-sided, so that nothing is hidden by a guess.
//!
//! **Material slots** (lane H8-MATERIALS). With a [`MaterialLibrary`] ([`DrawPlan::build_with`]), each section's
//! material becomes a [`MaterialSlot`]: its diffuse candidates (named, or the one texture the library's fallback
//! rules found), an unconnected-input constant colour, its blend mode, unlit or lit, its opacity mask clip value, and
//! the sky inputs of the sky dome's material. Without one ([`DrawPlan::build`]) a slot has only the named
//! candidates and draws opaque and lit, as stage 2 did. Blended instances (translucent, additive, modulate) are drawn
//! after the opaque ones in back-to-front order ([`back_to_front`]).
//!
//! **Baked lighting** (lane H9-LIGHTMAPS). With a [`SceneLighting`] ([`DrawPlan::build_lit`]), each vertex carries
//! its mesh's light-map UV set (`LightMapCoordinateIndex`), and each instance whose component has a light map carries
//! what the renderer needs for it ([`InstanceLight`]): a texture light map's atlas rectangle and coefficient scales,
//! or a per-vertex one's scales, and the dominant light's shadow map rectangle. Instances whose textures differ are
//! batched apart ([`LightingSlot`]); a per-vertex light map is a slot of its own, since its samples are per component.
//! A component whose light map cannot be applied (its mesh has no such UV set, or the per-vertex samples do not match
//! the vertex count) is drawn as before and counted.
//!
//! Status: UNVERIFIED as the game's look. This is the B2 benchmark's level of drawing: one diffuse texture, a sun and
//! ambient light, and the baked light maps where read.

use ow_assets::mesh::MeshLod;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::{DetMap, DetSet};

use crate::frame::{self, Affine, Mat4, ToEngine, Ue3Matrix};
use crate::lightmap::{COEFFICIENTS, LightMap, SAMPLE_BYTES, SceneLighting};
use crate::material::{
    Blend, DEFAULT_CLIP, DEFAULT_DIELECTRIC_SPECULAR_COLOR, DEFAULT_MAPPED_SPECULAR_COLOR,
    DEFAULT_SPECULAR_POWER, DiffuseSource, MaterialLibrary, SkyInputs,
};
use crate::scene::{ExportKey, MeshStatus, Pose, Scene, SceneMaterial};

/// A material channel the tool names (`prepare_level.py` `CHANNELS` values).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Diffuse,
    Normal,
    Specular,
    Emissive,
}

/// `prepare_level.py` `CHANNELS`, then `ALIASES`, plus narrow diffuse/normal/specular/emissive aliases by folded
/// parameter name. Masks, noise, and cubemaps stay excluded so FX/sky planes do not become opaque white geometry.
const CHANNEL_NAMES: &[(&str, Channel)] = &[
    // `prepare_level.py` CHANNELS
    ("p_diffuse", Channel::Diffuse),
    ("diffuse", Channel::Diffuse),
    ("p_normal", Channel::Normal),
    ("normal", Channel::Normal),
    ("p_specular", Channel::Specular),
    ("specular", Channel::Specular),
    ("p_emissive", Channel::Emissive),
    ("emissive", Channel::Emissive),
    // `prepare_level.py` ALIASES
    ("p_dif", Channel::Diffuse),
    ("dif", Channel::Diffuse),
    ("ad_diff", Channel::Diffuse),
    ("tex_diff", Channel::Diffuse),
    ("diff_texture", Channel::Diffuse),
    ("p_snowdiffuse", Channel::Diffuse),
    ("diffuse_a", Channel::Diffuse),
    ("diffuse_b", Channel::Diffuse),
    ("diffuse_c", Channel::Diffuse),
    ("p_nrm", Channel::Normal),
    ("nrm", Channel::Normal),
    ("normalmap", Channel::Normal),
    ("tex_spec", Channel::Specular),
    ("emissive_gp", Channel::Emissive),
    ("emissiveopacityinput", Channel::Emissive),
    // Additional narrow UE3/BL2 channel parameter aliases (UNVERIFIED host approximations)
    ("p_diff", Channel::Diffuse),
    ("diff", Channel::Diffuse),
    ("p_diffuse_a", Channel::Diffuse),
    ("p_diffuse_b", Channel::Diffuse),
    ("p_diffuse_c", Channel::Diffuse),
    ("diffusemap", Channel::Diffuse),
    ("diffuse_map", Channel::Diffuse),
    ("p_basecolor", Channel::Diffuse),
    ("basecolor", Channel::Diffuse),
    ("p_albedo", Channel::Diffuse),
    ("albedo", Channel::Diffuse),
    ("p_norm", Channel::Normal),
    ("norm", Channel::Normal),
    ("p_normalmap", Channel::Normal),
    ("normal_map", Channel::Normal),
    ("tex_nrm", Channel::Normal),
    ("tex_norm", Channel::Normal),
    ("normal_a", Channel::Normal),
    ("normal_b", Channel::Normal),
    ("p_normal_a", Channel::Normal),
    ("p_normal_b", Channel::Normal),
    ("nrm_texture", Channel::Normal),
    ("normal_texture", Channel::Normal),
    ("p_spec", Channel::Specular),
    ("spec", Channel::Specular),
    ("p_specularmap", Channel::Specular),
    ("specularmap", Channel::Specular),
    ("specular_map", Channel::Specular),
    ("p_specular_map", Channel::Specular),
    ("p_emis", Channel::Emissive),
    ("emis", Channel::Emissive),
    ("emissivemap", Channel::Emissive),
    ("emissive_map", Channel::Emissive),
    ("p_emissivemap", Channel::Emissive),
    ("emissive_texture", Channel::Emissive),
    ("p_emissive_texture", Channel::Emissive),
    ("tex_emissive", Channel::Emissive),
    ("tex_emis", Channel::Emissive),
    ("p_glow", Channel::Emissive),
    ("glow_texture", Channel::Emissive),
];

/// Ported from `tools/prepare_level.py` helper-mesh visual exclusion constants (UNVERIFIED host visual policy;
/// collision stays independent in `ow-assets::scene`).
pub const HIDDEN_VISUAL_MESH: &str = "Common_Meshes.Blocking.Blocking_Cube";
pub const HIDDEN_COLLISION_MESH: &str = "Common_Meshes.CollisionCube";
pub const HIDDEN_COLLISION_MATERIAL: &str = "Common_Meshes.Collision.Mat_Collision";
pub const HIDDEN_CLOUD_MESH: &str = "Common_Meshes.Blocking.Blocking_Plane";
pub const HIDDEN_CLOUD_MATERIALS: [&str; 2] = [
    "Env_Ice.Materials.Mat_CloudLayer_Light",
    "Env_Ice.Materials.Mat_CloudLayer_01",
];
pub const HIDDEN_TRANSITION_MESH: &str = "Common_Meshes.BasePlane_256x128";
pub const HIDDEN_TRANSITION_MATERIAL: &str = "Common_Materials.Environment.WorldTransition";
pub const HIDDEN_BOX_LRG_MESH: &str = "Prop_Garbage.Meshes.BoxLrg";
pub const HIDDEN_BOX_LRG_SOURCES: [&str; 3] = [
    "TheWorld.PersistentLevel.InterpActor_26.StaticMeshComponent_20",
    "TheWorld.PersistentLevel.InterpActor_33.StaticMeshComponent_20",
    "TheWorld.PersistentLevel.InterpActor_34.StaticMeshComponent_20",
];
pub const HIDDEN_COLLISION_SOURCES: [&str; 3] = [
    "TheWorld.PersistentLevel.StaticMeshActor_372.StaticMeshComponent_2968",
    "TheWorld.PersistentLevel.StaticMeshActor_690.StaticMeshComponent_2968",
    "TheWorld.PersistentLevel.StaticMeshCollectionActor_27.StaticMeshActor_SMC_544",
];
/// Stray Scaleform menu background mesh placed in world packages (`UNVERIFIED` host visual policy).
pub const HIDDEN_FLASH_MENU_BACKGROUND_MESH: &str = "FX_Shared_Mesh.Meshes.FlashMenuBackground";

/// Strict default-deny allowlist of `DecalActor` / `DecalComponent` materials whose projection and
/// inverse-luminance dark-ink blend are calibrated for Sanctuary (`SANCTUARY_SCENE_IMPORT_GAPS.md` round 3;
/// `UNVERIFIED` host visual approximation). All other decal materials are denied by default so unverified
/// projections never pollute walls with artifacts.
pub const ALLOWLISTED_DECAL_MATERIALS: &[&str] = &[crate::material::DMAT_GRAFITTO_BURRITO_PATH];

/// Small forward surface bias along `HitNormal` (UE3 uu) preventing z-fighting between projected decal quads
/// and underlying reverse-Z wall meshes (`UNVERIFIED` host visual approximation).
pub const DECAL_SURFACE_BIAS_UU: f32 = 1.5;

/// Sanity upper bound on a projected decal's width/height in UE3 uu (`UNVERIFIED` host guard).
pub const DECAL_MAX_DIMENSION_UU: f32 = 4_096.0;

/// Whether `material` is explicitly allowlisted for `DecalActor` quad projection (default-deny).
pub fn is_allowlisted_decal_material(material: &str) -> bool {
    let short = strip_package_prefix(material);
    ALLOWLISTED_DECAL_MATERIALS
        .iter()
        .any(|allowed| short.eq_ignore_ascii_case(allowed))
}

/// Decoded UE3 `DecalActor` / `DecalComponent` projection quad input (`UNVERIFIED` host approximation).
#[derive(Debug, Clone, PartialEq)]
pub struct DecalProjection {
    pub level: String,
    pub material: String,
    pub texture: String,
    pub hit_location: [f32; 3],
    pub hit_normal: [f32; 3],
    pub hit_tangent: [f32; 3],
    pub hit_binormal: [f32; 3],
    pub width: f32,
    pub height: f32,
    pub tile_x: f32,
    pub tile_y: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub decal_rotation_deg: f32,
}

fn strip_package_prefix(path: &str) -> &str {
    path.rsplit_once(':').map_or(path, |(_, tail)| tail)
}

/// Whether `material` is a collision-only or editor-only helper material (e.g. `Mat_Collision`, `EditorOnly`) that
/// should never render as an opaque grey/white box in the host (UNVERIFIED host visual policy).
pub fn is_collision_or_editor_material(material: &str) -> bool {
    let lower = strip_package_prefix(material).to_ascii_lowercase();
    let short = lower.rsplit('.').next().unwrap_or(&lower);
    lower == "common_meshes.collision.mat_collision"
        || lower == "common_materials.collision.mat_collision"
        || short == "mat_collision"
        || short.starts_with("mat_collision_")
        || lower.contains("editoronly")
        || lower.contains("editor_only")
        || lower.contains("collisiononly")
        || lower.contains("collision_only")
}

/// Whether an observed helper placement has no recoverable host-side visual (`tools/prepare_level.py`
/// `hidden_visual_mesh`, extended to catch collision/editor-only material helpers; UNVERIFIED host visual policy).
/// Collision in `ow-assets::scene` stays independent of this visual exclusion.
pub fn hidden_visual_mesh(
    mesh_identity: &str,
    effective_materials: &[Option<String>],
    source: &str,
    level_name: Option<&str>,
    source_hidden: bool,
) -> bool {
    let mesh = strip_package_prefix(mesh_identity);
    if mesh.eq_ignore_ascii_case(HIDDEN_BOX_LRG_MESH)
        && HIDDEN_BOX_LRG_SOURCES.contains(&source)
    {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_COLLISION_MESH)
        && HIDDEN_COLLISION_SOURCES.contains(&source)
        && level_name.is_none_or(|l| l.eq_ignore_ascii_case("Sanctuary_P"))
    {
        return true;
    }
    if source_hidden && !source.contains(".InterpActor_") {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_COLLISION_MESH) {
        if source_hidden {
            return true;
        }
        return !effective_materials
            .iter()
            .flatten()
            .any(|m| !is_collision_or_editor_material(m));
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_VISUAL_MESH)
        || mesh.eq_ignore_ascii_case(HIDDEN_FLASH_MENU_BACKGROUND_MESH)
    {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_CLOUD_MESH)
        && !effective_materials.is_empty()
        && effective_materials.iter().all(|slot| {
            slot.as_deref().is_some_and(|m| {
                let s = strip_package_prefix(m);
                HIDDEN_CLOUD_MATERIALS
                    .iter()
                    .any(|c| s.eq_ignore_ascii_case(c))
            })
        })
    {
        return true;
    }
    if mesh.eq_ignore_ascii_case(HIDDEN_TRANSITION_MESH)
        && !effective_materials.is_empty()
        && effective_materials.iter().all(|slot| {
            slot.as_deref().is_some_and(|m| {
                strip_package_prefix(m).eq_ignore_ascii_case(HIDDEN_TRANSITION_MATERIAL)
            })
        })
    {
        return true;
    }
    // Catch any remaining placement surfaced exclusively with Mat_Collision / EditorOnly helper materials.
    let mut assigned = effective_materials.iter().flatten().peekable();
    if assigned.peek().is_some() && assigned.all(|m| is_collision_or_editor_material(m)) {
        return true;
    }
    false
}

/// Sanctuary unassigned-section companion/same-mesh material approximations (`tools/prepare_level.py`
/// `apply_section_material_policies`; UNVERIFIED host visual approximations).
fn fallback_unassigned_section_material<'a>(
    scene: &'a Scene,
    mesh: &str,
    slot: usize,
    effective: &'a [Option<String>],
) -> Option<&'a str> {
    let short = strip_package_prefix(mesh);
    if short.eq_ignore_ascii_case("Env_Sanctuary.Meshes.SancBuild1_Trim") && slot == 1 {
        let slot0 = effective.first().and_then(|m| m.as_deref())?;
        if strip_package_prefix(slot0)
            .eq_ignore_ascii_case("Prop_SancBuildings.Material.Mati_SancBuild1a_04")
            && scene.materials.contains_key(slot0)
        {
            return Some(slot0);
        }
    }
    if short.eq_ignore_ascii_case("Prop_RolandsResistance.Mesh.ResistanceBanner_03") && slot == 1 {
        let companion = "Prop_RolandsResistance.Materials.Mati_ResistanceBanners_Static";
        if let Some((key, _)) = scene
            .materials
            .iter()
            .find(|(k, _)| strip_package_prefix(k).eq_ignore_ascii_case(companion))
        {
            return Some(key.as_str());
        }
    }
    None
}

/// The channel a texture parameter feeds (`prepare_level.py` `channel_for_parameter`): its name folded, looked up in
/// `CHANNELS`, then `ALIASES`.
pub fn channel_for_parameter(name: &str) -> Option<Channel> {
    let folded = name.to_lowercase();
    CHANNEL_NAMES
        .iter()
        .find(|(n, _)| *n == folded)
        .map(|&(_, c)| c)
}

/// `prepare_level.py` `parameter_priority`: a direct channel override over a shared master default.
pub fn parameter_priority(name: &str) -> i32 {
    match name.to_lowercase().as_str() {
        "p_diffuse" | "diffuse" | "p_normal" | "normal" | "p_emissive" | "emissive"
        | "p_specular" | "specular" => 100,
        "diffuse_a" | "diffuse_b" | "diffuse_c" | "p_diffuse_a" | "p_diffuse_b"
        | "p_diffuse_c" | "p_dif" | "dif" | "p_diff" | "diff" | "ad_diff" | "tex_diff"
        | "p_nrm" | "nrm" | "p_norm" | "norm" | "normalmap" | "p_normalmap" | "normal_map"
        | "normal_a" | "normal_b" | "p_normal_a" | "p_normal_b" | "tex_nrm" | "tex_norm"
        | "p_emis" | "emis" | "emissive_gp" | "emissivemap" | "p_emissivemap"
        | "emissive_map" | "tex_emissive" | "tex_emis" | "tex_spec" | "p_spec" | "spec"
        | "p_specularmap" | "specularmap" | "specular_map" | "p_specular_map" => 90,
        "p_snowdiffuse" => 50,
        _ => 80,
    }
}

/// A placeholder texture the tool never prefers over a real one (`prepare_level.py`, `'common_textures.stub.'`).
fn is_stub(texture: &str) -> bool {
    texture.to_lowercase().contains("common_textures.stub.")
}

/// A texture a material names under a channel parameter, with what the tool ranks it by.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiffuseCandidate {
    /// The texture's object path (a key of [`Scene::textures`]).
    pub path: String,
    /// [`parameter_priority`] of its parameter.
    pub priority: i32,
    /// A `Common_Textures.Stub` texture.
    pub stub: bool,
}

/// The candidates of `material` for `channel` in the tool's order (module documentation): its named texture
/// parameters as the tool's dict holds them, the deepest parent first and a nearer level replacing a name in place,
/// then those whose name maps to `channel`.
pub fn channel_candidates(material: &SceneMaterial, channel: Channel) -> Vec<DiffuseCandidate> {
    let mut entries: Vec<_> = material
        .textures
        .iter()
        .filter(|t| t.parameter.is_some())
        .collect();
    entries.sort_by_key(|t| std::cmp::Reverse(t.depth));
    let mut parameters: Vec<(String, &str)> = Vec::new();
    for t in entries {
        let Some(name) = t.parameter.as_deref() else {
            continue;
        };
        if channel_for_parameter(name).is_none() {
            continue;
        }
        let folded = name.to_lowercase();
        match parameters.iter_mut().find(|(n, _)| *n == folded) {
            Some(slot) => slot.1 = t.path.as_str(),
            None => parameters.push((folded, t.path.as_str())),
        }
    }
    parameters
        .into_iter()
        .filter(|(name, _)| channel_for_parameter(name) == Some(channel))
        .map(|(name, texture)| DiffuseCandidate {
            path: texture.to_string(),
            priority: parameter_priority(&name),
            stub: is_stub(texture),
        })
        .collect()
}

/// The diffuse candidates of `material` in the tool's order.
pub fn diffuse_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Diffuse)
}

/// The normal-map candidates of `material` in the tool's order.
pub fn normal_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Normal)
}

/// The emissive-map candidates of `material` in the tool's order.
pub fn emissive_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Emissive)
}

/// The specular-map candidates of `material` in the tool's order.
pub fn specular_candidates(material: &SceneMaterial) -> Vec<DiffuseCandidate> {
    channel_candidates(material, Channel::Specular)
}

/// The tool's channel loop over `candidates`, skipping those `usable` refuses (a texture that does not decode): the
/// first candidate, replaced by a later one that is not a stub where the current one is, or by one of the same
/// stubness and higher priority.
pub fn pick_from<'a>(
    candidates: &'a [DiffuseCandidate],
    usable: &dyn Fn(&str) -> bool,
) -> Option<&'a DiffuseCandidate> {
    let mut picked: Option<&DiffuseCandidate> = None;
    for c in candidates.iter().filter(|c| usable(&c.path)) {
        let replace = match picked {
            None => true,
            Some(current) => {
                (current.stub && !c.stub)
                    || (current.stub == c.stub && c.priority > current.priority)
            }
        };
        if replace {
            picked = Some(c);
        }
    }
    picked
}

/// The diffuse texture of `material` by the tool's parameter rule, every candidate taken as decodable, or `None`.
pub fn pick_diffuse(material: &SceneMaterial) -> Option<String> {
    pick_from(&diffuse_candidates(material), &|_| true).map(|c| c.path.clone())
}

/// One vertex as the renderer uploads it: position in uu, the packed normal unpacked, the first UV set, and the
/// light-map UV set (the first set too when the mesh is built without one).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub lightmap_uv: [f32; 2],
}

/// Bytes per uploaded vertex: 10 floats.
pub const VERTEX_BYTES: usize = 40;

/// A section's index range in its mesh's index buffer.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionRange {
    pub first_index: u32,
    pub index_count: u32,
}

/// A mesh's LOD 0 as the renderer uploads it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MeshData {
    /// The mesh's object path (a key of [`Scene::meshes`]).
    pub path: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// By section slot.
    pub sections: Vec<SectionRange>,
    /// Every vertex has the light-map UV set asked for ([`MeshData::from_lod_with`]).
    pub lightmap_uvs: bool,
}

impl MeshData {
    /// LOD 0 of a decoded mesh. `None` for an LOD with no vertex, an index past the vertices, or a section's range
    /// past the index buffer (`ow-assets` checks these already; this keeps the renderer from trusting it blindly).
    pub fn from_lod(path: &str, lod: &MeshLod) -> Option<MeshData> {
        Self::from_lod_with(path, lod, 0)
    }

    /// [`MeshData::from_lod`] with UV set `lightmap_set` as the light-map UVs (the first set where a vertex lacks it,
    /// and then [`MeshData::lightmap_uvs`] is false).
    pub fn from_lod_with(path: &str, lod: &MeshLod, lightmap_set: usize) -> Option<MeshData> {
        if lod.vertices.is_empty()
            || lod
                .indices
                .iter()
                .any(|&i| i as usize >= lod.vertices.len())
        {
            return None;
        }
        let vertices = lod
            .vertices
            .iter()
            .map(|v| {
                let uv = v.uvs.first().copied().unwrap_or([0.0, 0.0]);
                Vertex {
                    position: v.position,
                    normal: v.normal,
                    uv,
                    lightmap_uv: v.uvs.get(lightmap_set).copied().unwrap_or(uv),
                }
            })
            .collect();
        let lightmap_uvs = lod.vertices.iter().all(|v| v.uvs.len() > lightmap_set);
        let mut sections = Vec::with_capacity(lod.sections.len());
        for s in &lod.sections {
            let count = s.face_count.checked_mul(3)?;
            let end = s.first_index.checked_add(count)?;
            if end as usize > lod.indices.len() {
                return None;
            }
            sections.push(SectionRange {
                first_index: s.first_index,
                index_count: count,
            });
        }
        Some(MeshData {
            path: path.to_string(),
            vertices,
            indices: lod.indices.clone(),
            sections,
            lightmap_uvs,
        })
    }

    /// The vertices as the vertex buffer holds them: position, normal, UV, light-map UV, little-endian `f32`s.
    pub fn vertex_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.vertices.len() * VERTEX_BYTES);
        for v in &self.vertices {
            for f in v
                .position
                .iter()
                .chain(&v.normal)
                .chain(&v.uv)
                .chain(&v.lightmap_uv)
            {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
        out
    }

    /// The indices as the index buffer holds them: little-endian `u32`s.
    pub fn index_bytes(&self) -> Vec<u8> {
        self.indices.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Local-space axis-aligned bounding box `(min, max)` over all finite vertex positions, ignoring non-finite
    /// vertices, or `None` if empty or no vertex position is finite.
    pub fn local_bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut any = false;
        for v in &self.vertices {
            if !v.position.iter().all(|c| c.is_finite()) {
                continue;
            }
            any = true;
            for k in 0..3 {
                min[k] = min[k].min(v.position[k]);
                max[k] = max[k].max(v.position[k]);
            }
        }
        if any && min.iter().all(|c| c.is_finite()) && max.iter().all(|c| c.is_finite()) {
            Some((min, max))
        } else {
            None
        }
    }
}

/// Transforms a local-space AABB `(min, max)` through a 4x4 affine engine matrix `world` by transforming all 8
/// corners and returning their enclosing world-space AABB, or `None` if any input or transformed coordinate is
/// non-finite.
pub fn transform_aabb(
    local: ([f32; 3], [f32; 3]),
    world: &Mat4,
) -> Option<([f32; 3], [f32; 3])> {
    let (lmin, lmax) = local;
    if !lmin.iter().all(|c| c.is_finite())
        || !lmax.iter().all(|c| c.is_finite())
        || !world.is_finite()
    {
        return None;
    }
    let mut wmin = [f32::INFINITY; 3];
    let mut wmax = [f32::NEG_INFINITY; 3];
    for &x in &[lmin[0], lmax[0]] {
        for &y in &[lmin[1], lmax[1]] {
            for &z in &[lmin[2], lmax[2]] {
                let p = world.apply([x, y, z, 1.0]);
                if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                    return None;
                }
                for k in 0..3 {
                    wmin[k] = wmin[k].min(p[k]);
                    wmax[k] = wmax[k].max(p[k]);
                }
            }
        }
    }
    if wmin.iter().all(|c| c.is_finite()) && wmax.iter().all(|c| c.is_finite()) {
        Some((wmin, wmax))
    } else {
        None
    }
}

/// Returns the component-wise union of two finite AABBs.
pub fn union_aabb(a: ([f32; 3], [f32; 3]), b: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    (
        [a.0[0].min(b.0[0]), a.0[1].min(b.0[1]), a.0[2].min(b.0[2])],
        [a.1[0].max(b.1[0]), a.1[1].max(b.1[1]), a.1[2].max(b.1[2])],
    )
}

/// Computes the enclosing world-space AABB for a slice of `instances` of a mesh with `local` bounds, or `None`
/// if `local` is `None`, `instances` is empty, or any instance transform produces a non-finite corner.
pub fn instances_world_bounds(
    local: Option<([f32; 3], [f32; 3])>,
    instances: &[Instance],
) -> Option<([f32; 3], [f32; 3])> {
    let local = local?;
    let mut acc: Option<([f32; 3], [f32; 3])> = None;
    for inst in instances {
        let b = transform_aabb(local, &inst.world)?;
        acc = Some(match acc {
            Some(prev) => union_aabb(prev, b),
            None => b,
        });
    }
    acc
}

/// What one instanced draw shares.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BatchKey {
    /// Index into [`DrawPlan::meshes`].
    pub mesh: u32,
    /// The section slot.
    pub section: u32,
    /// Index into [`DrawPlan::slots`] (the section's material); `None` draws untextured, opaque and lit.
    pub material: Option<u32>,
    /// Index into [`DrawPlan::lightings`]; `None` for instances with no light map or shadow map applied.
    pub lighting: Option<u32>,
    pub two_sided: bool,
    /// Drawn with the other front face ([`Affine::mirrors`]).
    pub mirrored: bool,
}

/// The normal matrix of a transform, for column vectors: the inverse transpose of its 3x3, in the engine's
/// column-major order, as three columns. With the transform's rows (the engine matrix's columns) `a`, `b`, `c`, the
/// inverse transpose is `[b x c, c x a, a x b] / det`; dividing by the determinant's sign only keeps the direction
/// (the shader normalises), and a flattened transform (determinant 0) keeps its cross products. Computed in `f64` and
/// rounded to `f32` once.
pub fn normal_matrix(affine: &Affine) -> [[f32; 3]; 3] {
    let cross = |u: [f64; 3], v: [f64; 3]| {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let [a, b, c] = affine.rows;
    let sign = if affine.determinant() < 0.0 {
        -1.0
    } else {
        1.0
    };
    [cross(b, c), cross(c, a), cross(a, b)].map(|col| col.map(|v| (v * sign) as f32))
}

/// How an instance's light map is applied ([`InstanceLight::mode`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LightMode {
    /// No light map: the scene's sky term.
    #[default]
    None,
    /// The batch's per-vertex samples.
    Vertex,
    /// The batch's atlas textures.
    Texture,
}

/// How an instance's shadow map is read ([`InstanceLight::shadow`]).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShadowMode {
    /// None: the sun is unshadowed.
    #[default]
    None,
    /// The texel is the light's visibility.
    Factor,
    /// The texel is a distance field, thresholded at one half (UNVERIFIED reading).
    DistanceField,
    /// Dominant directional sun/moon light is fully occluded (`visible = 0.0`, from `IrrelevantLights`).
    Occluded,
}

/// An instance's baked lighting (module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InstanceLight {
    pub mode: LightMode,
    /// The light map's atlas rectangle: UV scale then bias.
    pub lightmap_rect: [f32; 4],
    /// The scales of coefficients 0 and 1.
    pub scales: [[f32; 3]; 2],
    pub shadow: ShadowMode,
    /// The shadow map's atlas rectangle: UV scale then bias.
    pub shadow_rect: [f32; 4],
}

/// One drawn placement of a batch: its world matrix and its normal matrix ([`normal_matrix`]), and its baked
/// lighting.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instance {
    pub world: Mat4,
    pub normal: [[f32; 3]; 3],
    pub light: InstanceLight,
}

impl Instance {
    pub fn new(affine: &Affine) -> Instance {
        Instance {
            world: affine.to_engine(),
            normal: normal_matrix(affine),
            light: InstanceLight::default(),
        }
    }
}

/// What identifies a texture lighting slot: its coefficient 0 and 1 atlases and its shadow atlas.
type LightingKey = (Option<String>, Option<String>, Option<String>);

/// The lighting textures, samples, or per-instance override vertex colours a batch binds: coefficient 0 and 1
/// atlases (keys of [`SceneLighting::textures`]), the shadow atlas, a per-vertex light map's samples, and optional
/// per-instance `[B, G, R, A]` override vertex colours.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightingSlot {
    pub textures: [Option<String>; 2],
    pub shadow: Option<String>,
    /// One sample per LOD 0 vertex of the batch's mesh.
    pub samples: Option<Vec<[u8; SAMPLE_BYTES]>>,
    /// Per-instance artist-painted vertex colours (`[B, G, R, A]`), one per LOD 0 vertex of the batch's mesh
    /// (UNVERIFIED rendering combine).
    pub override_colors: Option<Vec<[u8; 4]>>,
}

/// One instanced draw: a mesh section and its placements, in placement order.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub key: BatchKey,
    pub instances: Vec<Instance>,
    /// World-space AABB `(min, max)` enclosing all transformed instances of this batch's mesh, or `None` when
    /// uncullable (sky batches, batches containing dynamic placements, empty meshes, or non-finite coordinates).
    pub bounds: Option<([f32; 3], [f32; 3])>,
}

impl Batch {
    /// Creates a batch with explicit `bounds` (`None` marks it uncullable).
    pub fn new(
        key: BatchKey,
        instances: Vec<Instance>,
        bounds: Option<([f32; 3], [f32; 3])>,
    ) -> Batch {
        Batch {
            key,
            instances,
            bounds,
        }
    }
}

/// What [`DrawPlan::build`] counted.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlanStats {
    pub placements: usize,
    /// Skipped because their owning sublevel was listed in `excluded_levels` (e.g. `Sanctuary_Outer` for landed
    /// Sanctuary; `docs/decisions/2026-09/2026-09-25-01-landed-walk-excludes-sanctuary-outer.md`).
    pub excluded_level: usize,
    /// Hidden by their serialized flags.
    pub hidden: usize,
    /// Not hidden by serialized flags, but excluded as a visual helper (`hidden_visual_mesh`: `Blocking_Cube`,
    /// `CollisionCube`, `BoxLrg` blocking volumes, cloud/transition helper planes, and collision/editor-only material
    /// placements; collision stays independent in `ow-assets::scene`).
    pub hidden_helpers: usize,
    /// Not hidden, but their mesh did not decode.
    pub no_mesh: usize,
    /// Not hidden, but the boundary refused their transform.
    pub bad_transform: usize,
    /// Drawn.
    pub drawn: usize,
    /// Drawn with a mirroring transform.
    pub mirrored: usize,
    /// Section instances over all batches.
    pub instances: usize,
    /// Sections with no triangles, skipped.
    pub empty_sections: usize,
    /// Section instances drawn untextured because the section has no material (no override, no section material).
    pub untextured_no_material: usize,
    /// Untextured because the section's material is not in [`Scene::materials`].
    pub untextured_unknown_material: usize,
    /// Untextured because the material has no diffuse: by parameter, and (with a library) by the fallback rules, as
    /// a constant colour or as the sky.
    pub untextured_no_diffuse: usize,
    /// Textured by a fallback rule of the library (unnamed sample, cooked `_Dif`, sole cooked texture).
    pub fallback_textured: usize,
    /// Drawn with an unconnected input's constant colour.
    pub constant_coloured: usize,
    /// Section instances by blend mode (the sky dome counted under `sky_instances` instead).
    pub by_blend: [usize; 5],
    /// Section instances of the sky dome's material.
    pub sky_instances: usize,
    /// Section instances of a blended material (translucent, additive or modulate) with neither a diffuse nor a
    /// constant, not batched: what they blend is the stripped graph's, and drawn with grey a translucent one covered
    /// Sanctuary's water decals in white, an additive one would lay a grey veil and a modulate one darken by about
    /// half. Counted under `untextured_no_diffuse` and `by_blend` too.
    pub blended_skipped: usize,
    /// Drawn placements lit by a texture light map, by a per-vertex one, and with a shadow map (lane H9).
    pub lit_texture: usize,
    pub lit_vertex: usize,
    pub shadowed: usize,
    /// Drawn placements whose light map was not applied: the mesh lacks the light-map UV set (or its set was not
    /// read: `LightingCensus::uv_set_unread`), or the per-vertex samples do not match the mesh's vertex count.
    pub lightmap_no_uvs: usize,
    pub lightmap_vertex_mismatch: usize,
    /// Texture light maps with a third coefficient texture, which the renderer does not bind (none on Sanctuary).
    pub third_coefficient: usize,
    /// Drawn placements whose shadow map was not applied because the mesh lacks the light-map UV set (review r1 of
    /// PR #365).
    pub shadow_no_uvs: usize,
    /// Drawn placements whose dominant directional sun/moon light is fully occluded via `IrrelevantLights`.
    pub sun_occluded: usize,
}

impl PlanStats {
    /// The section instances of `blend`.
    pub fn blend_count(&self, blend: Blend) -> usize {
        self.by_blend[blend_index(blend)]
    }
}

/// The place of `blend` in [`PlanStats::by_blend`].
fn blend_index(blend: Blend) -> usize {
    match blend {
        Blend::Opaque => 0,
        Blend::Masked => 1,
        Blend::Translucent => 2,
        Blend::Additive => 3,
        Blend::Modulate => 4,
    }
}

/// How a section's material is drawn (module documentation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialSlot {
    /// The material's object path.
    pub path: String,
    /// The diffuse candidates in the tool's order; empty draws untextured.
    pub diffuse: Vec<DiffuseCandidate>,
    /// An unconnected input's constant or vector-parameter colour, drawn instead of a texture when `diffuse` is empty.
    pub constant: Option<[f32; 3]>,
    pub blend: Blend,
    pub unlit: bool,
    /// The opacity mask clip value of a masked material.
    pub clip: f32,
    /// The sky dome's inputs: drawn first, unlit, behind everything.
    pub sky: Option<SkyInputs>,
    /// Normal-map candidates (`Channel::Normal` parameters, inspected fallback, and cooked `_Nrm`/`_Norm` fallbacks).
    pub normal_candidates: Vec<DiffuseCandidate>,
    /// Emissive-map candidates (`Channel::Emissive` parameters, inspected fallback, and cooked `_Emis`/`_Emi` fallbacks).
    pub emissive_candidates: Vec<DiffuseCandidate>,
    /// Specular-map candidates (`Channel::Specular` parameters and cooked `_Spec`/`_SPC`/`_S` fallbacks; UNVERIFIED).
    pub specular_candidates: Vec<DiffuseCandidate>,
    /// Linear RGB diffuse tint multiplier (default `[1.0, 1.0, 1.0]`; UNVERIFIED host approximation).
    pub diffuse_tint: [f32; 3],
    /// Linear RGB emissive colour / multiplier (default `[0.0, 0.0, 0.0]`; UNVERIFIED host approximation).
    pub emissive_color: [f32; 3],
    /// Linear RGB specular colour (from `p_SpecColor_SpecPow` / `SpecularColor`, or dielectric default; UNVERIFIED).
    pub specular_color: [f32; 3],
    /// Blinn-Phong specular exponent clamped to `[4.0, 128.0]` (default `24.0`; UNVERIFIED).
    pub specular_power: f32,
    /// World-up snow top-coating `[linear_r, linear_g, linear_b, coverage]` (`coverage == 0.0` disables; UNVERIFIED).
    pub snow_overlay: [f32; 4],
}

impl MaterialSlot {
    /// The slot of `material` at `path`, read with `library` when given.
    fn new(
        path: &str,
        material: &SceneMaterial,
        library: Option<&MaterialLibrary>,
    ) -> MaterialSlot {
        let named = diffuse_candidates(material);
        let named_normal = normal_candidates(material);
        let named_emissive = emissive_candidates(material);
        let named_specular = specular_candidates(material);
        let has_named_spec = named_specular.iter().any(|c| !c.stub);
        let info = library.and_then(|l| l.materials.get(path));
        let mut slot = MaterialSlot {
            path: path.to_string(),
            diffuse: named,
            constant: None,
            blend: Blend::Opaque,
            unlit: false,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates: named_normal,
            emissive_candidates: named_emissive,
            specular_candidates: named_specular,
            diffuse_tint: [1.0, 1.0, 1.0],
            emissive_color: [0.0, 0.0, 0.0],
            specular_color: if has_named_spec {
                DEFAULT_MAPPED_SPECULAR_COLOR
            } else {
                DEFAULT_DIELECTRIC_SPECULAR_COLOR
            },
            specular_power: DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0, 0.0, 0.0, 0.0],
        };
        if let Some(info) = info {
            slot.blend = info.blend;
            slot.unlit = info.unlit();
            slot.clip = info.opacity_mask_clip;
            slot.sky = info.sky.clone();
            slot.diffuse_tint = info.diffuse_tint;
            slot.emissive_color = info.emissive_color;
            slot.specular_color = info.specular_color;
            slot.specular_power = if info.is_master_world()
                && !info.unlit()
                && matches!(info.blend, Blend::Opaque | Blend::Masked)
            {
                crate::material::pack_master_world_vcolor_specular_power(info.specular_power)
            } else {
                info.specular_power
            };
            slot.snow_overlay = info.snow_overlay;
            for nrm in &info.normal_candidates {
                if !slot.normal_candidates.iter().any(|c| c.path == *nrm) {
                    slot.normal_candidates.push(DiffuseCandidate {
                        path: nrm.clone(),
                        priority: 0,
                        stub: is_stub(nrm),
                    });
                }
            }
            for emis in &info.emissive_candidates {
                if !slot.emissive_candidates.iter().any(|c| c.path == *emis) {
                    slot.emissive_candidates.push(DiffuseCandidate {
                        path: emis.clone(),
                        priority: 0,
                        stub: is_stub(emis),
                    });
                }
            }
            for spec in &info.specular_candidates {
                if !slot.specular_candidates.iter().any(|c| c.path == *spec) {
                    slot.specular_candidates.push(DiffuseCandidate {
                        path: spec.clone(),
                        priority: 0,
                        stub: is_stub(spec),
                    });
                }
            }
            if crate::material::is_disabled_aurora(info) {
                slot.diffuse.clear();
                slot.constant = None;
            } else if let DiffuseSource::RegularFallback(t) = &info.diffuse {
                slot.diffuse = vec![DiffuseCandidate {
                    path: t.clone(),
                    priority: 100,
                    stub: is_stub(t),
                }];
            } else if slot.diffuse.is_empty() {
                if let Some(t) = info.diffuse.texture() {
                    slot.diffuse.push(DiffuseCandidate {
                        path: t.to_string(),
                        priority: 0,
                        stub: is_stub(t),
                    });
                } else if let Some(c) = info.diffuse.constant_color() {
                    slot.constant = Some(c);
                } else if matches!(info.blend, Blend::Opaque | Blend::Masked)
                    && info.diffuse_tint != [1.0, 1.0, 1.0]
                {
                    slot.constant = Some(info.diffuse_tint);
                }
            }
            // Keep `SkyboxMountainSnow_Dif` attached as a secondary diffuse candidate on `Mat_MountainDistant`
            // so `render.rs` can bind both rock (`SkyboxMountain_Dif`) and snow (`SkyboxMountainSnow_Dif`) layers.
            if crate::material::is_mountain_distant_slot(path)
                && let Some(snow_tex) = info.cooked_textures.iter().find(|t| {
                    strip_package_prefix(t)
                        .eq_ignore_ascii_case(crate::material::MAT_MOUNTAIN_SNOW_TEXTURE)
                })
                && !slot.diffuse.iter().any(|c| c.path == *snow_tex)
            {
                slot.diffuse.push(DiffuseCandidate {
                    path: snow_tex.clone(),
                    priority: -10,
                    stub: is_stub(snow_tex),
                });
            }
        }
        slot
    }
}

/// The order blended instances are drawn in: farthest from `eye` first (by each instance's origin), ties in
/// `(batch, instance)` order. `items` are `(batch, instance, origin)`; the result keeps `(batch, instance)`.
pub fn back_to_front(items: &[(usize, u32, [f32; 3])], eye: [f32; 3]) -> Vec<(usize, u32)> {
    let mut keyed: Vec<(f64, usize, u32)> = items
        .iter()
        .map(|&(b, i, o)| {
            let d = [0, 1, 2].map(|k| f64::from(o[k]) - f64::from(eye[k]));
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2], b, i)
        })
        .collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    keyed.into_iter().map(|(_, b, i)| (b, i)).collect()
}

/// Owner classes whose rendered instance transforms may be updated dynamically at runtime without reallocating
/// GPU buffers (doors/movers and interactive objects; **UNVERIFIED** host policy).
pub fn is_dynamic_owner_class(owner_class: &str) -> bool {
    matches!(
        owner_class,
        "Engine.InterpActor" | "WillowGame.WillowInteractiveObject"
    )
}

/// The normal matrix of a transform from its column-major 4x4 engine matrix (`Mat4::cols`), delegating to
/// [`normal_matrix`] so dynamic transform updates match initial uploads bit-for-bit.
pub fn normal_matrix_from_cols(cols: &[[f32; 4]; 4]) -> [[f32; 3]; 3] {
    let affine = Affine {
        rows: [
            [f64::from(cols[0][0]), f64::from(cols[0][1]), f64::from(cols[0][2])],
            [f64::from(cols[1][0]), f64::from(cols[1][1]), f64::from(cols[1][2])],
            [f64::from(cols[2][0]), f64::from(cols[2][1]), f64::from(cols[2][2])],
        ],
        translation: [
            f64::from(cols[3][0]),
            f64::from(cols[3][1]),
            f64::from(cols[3][2]),
        ],
    };
    normal_matrix(&affine)
}

/// One section-instance slot inside [`DrawPlan::batches`] belonging to a dynamic-capable placement.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DynamicInstanceRef {
    /// Index into [`DrawPlan::batches`].
    pub batch: usize,
    /// Instance index inside `batches[batch].instances`.
    pub instance: usize,
}

/// Everything the renderer needs from a scene.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DrawPlan {
    pub meshes: Vec<MeshData>,
    /// The materials the batches use, first-use order.
    pub slots: Vec<MaterialSlot>,
    /// The lighting the batches bind, first-use order.
    pub lightings: Vec<LightingSlot>,
    /// Sorted by render-state order `(two_sided, mirrored, blend, material, lighting, mesh, section)`.
    pub batches: Vec<Batch>,
    /// Instance locations for dynamic-capable placements (`Engine.InterpActor` and
    /// `WillowGame.WillowInteractiveObject`), keyed by placement [`ExportKey`].
    pub dynamic_placements: DetMap<ExportKey, Vec<DynamicInstanceRef>>,
    pub stats: PlanStats,
}

/// The world transform of a placement pose (module documentation), or `None` where the boundary refuses it.
pub fn world_affine(pose: &Pose) -> Option<Affine> {
    match *pose {
        Pose::Attached { actor, component } => {
            let c = frame::Placement::new(
                component.translation,
                component.rotation,
                component.scale,
                component.scale3d,
            );
            let a = frame::Placement::new(
                actor.location,
                actor.rotation,
                actor.draw_scale,
                actor.draw_scale3d,
            );
            frame::component_to_world(&c, &a)
        }
        Pose::Collection {
            matrix,
            scale3d,
            scale,
            ..
        } => {
            let plane = |i: usize| [matrix[i], matrix[i + 1], matrix[i + 2], matrix[i + 3]];
            let m = Ue3Matrix {
                x_plane: plane(0),
                y_plane: plane(4),
                z_plane: plane(8),
                w_plane: plane(12),
            };
            // The boundary multiplies each row by an f32 scale; the product of Scale3D and scale is kept in f64 here,
            // as the tool keeps it, and applied to the unscaled rows.
            let mut affine = Affine::from_ue3_matrix(&m, [1.0, 1.0, 1.0])?;
            for (row, s) in affine.rows.iter_mut().zip(scale3d) {
                let k = f64::from(s) * f64::from(scale);
                for cell in row.iter_mut() {
                    *cell *= k;
                }
            }
            affine.is_finite().then_some(affine)
        }
    }
}

impl DrawPlan {
    /// The plan for every placement of `scene` that is not hidden, its materials by named diffuse only (stage 2).
    pub fn build(scene: &Scene) -> DrawPlan {
        Self::build_with(scene, None)
    }

    /// The plan with each material read through `library` when given (module documentation).
    pub fn build_with(scene: &Scene, library: Option<&MaterialLibrary>) -> DrawPlan {
        Self::build_lit(scene, library, None)
    }

    /// [`DrawPlan::build_with`], with the baked lighting of `lighting` when given (module documentation).
    pub fn build_lit(
        scene: &Scene,
        library: Option<&MaterialLibrary>,
        lighting: Option<&SceneLighting>,
    ) -> DrawPlan {
        Self::build_lit_excluding(scene, library, lighting, &[])
    }

    /// [`DrawPlan::build_lit`], skipping any placement whose owning sublevel matches an entry in `excluded_levels`
    /// (ASCII case-insensitive, e.g. `Sanctuary_Outer` for landed Sanctuary rendering).
    pub fn build_lit_excluding(
        scene: &Scene,
        library: Option<&MaterialLibrary>,
        lighting: Option<&SceneLighting>,
        excluded_levels: &[String],
    ) -> DrawPlan {
        let mut stats = PlanStats::default();
        let mut lightings: Vec<LightingSlot> = Vec::new();
        let mut lighting_ids: DetMap<LightingKey, u32> = DetMap::new();
        let mut meshes: Vec<MeshData> = Vec::new();
        let mut mesh_ids: DetMap<String, Option<u32>> = DetMap::new();
        let mut slots: Vec<MaterialSlot> = Vec::new();
        let mut slot_ids: DetMap<String, u32> = DetMap::new();
        let mut batches: DetMap<BatchKey, Vec<Instance>> = DetMap::new();
        let mut dynamic_entries: DetMap<ExportKey, Vec<(BatchKey, usize)>> = DetMap::new();
        let mut dynamic_batch_keys: DetSet<BatchKey> = DetSet::new();
        let door_attachment_keys = crate::doors::door_attachment_keys(scene);
        for (key, p) in scene.placements.iter() {
            stats.placements += 1;
            let level_name = scene.levels.get(key.level as usize).map(|l| l.name.as_str());
            if level_name.is_some_and(|name| {
                excluded_levels
                    .iter()
                    .any(|ex| ex.eq_ignore_ascii_case(name))
            }) {
                stats.excluded_level += 1;
                continue;
            }
            // Dynamic `Engine.InterpActor` placements hidden only by actor-level `bHidden = true` (not component
            // `HiddenGame` and not excluded by `hidden_visual_mesh`) retain a zero-scaled dynamic slot so Matinee
            // `Visibility` tracks can unhide them in place without reallocating GPU buffers (UNVERIFIED).
            let retain_hidden_interp = p.is_hidden()
                && p.owner_class == "Engine.InterpActor"
                && !p.hidden.hidden_game;
            if p.is_hidden() && !retain_hidden_interp {
                stats.hidden += 1;
                continue;
            }
            let effective = scene.effective_materials(p);
            if hidden_visual_mesh(&p.mesh, &effective, &p.path, level_name, p.is_hidden()) {
                if retain_hidden_interp {
                    stats.hidden += 1;
                } else {
                    stats.hidden_helpers += 1;
                }
                continue;
            }
            let mesh_id = match mesh_ids.get(&p.mesh) {
                Some(id) => *id,
                None => {
                    let id = match scene.meshes.get(p.mesh.as_str()).map(|m| &m.status) {
                        Some(MeshStatus::Decoded(asset)) => asset
                            .lods
                            .first()
                            .and_then(|lod| {
                                // A mesh whose light-map UV set was not read has none to apply.
                                let set = lighting.map(|l| l.uv_sets.get(p.mesh.as_str()).copied());
                                let mut data = MeshData::from_lod_with(
                                    &p.mesh,
                                    lod,
                                    set.flatten().unwrap_or(0),
                                )?;
                                if set == Some(None) {
                                    data.lightmap_uvs = false;
                                }
                                Some(data)
                            })
                            .map(|data| {
                                meshes.push(data);
                                u32::try_from(meshes.len() - 1).unwrap_or(u32::MAX)
                            }),
                        _ => None,
                    };
                    mesh_ids.insert(p.mesh.clone(), id);
                    id
                }
            };
            let Some(mesh_id) = mesh_id else {
                stats.no_mesh += 1;
                continue;
            };
            let Some(affine) = world_affine(&p.pose) else {
                stats.bad_transform += 1;
                continue;
            };
            stats.drawn += 1;
            let mirrored = affine.mirrors();
            stats.mirrored += usize::from(mirrored);
            let mut instance = Instance::new(&affine);
            if retain_hidden_interp {
                let o = instance.world.cols[3];
                instance.world = Mat4 {
                    cols: [
                        [0.0, 0.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 0.0],
                        [0.0, 0.0, 0.0, 0.0],
                        [o[0], o[1], o[2], 1.0],
                    ],
                };
            }
            let mesh = &meshes[mesh_id as usize];
            let lighting_id = match lighting.and_then(|l| l.components.get(key)) {
                Some(light) => {
                    let mut slot = LightingSlot::default();
                    match &light.light_map {
                        Some(LightMap::Texture {
                            textures,
                            scales,
                            uv_scale,
                            uv_bias,
                        }) if mesh.lightmap_uvs => {
                            slot.textures = [textures[0].clone(), textures[1].clone()];
                            stats.third_coefficient +=
                                usize::from(textures[COEFFICIENTS - 1].is_some());
                            instance.light.mode = LightMode::Texture;
                            instance.light.lightmap_rect =
                                [uv_scale[0], uv_scale[1], uv_bias[0], uv_bias[1]];
                            instance.light.scales = [scales[0], scales[1]];
                            stats.lit_texture += 1;
                        }
                        Some(LightMap::Vertex { samples, scales })
                            if samples.len() == mesh.vertices.len() =>
                        {
                            slot.samples = Some(samples.clone());
                            instance.light.mode = LightMode::Vertex;
                            instance.light.scales = [scales[0], scales[1]];
                            stats.lit_vertex += 1;
                        }
                        Some(LightMap::Texture { .. }) => stats.lightmap_no_uvs += 1,
                        Some(LightMap::Vertex { .. }) => stats.lightmap_vertex_mismatch += 1,
                        None => {}
                    }
                    if let Some(shadow) = light.shadow.as_ref().filter(|_| mesh.lightmap_uvs) {
                        slot.shadow = Some(shadow.texture.clone());
                        instance.light.shadow = if shadow.shadow_factor {
                            ShadowMode::Factor
                        } else {
                            ShadowMode::DistanceField
                        };
                        instance.light.shadow_rect = [
                            shadow.uv_scale[0],
                            shadow.uv_scale[1],
                            shadow.uv_bias[0],
                            shadow.uv_bias[1],
                        ];
                        stats.shadowed += 1;
                    } else if light.shadow.is_some() {
                        stats.shadow_no_uvs += 1;
                    }
                    if let Some(colors) = &light.override_colors
                        && colors.len() == mesh.vertices.len()
                    {
                        slot.override_colors = Some(colors.clone());
                    }
                    if slot == LightingSlot::default() {
                        None
                    } else if slot.samples.is_some() || slot.override_colors.is_some() {
                        // Per-vertex samples and per-instance override vertex colours belong to this component alone;
                        // keep any texture light map and shadow map on the same slot intact.
                        lightings.push(slot);
                        Some(u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX))
                    } else {
                        let id = (
                            slot.textures[0].clone(),
                            slot.textures[1].clone(),
                            slot.shadow.clone(),
                        );
                        Some(*lighting_ids.entry(id).or_insert_with(|| {
                            lightings.push(slot);
                            u32::try_from(lightings.len() - 1).unwrap_or(u32::MAX)
                        }))
                    }
                }
                None => None,
            };
            if matches!(instance.light.shadow, ShadowMode::None)
                && lighting.is_some_and(|l| l.is_sun_occluded(key))
            {
                instance.light.shadow = ShadowMode::Occluded;
                stats.sun_occluded += 1;
            }
            for (slot, range) in mesh.sections.iter().enumerate() {
                if range.index_count == 0 {
                    stats.empty_sections += 1;
                    continue;
                }
                let path = effective
                    .get(slot)
                    .and_then(|m| m.as_deref())
                    .or_else(|| {
                        fallback_unassigned_section_material(scene, &p.mesh, slot, &effective)
                    });
                let material = path.and_then(|m| scene.materials.get(m).map(|sm| (m, sm)));
                let index = material.map(|(m, sm)| {
                    *slot_ids.entry(m.to_string()).or_insert_with(|| {
                        slots.push(MaterialSlot::new(m, sm, library));
                        u32::try_from(slots.len() - 1).unwrap_or(u32::MAX)
                    })
                });
                let made = index.and_then(|i| slots.get(i as usize));
                match (path, made) {
                    (None, _) => stats.untextured_no_material += 1,
                    (Some(_), None) => stats.untextured_unknown_material += 1,
                    (Some(_), Some(m)) if m.sky.is_some() => {}
                    (Some(_), Some(m)) if m.constant.is_some() => stats.constant_coloured += 1,
                    (Some(_), Some(m)) if m.diffuse.is_empty() => stats.untextured_no_diffuse += 1,
                    (Some(p_mat), Some(m)) => {
                        let named =
                            material.is_some_and(|(_, sm)| !diffuse_candidates(sm).is_empty());
                        let replaced_regular = library
                            .and_then(|l| l.materials.get(p_mat))
                            .is_some_and(|i| matches!(i.diffuse, DiffuseSource::RegularFallback(_)));
                        if (replaced_regular || !named) && !m.diffuse.is_empty() {
                            stats.fallback_textured += 1;
                        }
                    }
                }
                match made {
                    Some(m) if m.sky.is_some() => stats.sky_instances += 1,
                    Some(m) => stats.by_blend[blend_index(m.blend)] += 1,
                    None => stats.by_blend[blend_index(Blend::Opaque)] += 1,
                }
                if made.is_some_and(|m| {
                    matches!(
                        m.blend,
                        Blend::Translucent | Blend::Additive | Blend::Modulate
                    ) && m.sky.is_none()
                        && m.constant.is_none()
                        && m.diffuse.is_empty()
                }) {
                    stats.blended_skipped += 1;
                    continue;
                }
                let two_sided = library
                    .and_then(|l| path.and_then(|m| l.materials.get(m)))
                    .and_then(|i| i.two_sided)
                    .or_else(|| material.and_then(|(_, sm)| sm.two_sided))
                    .unwrap_or(true);
                let batch = BatchKey {
                    mesh: mesh_id,
                    section: u32::try_from(slot).unwrap_or(u32::MAX),
                    material: index,
                    lighting: lighting_id,
                    two_sided,
                    mirrored,
                };
                let list = batches.entry(batch).or_default();
                let instance_index = list.len();
                list.push(instance);
                if is_dynamic_owner_class(&p.owner_class) || door_attachment_keys.contains(key) {
                    dynamic_batch_keys.insert(batch);
                    dynamic_entries
                        .entry(*key)
                        .or_default()
                        .push((batch, instance_index));
                }
                stats.instances += 1;
            }
        }
        let mesh_bounds: Vec<Option<([f32; 3], [f32; 3])>> =
            meshes.iter().map(MeshData::local_bounds).collect();
        let mut batch_vec: Vec<Batch> = batches
            .into_iter()
            .map(|(key, instances)| {
                let is_sky = key
                    .material
                    .and_then(|m| slots.get(m as usize))
                    .is_some_and(|s| s.sky.is_some());
                let is_dynamic = dynamic_batch_keys.contains(&key);
                let bounds = if is_sky || is_dynamic {
                    None
                } else {
                    let local = mesh_bounds.get(key.mesh as usize).copied().flatten();
                    instances_world_bounds(local, &instances)
                };
                Batch {
                    key,
                    instances,
                    bounds,
                }
            })
            .collect();
        // Group batches by render-state hierarchy (pipeline sidedness/mirroring, blend mode, material slot,
        // lighting slot, mesh buffers, section) to minimize GPU state switches in the render pass.
        batch_vec.sort_by_key(|b| {
            let blend_rank = b
                .key
                .material
                .and_then(|m| slots.get(m as usize))
                .map_or(0usize, |s| blend_index(s.blend));
            (
                b.key.two_sided,
                b.key.mirrored,
                blend_rank,
                b.key.material,
                b.key.lighting,
                b.key.mesh,
                b.key.section,
            )
        });
        let mut batch_indices: DetMap<BatchKey, usize> = DetMap::new();
        for (idx, b) in batch_vec.iter().enumerate() {
            batch_indices.insert(b.key, idx);
        }
        let mut dynamic_placements: DetMap<ExportKey, Vec<DynamicInstanceRef>> = DetMap::new();
        for (export_key, refs) in dynamic_entries {
            let mapped: Vec<DynamicInstanceRef> = refs
                .into_iter()
                .filter_map(|(bk, instance)| {
                    batch_indices
                        .get(&bk)
                        .copied()
                        .map(|batch| DynamicInstanceRef { batch, instance })
                })
                .collect();
            if !mapped.is_empty() {
                dynamic_placements.insert(export_key, mapped);
            }
        }
        let mut plan = DrawPlan {
            meshes,
            slots,
            lightings,
            batches: batch_vec,
            dynamic_placements,
            stats,
        };
        if let Some(lib) = library
            && !lib.decals.is_empty()
        {
            append_allowlisted_decal_quads(&mut plan, &lib.decals, excluded_levels);
        }
        plan
    }
}

/// Builds a unit decal quad mesh in local XY (`[-0.5, +0.5]^2`, normal `+Z`) with UV tiling/offset.
fn build_decal_quad_mesh(
    name: &str,
    tile_x: f32,
    tile_y: f32,
    offset_x: f32,
    offset_y: f32,
) -> MeshData {
    let tx = if tile_x.is_finite() && tile_x.abs() > 1e-4 {
        tile_x
    } else {
        1.0
    };
    let ty = if tile_y.is_finite() && tile_y.abs() > 1e-4 {
        tile_y
    } else {
        1.0
    };
    let ox = if offset_x.is_finite() { offset_x } else { 0.0 };
    let oy = if offset_y.is_finite() { offset_y } else { 0.0 };
    let corners = [
        ([-0.5, -0.5, 0.0], [ox, oy]),
        ([0.5, -0.5, 0.0], [ox + tx, oy]),
        ([0.5, 0.5, 0.0], [ox + tx, oy + ty]),
        ([-0.5, 0.5, 0.0], [ox, oy + ty]),
    ];
    let vertices = corners
        .map(|(position, uv)| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            uv,
            lightmap_uv: uv,
        })
        .to_vec();
    MeshData {
        path: name.to_string(),
        vertices,
        indices: vec![0, 1, 2, 0, 2, 3],
        sections: vec![SectionRange {
            first_index: 0,
            index_count: 6,
        }],
        lightmap_uvs: false,
    }
}

/// Builds an orthonormal world-space [`Instance`] projecting `decal` onto its hit surface, shifted
/// forward by [`DECAL_SURFACE_BIAS_UU`] along `hit_normal` to prevent reverse-Z fighting (`UNVERIFIED`).
///
/// Refuses non-allowlisted decal materials (default-deny), non-finite coordinates, degenerate normals,
/// or out-of-bounds dimensions.
pub fn build_decal_quad_instance(decal: &DecalProjection) -> Option<Instance> {
    if !is_allowlisted_decal_material(&decal.material) {
        return None;
    }
    if !(decal.width.is_finite()
        && decal.height.is_finite()
        && decal.width > 1e-2
        && decal.height > 1e-2
        && decal.width <= DECAL_MAX_DIMENSION_UU
        && decal.height <= DECAL_MAX_DIMENSION_UU)
    {
        return None;
    }
    if !decal.hit_location.iter().all(|v| v.is_finite())
        || !decal.hit_normal.iter().all(|v| v.is_finite())
        || !decal.hit_tangent.iter().all(|v| v.is_finite())
        || !decal.hit_binormal.iter().all(|v| v.is_finite())
    {
        return None;
    }
    let dot3 = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross3 = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let norm3 = |v: [f64; 3]| -> Option<[f64; 3]> {
        let l2 = dot3(v, v);
        if !(l2.is_finite() && l2 > 1e-10) {
            return None;
        }
        let inv = 1.0 / sqrt_f64(l2);
        Some([v[0] * inv, v[1] * inv, v[2] * inv])
    };

    let n = norm3(decal.hit_normal.map(f64::from))?;
    let raw_t = decal.hit_tangent.map(f64::from);
    let t_dot_n = dot3(raw_t, n);
    let t_proj = [
        raw_t[0] - n[0] * t_dot_n,
        raw_t[1] - n[1] * t_dot_n,
        raw_t[2] - n[2] * t_dot_n,
    ];
    let mut t = norm3(t_proj).or_else(|| {
        let up = if n[2].abs() > 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        norm3(cross3(up, n))
    })?;
    let raw_b = decal.hit_binormal.map(f64::from);
    let b_dot_n = dot3(raw_b, n);
    let b_dot_t = dot3(raw_b, t);
    let b_proj = [
        raw_b[0] - n[0] * b_dot_n - t[0] * b_dot_t,
        raw_b[1] - n[1] * b_dot_n - t[1] * b_dot_t,
        raw_b[2] - n[2] * b_dot_n - t[2] * b_dot_t,
    ];
    let mut b = norm3(b_proj).or_else(|| norm3(cross3(n, t)))?;

    if decal.decal_rotation_deg.is_finite() && decal.decal_rotation_deg.abs() > 1e-4 {
        let rad = f64::from(decal.decal_rotation_deg) * (std::f64::consts::PI / 180.0);
        let c = cos_f64(rad);
        let s = sin_f64(rad);
        let t_rot = [
            t[0] * c + b[0] * s,
            t[1] * c + b[1] * s,
            t[2] * c + b[2] * s,
        ];
        let b_rot = [
            -t[0] * s + b[0] * c,
            -t[1] * s + b[1] * c,
            -t[2] * s + b[2] * c,
        ];
        t = t_rot;
        b = b_rot;
    }

    let w = f64::from(decal.width);
    let h = f64::from(decal.height);
    let bias = f64::from(DECAL_SURFACE_BIAS_UU);
    let center = [
        f64::from(decal.hit_location[0]) + n[0] * bias,
        f64::from(decal.hit_location[1]) + n[1] * bias,
        f64::from(decal.hit_location[2]) + n[2] * bias,
    ];
    let affine = Affine {
        rows: [
            [t[0] * w, t[1] * w, t[2] * w],
            [b[0] * h, b[1] * h, b[2] * h],
            n,
        ],
        translation: center,
    };
    if !affine.is_finite() {
        return None;
    }
    Some(Instance::new(&affine))
}

/// Appends allowlisted `DecalActor` projection quads to `plan` (default-deny for unverified decal
/// materials, skipping any decal whose owning sublevel matches `excluded_levels`; `UNVERIFIED`).
/// Returns the number of decal quad instances appended.
pub fn append_allowlisted_decal_quads(
    plan: &mut DrawPlan,
    decals: &[DecalProjection],
    excluded_levels: &[String],
) -> usize {
    if decals.is_empty() {
        return 0;
    }
    let mut unit_mesh_id: Option<u32> = None;
    let mut slot_by_key: DetMap<(String, String), u32> = DetMap::new();
    let mut grouped: DetMap<(u32, u32), Vec<Instance>> = DetMap::new();
    let mut appended = 0usize;

    for decal in decals {
        if excluded_levels
            .iter()
            .any(|ex| ex.eq_ignore_ascii_case(&decal.level))
        {
            continue;
        }
        if decal.texture.is_empty() {
            continue;
        }
        let Some(inst) = build_decal_quad_instance(decal) else {
            continue;
        };
        let default_uv = (decal.tile_x - 1.0).abs() < 1e-4
            && (decal.tile_y - 1.0).abs() < 1e-4
            && decal.offset_x.abs() < 1e-4
            && decal.offset_y.abs() < 1e-4;
        let mesh_id = if default_uv {
            *unit_mesh_id.get_or_insert_with(|| {
                plan.meshes.push(build_decal_quad_mesh(
                    "OpenWillow.DecalQuad.Unit",
                    1.0,
                    1.0,
                    0.0,
                    0.0,
                ));
                u32::try_from(plan.meshes.len() - 1).unwrap_or(u32::MAX)
            })
        } else {
            plan.meshes.push(build_decal_quad_mesh(
                "OpenWillow.DecalQuad.Tiled",
                decal.tile_x,
                decal.tile_y,
                decal.offset_x,
                decal.offset_y,
            ));
            u32::try_from(plan.meshes.len() - 1).unwrap_or(u32::MAX)
        };
        let mat_key = (
            decal.material.to_ascii_lowercase(),
            decal.texture.to_ascii_lowercase(),
        );
        let slot_id = *slot_by_key.entry(mat_key).or_insert_with(|| {
            plan.slots.push(MaterialSlot {
                path: decal.material.clone(),
                diffuse: vec![DiffuseCandidate {
                    path: decal.texture.clone(),
                    priority: 100,
                    stub: is_stub(&decal.texture),
                }],
                constant: None,
                blend: Blend::Translucent,
                unlit: true,
                clip: DEFAULT_CLIP,
                sky: None,
                normal_candidates: Vec::new(),
                emissive_candidates: Vec::new(),
                specular_candidates: Vec::new(),
                diffuse_tint: [1.0, 1.0, 1.0],
                emissive_color: [0.0, 0.0, 0.0],
                specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                specular_power: DEFAULT_SPECULAR_POWER,
                snow_overlay: [0.0, 0.0, 0.0, 0.0],
            });
            u32::try_from(plan.slots.len() - 1).unwrap_or(u32::MAX)
        });
        grouped.entry((mesh_id, slot_id)).or_default().push(inst);
        appended += 1;
    }

    for ((mesh_id, slot_id), instances) in grouped {
        let local = plan
            .meshes
            .get(mesh_id as usize)
            .and_then(MeshData::local_bounds);
        let bounds = instances_world_bounds(local, &instances);
        plan.batches.push(Batch {
            key: BatchKey {
                mesh: mesh_id,
                section: 0,
                material: Some(slot_id),
                lighting: None,
                two_sided: true,
                mirrored: false,
            },
            instances,
            bounds,
        });
    }
    appended
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod l6_7_tests {
    use super::*;
    use crate::lightmap::{ComponentLight, LightMap, SceneLighting, ShadowMap};
    use crate::scene::{
        ActorPose, ComponentPose, HiddenFlags, MaterialStatus, MeshStatus, Placement, Scene,
        SceneAssets, SceneMaterial, SceneMesh,
    };
    use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use ow_core::units::Rotator;

    fn synth_scene_with_three_placements() -> (Scene, ExportKey, ExportKey, ExportKey) {
        let mut s = Scene::empty("Synth_P", SceneAssets::new(std::path::PathBuf::new()));
        let mut lod = MeshLod::default();
        for (pos, uv) in [
            ([0.0, 0.0, 0.0], [0.0, 0.0]),
            ([10.0, 0.0, 0.0], [1.0, 0.0]),
            ([0.0, 10.0, 0.0], [0.0, 1.0]),
        ] {
            let mut v = MeshVertex::default();
            v.position = pos;
            v.normal = [0.0, 0.0, 1.0];
            v.uvs = vec![uv, uv];
            lod.vertices.push(v);
        }
        lod.indices = vec![0, 1, 2];
        let mut sec = MeshSection::default();
        sec.face_count = 1;
        sec.max_vertex = 2;
        lod.sections.push(sec);
        let mut asset = MeshAsset::default();
        asset.lods.push(lod);
        s.meshes.insert("Meshes.IcePlate".into(), SceneMesh {
            status: MeshStatus::Decoded(asset),
            holder: None,
            section_materials: vec![Some("Mats.Ice".into())],
        });
        s.materials.insert("Mats.Ice".into(), SceneMaterial {
            class: "Engine.MaterialInstanceConstant".into(),
            parent: None,
            textures: Vec::new(),
            two_sided: Some(false),
            status: MaterialStatus::Read,
        });
        let pose = |x: f32| Pose::Attached {
            actor: ActorPose {
                location: [x, 0.0, 0.0],
                rotation: Rotator::new(0, 0, 0),
                draw_scale: 1.0,
                draw_scale3d: [1.0; 3],
            },
            component: ComponentPose {
                translation: [0.0; 3],
                rotation: Rotator::new(0, 0, 0),
                scale: 1.0,
                scale3d: [1.0; 3],
            },
        };
        let mk_p = |x: f32| Placement {
            path: format!("TheWorld.PersistentLevel.StaticMeshActor_{x}.StaticMeshComponent_0"),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Meshes.IcePlate".into(),
            pose: pose(x),
            hidden: HiddenFlags { hidden_game: false, owner_hidden: false },
            materials: Vec::new(),
        };
        let k1 = ExportKey { level: 0, export: 1 };
        let k2 = ExportKey { level: 0, export: 2 };
        let k3 = ExportKey { level: 0, export: 3 };
        s.placements.insert(k1, mk_p(0.0));
        s.placements.insert(k2, mk_p(100.0));
        s.placements.insert(k3, mk_p(200.0));
        (s, k1, k2, k3)
    }

    #[test]
    fn lighting_slot_preserves_override_colors_alongside_texture_lightmap_and_shadow() {
        let (s, k1, k2, k3) = synth_scene_with_three_placements();
        let mut l = SceneLighting::default();
        l.uv_sets.insert("Meshes.IcePlate".into(), 1);
        let tex_lm = || LightMap::Texture {
            textures: [Some("lightmap:Synth_P.Env".into()), Some("lightmap:Synth_P.Bounce".into()), None],
            scales: [[1.0; 3], [2.0; 3], [0.0; 3]],
            uv_scale: [0.5, 0.5],
            uv_bias: [0.0, 0.0],
        };
        let shad = || ShadowMap {
            texture: "lightmap:Synth_P.Shadow".into(),
            uv_scale: [1.0, 1.0],
            uv_bias: [0.0, 0.0],
            shadow_factor: false,
        };
        let bgra = vec![[10, 20, 30, 255], [40, 50, 60, 200], [70, 80, 90, 100]];
        // k1: texture lightmap + shadow + matching-length override_colors -> dedicated slot preserving all three!
        l.components.insert(k1, ComponentLight {
            light_map: Some(tex_lm()),
            shadow: Some(shad()),
            override_colors: Some(bgra.clone()),
        });
        // k2: same texture lightmap + shadow, NO override_colors -> separate shared slot with override_colors == None!
        l.components.insert(k2, ComponentLight {
            light_map: Some(tex_lm()),
            shadow: Some(shad()),
            override_colors: None,
        });
        // k3: override_colors ONLY (no lightmap/shadow) with wrong length (2 != 3) -> dropped cleanly (no slot).
        l.components.insert(k3, ComponentLight {
            light_map: None,
            shadow: None,
            override_colors: Some(vec![[1, 2, 3, 4]; 2]),
        });

        let plan = DrawPlan::build_lit(&s, None, Some(&l));
        assert_eq!(plan.lightings.len(), 2);
        let with_ov = plan.lightings.iter().find(|slot| slot.override_colors.is_some()).unwrap();
        assert_eq!(with_ov.override_colors.as_ref(), Some(&bgra));
        assert_eq!(with_ov.textures, [Some("lightmap:Synth_P.Env".into()), Some("lightmap:Synth_P.Bounce".into())]);
        assert_eq!(with_ov.shadow.as_deref(), Some("lightmap:Synth_P.Shadow"));

        let without_ov = plan.lightings.iter().find(|slot| slot.override_colors.is_none()).unwrap();
        assert_eq!(without_ov.textures, with_ov.textures);
        assert_eq!(without_ov.shadow, with_ov.shadow);
    }

    #[test]
    fn lighting_slot_retained_for_override_colors_without_lightmap() {
        let (s, k1, _, _) = synth_scene_with_three_placements();
        let mut l = SceneLighting::default();
        let bgra = vec![[255, 128, 64, 255], [10, 20, 30, 255], [0, 0, 0, 255]];
        l.components.insert(k1, ComponentLight {
            light_map: None,
            shadow: None,
            override_colors: Some(bgra.clone()),
        });
        let plan = DrawPlan::build_lit(&s, None, Some(&l));
        assert_eq!(plan.lightings.len(), 1);
        assert_eq!(plan.lightings[0].override_colors, Some(bgra));
        assert_eq!(plan.lightings[0].textures, [None, None]);
        assert_eq!(plan.lightings[0].shadow, None);
    }

    #[test]
    fn b_hidden_dynamic_interp_actor_retains_zero_scaled_dynamic_slot() {
        let (mut s, k1, k2, _) = synth_scene_with_three_placements();
        let interp = s.placements.get_mut(&k1).unwrap();
        interp.path = "TheWorld.PersistentLevel.InterpActor_7.StaticMeshComponent_0".into();
        interp.owner_class = "Engine.InterpActor".into();
        interp.hidden = HiddenFlags { hidden_game: false, owner_hidden: true };

        let hidden_static = s.placements.get_mut(&k2).unwrap();
        hidden_static.hidden = HiddenFlags { hidden_game: false, owner_hidden: true };

        let plan = DrawPlan::build(&s);
        assert!(plan.dynamic_placements.contains_key(&k1), "bHidden InterpActor must retain dynamic slot");
        assert!(!plan.dynamic_placements.contains_key(&k2));
        assert_eq!(plan.stats.hidden, 1, "only static hidden placement is skipped");
        let r = plan.dynamic_placements[&k1][0];
        let inst = plan.batches[r.batch].instances[r.instance];
        assert_eq!(inst.world.cols[0], [0.0; 4]);
        assert_eq!(inst.world.cols[1], [0.0; 4]);
        assert_eq!(inst.world.cols[2], [0.0; 4]);
    }

    #[test]
    fn sun_occluded_sets_shadow_mode_occluded_without_overriding_shadow_map() {
        let (s, k1, k2, k3) = synth_scene_with_three_placements();
        let mut l = SceneLighting::default();
        l.uv_sets.insert("Meshes.IcePlate".into(), 1);
        // k1: FLightMap1D indoor wall, no shadow map, sun_occluded -> ShadowMode::Occluded.
        l.components.insert(
            k1,
            ComponentLight {
                light_map: Some(LightMap::Vertex {
                    samples: vec![[20, 90, 220, 0, 0, 0, 0, 0]; 3],
                    scales: [[1.0; 3], [0.0; 3], [0.0; 3]],
                }),
                shadow: None,
                override_colors: None,
            },
        );
        l.sun_occluded.insert(k1);
        // k2: has an explicit sun ShadowMap2D -> ShadowMode::DistanceField wins even if marked.
        l.components.insert(
            k2,
            ComponentLight {
                light_map: None,
                shadow: Some(ShadowMap {
                    texture: "lightmap:Synth_P.Shadow".into(),
                    uv_scale: [1.0, 1.0],
                    uv_bias: [0.0, 0.0],
                    shadow_factor: false,
                }),
                override_colors: None,
            },
        );
        l.sun_occluded.insert(k2);
        // k3: outdoor placement, no shadow map, NOT sun_occluded -> ShadowMode::None.
        l.components.insert(
            k3,
            ComponentLight {
                light_map: None,
                shadow: None,
                override_colors: None,
            },
        );

        let plan = DrawPlan::build_lit(&s, None, Some(&l));
        assert_eq!(plan.stats.sun_occluded, 1);
        assert_eq!(plan.stats.shadowed, 1);
        assert_eq!(plan.stats.lit_vertex, 1);

        let mut occluded_count = 0usize;
        let mut df_count = 0usize;
        let mut none_count = 0usize;
        for b in &plan.batches {
            for inst in &b.instances {
                match inst.light.shadow {
                    ShadowMode::Occluded => {
                        assert_eq!(inst.light.mode, LightMode::Vertex);
                        occluded_count += 1;
                    }
                    ShadowMode::DistanceField => df_count += 1,
                    ShadowMode::None => none_count += 1,
                    other => panic!("unexpected shadow mode {other:?}"),
                }
            }
        }
        assert_eq!((occluded_count, df_count, none_count), (1, 1, 1));
    }

    #[test]
    fn flash_menu_background_mesh_is_hidden_cleanly() {
        assert!(hidden_visual_mesh(
            HIDDEN_FLASH_MENU_BACKGROUND_MESH,
            &[Some("FX_Shared_Mesh.Materials.Mat_FlashMenuBaseBackground".into())],
            "TheWorld.PersistentLevel.StaticMeshActor_1.StaticMeshComponent_1",
            Some("Sanctuary_P"),
            false,
        ));
        assert!(hidden_visual_mesh(
            "Sanctuary_P:FX_Shared_Mesh.Meshes.FlashMenuBackground",
            &[],
            "TheWorld.PersistentLevel.StaticMeshActor_2.StaticMeshComponent_2",
            None,
            false,
        ));
        // Unrelated regular mesh is unaffected.
        assert!(!hidden_visual_mesh(
            "Prop_SancBuildings.Meshes.SancWall_01",
            &[Some("Prop_SancBuildings.Material.Mati_SancBuild1a".into())],
            "TheWorld.PersistentLevel.StaticMeshActor_3.StaticMeshComponent_3",
            Some("Sanctuary_P"),
            false,
        ));
    }

    #[test]
    fn master_world_slot_packs_vcolor_flag_and_mountain_distant_attaches_snow_tex() {
        use crate::material::{
            MAT_MOUNTAIN_DISTANT_PATH, MAT_MOUNTAIN_ROCK_TEXTURE, MAT_MOUNTAIN_SNOW_TEXTURE,
            MASTER_WORLD_PATH, MaterialInfo, MaterialLibrary,
            unpack_specular_power_and_master_world,
        };

        let (mut s, _, _, _) = synth_scene_with_three_placements();
        s.materials.insert(
            "Prop_SancBuildings_02.Material.Mati_Wall".into(),
            SceneMaterial {
                class: "Engine.MaterialInstanceConstant".into(),
                parent: Some(MASTER_WORLD_PATH.into()),
                textures: Vec::new(),
                two_sided: Some(false),
                status: MaterialStatus::Read,
            },
        );
        s.materials.insert(
            MAT_MOUNTAIN_DISTANT_PATH.into(),
            SceneMaterial {
                class: "Engine.Material".into(),
                parent: None,
                textures: Vec::new(),
                two_sided: Some(true),
                status: MaterialStatus::Read,
            },
        );

        let mut lib = MaterialLibrary::default();
        let mut mw_info = MaterialInfo::empty();
        mw_info.base = Some(MASTER_WORLD_PATH.into());
        mw_info.blend = Blend::Opaque;
        mw_info.specular_power = 32.0;
        lib.materials
            .insert("Prop_SancBuildings_02.Material.Mati_Wall".into(), mw_info);

        let mut md_info = MaterialInfo::empty();
        md_info.base = Some(MAT_MOUNTAIN_DISTANT_PATH.into());
        md_info.blend = Blend::Opaque;
        md_info.diffuse = DiffuseSource::InspectedFallback(MAT_MOUNTAIN_ROCK_TEXTURE.into());
        md_info.cooked_textures = vec![
            MAT_MOUNTAIN_SNOW_TEXTURE.into(),
            MAT_MOUNTAIN_ROCK_TEXTURE.into(),
        ];
        lib.materials
            .insert(MAT_MOUNTAIN_DISTANT_PATH.into(), md_info);

        let mw_slot = MaterialSlot::new(
            "Prop_SancBuildings_02.Material.Mati_Wall",
            s.materials
                .get("Prop_SancBuildings_02.Material.Mati_Wall")
                .unwrap(),
            Some(&lib),
        );
        assert_eq!(
            unpack_specular_power_and_master_world(mw_slot.specular_power),
            (32.0, true)
        );

        let md_slot = MaterialSlot::new(
            MAT_MOUNTAIN_DISTANT_PATH,
            s.materials.get(MAT_MOUNTAIN_DISTANT_PATH).unwrap(),
            Some(&lib),
        );
        assert_eq!(md_slot.diffuse.len(), 2);
        assert_eq!(md_slot.diffuse[0].path, MAT_MOUNTAIN_ROCK_TEXTURE);
        assert_eq!(md_slot.diffuse[1].path, MAT_MOUNTAIN_SNOW_TEXTURE);
        assert_eq!(
            pick_from(&md_slot.diffuse, &|_| true).map(|c| c.path.as_str()),
            Some(MAT_MOUNTAIN_ROCK_TEXTURE)
        );
    }

    #[test]
    fn allowlisted_decal_projection_accepts_grafitto_and_default_denies_unverified() {
        let (s, _, _, _) = synth_scene_with_three_placements();
        let mut plan = DrawPlan::build(&s);
        let base_batches = plan.batches.len();

        let allowlisted = DecalProjection {
            level: "Synth_P".into(),
            material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
            texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
            hit_location: [100.0, 200.0, 50.0],
            hit_normal: [-1.0, 0.0, 0.0],
            hit_tangent: [0.0, 1.0, 0.0],
            hit_binormal: [0.0, 0.0, 1.0],
            width: 320.0,
            height: 180.0,
            tile_x: 1.0,
            tile_y: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            decal_rotation_deg: 0.0,
        };
        let denied = DecalProjection {
            material: "Prop_Decals.DMat_WallConcrete_02".into(),
            ..allowlisted.clone()
        };
        let degenerate = DecalProjection {
            hit_normal: [0.0, 0.0, 0.0],
            ..allowlisted.clone()
        };
        let excluded_level = DecalProjection {
            level: "Synth_Outer".into(),
            ..allowlisted.clone()
        };

        assert!(is_allowlisted_decal_material(
            "Sanctuary_P:Prop_Decals.DMat_GrafittoBurrito"
        ));
        assert!(!is_allowlisted_decal_material("Prop_Decals.DMat_WallConcrete_02"));

        let added = append_allowlisted_decal_quads(
            &mut plan,
            &[allowlisted, denied, degenerate, excluded_level],
            &["Synth_Outer".into()],
        );
        assert_eq!(added, 1, "only the valid allowlisted decal must be appended");
        assert_eq!(plan.batches.len(), base_batches + 1);

        let batch = plan.batches.last().unwrap();
        assert_eq!(batch.instances.len(), 1);
        let inst = &batch.instances[0];
        // Center shifted forward along hit_normal (-X) by DECAL_SURFACE_BIAS_UU.
        let center = inst.world.apply([0.0, 0.0, 0.0, 1.0]);
        assert!((center[0] - (100.0 - DECAL_SURFACE_BIAS_UU)).abs() < 1e-4);
        assert!((center[1] - 200.0).abs() < 1e-4);
        assert!((center[2] - 50.0).abs() < 1e-4);
        // Local (+0.5, +0.5, 0) maps to +half_width * tangent (+Y) and +half_height * binormal (+Z).
        let corner = inst.world.apply([0.5, 0.5, 0.0, 1.0]);
        assert!((corner[1] - 360.0).abs() < 1e-3);
        assert!((corner[2] - 140.0).abs() < 1e-3);
        let slot = &plan.slots[batch.key.material.unwrap() as usize];
        assert_eq!(slot.blend, Blend::Translucent);
        assert!(slot.unlit);
    }
}
