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
use super::geom::{V3, is_finite};
use crate::placement::{Affine, Placement as FramePlacement, Ue3Matrix, component_to_world};
use crate::scene::{ExportKey, MeshStatus, Pose, Scene, StaticMeshCollisionFlags};

/// The record a `NotYet` of this module names.
pub const RECORD: &str = "docs/decisions/2026-11/2026-11-16-52-host-movement-and-collision-h4.md";

/// Strict upper bound on per-polygon triangle brushes emitted for any single static-mesh placement
/// (host safety cap against corrupt or pathological high-poly meshes; **UNVERIFIED**).
pub const MAX_PER_POLY_TRIANGLES_PER_PLACEMENT: usize = 65_536;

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
    /// Blocking placements without hulls (or with complex per-polygon collision enabled) that received
    /// per-polygon LOD 0 triangle brushes.
    pub placed_per_poly: usize,
    /// Subset of [`Self::placed_per_poly`] whose `Engine.StaticMesh` explicitly requested complex per-polygon
    /// collision (`UseSimpleBoxCollision = False` or `UseSimpleLineCollision = False`).
    pub placed_complex_mesh: usize,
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
    let mut collision_flags_cache: DetMap<String, Option<StaticMeshCollisionFlags>> = DetMap::new();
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
        // When `per_poly_fallback` is enabled, honor `Engine.StaticMesh.UseSimpleBoxCollision = False`
        // and `UseSimpleLineCollision = False` (`bUseSimpleLineCollision = False`) for hollow/complex
        // meshes (cliffs, ship hulls, bridges, ice caves, walkways, doorways) so they emit per-polygon
        // LOD 0 triangles instead of sealing walkable paths with a coarse `RB_BodySetup` box/convex hull.
        // Kept inactive for `walk_default()` (`per_poly_fallback == false`) so H4 `--walk` baselines
        // remain bit-identical. UNVERIFIED.
        let collision_flags = if options.per_poly_fallback {
            *collision_flags_cache
                .entry(placement.mesh.clone())
                .or_insert_with(|| scene.mesh_collision_flags(defs, &placement.mesh))
        } else {
            None
        };
        let requires_complex =
            collision_flags.is_some_and(StaticMeshCollisionFlags::requires_per_poly_collision);
        let mut fallback_needed = match bodies.get(placement.mesh.as_str()) {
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
                if requires_complex {
                    true
                } else {
                    continue;
                }
            }
            Some(BodyState::NotDecoded) | None => {
                census.mesh_not_decoded = census.mesh_not_decoded.saturating_add(1);
                continue;
            }
        };
        if options.per_poly_fallback && requires_complex {
            fallback_needed = true;
        }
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
                if requires_complex {
                    census.placed_complex_mesh = census.placed_complex_mesh.saturating_add(1);
                }
                placement_sources.insert(*key, source);
            }
            continue;
        }
        let Some(BodyState::Decoded(body)) = bodies.get(placement.mesh.as_str()) else {
            continue;
        };
        if options.per_poly_fallback
            && let Some(comp_obj) = comp_obj
            && !blocks_pawn_per_poly(defs, space, level.package, key.export, comp_obj, &placement.owner_class)
        {
            continue;
        }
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
    append_mesh_per_poly_with_budget(
        scene,
        mesh_path,
        affine,
        source,
        level_name,
        MAX_PER_POLY_TRIANGLES_PER_PLACEMENT,
        brushes,
        census,
    )
}

