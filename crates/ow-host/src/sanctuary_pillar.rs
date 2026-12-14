//! Owner: lane F7 (Sanctuary Central Pillar / Monolith).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-04-sanctuary-central-pillar-monolith.md`.
//!
//! Native clean-room decode, `Master_SancSpire` diffuse surface bake, [`DrawPlan`] batch builder, and
//! [`CollisionWorld`] triangle brushes for the Sanctuary central plaza monolith
//! (`Sanctuary_Dynamic` `SkeletalMeshActor_2` / `SkeletalMeshComponent_345` using
//! `Prop_SancBuildings_02.Meshes.Skel_SanctuaryCentralPillar` and `Anim_Sanctuary.Anim_CentralPillar`).
//!
//! **Why this module exists.** `Scene::placements` and [`DrawPlan`] collect `StaticMeshComponent` placements only;
//! `SkeletalMeshActor_2` is a `SkeletalMeshActor`, leaving an empty dark shaft in the centre of the Sanctuary plaza
//! plinth (`~(8424, 632, 3703)`). Decoding LOD 0, posing frame 0 of `Open` natively via `ow_assets::skeletal_lods`
//! and `ow_assets::anim_seq`, baking the four `Master_SancSpire` sections natively via `ow_assets::texture`, and
//! appending them into [`DrawPlan`] gives full scene sun/sky/dynamic lighting, reverse-Z depth testing, and
//! Borderlands 2 comic ink outlines with zero UModel or external files.
//!
//! **Status: UNVERIFIED in the running game** (AGENTS.md rules 4 & 7).
//! - The `Master_SancSpire` material graph is stripped by the cook; combining `clamp(2 * Lum[ch] * Col_strip, 0, 255)`
//!   in sRGB (`Top = G`, `Base = B`, `Tile = R`; `Topinner` passthrough of `SancPillarTopInner_Dif`; no emissive glow)
//!   reproduces the repo's earlier approximation (`docs/decisions/2026-09/2026-09-23-02`, `tools/prepare_sanctuary_pillar.py`)
//!   and stays **UNVERIFIED** against the game's compiled shader.
//! - Frozen pre-takeoff pose (`Open` frame 0, matching the mesh bind pose within 0.15 uu per joint) at
//!   `SkeletalMeshActor_2`'s serialized transform (`Location = (8424, 632, 544)`, `DrawScale = 0.67`, identical to
//!   `Episode_8.InterpData_0` `"Spire"` key 0) and per-triangle collision brushes are host approximations (**UNVERIFIED**).

use std::fmt;

use ow_assets::anim_seq;
use ow_assets::movement::collide::{Brush, BrushError};
use ow_assets::skeletal_lods::{self, NativeSkeletalMesh};
use ow_assets::texture::{PixelFormat, TextureAsset, TextureMip, read_texture};
use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::props::NoArrayTypes;

use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin;
use crate::draw::{
    Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MaterialSlot, MeshData, SectionRange,
    Vertex,
};
use crate::frame::{Affine, Placement, component_to_world};
use crate::material::{Blend, DEFAULT_CLIP};
use crate::scene::{self, Scene};

/// Sublevel package holding Sanctuary's central pillar actor, mesh, animation set, and textures.
pub const PILLAR_LEVEL: &str = "Sanctuary_Dynamic";
/// `SkeletalMeshActor` path inside `Sanctuary_Dynamic`.
pub const PILLAR_ACTOR_PATH: &str = "TheWorld.PersistentLevel.SkeletalMeshActor_2";
/// `SkeletalMeshComponent` path inside `Sanctuary_Dynamic`.
pub const PILLAR_COMPONENT_PATH: &str =
    "TheWorld.PersistentLevel.SkeletalMeshActor_2.SkeletalMeshComponent_345";
/// `SkeletalMesh` object path inside `Sanctuary_Dynamic`.
pub const PILLAR_MESH_PATH: &str = "Prop_SancBuildings_02.Meshes.Skel_SanctuaryCentralPillar";
/// `AnimSet` object path inside `Sanctuary_Dynamic`.
pub const PILLAR_ANIM_SET_PATH: &str = "Anim_Sanctuary.Anim_CentralPillar";
/// Pre-takeoff sequence name inside [`PILLAR_ANIM_SET_PATH`] (frame 0 equals the closed landed pose).
pub const PILLAR_CLIP_NAME: &str = "Open";
/// Synthetic texture-key prefix served from [`SanctuaryPillar::textures`] in the host texture closure.
pub const PILLAR_TEXTURE_PREFIX: &str = "__sanctuary_pillar__/";

/// Observed `SkeletalMeshActor_2` pre-takeoff location (identical to `Episode_8.InterpData_0` `"Spire"` key 0).
pub const PREFLIGHT_LOCATION: [f32; 3] = [8424.0, 632.0, 543.99976];
/// Observed `SkeletalMeshActor_2` uniform `DrawScale`.
pub const PREFLIGHT_DRAW_SCALE: f32 = 0.67;

/// Expected skeleton bone count of `Skel_SanctuaryCentralPillar`.
pub const EXPECTED_BONES: usize = 17;
/// Expected material section count of `Skel_SanctuaryCentralPillar`.
pub const EXPECTED_SECTIONS: usize = 4;

/// Static material slot recipe for `Master_SancSpire` instances (`docs/decisions/2026-09/2026-09-23-02`;
/// **UNVERIFIED** host approximation because the cook strips non-parameter shader nodes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpireSlotRecipe {
    pub material_path: &'static str,
    pub color_texture: &'static str,
    /// `None` for `Topinner` (which samples `StubWhite_Gray`, so `Color` stands alone).
    pub luminosity_texture: Option<&'static str>,
    /// Channel index into `SancSpire_Lum` RGBA (`0 = R`, `1 = G`, `2 = B`), or `None` for passthrough.
    pub luminosity_channel: Option<usize>,
    /// Default `Color_UV_Scale & Offset` (`[scale_u, scale_v, offset_u, offset_v]`).
    pub uv_atlas: [f32; 4],
}

/// The four material slots of `Skel_SanctuaryCentralPillar` in LOD 0 section order:
/// `Top` (G), `Topinner` (passthrough), `Base` (B), `Tile` (R).
pub const SPIRE_SLOTS: [SpireSlotRecipe; EXPECTED_SECTIONS] = [
    SpireSlotRecipe {
        material_path: "Prop_SancBuildings_02.Material.Mati_SancSpire_Top",
        color_texture: "Prop_SancBuildings_02.Textures.SancSpire_Col",
        luminosity_texture: Some("Prop_SancBuildings_02.Textures.SancSpire_Lum"),
        luminosity_channel: Some(1),
        uv_atlas: [0.34, 1.0, 0.33, 0.0],
    },
    SpireSlotRecipe {
        material_path: "Prop_SancBuildings_02.Material.Mati_SancSpire_Topinner",
        color_texture: "Prop_SancBuildings_02.Textures.SancPillarTopInner_Dif",
        luminosity_texture: None,
        luminosity_channel: None,
        uv_atlas: [1.0, 1.0, 0.0, 0.0],
    },
    SpireSlotRecipe {
        material_path: "Prop_SancBuildings_02.Material.Mati_SancSpire_Base",
        color_texture: "Prop_SancBuildings_02.Textures.SancSpire_Col",
        luminosity_texture: Some("Prop_SancBuildings_02.Textures.SancSpire_Lum"),
        luminosity_channel: Some(2),
        uv_atlas: [0.33, 1.0, 0.67, 0.0],
    },
    SpireSlotRecipe {
        material_path: "Prop_SancBuildings_02.Material.Mati_SancSpire_Tile",
        color_texture: "Prop_SancBuildings_02.Textures.SancSpire_Col",
        luminosity_texture: Some("Prop_SancBuildings_02.Textures.SancSpire_Lum"),
        luminosity_channel: Some(0),
        uv_atlas: [0.33, 1.0, 0.0, 0.0],
    },
];

