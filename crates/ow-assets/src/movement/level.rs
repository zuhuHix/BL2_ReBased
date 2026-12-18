//! Owner: lane H4-MOVEMENT. A loaded scene's collision: every static mesh placement whose component blocks, with the
//! convex and box hulls of its mesh's `RB_BodySetup` placed in the world, plus a census of what was read and what is
//! not yet.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-52-*`.
//!
//! - **Which placements collide.** Every placement of [`Scene::placements`], hidden ones included (a hidden helper
//!   keeps its collision, as `tools/prepare_level.py` keeps it), whose component has `CollideActors` and
//!   `BlockActors` both true. The flags are read from the definition store's object, so a flag the component does
//!   not tag takes the class default; `prepare_level.py` reads only the component's own tags and takes an untagged
//!   flag as true, so the two can differ (counted in [`CollisionCensus`]). The owner actor's `bCollideActors` and
//!   `bBlockActors` are not read (the tool does not read them either). UNVERIFIED as the game's collision filter.
//! - **What a placement collides with.** Its mesh's body (`ow_assets::collision::read_body_setup`), each hull's
//!   vertices through the placement's world transform (`frame::component_to_world`, or a collection entry's
//!   matrix and scale, `frame::Affine::from_ue3_matrix`), then made a [`Brush`]. An affine map keeps a hull convex.
//! - **Not yet** (each a census line, none replaced by a guess): a mesh with no body (the game's per-polygon
//!   collision of such a mesh is not read; `prepare_level.py`'s two named triangle stand-ins are not applied),
//!   terrain and BSP collision (`tools/terrain_decode.py` and `tools/bsp_decode.py` are not ported), and blocking
//!   volumes (`tools/collision_volumes.py` is not ported; their placement in the scene is not read either).

use crate::bsp::{self, BspBatchOptions};
use crate::collision::{BodyCollision, read_body_setup};
use ow_core::{DetMap, NotYet};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::props::NoArrayTypes;

use super::collide::{Brush, CollisionWorld};
use super::geom::V3;
use crate::placement::{Affine, Placement as FramePlacement, Ue3Matrix, component_to_world};
use crate::scene::{ExportKey, MeshStatus, Pose, Scene};

/// The record a `NotYet` of this module names.
pub const RECORD: &str = "docs/decisions/2026-11/2026-11-16-52-host-movement-and-collision-h4.md";

/// Options controlling which scene geometry is converted into collision brushes by [`build_with_options`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollisionOptions {
    /// Level package names (matched ASCII case-insensitively) whose placements, BSP models, and terrains are skipped.
    pub excluded_levels: Vec<String>,
    /// When true, blocking static mesh placements whose mesh has no `RB_BodySetup` or empty `body.hulls` fall back
    /// to per-polygon LOD 0 triangle brushes via [`Brush::from_triangle`] (filtered by component `BlockNonZeroExtent`
    /// and non-collection owner `bCollideActors`/`bBlockActors` where declared).
    pub per_poly_fallback: bool,
    /// When true, solid persistent-level root BSP models (`ow_assets::bsp`) of non-excluded levels contribute triangle
    /// brushes.
    pub include_bsp: bool,
    /// When true, decoded `Engine.Terrain` actors (`ow_assets::terrain`) of non-excluded levels contribute triangle
    /// brushes.
    pub include_terrain: bool,
}

impl CollisionOptions {
    /// The H4 `--walk` baseline: all levels, `RB_BodySetup` hulls only (bit-identical to [`build`]).
    pub fn walk_default() -> Self {
        Self {
            excluded_levels: Vec::new(),
            per_poly_fallback: false,
            include_bsp: false,
            include_terrain: false,
        }
    }

    /// Full play-mode collision: excludes `excluded_levels` and adds per-polygon static mesh fallback, BSP, and
    /// terrain triangle brushes.
    pub fn full_play(excluded_levels: Vec<String>) -> Self {
        Self {
            excluded_levels,
            per_poly_fallback: true,
            include_bsp: true,
            include_terrain: true,
        }
    }
}