#[allow(clippy::too_many_arguments)]
fn append_mesh_per_poly_with_budget(
    scene: &Scene,
    mesh_path: &str,
    affine: &Affine,
    source: u32,
    level_name: &str,
    max_triangles: usize,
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
    let world_verts: Vec<Option<V3>> = lod
        .vertices
        .iter()
        .map(|v| {
            if !v.position.iter().all(|c| c.is_finite()) {
                return None;
            }
            let p = affine.point([
                f64::from(v.position[0]),
                f64::from(v.position[1]),
                f64::from(v.position[2]),
            ]);
            is_finite(p).then_some(p)
        })
        .collect();
    let mut added = 0usize;
    let mut emit_slice = |slice: &[u32]| -> bool {
        for tri in slice.chunks_exact(3) {
            if added >= max_triangles {
                bump(
                    &mut census.brushes_refused,
                    "per-poly triangle budget exceeded".to_string(),
                );
                return true;
            }
            let (i0, i1, i2) = (tri[0], tri[1], tri[2]);
            if i0 == i1 || i1 == i2 || i0 == i2 {
                bump(&mut census.brushes_refused, "degenerate triangle".to_string());
                continue;
            }
            let (Some(va), Some(vb), Some(vc)) = (
                world_verts.get(i0 as usize),
                world_verts.get(i1 as usize),
                world_verts.get(i2 as usize),
            ) else {
                bump(
                    &mut census.brushes_refused,
                    "triangle vertex index out of range".to_string(),
                );
                continue;
            };
            let (Some(a), Some(b), Some(c)) = (*va, *vb, *vc) else {
                bump(
                    &mut census.brushes_refused,
                    "non-finite triangle vertex".to_string(),
                );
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
        false
    };
    if lod.sections.is_empty() {
        let _ = emit_slice(&lod.indices);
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
            if let Some(slice) = lod.indices.get(start..end)
                && emit_slice(slice)
            {
                break;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
    use crate::movement::collide::Shape;
    use crate::scene::{
        ActorPose, ComponentPose, HiddenFlags, Holder, Placement, SceneAssets, SceneLevel, SceneMesh,
    };
    use ow_core::units::Rotator;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints};

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn plane(p: [f32; 4]) -> Vec<u8> {
        f32s(&[p[3], p[0], p[1], p[2]])
    }

    /// Synthetic doorway mesh with `UseSimpleBoxCollision = false` and a solid sealing `BoxElem` in its
    /// `RB_BodySetup`: verifies `per_poly_fallback: true` emits LOD 0 per-poly triangles (leaving the doorway
    /// opening walkable) while `CollisionOptions::walk_default()` keeps the simple hull bit-identical.
    #[test]
    fn use_simple_box_collision_false_uses_per_poly_when_fallback_enabled_and_keeps_hull_for_walk_default() {
        let core_bytes = {
            let mut d = Declarations::new(&["Float", "Int"]);
            let object = d.cls("Object", 0);
            d.default_object(object, "Object");
            let vector = d.struct_in(object, "Vector", 0, None);
            for f in ["Z", "Y", "X"] {
                d.prop("Float", vector, f, 0);
            }
            let rotator = d.struct_in(object, "Rotator", 0, None);
            for f in ["Roll", "Yaw", "Pitch"] {
                d.prop("Int", rotator, f, 0);
            }
            let component = d.cls("Component", object);
            d.default_object(component, "Component");
            d.build()
        };
        let engine_bytes = {
            let mut d = Declarations::new(&["Bool", "Float", "Struct"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let object = d.p.add_import("Core", "Class", core, "Object");
            let component = d.p.add_import("Core", "Class", core, "Component");
            let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
            let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");

            let actor = d.cls("Actor", object);
            d.prop("Bool", actor, "bCollideActors", 0);
            d.prop("Bool", actor, "bBlockActors", 0);
            d.prop("Struct", actor, "Location", vector);
            d.prop("Struct", actor, "Rotation", rotator);
            d.prop("Float", actor, "DrawScale", 0);
            d.prop("Struct", actor, "DrawScale3D", vector);
            let mut actor_cdo = ints(&[0]);
            actor_cdo.extend(d.p.bool_tag("bCollideActors", true));
            actor_cdo.extend(d.p.bool_tag("bBlockActors", true));
            actor_cdo.extend(d.p.float_tag("DrawScale", 1.0));
            actor_cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &f32s(&[1.0, 1.0, 1.0])));
            actor_cdo.extend_from_slice(&d.none);
            d.p.add_export(actor, "Default__Actor", actor_cdo);

            let actor_comp = d.cls("ActorComponent", component);
            d.default_object(actor_comp, "ActorComponent");
            let prim = d.cls("PrimitiveComponent", actor_comp);
            for flag in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                d.prop("Bool", prim, flag, 0);
            }
            let mut prim_cdo = ints(&[0]);
            for flag in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                prim_cdo.extend(d.p.bool_tag(flag, true));
            }
            prim_cdo.extend_from_slice(&d.none);
            d.p.add_export(prim, "Default__PrimitiveComponent", prim_cdo);

            let smc = d.cls("StaticMeshComponent", prim);
            d.default_object(smc, "StaticMeshComponent");
            for (name, sup) in [
                ("StaticMeshActor", actor),
                ("World", object),
                ("Level", object),
                ("StaticMesh", object),
                ("RB_BodySetup", object),
            ] {
                let cls = d.cls(name, sup);
                d.default_object(cls, name);
            }
            d.build()
        };

        let (lvl_bytes, comp_doorway, comp_solid, mesh_doorway_exp, mesh_solid_exp, body_exp) = {
            let mut p = PackageBuilder::new_empty();
            p.names(["None"]);
            let engine = p.add_import("Core", "Package", 0, "Engine");
            let cls_world = p.add_import("Core", "Class", engine, "World");
            let cls_level = p.add_import("Core", "Class", engine, "Level");
            let cls_sma = p.add_import("Core", "Class", engine, "StaticMeshActor");
            let cls_smc = p.add_import("Core", "Class", engine, "StaticMeshComponent");
            let cls_sm = p.add_import("Core", "Class", engine, "StaticMesh");
            let cls_body = p.add_import("Core", "Class", engine, "RB_BodySetup");

            let world = p.add_export(cls_world, "TheWorld", vec![0u8; 4]);
            let mut lvl_exp = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
            lvl_exp.outer = world;
            let level = p.add_export_with(lvl_exp);

            let make_actor = |p: &mut PackageBuilder, name: &str| -> i32 {
                let mut body = vec![0u8; 26];
                body.extend(p.bool_tag("bCollideActors", true));
                body.extend(p.bool_tag("bBlockActors", true));
                body.extend(p.none());
                let mut exp = Export::new(cls_sma, name, body);
                exp.outer = level;
                p.add_export_with(exp)
            };
            let make_comp = |p: &mut PackageBuilder, outer: i32, name: &str| -> i32 {
                let mut body = vec![0u8; 8];
                body.extend(p.bool_tag("CollideActors", true));
                body.extend(p.bool_tag("BlockActors", true));
                body.extend(p.bool_tag("BlockNonZeroExtent", true));
                body.extend(p.none());
                let mut exp = Export::new(cls_smc, name, body);
                exp.outer = outer;
                p.add_export_with(exp)
            };

            let a_doorway = make_actor(&mut p, "StaticMeshActor_Doorway");
            let c_doorway = make_comp(&mut p, a_doorway, "StaticMeshComponent_Doorway");
            let a_solid = make_actor(&mut p, "StaticMeshActor_Solid");
            let c_solid = make_comp(&mut p, a_solid, "StaticMeshComponent_Solid");

            // Solid 200x200x200 BoxElem centered at (0, 0, 100) sealing the entire opening.
            let mut box_elem = Vec::new();
            let tm = [
                [1.0f32, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 100.0, 1.0],
            ];
            let mut m = Vec::new();
            for row in tm {
                m.extend(plane(row));
            }
            box_elem.extend(p.struct_tag("TM", "Matrix", &m));
            box_elem.extend(p.float_tag("X", 40.0));
            box_elem.extend(p.float_tag("Y", 200.0));
            box_elem.extend(p.float_tag("Z", 200.0));
            box_elem.extend(p.none());
            let mut agg = Vec::new();
            agg.extend(p.array_tag("BoxElems", 1, &box_elem));
            agg.extend(p.none());
            let mut body_payload = vec![0u8; 4];
            body_payload.extend(p.struct_tag("AggGeom", "KAggregateGeom", &agg));
            body_payload.extend(p.none());
            let body_exp = p.add_export(cls_body, "RB_BodySetup_Seal", body_payload);

            // StaticMesh with `UseSimpleBoxCollision = false`.
            let mut doorway_sm = vec![0u8; 4];
            doorway_sm.extend(p.bool_tag("UseSimpleBoxCollision", false));
            doorway_sm.extend(p.none());
            let mesh_doorway = p.add_export(cls_sm, "SynthDoorwayMesh", doorway_sm);

            // Control StaticMesh without `UseSimpleBoxCollision = false` (default true).
            let mut solid_sm = vec![0u8; 4];
            solid_sm.extend(p.bool_tag("UseSimpleBoxCollision", true));
            solid_sm.extend(p.none());
            let mesh_solid = p.add_export(cls_sm, "SynthSolidMesh", solid_sm);

            (p.build(), c_doorway, c_solid, mesh_doorway, mesh_solid, body_exp)
        };

        let scratch = std::env::temp_dir().join(format!(
            "ow-assets-use-simple-box-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", &core_bytes),
            ("Engine.upk", &engine_bytes),
            ("DoorwayTest_P.upk", &lvl_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &scratch,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("DoorwayTest_P").unwrap())
            .expect("load DoorwayTest_P");

        // Hollow frame LOD 0: only a left jamb (y = -100..-70) and right jamb (y = 70..100), leaving
        // the middle opening y = -70..70 completely clear.
        let make_frame_mesh = |export: i32| -> SceneMesh {
            let mut lod = MeshLod::default();
            for pos in [
                // Left jamb quad (2 tris at x = 0, y = -100..-70, z = 0..200)
                [0.0, -100.0, 0.0],
                [0.0, -70.0, 0.0],
                [0.0, -70.0, 200.0],
                [0.0, -100.0, 200.0],
                // Right jamb quad (2 tris at x = 0, y = 70..100, z = 0..200)
                [0.0, 70.0, 0.0],
                [0.0, 100.0, 0.0],
                [0.0, 100.0, 200.0],
                [0.0, 70.0, 200.0],
            ] {
                let mut v = MeshVertex::default();
                v.position = pos;
                v.normal = [1.0, 0.0, 0.0];
                lod.vertices.push(v);
            }
            lod.indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
            let mut sec = MeshSection::default();
            sec.face_count = 4;
            sec.max_vertex = 7;
            sec.enable_collision = true;
            lod.sections.push(sec);
            let mut asset = MeshAsset::default();
            asset.body_setup = body_exp;
            asset.lods.push(lod);
            SceneMesh {
                holder: Some(Holder {
                    package: pkg_id,
                    file: "DoorwayTest_P".into(),
                    export,
                }),
                status: MeshStatus::Decoded(asset),
                section_materials: vec![None],
            }
        };

        let mut scene = Scene::empty("DoorwayTest_P", SceneAssets::new(&scratch));
        scene.levels.push(SceneLevel {
            name: "DoorwayTest_P".into(),
            package: pkg_id,
        });
        scene
            .meshes
            .insert("DoorwayTest_P.SynthDoorwayMesh".into(), make_frame_mesh(mesh_doorway_exp));
        scene
            .meshes
            .insert("DoorwayTest_P.SynthSolidMesh".into(), make_frame_mesh(mesh_solid_exp));

        let pose_at = |x: f32| Pose::Attached {
            actor: ActorPose {
                location: [x, 0.0, 0.0],
                rotation: Rotator::default(),
                draw_scale: 1.0,
                draw_scale3d: [1.0; 3],
            },
            component: ComponentPose {
                translation: [0.0; 3],
                rotation: Rotator::default(),
                scale: 1.0,
                scale3d: [1.0; 3],
            },
        };
        scene.placements.insert(
            ExportKey { level: 0, export: comp_doorway },
            Placement {
                path: "TheWorld.PersistentLevel.StaticMeshActor_Doorway.StaticMeshComponent_Doorway".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "DoorwayTest_P.SynthDoorwayMesh".into(),
                pose: pose_at(200.0),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            ExportKey { level: 0, export: comp_solid },
            Placement {
                path: "TheWorld.PersistentLevel.StaticMeshActor_Solid.StaticMeshComponent_Solid".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "DoorwayTest_P.SynthSolidMesh".into(),
                pose: pose_at(600.0),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        let mut space = ObjectSpace::new();
        let pawn = Shape::Cylinder {
            radius: 30.0,
            half_height: 80.0,
        };

        // 1. `walk_default()` (`per_poly_fallback: false`): keeps simple BoxElem hulls for both placements.
        let walk_col = build_with_options(&scene, &mut defs, &mut space, &CollisionOptions::walk_default());
        assert_eq!(walk_col.census.placed_with_hulls, 2);
        assert_eq!(walk_col.census.placed_per_poly, 0);
        assert_eq!(walk_col.census.per_poly_brushes, 0);
        assert!(
            walk_col.world.trace(&pawn, [0.0, 0.0, 100.0], [400.0, 0.0, 100.0]).blocked(),
            "walk_default must keep the simple BoxElem sealing hull"
        );

        // 2. `per_poly_fallback: true`: doorway mesh (`UseSimpleBoxCollision = false`) emits its 4 per-poly
        //    jamb triangles so the center opening is walkable, while the control mesh keeps its simple BoxElem.
        let mut play_opts = CollisionOptions::walk_default();
        play_opts.per_poly_fallback = true;
        let play_col = build_with_options(&scene, &mut defs, &mut space, &play_opts);
        assert_eq!(play_col.census.placed_with_hulls, 1);
        assert_eq!(play_col.census.placed_per_poly, 1);
        assert_eq!(play_col.census.placed_complex_mesh, 1);
        assert_eq!(play_col.census.per_poly_brushes, 4);
        assert!(
            !play_col.world.trace(&pawn, [0.0, 0.0, 100.0], [400.0, 0.0, 100.0]).blocked(),
            "per_poly_fallback must leave the UseSimpleBoxCollision=false doorway opening walkable"
        );
        assert!(
            play_col.world.trace(&pawn, [0.0, -85.0, 100.0], [400.0, -85.0, 100.0]).blocked(),
            "per_poly_fallback must still block on the doorway's left jamb triangles"
        );
        assert!(
            play_col.world.trace(&pawn, [450.0, 0.0, 100.0], [750.0, 0.0, 100.0]).blocked(),
            "control mesh with UseSimpleBoxCollision=true must still use its simple BoxElem hull"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// Verifies that `UseSimpleLineCollision = false` and `bUseSimpleLineCollision = false` both
    /// route complex/hollow meshes to per-polygon LOD 0 triangle collision (never sealing openings
    /// with coarse `RB_BodySetup` boxes), while `walk_default()` remains bit-identical.
    #[test]
    fn use_simple_line_collision_false_retains_per_poly_and_guards_nan_inf_degenerate_and_oob() {
        let core_bytes = {
            let mut d = Declarations::new(&["Float", "Int"]);
            let object = d.cls("Object", 0);
            d.default_object(object, "Object");
            let vector = d.struct_in(object, "Vector", 0, None);
            for f in ["Z", "Y", "X"] {
                d.prop("Float", vector, f, 0);
            }
            let rotator = d.struct_in(object, "Rotator", 0, None);
            for f in ["Roll", "Yaw", "Pitch"] {
                d.prop("Int", rotator, f, 0);
            }
            let component = d.cls("Component", object);
            d.default_object(component, "Component");
            d.build()
        };
        let engine_bytes = {
            let mut d = Declarations::new(&["Bool", "Float", "Struct"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let object = d.p.add_import("Core", "Class", core, "Object");
            let component = d.p.add_import("Core", "Class", core, "Component");
            let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
            let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");

            let actor = d.cls("Actor", object);
            d.prop("Bool", actor, "bCollideActors", 0);
            d.prop("Bool", actor, "bBlockActors", 0);
            d.prop("Struct", actor, "Location", vector);
            d.prop("Struct", actor, "Rotation", rotator);
            d.prop("Float", actor, "DrawScale", 0);
            d.prop("Struct", actor, "DrawScale3D", vector);
            let mut actor_cdo = ints(&[0]);
            actor_cdo.extend(d.p.bool_tag("bCollideActors", true));
            actor_cdo.extend(d.p.bool_tag("bBlockActors", true));
            actor_cdo.extend(d.p.float_tag("DrawScale", 1.0));
            actor_cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &f32s(&[1.0, 1.0, 1.0])));
            actor_cdo.extend_from_slice(&d.none);
            d.p.add_export(actor, "Default__Actor", actor_cdo);

            let actor_comp = d.cls("ActorComponent", component);
            d.default_object(actor_comp, "ActorComponent");
            let prim = d.cls("PrimitiveComponent", actor_comp);
            for flag in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                d.prop("Bool", prim, flag, 0);
            }
            let mut prim_cdo = ints(&[0]);
            for flag in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                prim_cdo.extend(d.p.bool_tag(flag, true));
            }
            prim_cdo.extend_from_slice(&d.none);
            d.p.add_export(prim, "Default__PrimitiveComponent", prim_cdo);

            let smc = d.cls("StaticMeshComponent", prim);
            d.default_object(smc, "StaticMeshComponent");
            for (name, sup) in [
                ("StaticMeshActor", actor),
                ("World", object),
                ("Level", object),
                ("StaticMesh", object),
                ("RB_BodySetup", object),
            ] {
                let cls = d.cls(name, sup);
                d.default_object(cls, name);
            }
            d.build()
        };

        let (lvl_bytes, c_line_a, c_line_b, c_dirty, c_nan_pose, m_line_a, m_line_b, m_dirty, body_exp) = {
            let mut p = PackageBuilder::new_empty();
            p.names(["None"]);
            let engine = p.add_import("Core", "Package", 0, "Engine");
            let cls_world = p.add_import("Core", "Class", engine, "World");
            let cls_level = p.add_import("Core", "Class", engine, "Level");
            let cls_sma = p.add_import("Core", "Class", engine, "StaticMeshActor");
            let cls_smc = p.add_import("Core", "Class", engine, "StaticMeshComponent");
            let cls_sm = p.add_import("Core", "Class", engine, "StaticMesh");
            let cls_body = p.add_import("Core", "Class", engine, "RB_BodySetup");

            let world = p.add_export(cls_world, "TheWorld", vec![0u8; 4]);
            let mut lvl_exp = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
            lvl_exp.outer = world;
            let level = p.add_export_with(lvl_exp);

            let make_pair = |p: &mut PackageBuilder, suffix: &str| -> i32 {
                let mut ab = vec![0u8; 26];
                ab.extend(p.bool_tag("bCollideActors", true));
                ab.extend(p.bool_tag("bBlockActors", true));
                ab.extend(p.none());
                let mut ae = Export::new(cls_sma, &format!("Actor_{suffix}"), ab);
                ae.outer = level;
                let a = p.add_export_with(ae);

                let mut cb = vec![0u8; 8];
                cb.extend(p.bool_tag("CollideActors", true));
                cb.extend(p.bool_tag("BlockActors", true));
                cb.extend(p.bool_tag("BlockNonZeroExtent", true));
                cb.extend(p.none());
                let mut ce = Export::new(cls_smc, &format!("Comp_{suffix}"), cb);
                ce.outer = a;
                p.add_export_with(ce)
            };

            let c_line_a = make_pair(&mut p, "LineA");
            let c_line_b = make_pair(&mut p, "LineB");
            let c_dirty = make_pair(&mut p, "Dirty");
            let c_nan_pose = make_pair(&mut p, "NanPose");

            // Sealing 40x200x200 BoxElem centered at (0, 0, 100).
            let mut box_elem = Vec::new();
            let tm = [
                [1.0f32, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 100.0, 1.0],
            ];
            let mut m = Vec::new();
            for row in tm {
                m.extend(plane(row));
            }
            box_elem.extend(p.struct_tag("TM", "Matrix", &m));
            box_elem.extend(p.float_tag("X", 40.0));
            box_elem.extend(p.float_tag("Y", 200.0));
            box_elem.extend(p.float_tag("Z", 200.0));
            box_elem.extend(p.none());
            let mut agg = Vec::new();
            agg.extend(p.array_tag("BoxElems", 1, &box_elem));
            agg.extend(p.none());
            let mut body_payload = vec![0u8; 4];
            body_payload.extend(p.struct_tag("AggGeom", "KAggregateGeom", &agg));
            body_payload.extend(p.none());
            let body_exp = p.add_export(cls_body, "RB_BodySetup_Box", body_payload);

            let mut sm_a = vec![0u8; 4];
            sm_a.extend(p.bool_tag("UseSimpleLineCollision", false));
            sm_a.extend(p.none());
            let m_line_a = p.add_export(cls_sm, "SynthArchLineA", sm_a);

            let mut sm_b = vec![0u8; 4];
            sm_b.extend(p.bool_tag("bUseSimpleLineCollision", false));
            sm_b.extend(p.none());
            let m_line_b = p.add_export(cls_sm, "SynthArchLineB", sm_b);

            let mut sm_dirty = vec![0u8; 4];
            sm_dirty.extend(p.bool_tag("UseSimpleBoxCollision", false));
            sm_dirty.extend(p.none());
            let m_dirty = p.add_export(cls_sm, "SynthDirtyMesh", sm_dirty);

            (
                p.build(),
                c_line_a,
                c_line_b,
                c_dirty,
                c_nan_pose,
                m_line_a,
                m_line_b,
                m_dirty,
                body_exp,
            )
        };

        let scratch = std::env::temp_dir().join(format!(
            "ow-assets-complex-line-guards-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", &core_bytes),
            ("Engine.upk", &engine_bytes),
            ("ComplexLineTest_P.upk", &lvl_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &scratch,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("ComplexLineTest_P").unwrap())
            .expect("load ComplexLineTest_P");

        // Hollow archway LOD 0 (only left + right jambs; center y = -70..70 is open).
        let make_arch_mesh = |export: i32| -> SceneMesh {
            let mut lod = MeshLod::default();
            for pos in [
                [0.0, -100.0, 0.0],
                [0.0, -70.0, 0.0],
                [0.0, -70.0, 200.0],
                [0.0, -100.0, 200.0],
                [0.0, 70.0, 0.0],
                [0.0, 100.0, 0.0],
                [0.0, 100.0, 200.0],
                [0.0, 70.0, 200.0],
            ] {
                let mut v = MeshVertex::default();
                v.position = pos;
                v.normal = [1.0, 0.0, 0.0];
                lod.vertices.push(v);
            }
            lod.indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
            let mut sec = MeshSection::default();
            sec.face_count = 4;
            sec.max_vertex = 7;
            sec.enable_collision = true;
            lod.sections.push(sec);
            let mut asset = MeshAsset::default();
            asset.body_setup = body_exp;
            asset.lods.push(lod);
            SceneMesh {
                holder: Some(Holder {
                    package: pkg_id,
                    file: "ComplexLineTest_P".into(),
                    export,
                }),
                status: MeshStatus::Decoded(asset),
                section_materials: vec![None],
            }
        };

        // Dirty mesh: 2 valid floor tris + 1 NaN tri + 1 Inf tri + 1 collinear tri + 1 dup-index tri + 1 OOB tri.
        let dirty_mesh = {
            let mut lod = MeshLod::default();
            for pos in [
                // 0..3: valid 400x400 floor quad at Z=0
                [0.0, 0.0, 0.0],
                [400.0, 0.0, 0.0],
                [400.0, 400.0, 0.0],
                [0.0, 400.0, 0.0],
                // 4: NaN vertex
                [f32::NAN, 10.0, 0.0],
                // 5: Inf vertex
                [f32::INFINITY, 10.0, 0.0],
                // 6..8: collinear zero-area triangle
                [0.0, 50.0, 0.0],
                [100.0, 50.0, 0.0],
                [200.0, 50.0, 0.0],
                // 9: beyond WORLD_BOUND (1_048_576 uu)
                [2_000_000.0, 0.0, 0.0],
            ] {
                let mut v = MeshVertex::default();
                v.position = pos;
                v.normal = [0.0, 0.0, 1.0];
                lod.vertices.push(v);
            }
            lod.indices = vec![
                0, 1, 2, // valid #1
                0, 2, 3, // valid #2
                0, 1, 4, // NaN vertex -> refused
                0, 1, 5, // Inf vertex -> refused
                6, 7, 8, // collinear -> degenerate triangle
                0, 0, 1, // duplicate vertex index -> degenerate triangle
                0, 1, 9, // beyond WORLD_BOUND -> out of bounds
            ];
            let mut sec = MeshSection::default();
            sec.face_count = 7;
            sec.max_vertex = 9;
            sec.enable_collision = true;
            lod.sections.push(sec);
            let mut asset = MeshAsset::default();
            asset.body_setup = body_exp;
            asset.lods.push(lod);
            SceneMesh {
                holder: Some(Holder {
                    package: pkg_id,
                    file: "ComplexLineTest_P".into(),
                    export: m_dirty,
                }),
                status: MeshStatus::Decoded(asset),
                section_materials: vec![None],
            }
        };

        let mut scene = Scene::empty("ComplexLineTest_P", SceneAssets::new(&scratch));
        scene.levels.push(SceneLevel {
            name: "ComplexLineTest_P".into(),
            package: pkg_id,
        });
        scene
            .meshes
            .insert("ComplexLineTest_P.SynthArchLineA".into(), make_arch_mesh(m_line_a));
        scene
            .meshes
            .insert("ComplexLineTest_P.SynthArchLineB".into(), make_arch_mesh(m_line_b));
        scene
            .meshes
            .insert("ComplexLineTest_P.SynthDirtyMesh".into(), dirty_mesh);

        let pose_at = |loc: [f32; 3]| Pose::Attached {
            actor: ActorPose {
                location: loc,
                rotation: Rotator::default(),
                draw_scale: 1.0,
                draw_scale3d: [1.0; 3],
            },
            component: ComponentPose {
                translation: [0.0; 3],
                rotation: Rotator::default(),
                scale: 1.0,
                scale3d: [1.0; 3],
            },
        };
        scene.placements.insert(
            ExportKey { level: 0, export: c_line_a },
            Placement {
                path: "TheWorld.PersistentLevel.Actor_LineA.Comp_LineA".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "ComplexLineTest_P.SynthArchLineA".into(),
                pose: pose_at([200.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            ExportKey { level: 0, export: c_line_b },
            Placement {
                path: "TheWorld.PersistentLevel.Actor_LineB.Comp_LineB".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "ComplexLineTest_P.SynthArchLineB".into(),
                pose: pose_at([600.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            ExportKey { level: 0, export: c_dirty },
            Placement {
                path: "TheWorld.PersistentLevel.Actor_Dirty.Comp_Dirty".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "ComplexLineTest_P.SynthDirtyMesh".into(),
                pose: pose_at([2000.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
        scene.placements.insert(
            ExportKey { level: 0, export: c_nan_pose },
            Placement {
                path: "TheWorld.PersistentLevel.Actor_NanPose.Comp_NanPose".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "ComplexLineTest_P.SynthArchLineA".into(),
                pose: pose_at([f32::NAN, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );

        let mut space = ObjectSpace::new();
        let pawn = Shape::Cylinder {
            radius: 30.0,
            half_height: 80.0,
        };
        let mut play_opts = CollisionOptions::walk_default();
        play_opts.per_poly_fallback = true;
        let col = build_with_options(&scene, &mut defs, &mut space, &play_opts);

        assert_eq!(col.census.placed_with_hulls, 0);
        assert_eq!(col.census.placed_per_poly, 3);
        assert_eq!(col.census.placed_complex_mesh, 3);
        assert_eq!(col.census.pose_refused, 1, "NaN actor pose must be refused");
        assert_eq!(
            col.census.per_poly_brushes,
            4 + 4 + 2,
            "4 tris each for LineA/LineB + only 2 valid tris for DirtyMesh"
        );
        assert_eq!(
            col.census.brushes_refused.get("non-finite triangle vertex").copied(),
            Some(2),
            "NaN and Inf vertices must both be refused"
        );
        assert_eq!(
            col.census.brushes_refused.get("degenerate triangle").copied(),
            Some(2),
            "collinear and duplicate-index triangles must both be refused"
        );
        assert_eq!(
            col.census.brushes_refused.get("a point beyond the world bound").copied(),
            Some(1),
            "out-of-bounds vertex beyond WORLD_BOUND must be refused"
        );
        // Both UseSimpleLineCollision=false and bUseSimpleLineCollision=false leave openings walkable!
        assert!(
            !col.world.trace(&pawn, [0.0, 0.0, 100.0], [800.0, 0.0, 100.0]).blocked(),
            "both arch openings must be walkable"
        );
        // And both still block on their jambs.
        assert!(
            col.world.trace(&pawn, [0.0, -85.0, 100.0], [400.0, -85.0, 100.0]).blocked(),
            "LineA jamb must still block"
        );
        assert!(
            col.world.trace(&pawn, [450.0, 85.0, 100.0], [750.0, 85.0, 100.0]).blocked(),
            "LineB jamb must still block"
        );
        // Every emitted brush must have strictly finite bounds.
        assert!(col.world.brushes().iter().all(|b| is_finite(b.lo) && is_finite(b.hi)));

        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn per_poly_triangle_budget_stops_at_cap_and_records_refusal() {
        let mut lod = MeshLod::default();
        for i in 0..4u32 {
            let x = (i as f32) * 100.0;
            for pos in [[x, 0.0, 0.0], [x + 50.0, 0.0, 0.0], [x, 50.0, 0.0]] {
                let mut v = MeshVertex::default();
                v.position = pos;
                v.normal = [0.0, 0.0, 1.0];
                lod.vertices.push(v);
            }
        }
        lod.indices = (0..12u32).collect();
        let mut sec = MeshSection::default();
        sec.face_count = 4;
        sec.max_vertex = 11;
        sec.enable_collision = true;
        lod.sections.push(sec);
        let mut asset = MeshAsset::default();
        asset.lods.push(lod);

        let mut scene = Scene::empty("BudgetTest_P", SceneAssets::new(std::env::temp_dir()));
        scene.meshes.insert(
            "BudgetTest_P.QuadMesh".into(),
            SceneMesh {
                holder: None,
                status: MeshStatus::Decoded(asset),
                section_materials: vec![None],
            },
        );
        let affine = component_to_world(&FramePlacement::default(), &FramePlacement::default())
            .expect("identity affine");
        let mut brushes = Vec::new();
        let mut census = CollisionCensus::default();
        let added = append_mesh_per_poly_with_budget(
            &scene,
            "BudgetTest_P.QuadMesh",
            &affine,
            0,
            "BudgetTest_P",
            2,
            &mut brushes,
            &mut census,
        );
        assert_eq!(added, 2);
        assert_eq!(brushes.len(), 2);
        assert_eq!(census.per_poly_brushes, 2);
        assert_eq!(
            census
                .brushes_refused
                .get("per-poly triangle budget exceeded")
                .copied(),
            Some(1)
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_southern_shelf_and_sanctuary_complex_collision_parity() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        for map_name in ["SouthernShelf_P", "Sanctuary_P"] {
            let mut defs = DefStore::open(
                cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore");
            let mut space = ObjectSpace::new();
            let assets = SceneAssets::new(&cooked);
            let map = PackageName::parse(map_name).expect("map name");
            let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("Scene::load");
            let complex_mesh_count = scene
                .meshes
                .keys()
                .filter(|m| {
                    scene
                        .mesh_collision_flags(&defs, m)
                        .is_some_and(StaticMeshCollisionFlags::requires_per_poly_collision)
                })
                .count();
            let excluded = crate::movement::sanctuary::landed_excluded_levels(map_name);
            let col = build_with_options(
                &scene,
                &mut defs,
                &mut space,
                &CollisionOptions::full_play(excluded),
            );
            eprintln!(
                "{map_name}: meshes={} complex_meshes={} placed_complex={} placed_per_poly={} per_poly_brushes={} total_brushes={} refused={:?}",
                scene.meshes.len(),
                complex_mesh_count,
                col.census.placed_complex_mesh,
                col.census.placed_per_poly,
                col.census.per_poly_brushes,
                col.world.brushes().len(),
                col.census.brushes_refused,
            );
            assert!(
                complex_mesh_count > 0,
                "{map_name}: expected complex collision StaticMeshes"
            );
            assert!(
                col.census.placed_complex_mesh > 0,
                "{map_name}: expected placed_complex_mesh > 0"
            );
            assert_eq!(
                col.census
                    .brushes_refused
                    .get("per-poly triangle budget exceeded")
                    .copied()
                    .unwrap_or(0),
                0,
                "{map_name}: real map meshes must not be clipped by MAX_PER_POLY_TRIANGLES_PER_PLACEMENT"
            );
            assert!(
                col.world
                    .brushes()
                    .iter()
                    .all(|b| is_finite(b.lo) && is_finite(b.hi)),
                "{map_name}: all emitted brushes must have finite bounds"
            );
        }
    }
}