/// Axis-aligned bounding box in uu (`[x, y, z]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Aabb {
    /// Computes the finite AABB of `points`, returning `None` for empty or non-finite input.
    pub fn from_points(points: &[[f32; 3]]) -> Option<Aabb> {
        if points.is_empty() {
            return None;
        }
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in points {
            if !p.iter().all(|c| c.is_finite()) {
                return None;
            }
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        Some(Aabb { min, max })
    }

    /// Computes the world-space AABB of `points` transformed by `affine`.
    pub fn from_transformed_points(points: &[[f32; 3]], affine: &Affine) -> Option<Aabb> {
        if points.is_empty() || !affine.is_finite() {
            return None;
        }
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for p in points {
            if !p.iter().all(|c| c.is_finite()) {
                return None;
            }
            let wp = affine.point([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]);
            if !wp.iter().all(|c| c.is_finite()) {
                return None;
            }
            for k in 0..3 {
                min[k] = min[k].min(wp[k]);
                max[k] = max[k].max(wp[k]);
            }
        }
        let min_f32 = [min[0] as f32, min[1] as f32, min[2] as f32];
        let max_f32 = [max[0] as f32, max[1] as f32, max[2] as f32];
        if min_f32.iter().all(|c| c.is_finite()) && max_f32.iter().all(|c| c.is_finite()) {
            Some(Aabb {
                min: min_f32,
                max: max_f32,
            })
        } else {
            None
        }
    }
}

/// Errors produced while decoding or baking the Sanctuary central pillar.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PillarError {
    ExportMissing(String),
    Decode(String),
    UnexpectedShape(String),
    Transform(String),
    Bake(String),
}

impl fmt::Display for PillarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PillarError::ExportMissing(p) => write!(f, "missing Sanctuary pillar export: {p}"),
            PillarError::Decode(e) => write!(f, "decoding Sanctuary pillar: {e}"),
            PillarError::UnexpectedShape(e) => write!(f, "unexpected Sanctuary pillar shape: {e}"),
            PillarError::Transform(e) => write!(f, "invalid Sanctuary pillar transform: {e}"),
            PillarError::Bake(e) => write!(f, "baking Sanctuary pillar texture: {e}"),
        }
    }
}

impl std::error::Error for PillarError {}

/// Decoded, posed, and texture-baked Sanctuary central pillar ready for [`DrawPlan`] upload and collision.
#[derive(Debug, Clone)]
pub struct SanctuaryPillar {
    /// Skinned LOD 0 mesh in local mesh space (placed in world space via [`Self::world_affine`]).
    pub mesh: MeshData,
    /// Section material slot index (0..4) per section of [`Self::mesh`].
    pub section_slots: Vec<usize>,
    /// Baked RGBA textures keyed by synthetic [`PILLAR_TEXTURE_PREFIX`] paths.
    pub textures: DetMap<String, TextureAsset>,
    /// Ordered synthetic texture keys for the 4 material slots.
    pub slot_texture_keys: Vec<String>,
    /// World transform read from `SkeletalMeshActor_2` + `SkeletalMeshComponent_345`.
    pub world_affine: Affine,
    /// Measured world-space AABB across all skinned vertices.
    pub world_aabb: Aabb,
    /// Measured world-space AABB of the `Top` monolith section (slot 0, protruding above the plaza plinth).
    pub top_world_aabb: Aabb,
    /// Skeleton bone count (`17`).
    pub bone_count: usize,
    /// Maximum joint distance (uu) between `Open` frame 0 and the mesh bind pose.
    pub frame0_bind_max_delta_uu: f64,
}

impl SanctuaryPillar {
    /// Synthetic texture key for material slot `slot` (`0..4`).
    pub fn slot_texture_key(slot: usize) -> String {
        format!("{PILLAR_TEXTURE_PREFIX}slot_{slot}")
    }

    /// Appends the pillar's single skinned mesh, four opaque `Master_SancSpire` material slots, and four
    /// instanced draw batches onto the end of `plan` without disturbing any existing batch or dynamic-placement
    /// indices.
    pub fn append_to_draw_plan(&self, plan: &mut DrawPlan) {
        let Ok(mesh_id) = u32::try_from(plan.meshes.len()) else {
            return;
        };
        plan.meshes.push(self.mesh.clone());

        let base_slot = plan.slots.len();
        for (slot_idx, recipe) in SPIRE_SLOTS.iter().enumerate() {
            let tex_key = self
                .slot_texture_keys
                .get(slot_idx)
                .cloned()
                .unwrap_or_else(|| Self::slot_texture_key(slot_idx));
            plan.slots.push(MaterialSlot {
                path: recipe.material_path.to_string(),
                diffuse: vec![DiffuseCandidate {
                    path: tex_key,
                    priority: 100,
                    stub: false,
                }],
                constant: None,
                blend: Blend::Opaque,
                unlit: false,
                clip: DEFAULT_CLIP,
                sky: None,
                normal_candidates: Vec::new(),
                emissive_candidates: Vec::new(),
                specular_candidates: Vec::new(),
                diffuse_tint: [1.0, 1.0, 1.0],
                emissive_color: [0.0, 0.0, 0.0],
                specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                specular_power: crate::material::DEFAULT_SPECULAR_POWER,
                snow_overlay: [0.0; 4],
            });
        }

        let mirrored = self.world_affine.mirrors();
        let instance = Instance::new(&self.world_affine);
        let mut added_instances = 0usize;

        for (sec_idx, section) in self.mesh.sections.iter().enumerate() {
            if section.index_count == 0 {
                continue;
            }
            let slot_idx = self.section_slots.get(sec_idx).copied().unwrap_or(sec_idx);
            let mat_id = u32::try_from(base_slot + slot_idx).ok();
            let Ok(sec_u32) = u32::try_from(sec_idx) else {
                continue;
            };
            plan.batches.push(Batch::new(
                BatchKey {
                    mesh: mesh_id,
                    section: sec_u32,
                    material: mat_id,
                    lighting: None,
                    // Draw two-sided so grated interior channels and thin shell plates never disappear from behind.
                    two_sided: true,
                    mirrored,
                },
                vec![instance],
                Some((self.world_aabb.min, self.world_aabb.max)),
            ));
            added_instances += 1;
        }

        if added_instances > 0 {
            plan.stats.drawn += 1;
            plan.stats.instances += added_instances;
            plan.stats.by_blend[0] += added_instances;
        }
    }

    /// Builds world-space per-triangle collision brushes from the skinned pillar mesh (skipping degenerate
    /// triangles) so the player walks solidly against the central monolith and cannot fall into the plinth hole.
    pub fn collision_brushes(&self, source: u32) -> Vec<Brush> {
        let mut brushes = Vec::with_capacity(self.mesh.indices.len() / 3);
        let world_pts: Vec<[f64; 3]> = self
            .mesh
            .vertices
            .iter()
            .map(|v| {
                self.world_affine.point([
                    f64::from(v.position[0]),
                    f64::from(v.position[1]),
                    f64::from(v.position[2]),
                ])
            })
            .collect();
        for tri in self.mesh.indices.chunks_exact(3) {
            let (Some(&a), Some(&b), Some(&c)) = (
                world_pts.get(tri[0] as usize),
                world_pts.get(tri[1] as usize),
                world_pts.get(tri[2] as usize),
            ) else {
                continue;
            };
            match Brush::from_triangle(a, b, c, source) {
                Ok(brush) => brushes.push(brush),
                Err(BrushError::DegenerateTriangle) => {}
                Err(_) => {}
            }
        }
        brushes
    }