impl Default for CollisionOptions {
    fn default() -> Self {
        Self::walk_default()
    }
}

/// What the collision build read and placed, and what it could not.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CollisionCensus {
    /// Every placement of the scene.
    pub placements: usize,
    /// Placements skipped because their level was listed in [`CollisionOptions::excluded_levels`].
    pub skipped_excluded_level: usize,
    /// Placements whose component has both flags true, and those with either false.
    pub blocking: usize,
    pub not_blocking: usize,
    /// Of the non-blocking placements: those whose component tags neither flag false itself (the tool would have
    /// kept them, taking an untagged flag as true).
    pub not_blocking_by_class_default: usize,
    /// Placements whose component's flags could not be read (the error text and count).
    pub flags_unreadable: DetMap<String, usize>,
    /// Blocking placements by what their mesh gave.
    pub placed_with_hulls: usize,
    /// Blocking placements without hulls that received per-polygon LOD 0 triangle brushes.
    pub placed_per_poly: usize,
    pub mesh_without_body: usize,
    pub mesh_not_decoded: usize,
    pub body_refused: usize,
    pub body_empty: usize,
    pub pose_refused: usize,
    /// Distinct meshes of blocking placements: with a body that decoded, without a body, refused.
    pub meshes_with_body: usize,
    pub meshes_without_body: usize,
    pub meshes_body_refused: DetMap<String, usize>,
    /// Hulls over the distinct decoded bodies, and brushes placed in the world (hulls plus any per-poly/BSP/terrain
    /// triangle brushes).
    pub body_hulls: usize,
    pub brushes: usize,
    /// Triangle brushes emitted by `per_poly_fallback`.
    pub per_poly_brushes: usize,
    /// Persistent-level BSP models that contributed at least one triangle brush, and total BSP triangle brushes.
    pub bsp_models: usize,
    pub bsp_brushes: usize,
    /// Decoded terrain actors that contributed at least one triangle brush, and total terrain triangle brushes.
    pub terrain_meshes: usize,
    pub terrain_brushes: usize,
    /// Brushes by the level their placement/model/terrain belongs to.
    pub brushes_by_level: DetMap<String, usize>,
    /// Hulls or triangles that did not become a brush, by reason.
    pub brushes_refused: DetMap<String, usize>,
    /// The parts no collision is read for yet.
    pub not_yet: Vec<(String, u64, NotYet)>,
}

/// The collision world of a scene and its census.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LevelCollision {
    pub world: CollisionWorld,
    pub census: CollisionCensus,
    /// Mapping from placement [`ExportKey`] to the [`Brush::source`] tag assigned to its brushes in [`Self::world`].
    pub placement_sources: DetMap<ExportKey, u32>,
    /// Human-readable labels for non-placement collision sources (BSP and terrain), keyed by [`Brush::source`].
    pub extra_source_labels: DetMap<u32, String>,
}

impl LevelCollision {
    /// Builds a `LevelCollision` from an existing collision world and placement-to-source mapping (useful for
    /// synthetic tests).
    pub fn from_world(world: CollisionWorld, placement_sources: DetMap<ExportKey, u32>) -> Self {
        Self {
            world,
            census: CollisionCensus::default(),
            placement_sources,
            extra_source_labels: DetMap::new(),
        }
    }

    /// Returns the collision [`Brush::source`] tag assigned to placement `key`, if it contributed at least one brush.
    pub fn placement_source(&self, key: &ExportKey) -> Option<u32> {
        self.placement_sources.get(key).copied()
    }

    /// Builds the dense label table indexed by [`Brush::source`] for shot/impact logs: placement ordinals first,
    /// followed by any BSP and terrain sources recorded in [`Self::extra_source_labels`].
    pub fn source_labels(&self, scene: &Scene) -> Vec<String> {
        let mut labels: Vec<String> = scene
            .placements
            .values()
            .map(|p| format!("{} ({})", p.path, p.mesh))
            .collect();
        for (&source, label) in self.extra_source_labels.iter() {
            let idx = source as usize;
            if idx >= labels.len() {
                labels.resize(idx + 1, String::new());
            }
            labels[idx] = label.clone();
        }
        labels
    }
}