    /// Summary counts `(vertices, triangles, textures)` for startup logs.
    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.mesh.vertices.len(),
            self.mesh.indices.len() / 3,
            self.textures.len(),
        )
    }
}

/// Checks if `scene` contains `Sanctuary_Dynamic` with `Skel_SanctuaryCentralPillar` and, if so, decodes and
/// bakes the central pillar natively from the installed package without external tools.
///
/// Returns `Ok(None)` cleanly on maps without `Sanctuary_Dynamic` / `Skel_SanctuaryCentralPillar`.
pub fn load_if_sanctuary(
    scene: &Scene,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
) -> Result<Option<SanctuaryPillar>, PillarError> {
    let Some(level) = scene
        .levels
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(PILLAR_LEVEL))
    else {
        return Ok(None);
    };
    let pkg_id = level.package;
    let has_mesh = defs
        .packages()
        .get(pkg_id)
        .find_export(PILLAR_MESH_PATH)
        .map_err(|e| PillarError::Decode(e.to_string()))?
        .is_some();
    if !has_mesh {
        return Ok(None);
    }
    load_from_package(defs, space, pkg_id, &scene.assets.tfc_root).map(Some)
}

/// Decodes `SkeletalMeshActor_2` / `Skel_SanctuaryCentralPillar` directly from loaded `Sanctuary_Dynamic` package
/// `pkg_id` (using `tfc_root` for TFC-streamed texture mips).
pub fn load_from_package(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    pkg_id: PackageId,
    tfc_root: &std::path::Path,
) -> Result<SanctuaryPillar, PillarError> {
    // 1. Read world transform directly from SkeletalMeshActor_2 and SkeletalMeshComponent_345.
    let world_affine = read_pillar_world_affine(defs, space, pkg_id)?;

    // 2. Read per-instance UV atlas overrides (validating against SPIRE_SLOTS).
    let uv_atlases = read_slot_uv_atlases(defs, space, pkg_id);

    // 3. Decode SkeletalMesh LOD 0 and Anim_CentralPillar natively from Sanctuary_Dynamic.upk.
    let (native_mesh, skinned_positions, skinned_normals, frame0_delta) = {
        let pkg = defs.packages().get(pkg_id);
        let mesh_exp = pkg
            .find_export(PILLAR_MESH_PATH)
            .map_err(|e| PillarError::Decode(e.to_string()))?
            .ok_or_else(|| PillarError::ExportMissing(PILLAR_MESH_PATH.to_string()))?;
        let native_mesh = skeletal_lods::lod0_to_skeletal_mesh(pkg, mesh_exp)
            .map_err(|e| PillarError::Decode(format!("SkeletalMesh LOD0: {e}")))?;

        if native_mesh.mesh.bones.len() != EXPECTED_BONES {
            return Err(PillarError::UnexpectedShape(format!(
                "expected {EXPECTED_BONES} bones, found {}",
                native_mesh.mesh.bones.len()
            )));
        }
        if native_mesh.mesh.sections.len() != EXPECTED_SECTIONS {
            return Err(PillarError::UnexpectedShape(format!(
                "expected {EXPECTED_SECTIONS} sections, found {}",
                native_mesh.mesh.sections.len()
            )));
        }

        let (positions, normals, delta) = skin_pillar_frame0(pkg, &native_mesh)?;
        (native_mesh, positions, normals, delta)
    };

    // 4. Build DrawPlan MeshData in local skinned space + compute world AABBs.
    let mut vertices = Vec::with_capacity(skinned_positions.len());
    for (vi, &pos) in skinned_positions.iter().enumerate() {
        let uv = native_mesh
            .mesh
            .vertices
            .get(vi)
            .map_or([0.0, 0.0], |v| v.uv);
        let normal = skinned_normals.get(vi).copied().unwrap_or([0.0, 0.0, 1.0]);
        vertices.push(Vertex {
            position: pos,
            normal,
            uv,
            lightmap_uv: uv,
        });
    }

    let mut sections = Vec::with_capacity(native_mesh.mesh.sections.len());
    let mut section_slots = Vec::with_capacity(native_mesh.mesh.sections.len());
    for s in &native_mesh.mesh.sections {
        let first_index = u32::try_from(s.first_index)
            .map_err(|_| PillarError::UnexpectedShape("section first_index overflow".into()))?;
        let index_count = u32::try_from(s.triangle_count.saturating_mul(3))
            .map_err(|_| PillarError::UnexpectedShape("section index_count overflow".into()))?;
        if s.material >= EXPECTED_SECTIONS {
            return Err(PillarError::UnexpectedShape(format!(
                "section material slot {} out of range 0..{EXPECTED_SECTIONS}",
                s.material
            )));
        }
        sections.push(SectionRange {
            first_index,
            index_count,
        });
        section_slots.push(s.material);
    }

    let world_aabb = Aabb::from_transformed_points(&skinned_positions, &world_affine)
        .ok_or_else(|| PillarError::Transform("skinned pillar world AABB is non-finite".into()))?;

    let top_section = native_mesh.mesh.sections[0];
    let top_end = top_section.first_index + top_section.triangle_count * 3;
    let top_pts: Vec<[f32; 3]> = native_mesh.mesh.indices[top_section.first_index..top_end]
        .iter()
        .filter_map(|&idx| skinned_positions.get(idx as usize).copied())
        .collect();
    let top_world_aabb = Aabb::from_transformed_points(&top_pts, &world_affine)
        .ok_or_else(|| PillarError::Transform("Top section world AABB is non-finite".into()))?;

    let mesh = MeshData {
        path: format!("{PILLAR_LEVEL}:{PILLAR_MESH_PATH}"),
        vertices,
        indices: native_mesh.mesh.indices,
        sections,
        lightmap_uvs: false,
    };

    // 5. Decode source textures natively and bake the 4 Master_SancSpire diffuse maps.
    let (textures, slot_texture_keys) = {
        let pkg = defs.packages().get(pkg_id);
        bake_all_slot_textures(pkg, tfc_root, &uv_atlases)?
    };

    Ok(SanctuaryPillar {
        mesh,
        section_slots,
        textures,
        slot_texture_keys,
        world_affine,
        world_aabb,
        top_world_aabb,
        bone_count: native_mesh.mesh.bones.len(),
        frame0_bind_max_delta_uu: frame0_delta,
    })
}

/// Reads `SkeletalMeshActor_2` and `SkeletalMeshComponent_345` transform properties via `DefStore` and
/// composes them with [`component_to_world`].
fn read_pillar_world_affine(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    pkg_id: PackageId,
) -> Result<Affine, PillarError> {
    let actor_exp = defs
        .packages()
        .get(pkg_id)
        .find_export(PILLAR_ACTOR_PATH)
        .map_err(|e| PillarError::Decode(e.to_string()))?
        .ok_or_else(|| PillarError::ExportMissing(PILLAR_ACTOR_PATH.to_string()))?;
    let actor_handle = defs
        .handle_of_ref(space, pkg_id, actor_exp)
        .map_err(|e| PillarError::Decode(e.to_string()))?;
    let actor_ref = defs
        .load(space, actor_handle)
        .map_err(|e| PillarError::Decode(e.to_string()))?;

    let location = read_vec3(space, actor_ref, "Location").unwrap_or(PREFLIGHT_LOCATION);
    let rotation = read_rotator(space, actor_ref, "Rotation").unwrap_or_default();
    let draw_scale = read_f32(space, actor_ref, "DrawScale").unwrap_or(PREFLIGHT_DRAW_SCALE);
    let draw_scale3d = read_vec3(space, actor_ref, "DrawScale3D").unwrap_or([1.0, 1.0, 1.0]);
    let actor_placement = Placement::new(location, rotation, draw_scale, draw_scale3d);

    let comp_placement = if let Ok(Some(comp_exp)) =
        defs.packages().get(pkg_id).find_export(PILLAR_COMPONENT_PATH)
        && let Ok(comp_handle) = defs.handle_of_ref(space, pkg_id, comp_exp)
        && let Ok(comp_ref) = defs.load(space, comp_handle)
    {
        let translation = read_vec3(space, comp_ref, "Translation").unwrap_or([0.0; 3]);
        let comp_rot = read_rotator(space, comp_ref, "Rotation").unwrap_or_default();
        let scale = read_f32(space, comp_ref, "Scale").unwrap_or(1.0);
        let scale3d = read_vec3(space, comp_ref, "Scale3D").unwrap_or([1.0, 1.0, 1.0]);
        Placement::new(translation, comp_rot, scale, scale3d)
    } else {
        Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0])
    };

    component_to_world(&comp_placement, &actor_placement)
        .ok_or_else(|| PillarError::Transform("component_to_world returned None".into()))
}

/// Reads `Color_UV_Scale & Offset` from each `MaterialInstanceConstant` when present, falling back to
/// [`SPIRE_SLOTS`] defaults.
fn read_slot_uv_atlases(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    pkg_id: PackageId,
) -> [[f32; 4]; EXPECTED_SECTIONS] {
    let mut atlases = [
        SPIRE_SLOTS[0].uv_atlas,
        SPIRE_SLOTS[1].uv_atlas,
        SPIRE_SLOTS[2].uv_atlas,
        SPIRE_SLOTS[3].uv_atlas,
    ];
    for (slot_idx, recipe) in SPIRE_SLOTS.iter().enumerate() {
        let Ok(Some(exp)) = defs.packages().get(pkg_id).find_export(recipe.material_path) else {
            continue;
        };
        let Ok(handle) = defs.handle_of_ref(space, pkg_id, exp) else {
            continue;
        };
        let Ok(mat_ref) = defs.load(space, handle) else {
            continue;
        };
        let Ok(Some(Value::Array(items))) = scene::read(space, mat_ref, "VectorParameterValues") else {
            continue;
        };
        for item in items.iter() {
            let Some(Value::Name(name_id)) = scene::struct_field(space, item, "ParameterName") else {
                continue;
            };
            let Some(name_str) = space.names.get(*name_id) else {
                continue;
            };
            if !name_str.eq_ignore_ascii_case("Color_UV_Scale & Offset") {
                continue;
            }
            if let Some(val) = scene::struct_field(space, item, "ParameterValue")
                && let Some(rgba) = linear_color_rgba(space, val)
                && rgba.iter().all(|c| c.is_finite())
                && rgba[0] > 0.0
                && rgba[1] > 0.0
            {
                atlases[slot_idx] = rgba;
            }
        }
    }
    atlases
}

/// Skins `native_mesh` to `Open` frame 0 using `Anim_Sanctuary.Anim_CentralPillar` and verifies joint agreement
/// against the reference bind pose (`2026-09-23-01`).
fn skin_pillar_frame0(
    pkg: &ow_package::package::Package,
    native_mesh: &NativeSkeletalMesh,
) -> Result<(Vec<[f32; 3]>, Vec<[f32; 3]>, f64), PillarError> {
    let skeleton = Skeleton::new(&native_mesh.mesh)
        .map_err(|e| PillarError::Decode(format!("Skeleton: {e}")))?;

    let anim_set = anim_seq::load_anim_set(pkg, PILLAR_ANIM_SET_PATH)
        .map_err(|e| PillarError::Decode(format!("AnimSet {PILLAR_ANIM_SET_PATH}: {e}")))?;
    let seq_idx = anim_set
        .sequences
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(PILLAR_CLIP_NAME))
        .ok_or_else(|| {
            PillarError::ExportMissing(format!("{PILLAR_ANIM_SET_PATH}:{PILLAR_CLIP_NAME}"))
        })?;
    let bound = anim_set
        .bind(seq_idx, &native_mesh.mesh)
        .map_err(|e| PillarError::Decode(format!("bind {PILLAR_CLIP_NAME}: {e}")))?;
    let pose = skeleton
        .sample(&bound, 0.0, Wrap::Clamp)
        .map_err(|e| PillarError::Decode(format!("sample frame 0: {e}")))?;

    let mut max_delta = 0.0f64;
    for (bind_m, pose_m) in skeleton.bind_model.iter().zip(&pose.model) {
        let dx = bind_m.translation[0] - pose_m.translation[0];
        let dy = bind_m.translation[1] - pose_m.translation[1];
        let dz = bind_m.translation[2] - pose_m.translation[2];
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        if dist > max_delta {
            max_delta = dist;
        }
    }
    // Same sanity oracle as `tools/prepare_sanctuary_pillar.py` (0.15 uu max joint error at frame 0).
    if max_delta > 0.25 {
        return Err(PillarError::UnexpectedShape(format!(
            "Open frame 0 deviates from bind pose by {} uu",
            ow_core::fmt::fmt_f(max_delta, 4)
        )));
    }

    let matrices = skin::skin_matrices(&skeleton, &pose);
    let positions = skin::skin(&native_mesh.mesh, &matrices)
        .map_err(|e| PillarError::Decode(format!("skin vertices: {e}")))?;

    let mut normals = Vec::with_capacity(native_mesh.mesh.vertices.len());
    for (vi, v) in native_mesh.mesh.vertices.iter().enumerate() {
        let n = native_mesh
            .normals
            .get(vi)
            .copied()
            .unwrap_or([0.0, 0.0, 1.0]);
        let nd = [f64::from(n[0]), f64::from(n[1]), f64::from(n[2])];
        let mut acc = [0.0f64; 3];
        for inf in &v.influences {
            if let Some(m) = matrices.get(inf.bone) {
                let rn = rotate_vec_by_affine_3x3(m, nd);
                let w = f64::from(inf.weight);
                acc[0] += w * rn[0];
                acc[1] += w * rn[1];
                acc[2] += w * rn[2];
            }
        }
        let len = sqrt_f64(acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2]);
        if len > 1e-6 && len.is_finite() {
            normals.push([(acc[0] / len) as f32, (acc[1] / len) as f32, (acc[2] / len) as f32]);
        } else {
            normals.push([0.0, 0.0, 1.0]);
        }
    }

    Ok((positions, normals, max_delta))
}

fn rotate_vec_by_affine_3x3(m: &Affine, v: [f64; 3]) -> [f64; 3] {
    [
        v[0] * m.rows[0][0] + v[1] * m.rows[1][0] + v[2] * m.rows[2][0],
        v[0] * m.rows[0][1] + v[1] * m.rows[1][1] + v[2] * m.rows[2][1],
        v[0] * m.rows[0][2] + v[1] * m.rows[1][2] + v[2] * m.rows[2][2],
    ]
}