/// A body read once per mesh path.
enum BodyState {
    Decoded(BodyCollision),
    NoBody,
    NotDecoded,
    Refused(String),
}

fn is_excluded_level(name: &str, excluded_levels: &[String]) -> bool {
    excluded_levels.iter().any(|ex| ex.eq_ignore_ascii_case(name))
}

/// Builds the collision of `scene`, reading component flags and bodies through `defs` and `space` (the store and
/// object space the scene was loaded with). Unchanged H4 `--walk` baseline: hulls only, no excluded levels.
pub fn build(scene: &Scene, defs: &mut DefStore, space: &mut ObjectSpace) -> LevelCollision {
    build_with_options(scene, defs, space, &CollisionOptions::walk_default())
}

/// Builds the collision of `scene` according to `options` (level exclusions, optional per-polygon static mesh
/// fallback, BSP, and terrain triangle brushes).
pub fn build_with_options(
    scene: &Scene,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    options: &CollisionOptions,
) -> LevelCollision {
    let mut census = CollisionCensus::default();
    let mut bodies: DetMap<String, BodyState> = DetMap::new();
    let mut brushes = Vec::new();
    let mut placement_sources: DetMap<ExportKey, u32> = DetMap::new();
    let mut extra_source_labels: DetMap<u32, String> = DetMap::new();

    for (placement_idx, (key, placement)) in scene.placements.iter().enumerate() {
        census.placements = census.placements.saturating_add(1);
        let Some(level) = scene.levels.get(key.level as usize) else {
            bump(&mut census.flags_unreadable, "no such level".into());
            continue;
        };
        if is_excluded_level(&level.name, &options.excluded_levels) {
            census.skipped_excluded_level = census.skipped_excluded_level.saturating_add(1);
            continue;
        }
        let (comp_obj, collide, block) = if key.export <= 0 {
            // Synthesized `InteractiveObjectDefinition` static-mesh placement: default colliding.
            (None, true, true)
        } else {
            let comp_obj = match defs.load_export(space, level.package, key.export, PropertyPrefix::Component) {
                Ok(o) => o,
                Err(e) => {
                    bump(&mut census.flags_unreadable, e.to_string());
                    continue;
                }
            };
            let flags = read_bool(space, comp_obj, "CollideActors")
                .and_then(|c| Ok((c, read_bool(space, comp_obj, "BlockActors")?)));
            let (collide, block) = match flags {
                Ok(f) => f,
                Err(e) => {
                    bump(&mut census.flags_unreadable, e);
                    continue;
                }
            };
            (Some(comp_obj), collide, block)
        };
        if !(collide && block) {
            census.not_blocking = census.not_blocking.saturating_add(1);
            if key.export > 0 && !own_flag_false(defs, level.package, key.export) {
                census.not_blocking_by_class_default = census.not_blocking_by_class_default.saturating_add(1);
            }
            continue;
        }
        census.blocking = census.blocking.saturating_add(1);
        if !bodies.contains_key(placement.mesh.as_str()) {
            let state = body_of(scene, defs, &placement.mesh);
            match &state {
                BodyState::Decoded(b) => {
                    census.meshes_with_body = census.meshes_with_body.saturating_add(1);
                    census.body_hulls = census.body_hulls.saturating_add(b.hulls.len());
                }
                BodyState::NoBody => census.meshes_without_body = census.meshes_without_body.saturating_add(1),
                BodyState::Refused(reason) => {
                    bump(&mut census.meshes_body_refused, reason.clone());
                }
                BodyState::NotDecoded => {}
            }
            bodies.insert(placement.mesh.clone(), state);
        }
        let source = u32::try_from(placement_idx).unwrap_or(u32::MAX);
        let fallback_needed = match bodies.get(placement.mesh.as_str()) {
            Some(BodyState::Decoded(b)) if !b.hulls.is_empty() => false,
            Some(BodyState::Decoded(_)) => {
                census.body_empty = census.body_empty.saturating_add(1);
                true
            }
            Some(BodyState::NoBody) => {
                census.mesh_without_body = census.mesh_without_body.saturating_add(1);
                true
            }
            Some(BodyState::Refused(_)) => {
                census.body_refused = census.body_refused.saturating_add(1);
                continue;
            }
            Some(BodyState::NotDecoded) | None => {
                census.mesh_not_decoded = census.mesh_not_decoded.saturating_add(1);
                continue;
            }
        };
        if fallback_needed {
            if !options.per_poly_fallback {
                continue;
            }
            if let Some(comp_obj) = comp_obj
                && !blocks_pawn_per_poly(defs, space, level.package, key.export, comp_obj, &placement.owner_class)
            {
                continue;
            }
            let Some(affine) = world_affine(&placement.pose) else {
                census.pose_refused = census.pose_refused.saturating_add(1);
                continue;
            };
            let added = append_mesh_per_poly(
                scene,
                &placement.mesh,
                &affine,
                source,
                &level.name,
                &mut brushes,
                &mut census,
            );
            if added > 0 {
                census.placed_per_poly = census.placed_per_poly.saturating_add(1);
                placement_sources.insert(*key, source);
            }
            continue;
        }
        let Some(BodyState::Decoded(body)) = bodies.get(placement.mesh.as_str()) else {
            continue;
        };
        let Some(affine) = world_affine(&placement.pose) else {
            census.pose_refused = census.pose_refused.saturating_add(1);
            continue;
        };
        census.placed_with_hulls = census.placed_with_hulls.saturating_add(1);
        let mut added_brushes = false;
        for hull in &body.hulls {
            let points: Vec<V3> = hull.vertices.iter().map(|v| affine.point(*v)).collect();
            match Brush::from_hull(&points, &hull.triangles, source) {
                Ok(b) => {
                    brushes.push(b);
                    added_brushes = true;
                    census.brushes = census.brushes.saturating_add(1);
                    bump(&mut census.brushes_by_level, level.name.clone());
                }
                Err(e) => bump(&mut census.brushes_refused, e.to_string()),
            }
        }
        if added_brushes {
            placement_sources.insert(*key, source);
        }
    }

    let mut next_extra_source = u32::try_from(scene.placements.len()).unwrap_or(u32::MAX);

    if options.include_bsp {
        append_bsp_collision(
            scene,
            defs,
            &options.excluded_levels,
            &mut next_extra_source,
            &mut brushes,
            &mut extra_source_labels,
            &mut census,
        );
    }

    if options.include_terrain {
        append_terrain_collision(
            scene,
            defs,
            &options.excluded_levels,
            &mut next_extra_source,
            &mut brushes,
            &mut extra_source_labels,
            &mut census,
        );
    }

    if !options.include_terrain {
        let terrain_components: u64 = scene.terrains.values().map(|t| u64::from(t.components)).sum();
        census.not_yet.push((
            format!("terrain collision ({} actors)", scene.terrains.len()),
            terrain_components,
            NotYet::not_ported("terrain collision (tools/terrain_decode.py)", RECORD),
        ));
    }
    if !options.include_bsp {
        let bsp: u64 = scene.models.values().map(|m| u64::from(m.models)).sum();
        census.not_yet.push((
            "BSP collision (models)".into(),
            bsp,
            NotYet::not_ported("BSP collision (tools/bsp_decode.py)", RECORD),
        ));
    }
    census.not_yet.push((
        "blocking volumes".into(),
        0,
        NotYet::not_ported("blocking volumes (tools/collision_volumes.py)", RECORD),
    ));
    if !options.per_poly_fallback {
        census.not_yet.push((
            "per-polygon collision of meshes without a body (placements)".into(),
            census.mesh_without_body as u64,
            NotYet::not_read("per-polygon (kDOP) static mesh collision", RECORD),
        ));
    }
    LevelCollision {
        world: CollisionWorld::new(brushes),
        census,
        placement_sources,
        extra_source_labels,
    }
}