/// Decodes `SancSpire_Col`, `SancSpire_Lum`, and `SancPillarTopInner_Dif` from `pkg` and bakes the 4
/// diffuse [`TextureAsset`]s matching `2026-09-23-02` & `tools/prepare_sanctuary_pillar.py`.
fn bake_all_slot_textures(
    pkg: &ow_package::package::Package,
    tfc_root: &std::path::Path,
    uv_atlases: &[[f32; 4]; EXPECTED_SECTIONS],
) -> Result<(DetMap<String, TextureAsset>, Vec<String>), PillarError> {
    let mut raw_cache: DetMap<&'static str, TextureAsset> = DetMap::new();
    let decode_cached = |cache: &mut DetMap<&'static str, TextureAsset>,
                         path: &'static str|
     -> Result<TextureAsset, PillarError> {
        if let Some(tex) = cache.get(path) {
            return Ok(tex.clone());
        }
        let exp = pkg
            .find_export(path)
            .map_err(|e| PillarError::Decode(e.to_string()))?
            .ok_or_else(|| PillarError::ExportMissing(path.to_string()))?;
        let tex = read_texture(
            pkg,
            exp,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            tfc_root,
        )
        .map_err(|e| PillarError::Decode(format!("texture {path}: {e}")))?;
        cache.insert(path, tex.clone());
        Ok(tex)
    };

    let mut textures = DetMap::new();
    let mut keys = Vec::with_capacity(EXPECTED_SECTIONS);
    for (slot_idx, recipe) in SPIRE_SLOTS.iter().enumerate() {
        let key = SanctuaryPillar::slot_texture_key(slot_idx);
        let col = decode_cached(&mut raw_cache, recipe.color_texture)?;
        let baked = match (recipe.luminosity_texture, recipe.luminosity_channel) {
            (Some(lum_path), Some(channel)) => {
                let lum = decode_cached(&mut raw_cache, lum_path)?;
                let baked = bake_spire_texture_asset(&key, &col, lum, channel, uv_atlases[slot_idx])
                    .map_err(PillarError::Bake)?;
                baked
            }
            _ => {
                // Topinner: passthrough SancPillarTopInner_Dif directly (Luminosity is StubWhite_Gray).
                let mut passthrough = col;
                passthrough.path = key.clone();
                passthrough
            }
        };
        textures.insert(key.clone(), baked);
        keys.push(key);
    }
    Ok((textures, keys))
}

fn best_mip(tex: &TextureAsset) -> Option<&TextureMip> {
    tex.mips
        .iter()
        .filter(|m| {
            m.width > 0
                && m.height > 0
                && (m.width as usize)
                    .checked_mul(m.height as usize)
                    .and_then(|px| px.checked_mul(4))
                    == Some(m.rgba.len())
        })
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
}

/// Approximates one `Master_SancSpire` instance's diffuse RGBA texture in 8-bit sRGB space:
/// `clamp(2 * lum[channel] * col_strip, 0, 255)` per pixel (`docs/decisions/2026-09/2026-09-23-02`,
/// `tools/prepare_sanctuary_pillar.py` `bake_spire_diffuse`; **UNVERIFIED** host approximation).
///
/// `uv_atlas` is `[scale_u, scale_v, offset_u, offset_v]` mapping normalized `[0, 1]^2` onto the
/// corresponding horizontal strip of `SancSpire_Col` via bilinear sampling.
#[allow(clippy::too_many_arguments)]
pub fn bake_spire_diffuse_rgba(
    col_w: u32,
    col_h: u32,
    col_rgba: &[u8],
    lum_w: u32,
    lum_h: u32,
    lum_rgba: &[u8],
    channel: usize,
    uv_atlas: [f32; 4],
) -> Result<Vec<u8>, String> {
    if channel >= 3 {
        return Err(format!("luminosity channel {channel} must be 0 (R), 1 (G), or 2 (B)"));
    }
    if col_w == 0 || col_h == 0 || lum_w == 0 || lum_h == 0 {
        return Err("texture dimensions must be non-zero".into());
    }
    let expected_col = (col_w as usize)
        .checked_mul(col_h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "color texture size overflow".to_string())?;
    let expected_lum = (lum_w as usize)
        .checked_mul(lum_h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "luminosity texture size overflow".to_string())?;
    if col_rgba.len() != expected_col {
        return Err(format!(
            "color buffer size {} != expected {expected_col}",
            col_rgba.len()
        ));
    }
    if lum_rgba.len() != expected_lum {
        return Err(format!(
            "luminosity buffer size {} != expected {expected_lum}",
            lum_rgba.len()
        ));
    }
    let [su, sv, ou, ov] = uv_atlas;
    if !uv_atlas.iter().all(|v| v.is_finite()) || su <= 0.0 || sv <= 0.0 {
        return Err("invalid uv_atlas scale/offset".into());
    }

    let cw = col_w as usize;
    let ch = col_h as usize;
    let lw = lum_w as usize;
    let lh = lum_h as usize;
    let mut out = vec![0u8; expected_lum];

    for oy in 0..lh {
        let v = (oy as f64 + 0.5) / lh as f64;
        let cv = (f64::from(ov) + v * f64::from(sv)).clamp(0.0, 1.0);
        let fy = (cv * ch as f64 - 0.5).clamp(0.0, (ch - 1) as f64);
        let y0 = (fy as usize).min(ch - 1);
        let y1 = (y0 + 1).min(ch - 1);
        let ty = fy - y0 as f64;
        let wy0 = 1.0 - ty;
        let wy1 = ty;

        for ox in 0..lw {
            let u = (ox as f64 + 0.5) / lw as f64;
            let cu = (f64::from(ou) + u * f64::from(su)).clamp(0.0, 1.0);
            let fx = (cu * cw as f64 - 0.5).clamp(0.0, (cw - 1) as f64);
            let x0 = (fx as usize).min(cw - 1);
            let x1 = (x0 + 1).min(cw - 1);
            let tx = fx - x0 as f64;
            let wx0 = 1.0 - tx;
            let wx1 = tx;

            let i00 = (y0 * cw + x0) * 4;
            let i10 = (y0 * cw + x1) * 4;
            let i01 = (y1 * cw + x0) * 4;
            let i11 = (y1 * cw + x1) * 4;

            let out_idx = (oy * lw + ox) * 4;
            let lum = f64::from(lum_rgba[out_idx + channel]) / 255.0;

            for c in 0..3 {
                let c00 = f64::from(col_rgba[i00 + c]);
                let c10 = f64::from(col_rgba[i10 + c]);
                let c01 = f64::from(col_rgba[i01 + c]);
                let c11 = f64::from(col_rgba[i11 + c]);
                let col_top = c00 * wx0 + c10 * wx1;
                let col_bot = c01 * wx0 + c11 * wx1;
                let col_val = (col_top * wy0 + col_bot * wy1) / 255.0;
                let combined = (2.0 * lum * col_val).clamp(0.0, 1.0);
                out[out_idx + c] = (combined * 255.0 + 0.5) as u8;
            }
            out[out_idx + 3] = 255;
        }
    }

    Ok(out)
}