/// True when a per-polygon fallback placement should block non-zero-extent pawn sweeps: rejects components whose
/// `BlockNonZeroExtent` is explicitly false, and non-collection actors whose owner `bCollideActors` or `bBlockActors`
/// is explicitly false (such as skybox `BorealisMesh`, `Moon`, `MoonBase02`, and hidden `SantuaryDome_Smesh`).
fn blocks_pawn_per_poly(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    package: ow_package::PackageId,
    export: i32,
    comp_obj: ObjRef,
    owner_class: &str,
) -> bool {
    if read_bool(space, comp_obj, "BlockNonZeroExtent") == Ok(false) {
        return false;
    }
    if owner_class == "Engine.StaticMeshCollectionActor" {
        return true;
    }
    let outer = usize::try_from(export.saturating_sub(1))
        .ok()
        .and_then(|idx| defs.packages().get(package).exports.get(idx))
        .map_or(0, |entry| entry.outer);
    if outer <= 0 {
        return true;
    }
    let Ok(owner_obj) = defs.load_export(space, package, outer, PropertyPrefix::PlacedActor) else {
        return true;
    };
    if read_bool(space, owner_obj, "bCollideActors") == Ok(false) {
        return false;
    }
    if read_bool(space, owner_obj, "bBlockActors") == Ok(false) {
        return false;
    }
    true
}

/// Emits world-space triangle brushes from LOD 0 of `mesh_path` into `brushes`, respecting UE3
/// `FStaticMeshElement.EnableCollision` on every section when sections are present so decorative
/// non-colliding meshes (such as `Prop_Papers.Meshes.CrumpledPaper`) emit zero phantom collision.
/// Returns how many brushes were added.
fn append_mesh_per_poly(
    scene: &Scene,
    mesh_path: &str,
    affine: &Affine,
    source: u32,
    level_name: &str,
    brushes: &mut Vec<Brush>,
    census: &mut CollisionCensus,
) -> usize {
    let Some(mesh) = scene.meshes.get(mesh_path) else {
        return 0;
    };
    let MeshStatus::Decoded(asset) = &mesh.status else {
        return 0;
    };
    let Some(lod) = asset.lods.first() else {
        return 0;
    };
    if lod.vertices.is_empty() || lod.indices.len() < 3 {
        return 0;
    }
    let world_verts: Vec<V3> = lod
        .vertices
        .iter()
        .map(|v| affine.point([f64::from(v.position[0]), f64::from(v.position[1]), f64::from(v.position[2])]))
        .collect();
    let mut added = 0usize;
    let mut emit_slice = |slice: &[u32]| {
        for tri in slice.chunks_exact(3) {
            let (Some(&a), Some(&b), Some(&c)) = (
                world_verts.get(tri[0] as usize),
                world_verts.get(tri[1] as usize),
                world_verts.get(tri[2] as usize),
            ) else {
                continue;
            };
            match Brush::from_triangle(a, b, c, source) {
                Ok(brush) => {
                    brushes.push(brush);
                    added = added.saturating_add(1);
                    census.brushes = census.brushes.saturating_add(1);
                    census.per_poly_brushes = census.per_poly_brushes.saturating_add(1);
                    bump(&mut census.brushes_by_level, level_name.to_string());
                }
                Err(e) => bump(&mut census.brushes_refused, e.to_string()),
            }
        }
    };
    if lod.sections.is_empty() {
        emit_slice(&lod.indices);
    } else {
        for sec in &lod.sections {
            if !sec.enable_collision || sec.face_count == 0 {
                continue;
            }
            let start = sec.first_index as usize;
            let count = (sec.face_count as usize).saturating_mul(3);
            let Some(end) = start.checked_add(count) else {
                continue;
            };
            if let Some(slice) = lod.indices.get(start..end) {
                emit_slice(slice);
            }
        }
    }
    added
}