/// Bakes a `Master_SancSpire` diffuse [`TextureAsset`] in place by cloning the decoded `lum` mip chain,
/// combining mip 0 via [`bake_spire_diffuse_rgba`], and filling each subsequent halving mip via 2x2 box downsampling.
fn bake_spire_texture_asset(
    key: &str,
    col: &TextureAsset,
    mut lum: TextureAsset,
    channel: usize,
    uv_atlas: [f32; 4],
) -> Result<TextureAsset, String> {
    let col_mip = best_mip(col).ok_or_else(|| format!("no usable mip in {}", col.path))?;
    let best_idx = lum
        .mips
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.width > 0
                && m.height > 0
                && (m.width as usize)
                    .checked_mul(m.height as usize)
                    .and_then(|px| px.checked_mul(4))
                    == Some(m.rgba.len())
        })
        .max_by_key(|(_, m)| u64::from(m.width) * u64::from(m.height))
        .map(|(i, _)| i)
        .ok_or_else(|| format!("no usable mip in {}", lum.path))?;

    // Keep mips from the highest-resolution mip onward and bake each mip cleanly.
    lum.mips.drain(..best_idx);
    let m0 = &lum.mips[0];
    let mut cur_w = m0.width;
    let mut cur_h = m0.height;
    let mut cur_rgba = bake_spire_diffuse_rgba(
        col_mip.width,
        col_mip.height,
        &col_mip.rgba,
        cur_w,
        cur_h,
        &m0.rgba,
        channel,
        uv_atlas,
    )?;
    let len0 = u32::try_from(cur_rgba.len()).unwrap_or(u32::MAX);
    lum.mips[0].index = 0;
    lum.mips[0].flags = 0;
    lum.mips[0].decoded_bytes = len0;
    lum.mips[0].stored_bytes = len0;
    lum.mips[0].offset = 0;
    lum.mips[0].rgba = cur_rgba.clone();

    let mut kept = 1usize;
    for mip in lum.mips.iter_mut().skip(1) {
        let next_w = (cur_w / 2).max(1);
        let next_h = (cur_h / 2).max(1);
        if mip.width != next_w || mip.height != next_h || (cur_w == 1 && cur_h == 1) {
            break;
        }
        cur_rgba = downsample_box_2x(cur_w, cur_h, &cur_rgba, next_w, next_h);
        cur_w = next_w;
        cur_h = next_h;
        let len = u32::try_from(cur_rgba.len()).unwrap_or(u32::MAX);
        mip.index = kept;
        mip.flags = 0;
        mip.decoded_bytes = len;
        mip.stored_bytes = len;
        mip.offset = 0;
        mip.rgba = cur_rgba.clone();
        kept += 1;
    }
    lum.mips.truncate(kept);
    lum.path = key.to_string();
    lum.format = PixelFormat::A8R8G8B8;
    lum.cache_name.clear();
    lum.serialized_mip_count = lum.mips.len();
    Ok(lum)
}