/// Decodes solid persistent-level root `Engine.Model` BSP geometry for all non-excluded levels into triangle brushes.
fn append_bsp_collision(
    scene: &Scene,
    defs: &DefStore,
    excluded_levels: &[String],
    next_source: &mut u32,
    brushes: &mut Vec<Brush>,
    extra_source_labels: &mut DetMap<u32, String>,
    census: &mut CollisionCensus,
) {
    if scene.models.is_empty() {
        return;
    }
    let bsp_options = BspBatchOptions {
        skip_poly_flags: bsp::PF_NOT_SOLID | bsp::PF_FAKE_BACKDROP | bsp::PF_PORTAL,
        ..BspBatchOptions::default()
    };
    let packages = defs.packages();
    for &level_key in scene.models.keys() {
        let Some(level) = scene.levels.get(level_key as usize) else {
            continue;
        };
        if is_excluded_level(&level.name, excluded_levels) {
            continue;
        }
        let pkg = packages.get(level.package);
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for export in 1..=count {
            if bsp::require_persistent_level_root(pkg, export, "Engine.Model").is_err() {
                continue;
            }
            let Ok(model) = bsp::decode_model(pkg, export, bsp::MODEL_PROPERTY_OFFSET, &NoArrayTypes) else {
                continue;
            };
            let Ok(batches) = bsp::build_surface_batches(&model, &bsp_options) else {
                continue;
            };
            let mut model_added = 0usize;
            for batch in &batches {
                if batch.indices.len() < 3 {
                    continue;
                }
                let source = *next_source;
                let mut batch_added = 0usize;
                for tri in batch.indices.chunks_exact(3) {
                    let (Some(va), Some(vb), Some(vc)) = (
                        batch.vertices.get(tri[0] as usize),
                        batch.vertices.get(tri[1] as usize),
                        batch.vertices.get(tri[2] as usize),
                    ) else {
                        continue;
                    };
                    let a = [f64::from(va.position[0]), f64::from(va.position[1]), f64::from(va.position[2])];
                    let b = [f64::from(vb.position[0]), f64::from(vb.position[1]), f64::from(vb.position[2])];
                    let c = [f64::from(vc.position[0]), f64::from(vc.position[1]), f64::from(vc.position[2])];
                    match Brush::from_triangle(a, b, c, source) {
                        Ok(brush) => {
                            brushes.push(brush);
                            batch_added = batch_added.saturating_add(1);
                            census.brushes = census.brushes.saturating_add(1);
                            census.bsp_brushes = census.bsp_brushes.saturating_add(1);
                            bump(&mut census.brushes_by_level, level.name.clone());
                        }
                        Err(e) => bump(&mut census.brushes_refused, e.to_string()),
                    }
                }
                if batch_added > 0 {
                    extra_source_labels.insert(source, format!("BSP {}:{}", level.name, model.path));
                    *next_source = next_source.saturating_add(1);
                    model_added = model_added.saturating_add(batch_added);
                }
            }
            if model_added > 0 {
                census.bsp_models = census.bsp_models.saturating_add(1);
            }
        }
    }
}

/// Decodes `Engine.Terrain` actors for all non-excluded levels into world-space triangle brushes.
fn append_terrain_collision(
    scene: &Scene,
    defs: &DefStore,
    excluded_levels: &[String],
    next_source: &mut u32,
    brushes: &mut Vec<Brush>,
    extra_source_labels: &mut DetMap<u32, String>,
    census: &mut CollisionCensus,
) {
    if scene.terrains.is_empty() {
        return;
    }
    let terrains = scene.decode_terrains_excluding(defs, excluded_levels);
    for (idx, mesh) in terrains.meshes.iter().enumerate() {
        if mesh.indices.len() < 3 {
            continue;
        }
        let level_name = terrains
            .mesh_levels
            .get(idx)
            .map(String::as_str)
            .unwrap_or("terrain");
        let source = *next_source;
        let mut mesh_added = 0usize;
        for tri in mesh.indices.chunks_exact(3) {
            let (Some(va), Some(vb), Some(vc)) = (
                mesh.vertices.get(tri[0] as usize),
                mesh.vertices.get(tri[1] as usize),
                mesh.vertices.get(tri[2] as usize),
            ) else {
                continue;
            };
            let a = [f64::from(va.position[0]), f64::from(va.position[1]), f64::from(va.position[2])];
            let b = [f64::from(vb.position[0]), f64::from(vb.position[1]), f64::from(vb.position[2])];
            let c = [f64::from(vc.position[0]), f64::from(vc.position[1]), f64::from(vc.position[2])];
            match Brush::from_triangle(a, b, c, source) {
                Ok(brush) => {
                    brushes.push(brush);
                    mesh_added = mesh_added.saturating_add(1);
                    census.brushes = census.brushes.saturating_add(1);
                    census.terrain_brushes = census.terrain_brushes.saturating_add(1);
                    bump(&mut census.brushes_by_level, level_name.to_string());
                }
                Err(e) => bump(&mut census.brushes_refused, e.to_string()),
            }
        }
        if mesh_added > 0 {
            census.terrain_meshes = census.terrain_meshes.saturating_add(1);
            extra_source_labels.insert(source, format!("Terrain {level_name}:{}", mesh.name));
            *next_source = next_source.saturating_add(1);
        }
    }
}