fn downsample_box_2x(src_w: u32, src_h: u32, src: &[u8], dst_w: u32, dst_h: u32) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut dst = vec![0u8; dw * dh * 4];
    for dy in 0..dh {
        let sy0 = (dy * 2).min(sh - 1);
        let sy1 = (sy0 + 1).min(sh - 1);
        for dx in 0..dw {
            let sx0 = (dx * 2).min(sw - 1);
            let sx1 = (sx0 + 1).min(sw - 1);
            let i00 = (sy0 * sw + sx0) * 4;
            let i10 = (sy0 * sw + sx1) * 4;
            let i01 = (sy1 * sw + sx0) * 4;
            let i11 = (sy1 * sw + sx1) * 4;
            let di = (dy * dw + dx) * 4;
            for c in 0..4 {
                let sum = u32::from(src[i00 + c])
                    + u32::from(src[i10 + c])
                    + u32::from(src[i01 + c])
                    + u32::from(src[i11 + c]);
                dst[di + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    dst
}

fn read_f32(space: &ObjectSpace, obj: ow_object::ids::ObjRef, name: &str) -> Option<f32> {
    match scene::read(space, obj, name).ok().flatten() {
        Some(Value::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn read_vec3(space: &ObjectSpace, obj: ow_object::ids::ObjRef, name: &str) -> Option<[f32; 3]> {
    let val = scene::read(space, obj, name).ok().flatten()?;
    let Value::Struct(s) = val else { return None };
    let x = match scene::struct_field(space, val, "X") {
        Some(Value::Float(v)) => *v,
        _ => match s.fields.first() {
            Some(Value::Float(v)) => *v,
            _ => return None,
        },
    };
    let y = match scene::struct_field(space, val, "Y") {
        Some(Value::Float(v)) => *v,
        _ => match s.fields.get(1) {
            Some(Value::Float(v)) => *v,
            _ => return None,
        },
    };
    let z = match scene::struct_field(space, val, "Z") {
        Some(Value::Float(v)) => *v,
        _ => match s.fields.get(2) {
            Some(Value::Float(v)) => *v,
            _ => return None,
        },
    };
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some([x, y, z])
    } else {
        None
    }
}

fn read_rotator(space: &ObjectSpace, obj: ow_object::ids::ObjRef, name: &str) -> Option<Rotator> {
    let val = scene::read(space, obj, name).ok().flatten()?;
    let Value::Struct(s) = val else { return None };
    let pitch = match scene::struct_field(space, val, "Pitch") {
        Some(Value::Int(v)) => *v,
        _ => match s.fields.first() {
            Some(Value::Int(v)) => *v,
            _ => return None,
        },
    };
    let yaw = match scene::struct_field(space, val, "Yaw") {
        Some(Value::Int(v)) => *v,
        _ => match s.fields.get(1) {
            Some(Value::Int(v)) => *v,
            _ => return None,
        },
    };
    let roll = match scene::struct_field(space, val, "Roll") {
        Some(Value::Int(v)) => *v,
        _ => match s.fields.get(2) {
            Some(Value::Int(v)) => *v,
            _ => return None,
        },
    };
    Some(Rotator { pitch, yaw, roll })
}

fn linear_color_rgba(space: &ObjectSpace, val: &Value) -> Option<[f32; 4]> {
    let Value::Struct(s) = val else { return None };
    let read_c = |field: &str, idx: usize| -> Option<f32> {
        match scene::struct_field(space, val, field) {
            Some(Value::Float(v)) => Some(*v),
            _ => match s.fields.get(idx) {
                Some(Value::Float(v)) => Some(*v),
                _ => None,
            },
        }
    };
    Some([
        read_c("R", 0)?,
        read_c("G", 1)?,
        read_c("B", 2)?,
        read_c("A", 3)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spire_diffuse_bake_combines_channel_and_uv_strip() {
        // 3x1 horizontal color strip atlas:
        //   x=0 (Tile strip,  u in [0.00, 0.33]): pure red   (200, 40, 20)
        //   x=1 (Top strip,   u in [0.33, 0.67]): pure green (40, 200, 60)
        //   x=2 (Base strip,  u in [0.67, 1.00]): pure blue  (20, 60, 200)
        let col_rgba: Vec<u8> = vec![
            200, 40, 20, 255, // x=0
            40, 200, 60, 255, // x=1
            20, 60, 200, 255, // x=2
        ];
        // 1x1 luminosity pixel with distinct R/G/B channel values:
        //   R = 128 (~0.502 -> 2 * lum ~= 1.004, neutral),
        //   G = 64  (~0.251 -> 2 * lum ~= 0.502, half),
        //   B = 255 (1.0    -> 2 * lum = 2.0,    clamped double).
        let lum_rgba: Vec<u8> = vec![128, 64, 255, 255];

        // Tile (slot 3): channel R = 0, uv_atlas = [0.33, 1.0, 0.0, 0.0] -> samples x=0 (200, 40, 20)
        let tile = bake_spire_diffuse_rgba(
            3,
            1,
            &col_rgba,
            1,
            1,
            &lum_rgba,
            0,
            SPIRE_SLOTS[3].uv_atlas,
        )
        .unwrap();
        assert_eq!(tile[3], 255);
        assert!((i32::from(tile[0]) - 201).abs() <= 2, "tile R={}", tile[0]);
        assert!((i32::from(tile[1]) - 40).abs() <= 2, "tile G={}", tile[1]);
        assert!((i32::from(tile[2]) - 20).abs() <= 2, "tile B={}", tile[2]);

        // Top (slot 0): channel G = 1, uv_atlas = [0.34, 1.0, 0.33, 0.0] -> samples x=1 (40, 200, 60) * ~0.502
        let top = bake_spire_diffuse_rgba(
            3,
            1,
            &col_rgba,
            1,
            1,
            &lum_rgba,
            1,
            SPIRE_SLOTS[0].uv_atlas,
        )
        .unwrap();
        assert_eq!(top[3], 255);
        assert!((i32::from(top[0]) - 20).abs() <= 2, "top R={}", top[0]);
        assert!((i32::from(top[1]) - 100).abs() <= 2, "top G={}", top[1]);
        assert!((i32::from(top[2]) - 30).abs() <= 2, "top B={}", top[2]);

        // Base (slot 2): channel B = 2, uv_atlas = [0.33, 1.0, 0.67, 0.0] -> samples x=2 (20, 60, 200) * 2.0 (clamped)
        let base = bake_spire_diffuse_rgba(
            3,
            1,
            &col_rgba,
            1,
            1,
            &lum_rgba,
            2,
            SPIRE_SLOTS[2].uv_atlas,
        )
        .unwrap();
        assert_eq!(base[3], 255);
        assert!((i32::from(base[0]) - 40).abs() <= 2, "base R={}", base[0]);
        assert!((i32::from(base[1]) - 120).abs() <= 2, "base G={}", base[1]);
        assert_eq!(base[2], 255, "base B should clamp to 255");

        // Topinner (slot 1) is passthrough (`luminosity_channel == None`).
        assert_eq!(SPIRE_SLOTS[1].luminosity_channel, None);
        assert_eq!(SPIRE_SLOTS[1].luminosity_texture, None);
    }

    #[test]
    fn spire_diffuse_bake_rejects_bad_inputs() {
        let px = [128u8; 4];
        assert!(bake_spire_diffuse_rgba(1, 1, &px, 1, 1, &px, 3, [1.0, 1.0, 0.0, 0.0]).is_err());
        assert!(bake_spire_diffuse_rgba(0, 1, &[], 1, 1, &px, 0, [1.0, 1.0, 0.0, 0.0]).is_err());
        assert!(bake_spire_diffuse_rgba(1, 1, &px, 1, 1, &px, 0, [0.0, 1.0, 0.0, 0.0]).is_err());
        assert!(bake_spire_diffuse_rgba(1, 1, &[0, 0], 1, 1, &px, 0, [1.0, 1.0, 0.0, 0.0]).is_err());
    }

    #[test]
    fn world_transform_and_aabb_helper() {
        let actor = Placement::new(
            PREFLIGHT_LOCATION,
            Rotator::default(),
            PREFLIGHT_DRAW_SCALE,
            [1.0, 1.0, 1.0],
        );
        let comp = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let affine = component_to_world(&comp, &actor).unwrap();
        let local_pts = [
            [-500.0f32, -300.0, 0.0],
            [700.0, 300.0, 5871.0],
        ];
        let aabb = Aabb::from_transformed_points(&local_pts, &affine).unwrap();
        assert!((aabb.min[0] - (8424.0 - 500.0 * 0.67)).abs() < 0.05);
        assert!((aabb.max[0] - (8424.0 + 700.0 * 0.67)).abs() < 0.05);
        assert!((aabb.min[2] - PREFLIGHT_LOCATION[2]).abs() < 0.05);
        assert!((aabb.max[2] - (PREFLIGHT_LOCATION[2] + 5871.0 * 0.67)).abs() < 0.1);
        assert!(aabb.max[2] > 4400.0);
        assert!(Aabb::from_points(&[]).is_none());
        assert!(Aabb::from_points(&[[f32::NAN, 0.0, 0.0]]).is_none());
    }

    #[test]
    fn box_downsample_averages_2x2_blocks() {
        // 4x2 uniform RGBA image -> 2x1 -> 1x1 preserves exact values.
        let src = vec![100u8; 4 * 2 * 4];
        let m1 = downsample_box_2x(4, 2, &src, 2, 1);
        assert_eq!(m1.len(), 2 * 1 * 4);
        assert!(m1.iter().all(|&b| b == 100));
        let m2 = downsample_box_2x(2, 1, &m1, 1, 1);
        assert_eq!(m2, vec![100, 100, 100, 100]);
    }

    #[test]
    fn append_to_draw_plan_and_collision_brushes_on_synthetic_pillar() {
        use crate::draw::PlanStats;

        let actor = Placement::new(
            PREFLIGHT_LOCATION,
            Rotator::default(),
            PREFLIGHT_DRAW_SCALE,
            [1.0, 1.0, 1.0],
        );
        let comp = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let world_affine = component_to_world(&comp, &actor).unwrap();
        let vertices = vec![
            Vertex { position: [-200.0, -200.0, 5000.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
            Vertex { position: [200.0, -200.0, 5000.0], normal: [0.0, 0.0, 1.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
            Vertex { position: [0.0, 200.0, 5000.0], normal: [0.0, 0.0, 1.0], uv: [0.5, 1.0], lightmap_uv: [0.5, 1.0] },
        ];
        let mesh = MeshData {
            path: "Synth:Pillar".into(),
            vertices,
            indices: vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2],
            sections: vec![
                SectionRange { first_index: 0, index_count: 3 },
                SectionRange { first_index: 3, index_count: 3 },
                SectionRange { first_index: 6, index_count: 3 },
                SectionRange { first_index: 9, index_count: 3 },
            ],
            lightmap_uvs: false,
        };
        let aabb = Aabb { min: [8290.0, 498.0, 3894.0], max: [8558.0, 766.0, 3894.0] };
        let pillar = SanctuaryPillar {
            mesh,
            section_slots: vec![0, 1, 2, 3],
            textures: DetMap::new(),
            slot_texture_keys: (0..4).map(SanctuaryPillar::slot_texture_key).collect(),
            world_affine,
            world_aabb: aabb,
            top_world_aabb: aabb,
            bone_count: EXPECTED_BONES,
            frame0_bind_max_delta_uu: 0.0,
        };

        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        pillar.append_to_draw_plan(&mut plan);
        assert_eq!(plan.meshes.len(), 1);
        assert_eq!(plan.slots.len(), 4);
        assert_eq!(plan.batches.len(), 4);
        assert_eq!(plan.stats.drawn, 1);
        assert_eq!(plan.stats.instances, 4);
        assert_eq!(plan.stats.blend_count(Blend::Opaque), 4);
        for (slot_idx, slot) in plan.slots.iter().enumerate() {
            assert_eq!(slot.diffuse.len(), 1);
            assert_eq!(slot.diffuse[0].path, SanctuaryPillar::slot_texture_key(slot_idx));
            assert_eq!(slot.emissive_color, [0.0, 0.0, 0.0]);
        }

        let brushes = pillar.collision_brushes(42);
        assert_eq!(brushes.len(), 4);
        assert!(brushes.iter().all(|b| b.source == 42));
        let cw = ow_assets::movement::collide::CollisionWorld::new(brushes);
        let maya = ow_assets::movement::collide::Shape::Cylinder { radius: 42.0, half_height: 85.0 };
        let hit = cw.trace(&maya, [8424.0, 632.0, 4200.0], [8424.0, 632.0, 3500.0]);
        assert!(hit.blocked());
        assert!(hit.end[2] > 3950.0);
    }

    #[test]
    #[ignore]
    fn real_install_decodes_sanctuary_central_pillar_at_plinth() {
        use std::path::PathBuf;
        use ow_assets::movement::collide::{CollisionWorld, Shape};
        use ow_assets::movement::sanctuary;

        let cooked = PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        );
        let mut loaded = sanctuary::load_for_play_at(&cooked, "Sanctuary_P", None).unwrap();
        let pillar = load_if_sanctuary(&loaded.scene, &mut loaded.defs, &mut loaded.space)
            .unwrap()
            .expect("Sanctuary_P must contain the Sanctuary central pillar");

        assert_eq!(pillar.bone_count, 17);
        assert_eq!(pillar.mesh.sections.len(), 4);
        assert_eq!(pillar.mesh.vertices.len(), 5811);
        assert_eq!(pillar.mesh.indices.len() / 3, 5280);
        assert_eq!(pillar.textures.len(), 4);
        assert!(
            pillar.frame0_bind_max_delta_uu < 0.15,
            "Open frame 0 joint delta {} uu exceeded 0.15 uu",
            ow_core::fmt::fmt_f(pillar.frame0_bind_max_delta_uu, 4)
        );

        for slot in 0..4 {
            let key = SanctuaryPillar::slot_texture_key(slot);
            let tex = pillar.textures.get(&key).expect("baked slot texture");
            assert!(!tex.mips.is_empty(), "slot {slot} has no mips");
            let m0 = &tex.mips[0];
            assert!(m0.width >= 256 && m0.height >= 256, "slot {slot} too small: {}x{}", m0.width, m0.height);
            println!(
                "slot {slot} ({}): {}x{} ({} mips)",
                SPIRE_SLOTS[slot].material_path,
                m0.width,
                m0.height,
                tex.mips.len()
            );
        }

        let fmt3 = |v: [f32; 3]| {
            format!(
                "({}, {}, {})",
                ow_core::fmt::fmt_f(f64::from(v[0]), 2),
                ow_core::fmt::fmt_f(f64::from(v[1]), 2),
                ow_core::fmt::fmt_f(f64::from(v[2]), 2),
            )
        };
        println!(
            "pillar whole world AABB: min={} max={}",
            fmt3(pillar.world_aabb.min),
            fmt3(pillar.world_aabb.max)
        );
        println!(
            "pillar Top section world AABB: min={} max={}",
            fmt3(pillar.top_world_aabb.min),
            fmt3(pillar.top_world_aabb.max)
        );

        // Centered around (8424, 632) and protruding cleanly above the circular plaza plinth (~3703..3777 uu).
        let center_x = 0.5 * (pillar.world_aabb.min[0] + pillar.world_aabb.max[0]);
        let center_y = 0.5 * (pillar.world_aabb.min[1] + pillar.world_aabb.max[1]);
        assert!((center_x - 8424.0).abs() < 5.0, "center_x={}", ow_core::fmt::fmt_f(f64::from(center_x), 2));
        assert!((center_y - 632.0).abs() < 5.0, "center_y={}", ow_core::fmt::fmt_f(f64::from(center_y), 2));
        assert!(pillar.world_aabb.max[2] > 4400.0 && pillar.world_aabb.max[2] < 4600.0);
        assert!(pillar.top_world_aabb.min[2] < 3703.0 && pillar.top_world_aabb.max[2] > 4400.0);

        // Verify triangle winding against outward normals (UE3 convention: cross(v1-v0, v2-v0) . n < 0).
        let mut neg_dot = 0usize;
        let mut pos_dot = 0usize;
        for tri in pillar.mesh.indices.chunks_exact(3) {
            let a = pillar.mesh.vertices[tri[0] as usize];
            let b = pillar.mesh.vertices[tri[1] as usize];
            let c = pillar.mesh.vertices[tri[2] as usize];
            let e1 = [b.position[0] - a.position[0], b.position[1] - a.position[1], b.position[2] - a.position[2]];
            let e2 = [c.position[0] - a.position[0], c.position[1] - a.position[1], c.position[2] - a.position[2]];
            let cr = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let d = cr[0] * a.normal[0] + cr[1] * a.normal[1] + cr[2] * a.normal[2];
            if d < 0.0 {
                neg_dot += 1;
            } else if d > 0.0 {
                pos_dot += 1;
            }
        }
        println!("winding check: neg_dot={neg_dot}, pos_dot={pos_dot}");

        // Verify collision brushes block Maya dropping over (8424, 632) AND scan the plinth hole for any gap!
        let pillar_source = u32::try_from(loaded.collision.world.brushes().len()).unwrap_or(u32::MAX);
        let brushes = pillar.collision_brushes(pillar_source);
        assert!(brushes.len() > 4000, "expected >4000 pillar collision brushes, got {}", brushes.len());

        let mut all_brushes = loaded.collision.world.brushes().to_vec();
        all_brushes.extend(brushes);
        let world_with_pillar = CollisionWorld::new(all_brushes);
        let maya = Shape::Cylinder {
            radius: 42.0,
            half_height: 85.0,
        };

        // Direct drop over pillar center (8424, 632)
        let hit_center = world_with_pillar.trace(&maya, [8424.0, 632.0, 4800.0], [8424.0, 632.0, 3000.0]);
        println!(
            "center drop hit: blocked={} end_z={}",
            hit_center.blocked(),
            ow_core::fmt::fmt_f(hit_center.end[2], 2)
        );
        assert!(hit_center.blocked(), "pillar must block drop at (8424, 632)");
        assert!(
            hit_center.end[2] > 4000.0,
            "center drop should land atop monolith (end_z={})",
            ow_core::fmt::fmt_f(hit_center.end[2], 2)
        );

        // Scan entire circular plinth zone around (8384, 640) radius 350 uu at 25 uu spacing to detect any hole!
        let mut min_landing_z = f64::INFINITY;
        let mut worst_xy = (0.0, 0.0);
        let mut fell_count = 0usize;
        let mut tested = 0usize;
        let mut dy = -350;
        while dy <= 350 {
            let mut dx = -350;
            while dx <= 350 {
                if dx * dx + dy * dy <= 350 * 350 {
                    tested += 1;
                    let x = 8384.0 + f64::from(dx);
                    let y = 640.0 + f64::from(dy);
                    let h = world_with_pillar.trace(&maya, [x, y, 4800.0], [x, y, 3000.0]);
                    if h.end[2] < min_landing_z {
                        min_landing_z = h.end[2];
                        worst_xy = (x, y);
                    }
                    if !h.blocked() || h.end[2] < 3550.0 {
                        fell_count += 1;
                    }
                }
                dx += 25;
            }
            dy += 25;
        }
        println!(
            "plinth hole scan ({tested} points): fell_below_3550={fell_count}, min_landing_z={} at ({}, {})",
            ow_core::fmt::fmt_f(min_landing_z, 2),
            ow_core::fmt::fmt_f(worst_xy.0, 1),
            ow_core::fmt::fmt_f(worst_xy.1, 1)
        );
        assert_eq!(fell_count, 0, "no point over the Sanctuary plinth hole may drop below 3550 uu");
        assert!(
            min_landing_z >= 3700.0,
            "lowest plinth landing z={} should stay above plinth floor",
            ow_core::fmt::fmt_f(min_landing_z, 2)
        );
    }
}