/// The mesh's body: resolved from its `body_setup` reference in the holder package, then read.
fn body_of(scene: &Scene, defs: &mut DefStore, mesh: &str) -> BodyState {
    let Some(m) = scene.meshes.get(mesh) else {
        return BodyState::NotDecoded;
    };
    let (MeshStatus::Decoded(asset), Some(holder)) = (&m.status, &m.holder) else {
        return BodyState::NotDecoded;
    };
    if asset.body_setup == 0 {
        return BodyState::NoBody;
    }
    let resolved = defs.code_mut().1.resolve(holder.package, asset.body_setup);
    match resolved {
        Ok(Some((package, index))) => match read_body_setup(defs.packages().get(package), index) {
            Ok(body) => BodyState::Decoded(body),
            Err(e) => BodyState::Refused(e.to_string()),
        },
        Ok(None) => BodyState::NoBody,
        Err(e) => BodyState::Refused(e.to_string()),
    }
}

/// True when the component's own tags set `CollideActors` or `BlockActors` false (`prepare_level.py` reads only
/// these). An unreadable stream counts as not set.
fn own_flag_false(defs: &DefStore, package: ow_package::PackageId, export: i32) -> bool {
    let pkg = defs.packages().get(package);
    let Ok(tagged) = ow_package::props::read_tagged(
        pkg,
        export,
        PropertyPrefix::Component.bytes(),
        &ow_package::props::NoArrayTypes,
    ) else {
        return false;
    };
    tagged.entries.iter().any(|e| {
        matches!(
            (e.name.as_str(), &e.value),
            ("CollideActors" | "BlockActors", ow_package::props::PropValue::Bool(false))
        )
    })
}

/// A placement's world transform.
fn world_affine(pose: &Pose) -> Option<Affine> {
    match pose {
        Pose::Attached { actor, component } => component_to_world(
            &FramePlacement::new(component.translation, component.rotation, component.scale, component.scale3d),
            &FramePlacement::new(actor.location, actor.rotation, actor.draw_scale, actor.draw_scale3d),
        ),
        Pose::Collection { matrix, scale3d, scale, .. } => {
            let plane = |i: usize| [matrix[i], matrix[i + 1], matrix[i + 2], matrix[i + 3]];
            let m = Ue3Matrix { x_plane: plane(0), y_plane: plane(4), z_plane: plane(8), w_plane: plane(12) };
            Affine::from_ue3_matrix(&m, [scale3d[0] * scale, scale3d[1] * scale, scale3d[2] * scale])
        }
    }
}

fn bump(map: &mut DetMap<String, usize>, key: String) {
    let n = map.entry(key).or_insert(0);
    *n = n.saturating_add(1);
}

fn read_bool(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<bool, String> {
    let class = space.heap.get(o).map_err(|e| e.to_string())?.class;
    let Some(p) = space.prop(class, name) else {
        return Err(format!("the class declares no {name}"));
    };
    match space.read(o, PropAddr::scalar(p)).map_err(|e| format!("{name}: {e}"))? {
        Value::Bool(b) => Ok(*b),
        v => Err(format!("{name} is a {}, not a bool", v.kind_name())),
    }
}
