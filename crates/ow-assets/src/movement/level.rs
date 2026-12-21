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

use crate::bsp::{self, BspBatchOptions, ModelPrefixPolicy};
use crate::collision::{
    BodyCollision, COLLISION_ARRAYS, CollisionError, ConvexHull, decode_aggregate_all_shapes, read_body_setup,
    read_body_setup_all_shapes, transform_brush,
};
use ow_core::{DetMap, DetSet, NotYet};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

use super::collide::{Brush, CollisionWorld, Hit, Shape};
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
    /// When true, active static cooked UE3 blocking volumes (`Engine.BlockingVolume` and
    /// `WillowGame.WillowBlockingVolume` with `bCollideActors != false`, `bBlockActors != false`, `bEnabled != false`,
    /// `CollisionType != COLLIDE_NoCollision`, and blocking `BrushComponent`) contribute collision brushes from
    /// `BrushComponent.BrushAggGeom` (or a volume-owned `Brush` `Engine.Model` when `BrushAggGeom` is absent;
    /// **UNVERIFIED** beyond Sanctuary's 2026-10-21 live bounds check).
    pub include_blocking_volumes: bool,
}

impl CollisionOptions {
    /// The H4 `--walk` baseline: all levels, `RB_BodySetup` hulls only (bit-identical to [`build`]).
    pub fn walk_default() -> Self {
        Self {
            excluded_levels: Vec::new(),
            per_poly_fallback: false,
            include_bsp: false,
            include_terrain: false,
            include_blocking_volumes: false,
        }
    }

    /// Full play-mode collision: excludes `excluded_levels` and adds per-polygon static mesh fallback, BSP,
    /// terrain triangle brushes, and active static `BlockingVolume` / `WillowBlockingVolume` brushes.
    pub fn full_play(excluded_levels: Vec<String>) -> Self {
        Self {
            excluded_levels,
            per_poly_fallback: true,
            include_bsp: true,
            include_terrain: true,
            include_blocking_volumes: true,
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
    /// Active cooked static blocking volumes (`BlockingVolume` / `WillowBlockingVolume`) that contributed at least one
    /// brush, total blocking-volume brushes, and volumes skipped by non-blocking collision flags or missing brush.
    pub blocking_volumes: usize,
    pub blocking_volume_brushes: usize,
    pub blocking_volumes_skipped: usize,
    /// Dynamic blocking volumes (`DynamicBlockingVolume` / `WillowDynamicBlockingVolume`) ingested with toggleable
    /// source IDs for live Kismet / `PlayWorld` toggling (`UNVERIFIED`).
    pub dynamic_blocking_volumes: usize,
    /// Refused `RB_BodySetup` placements rescued via `append_mesh_per_poly` when `per_poly_fallback` is enabled.
    pub refused_bodies_rescued_per_poly: usize,
    /// Brushes by the level their placement/model/terrain/volume belongs to.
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
    /// Human-readable labels for non-placement collision sources (BSP, terrain, blocking volumes), keyed by
    /// [`Brush::source`].
    pub extra_source_labels: DetMap<u32, String>,
    /// Mapping from cooked `DynamicBlockingVolume` actor path (`TheWorld.PersistentLevel.<Actor>`) to its
    /// [`Brush::source`] tag so `KismetRuntime` / `PlayWorld` can toggle it dynamically (`UNVERIFIED`).
    pub dynamic_blocking_volume_sources: DetMap<String, u32>,
    /// Logically disabled collision sources (tracked separately from transform parking so `set_source_transform`
    /// and `clear_source_transform` never accidentally re-enable a disabled volume or door).
    disabled_sources: DetSet<u32>,
    /// Active per-source rigid/affine delta transforms (moving doors, Matinee `InterpActor`s; `UNVERIFIED`).
    source_transforms: DetMap<u32, Affine>,
    /// Lazily captured `(original_world_brush_index, rest_brush)` pairs for each source transformed via
    /// [`Self::set_source_transform`].
    source_rest_brushes: DetMap<u32, Vec<(u32, Brush)>>,
    /// Compact BVH holding ONLY the brushes of currently-transformed enabled sources (the rest-pose copies in
    /// `self.world` are disabled via `set_source_enabled(source, false)` so moving doors never rebuild the static
    /// map BVH).
    dynamic_world: Option<CollisionWorld>,
    /// Maps each brush index in [`Self::dynamic_world`] back to its exact original index in `self.world.brushes()`
    /// so `Hit::brush` is never ambiguous between static and dynamic worlds.
    dynamic_world_brush_indices: Vec<u32>,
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
            dynamic_blocking_volume_sources: DetMap::new(),
            disabled_sources: DetSet::new(),
            source_transforms: DetMap::new(),
            source_rest_brushes: DetMap::new(),
            dynamic_world: None,
            dynamic_world_brush_indices: Vec::new(),
        }
    }

    /// Returns the collision [`Brush::source`] tag assigned to placement `key`, if it contributed at least one brush.
    pub fn placement_source(&self, key: &ExportKey) -> Option<u32> {
        self.placement_sources.get(key).copied()
    }

    /// Looks up the [`Brush::source`] assigned to a `DynamicBlockingVolume` by full path, leaf actor name, or
    /// `"<Level>:<Path>"` (ASCII case-insensitive).
    pub fn dynamic_blocking_volume_source(&self, actor_path: &str) -> Option<u32> {
        let needle = actor_path.trim();
        if needle.is_empty() {
            return None;
        }
        if let Some(&src) = self.dynamic_blocking_volume_sources.get(needle) {
            return Some(src);
        }
        let stripped = needle.rsplit_once(':').map_or(needle, |(_, rest)| rest);
        let leaf = stripped.rsplit('.').next().unwrap_or(stripped);
        for (path, &src) in &self.dynamic_blocking_volume_sources {
            if path.eq_ignore_ascii_case(stripped) {
                return Some(src);
            }
            let p_leaf = path.rsplit('.').next().unwrap_or(path.as_str());
            if p_leaf.eq_ignore_ascii_case(leaf) {
                return Some(src);
            }
        }
        None
    }

    /// Logically enables or disables collision for `source`, preserving any active rigid transform parking and
    /// updating `dynamic_world` when `source` is currently transformed.
    pub fn set_source_enabled(&mut self, source: u32, enabled: bool) {
        if enabled {
            self.disabled_sources.remove(&source);
        } else {
            self.disabled_sources.insert(source);
        }
        let parked_in_dynamic = self.source_transforms.contains_key(&source);
        self.world
            .set_source_enabled(source, enabled && !parked_in_dynamic);
        if parked_in_dynamic {
            self.rebuild_dynamic_world();
        }
    }

    /// True when `source` is logically enabled (independent of whether its rest-pose copy is parked in
    /// `self.world` due to an active rigid transform).
    pub fn is_source_enabled(&self, source: u32) -> bool {
        if self.disabled_sources.contains(&source) {
            return false;
        }
        self.source_transforms.contains_key(&source) || self.world.is_source_enabled(source)
    }

    /// Enables or disables collision for the `DynamicBlockingVolume` matching `actor_path`. Returns `true` when a
    /// matching dynamic volume was found.
    pub fn set_dynamic_blocking_volume_enabled(&mut self, actor_path: &str, enabled: bool) -> bool {
        let Some(source) = self.dynamic_blocking_volume_source(actor_path) else {
            return false;
        };
        self.set_source_enabled(source, enabled);
        true
    }

    /// Applies a rigid/affine delta transform (`p' = p * transform.rows + transform.translation`) to all brushes
    /// tagged with `source`, disabling their rest-pose copies in `self.world` and rebuilding only the compact
    /// `dynamic_world` BVH for enabled transformed sources.
    ///
    /// If `source` is currently disabled, its transform is recorded without re-enabling collision.
    /// Returns `true` when `source` had at least one brush and every transformed brush stayed finite and within
    /// bounds; returns `false` (leaving previous state intact) when `source` has no brushes or `transform` is
    /// invalid/singular.
    pub fn set_source_transform(&mut self, source: u32, transform: Affine) -> bool {
        if !self.source_rest_brushes.contains_key(&source) {
            let mut rest = Vec::new();
            for (idx, packed) in self.world.brushes().iter().enumerate() {
                if packed.source == source
                    && let Ok(idx_u32) = u32::try_from(idx)
                    && let Some(planes) = self.world.brush_planes(idx)
                {
                    rest.push((
                        idx_u32,
                        Brush {
                            planes: planes.to_vec(),
                            lo: packed.lo,
                            hi: packed.hi,
                            source: packed.source,
                        },
                    ));
                }
            }
            if rest.is_empty() {
                return false;
            }
            // Capture any direct `world.set_source_enabled(source, false)` state made before the first transform.
            if !self.world.is_source_enabled(source) {
                self.disabled_sources.insert(source);
            }
            self.source_rest_brushes.insert(source, rest);
        }
        let Some(rest) = self.source_rest_brushes.get(&source) else {
            return false;
        };
        // Validate every brush transforms cleanly before mutating state.
        if rest.iter().any(|(_, b)| transform_brush(b, &transform).is_none()) {
            return false;
        }
        self.source_transforms.insert(source, transform);
        self.world.set_source_enabled(source, false);
        self.rebuild_dynamic_world();
        true
    }

    /// Clears any active rigid transform for `source`, re-enabling its rest-pose brushes in `self.world` ONLY when
    /// `source` is not logically disabled. Returns `true` if `source` previously had an active transform.
    pub fn clear_source_transform(&mut self, source: u32) -> bool {
        let removed = self.source_transforms.remove(&source).is_some();
        if removed {
            if !self.disabled_sources.contains(&source) {
                self.world.set_source_enabled(source, true);
            }
            self.rebuild_dynamic_world();
        }
        removed
    }

    /// Returns the active rigid/affine transform for `source`, if any.
    pub fn source_transform(&self, source: u32) -> Option<Affine> {
        self.source_transforms.get(&source).copied()
    }

    /// Sweeps `shape` from `start` to `end` against both static `self.world` and any currently-transformed dynamic
    /// sources, returning both the merged [`Hit`] and the winning hit brush's [`Brush::source`].
    ///
    /// When a dynamic brush wins, `Hit::brush` is remapped back to its exact original index in
    /// `self.world.brushes()` via `dynamic_world_brush_indices` so `Hit::blocked()` stays true and `Hit::brush`
    /// never aliases an unrelated static brush.
    pub fn trace_with_source(&self, shape: &Shape, start: V3, end: V3) -> (Hit, Option<u32>) {
        let static_hit = self.world.trace(shape, start, end);
        let static_source = static_hit
            .brush
            .and_then(|idx| usize::try_from(idx).ok())
            .and_then(|idx| self.world.brushes().get(idx))
            .map(|b| b.source);
        let Some(dyn_world) = &self.dynamic_world else {
            return (static_hit, static_source);
        };
        let dyn_hit = dyn_world.trace(shape, start, end);
        let start_solid = static_hit.start_solid || dyn_hit.start_solid;
        if dyn_hit.blocked() && (!static_hit.blocked() || dyn_hit.fraction < static_hit.fraction) {
            let orig_brush = dyn_hit
                .brush
                .and_then(|idx| usize::try_from(idx).ok())
                .and_then(|idx| self.dynamic_world_brush_indices.get(idx).copied());
            let dyn_source = dyn_hit
                .brush
                .and_then(|idx| usize::try_from(idx).ok())
                .and_then(|idx| dyn_world.brushes().get(idx))
                .map(|b| b.source);
            (
                Hit {
                    fraction: dyn_hit.fraction,
                    end: dyn_hit.end,
                    normal: dyn_hit.normal,
                    brush: orig_brush,
                    start_solid,
                },
                dyn_source,
            )
        } else {
            (
                Hit {
                    fraction: static_hit.fraction,
                    end: static_hit.end,
                    normal: static_hit.normal,
                    brush: static_hit.brush,
                    start_solid,
                },
                static_source,
            )
        }
    }

    /// Sweeps `shape` from `start` to `end` against both static `self.world` and any currently-transformed dynamic
    /// sources, merging nearest-hit and `start_solid` semantics identically to a single unified [`CollisionWorld`].
    pub fn trace(&self, shape: &Shape, start: V3, end: V3) -> Hit {
        self.trace_with_source(shape, start, end).0
    }

    /// Materializes a standalone [`CollisionWorld`] with all currently active `source_transforms` baked directly
    /// into their brushes while preserving all logically disabled sources (both transformed and static), useful
    /// when passing a single `&CollisionWorld` into `Mover::tick`.
    pub fn with_applied_source_transforms(&self) -> CollisionWorld {
        if self.source_transforms.is_empty() {
            return self.world.clone();
        }
        let mut brushes = Vec::with_capacity(self.world.brushes().len());
        let mut disabled_to_preserve: DetSet<u32> = self.disabled_sources.clone();
        for (idx, packed) in self.world.brushes().iter().enumerate() {
            let Some(planes) = self.world.brush_planes(idx) else {
                continue;
            };
            let rest = Brush {
                planes: planes.to_vec(),
                lo: packed.lo,
                hi: packed.hi,
                source: packed.source,
            };
            if let Some(xform) = self.source_transforms.get(&packed.source) {
                if let Some(moved) = transform_brush(&rest, xform) {
                    brushes.push(moved);
                }
            } else {
                if !self.world.is_source_enabled(packed.source) {
                    disabled_to_preserve.insert(packed.source);
                }
                brushes.push(rest);
            }
        }
        let out = CollisionWorld::new(brushes);
        for src in disabled_to_preserve {
            out.set_source_enabled(src, false);
        }
        out
    }

    fn rebuild_dynamic_world(&mut self) {
        self.dynamic_world_brush_indices.clear();
        if self.source_transforms.is_empty() {
            self.dynamic_world = None;
            return;
        }
        let mut dyn_brushes = Vec::new();
        for (&source, xform) in &self.source_transforms {
            if self.disabled_sources.contains(&source) {
                continue;
            }
            if let Some(rest_list) = self.source_rest_brushes.get(&source) {
                for (orig_idx, brush) in rest_list {
                    if let Some(moved) = transform_brush(brush, xform) {
                        self.dynamic_world_brush_indices.push(*orig_idx);
                        dyn_brushes.push(moved);
                    }
                }
            }
        }
        self.dynamic_world = if dyn_brushes.is_empty() {
            None
        } else {
            Some(CollisionWorld::new(dyn_brushes))
        };
    }

    /// Builds the dense label table indexed by [`Brush::source`] for shot/impact logs: placement ordinals first,
    /// followed by any BSP, terrain, and blocking-volume sources recorded in [`Self::extra_source_labels`].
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
    Refused {
        reason: String,
        /// True ONLY when refusal came from `CollisionError::PerPolyShape` (`bPerPolyShape = true`), which
        /// intentionally delegates collision to per-polygon triangles (never true for `bNoRBCollision` or corrupt
        /// bodies).
        per_poly_shape: bool,
    },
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
    let mut dynamic_blocking_volume_sources: DetMap<String, u32> = DetMap::new();
    let mut initially_disabled_sources: Vec<u32> = Vec::new();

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
        let (comp_obj, collide, block) = if matches!(
            placement.owner_class.as_str(),
            "Engine.Emitter" | "Engine.KActor" | "WillowGame.WillowWaterSMActor"
        ) {
            // Synthesized mesh-particle signs (`Engine.Emitter`), dynamic Karma physics props
            // (`Engine.KActor`), and water surfaces (`WillowGame.WillowWaterSMActor`) are visual
            // or movable actors rather than immovable pawn-blocking static walls (UNVERIFIED).
            (None, false, false)
        } else if key.export <= 0 {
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
            let state = body_of(scene, defs, &placement.mesh, options.per_poly_fallback);
            match &state {
                BodyState::Decoded(b) => {
                    census.meshes_with_body = census.meshes_with_body.saturating_add(1);
                    census.body_hulls = census.body_hulls.saturating_add(b.hulls.len());
                }
                BodyState::NoBody => census.meshes_without_body = census.meshes_without_body.saturating_add(1),
                BodyState::Refused { reason, .. } => {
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
        let mut rescued_refused_body = false;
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
            Some(BodyState::Refused { per_poly_shape, .. }) => {
                census.body_refused = census.body_refused.saturating_add(1);
                // Restrict automatic per-poly rescue strictly to intentional `bPerPolyShape = true` bodies:
                // NEVER rescue `bNoRBCollision = true` or corrupt/bounds-invalid bodies.
                if options.per_poly_fallback && *per_poly_shape {
                    rescued_refused_body = true;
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
                if rescued_refused_body {
                    census.refused_bodies_rescued_per_poly =
                        census.refused_bodies_rescued_per_poly.saturating_add(1);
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

    if options.include_blocking_volumes {
        append_blocking_volume_collision(
            scene,
            defs,
            space,
            &options.excluded_levels,
            &mut next_extra_source,
            &mut brushes,
            &mut extra_source_labels,
            &mut dynamic_blocking_volume_sources,
            &mut initially_disabled_sources,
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
    if !options.include_blocking_volumes {
        census.not_yet.push((
            "blocking volumes".into(),
            0,
            NotYet::not_ported("blocking volumes (tools/collision_volumes.py)", RECORD),
        ));
    }
    if !options.per_poly_fallback {
        census.not_yet.push((
            "per-polygon collision of meshes without a body (placements)".into(),
            census.mesh_without_body as u64,
            NotYet::not_read("per-polygon (kDOP) static mesh collision", RECORD),
        ));
    }
    let world = CollisionWorld::new(brushes);
    let mut disabled_sources = DetSet::new();
    for src in initially_disabled_sources {
        world.set_source_enabled(src, false);
        disabled_sources.insert(src);
    }
    LevelCollision {
        world,
        census,
        placement_sources,
        extra_source_labels,
        dynamic_blocking_volume_sources,
        disabled_sources,
        source_transforms: DetMap::new(),
        source_rest_brushes: DetMap::new(),
        dynamic_world: None,
        dynamic_world_brush_indices: Vec::new(),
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

/// Prefix required for placed level actors (`TheWorld.PersistentLevel.<Actor>`), excluding archetypes/CDOs.
const PERSISTENT_LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

/// True when `class_path` is a static cooked UE3 blocking volume (`Engine.BlockingVolume` or
/// `WillowGame.WillowBlockingVolume`).
fn is_static_blocking_volume_class(class_path: &str) -> bool {
    let short = class_path.rsplit_once('.').map_or(class_path, |(_, tail)| tail);
    short.eq_ignore_ascii_case("BlockingVolume")
        || short.eq_ignore_ascii_case("WillowBlockingVolume")
}

/// True when `class_path` is a Kismet-toggleable cooked UE3 dynamic blocking volume
/// (`Engine.DynamicBlockingVolume` or `WillowGame.WillowDynamicBlockingVolume`).
fn is_dynamic_blocking_volume_class(class_path: &str) -> bool {
    let short = class_path.rsplit_once('.').map_or(class_path, |(_, tail)| tail);
    short.eq_ignore_ascii_case("DynamicBlockingVolume")
        || short.eq_ignore_ascii_case("WillowDynamicBlockingVolume")
}

/// True when an `Engine.Actor.ECollisionType` byte value blocks non-zero-extent pawn sweeps
/// (`NATIVE_INITIALIZE_BODY_COMPOSITION.md` section 5; **UNVERIFIED** across all maps).
///
/// `0` (`COLLIDE_CustomDefault`), `2` (`COLLIDE_BlockAll`), `6` (`COLLIDE_BlockAllButWeapons`), and `9`
/// allow pawn blocking; `1` (`COLLIDE_NoCollision`), `3` (`COLLIDE_BlockWeapons`), `4`/`5`/`7` (`Touch*`),
/// `8`, and values above `9` do not block pawns.
fn collision_type_byte_blocks_pawns(code: u8) -> bool {
    matches!(code, 0 | 2 | 6 | 9)
}

/// True when a tagged `CollisionType` property value allows non-zero-extent pawn blocking.
fn collision_type_prop_blocks_pawns(value: &PropValue) -> bool {
    match value {
        PropValue::Byte(code) => collision_type_byte_blocks_pawns(*code),
        PropValue::Enum(name) | PropValue::Name(name) => {
            let lower = name.to_ascii_lowercase();
            lower == "collide_customdefault"
                || lower == "collide_blockall"
                || lower == "collide_blockallbutweapons"
                || (lower.starts_with("collide_blockall") && !lower.contains("weapon"))
        }
        _ => false,
    }
}

/// Reads an optional `Value::Byte` property from `space`.
fn read_byte(space: &ObjectSpace, o: ObjRef, name: &str) -> Option<u8> {
    let class = space.heap.get(o).ok()?.class;
    let p = space.prop(class, name)?;
    match space.read(o, PropAddr::scalar(p)).ok()? {
        Value::Byte(b) => Some(*b),
        _ => None,
    }
}

/// Resolves a boolean flag on an actor or component from its raw tags first, falling back to its reflected
/// `ObjectSpace` object (which carries CDO defaults), and finally to `default_when_missing`.
fn resolve_volume_bool(
    entries: &[PropEntry],
    space: &ObjectSpace,
    obj: Option<ObjRef>,
    name: &str,
    default_when_missing: bool,
) -> bool {
    if let Some(entry) = entries.iter().find(|e| e.name == name)
        && let PropValue::Bool(b) = entry.value
    {
        return b;
    }
    if let Some(o) = obj
        && let Ok(b) = read_bool(space, o, name)
    {
        return b;
    }
    default_when_missing
}

/// True when `entries` / `obj` allow non-zero-extent pawn blocking under `CollisionType`.
fn resolve_volume_collision_type_blocks_pawns(
    entries: &[PropEntry],
    space: &ObjectSpace,
    obj: Option<ObjRef>,
) -> bool {
    if let Some(entry) = entries.iter().find(|e| e.name == "CollisionType") {
        return collision_type_prop_blocks_pawns(&entry.value);
    }
    if let Some(o) = obj
        && let Some(code) = read_byte(space, o, "CollisionType")
    {
        return collision_type_byte_blocks_pawns(code);
    }
    true
}

fn volume_struct_fields<'v>(value: &'v PropValue, what: &str) -> Result<&'v [PropEntry], String> {
    match value {
        PropValue::Struct { fields, .. } => Ok(fields),
        _ => Err(format!("{what} is not a struct")),
    }
}

fn volume_unique_field<'v>(entries: &'v [PropEntry], name: &str) -> Result<Option<&'v PropValue>, String> {
    let mut iter = entries.iter().filter(|e| e.name == name);
    let first = iter.next().map(|e| &e.value);
    if iter.next().is_some() {
        return Err(format!("{name} tagged twice"));
    }
    Ok(first)
}

fn volume_float(value: &PropValue, what: &str) -> Result<f64, String> {
    match value {
        PropValue::Float(v) if v.is_finite() => Ok(f64::from(*v)),
        PropValue::Float(_) => Err(format!("non-finite float in {what}")),
        _ => Err(format!("{what} is not a float")),
    }
}

fn volume_point(value: &PropValue, what: &str) -> Result<V3, String> {
    let entries = volume_struct_fields(value, what)?;
    let mut out = [0.0; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        let v = volume_unique_field(entries, axis)?
            .ok_or_else(|| format!("{what}.{axis} missing"))?;
        *slot = volume_float(v, what)?;
    }
    Ok(out)
}

fn volume_rotator_is_zero(value: &PropValue) -> Result<bool, String> {
    let entries = volume_struct_fields(value, "Rotation")?;
    for axis in ["Pitch", "Yaw", "Roll"] {
        if let Some(v) = volume_unique_field(entries, axis)? {
            match v {
                PropValue::Int(0) => {}
                PropValue::Int(_) => return Ok(false),
                _ => return Err(format!("Rotation.{axis} is not an int")),
            }
        }
    }
    Ok(true)
}

/// Validates a blocking volume actor's transform and returns its world `Location`.
///
/// Following `tools/collision_volumes.py` and decision `2026-10-21-02`, non-identity `Rotation`, `DrawScale`,
/// `DrawScale3D`, and `PrePivot` are refused rather than guessed because their brush composition order is
/// **UNVERIFIED**.
fn validate_volume_actor_transform(entries: &[PropEntry]) -> Result<V3, String> {
    if let Some(rot) = volume_unique_field(entries, "Rotation")?
        && !volume_rotator_is_zero(rot)?
    {
        return Err("unsupported blocking volume transform: Rotation".into());
    }
    if let Some(ds) = volume_unique_field(entries, "DrawScale")? {
        let s = volume_float(ds, "DrawScale")?;
        if (s - 1.0).abs() > 1e-5 {
            return Err("unsupported blocking volume transform: DrawScale".into());
        }
    }
    if let Some(ds3) = volume_unique_field(entries, "DrawScale3D")? {
        let v = volume_point(ds3, "DrawScale3D")?;
        if v.iter().any(|c| (c - 1.0).abs() > 1e-5) {
            return Err("unsupported blocking volume transform: DrawScale3D".into());
        }
    }
    if let Some(pp) = volume_unique_field(entries, "PrePivot")? {
        let v = volume_point(pp, "PrePivot")?;
        if v.iter().any(|c| c.abs() > 1e-5) {
            return Err("unsupported blocking volume transform: PrePivot".into());
        }
    }
    match volume_unique_field(entries, "Location")? {
        Some(loc) => volume_point(loc, "Location"),
        None => Ok([0.0; 3]),
    }
}

/// Refuses non-identity `BrushComponent` local transforms rather than guessing their brush composition order.
fn validate_volume_component_transform(entries: &[PropEntry]) -> Result<(), String> {
    if let Some(tr) = volume_unique_field(entries, "Translation")? {
        let v = volume_point(tr, "Translation")?;
        if v.iter().any(|c| c.abs() > 1e-5) {
            return Err("unsupported blocking volume component transform: Translation".into());
        }
    }
    if let Some(rot) = volume_unique_field(entries, "Rotation")?
        && !volume_rotator_is_zero(rot)?
    {
        return Err("unsupported blocking volume component transform: Rotation".into());
    }
    if let Some(sc) = volume_unique_field(entries, "Scale")? {
        let s = volume_float(sc, "Scale")?;
        if (s - 1.0).abs() > 1e-5 {
            return Err("unsupported blocking volume component transform: Scale".into());
        }
    }
    if let Some(sc3) = volume_unique_field(entries, "Scale3D")? {
        let v = volume_point(sc3, "Scale3D")?;
        if v.iter().any(|c| (c - 1.0).abs() > 1e-5) {
            return Err("unsupported blocking volume component transform: Scale3D".into());
        }
    }
    Ok(())
}

/// Decodes a `BrushComponent.BrushAggGeom` (`KAggregateGeom`) property into convex hulls using the exact
/// same strict validation rules as `ow_assets::collision::decode_aggregate_all_shapes` (supporting `ConvexElems`,
/// `BoxElems`, `SphereElems`, and `SphylElems`; `tools/collision_volumes.py`).
fn decode_volume_agg_geom(value: &PropValue) -> Result<Vec<ConvexHull>, String> {
    decode_aggregate_all_shapes(value)
        .map(|(hulls, _, _)| hulls)
        .map_err(|e| e.to_string())
}

/// Fallback when a `BlockingVolume` has no `BrushAggGeom`: decodes a volume-owned `Engine.Model` (`Brush`)
/// using `ow_assets::bsp::decode_model_native` (`ModelPrefixPolicy::FiniteBounds`, **UNVERIFIED**) and emits
/// world-shifted triangle brushes.
fn append_volume_brush_model(
    pkg: &Package,
    volume_export: i32,
    model_export: i32,
    location: V3,
    source: u32,
    level_name: &str,
    brushes: &mut Vec<Brush>,
    census: &mut CollisionCensus,
) -> usize {
    let Ok(obj) = pkg.object(model_export) else {
        return 0;
    };
    if obj.outer != volume_export || obj.class == 0 {
        return 0;
    }
    let Ok(class_path) = pkg.path_of(obj.class) else {
        return 0;
    };
    if !class_path.eq_ignore_ascii_case("Engine.Model") {
        return 0;
    }
    let Ok((_, object_end)) = props::property_range(pkg, model_export, bsp::MODEL_PROPERTY_OFFSET) else {
        return 0;
    };
    let Ok(walked) = props::read_tagged(pkg, model_export, bsp::MODEL_PROPERTY_OFFSET, &NoArrayTypes) else {
        return 0;
    };
    let Some(start) = (obj.offset as usize).checked_add(walked.end) else {
        return 0;
    };
    let Some(native) = pkg.data.get(start..object_end) else {
        return 0;
    };
    let Ok(path) = pkg.path_of(model_export) else {
        return 0;
    };
    let Ok(model) = bsp::decode_model_native(
        native,
        model_export,
        path,
        ModelPrefixPolicy::FiniteBounds,
        &mut |_| Ok(None),
    ) else {
        return 0;
    };
    let bsp_options = BspBatchOptions {
        skip_poly_flags: bsp::PF_NOT_SOLID | bsp::PF_FAKE_BACKDROP | bsp::PF_PORTAL,
        ..BspBatchOptions::default()
    };
    let Ok(batches) = bsp::build_surface_batches(&model, &bsp_options) else {
        return 0;
    };
    let mut added = 0usize;
    for batch in &batches {
        for tri in batch.indices.chunks_exact(3) {
            let (Some(va), Some(vb), Some(vc)) = (
                batch.vertices.get(tri[0] as usize),
                batch.vertices.get(tri[1] as usize),
                batch.vertices.get(tri[2] as usize),
            ) else {
                continue;
            };
            let a = [
                f64::from(va.position[0]) + location[0],
                f64::from(va.position[1]) + location[1],
                f64::from(va.position[2]) + location[2],
            ];
            let b = [
                f64::from(vb.position[0]) + location[0],
                f64::from(vb.position[1]) + location[1],
                f64::from(vb.position[2]) + location[2],
            ];
            let c = [
                f64::from(vc.position[0]) + location[0],
                f64::from(vc.position[1]) + location[1],
                f64::from(vc.position[2]) + location[2],
            ];
            match Brush::from_triangle(a, b, c, source) {
                Ok(brush) => {
                    brushes.push(brush);
                    added = added.saturating_add(1);
                    census.brushes = census.brushes.saturating_add(1);
                    census.blocking_volume_brushes = census.blocking_volume_brushes.saturating_add(1);
                    bump(&mut census.brushes_by_level, level_name.to_string());
                }
                Err(e) => bump(&mut census.brushes_refused, e.to_string()),
            }
        }
    }
    added
}

/// Finds the `BrushComponent` export owned by or referenced from a blocking volume actor.
fn find_volume_brush_component(pkg: &Package, volume_export: i32, actor_entries: &[PropEntry]) -> Option<i32> {
    for prop_name in ["CollisionComponent", "BrushComponent"] {
        if let Some(entry) = actor_entries.iter().find(|e| e.name == prop_name)
            && let PropValue::Object(comp_ref) = entry.value
            && comp_ref > 0
        {
            return Some(comp_ref);
        }
    }
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(obj) = pkg.object(idx) else {
            continue;
        };
        if obj.outer != volume_export || obj.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(obj.class) else {
            continue;
        };
        let short = class_path.rsplit_once('.').map_or(class_path.as_str(), |(_, tail)| tail);
        if short.eq_ignore_ascii_case("BrushComponent") {
            return Some(idx);
        }
    }
    None
}

/// Extracts cooked UE3 static (`BlockingVolume` / `WillowBlockingVolume`) and Kismet-toggleable dynamic
/// (`DynamicBlockingVolume` / `WillowDynamicBlockingVolume`) collision brushes across all non-excluded levels
/// (`tools/collision_volumes.py`, decision `2026-10-21-02`; **UNVERIFIED** beyond Sanctuary).
///
/// Static volumes with non-blocking flags are skipped. Dynamic volumes are always ingested with a dedicated
/// [`Brush::source`] recorded in `dynamic_blocking_volume_sources` so `KismetRuntime` / `PlayWorld` can toggle
/// them live; dynamic volumes whose initial cooked flags are non-blocking/disabled are appended to
/// `initially_disabled_sources` so they start passable until Kismet enables them.
#[allow(clippy::too_many_arguments)]
fn append_blocking_volume_collision(
    scene: &Scene,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    excluded_levels: &[String],
    next_source: &mut u32,
    brushes: &mut Vec<Brush>,
    extra_source_labels: &mut DetMap<u32, String>,
    dynamic_blocking_volume_sources: &mut DetMap<String, u32>,
    initially_disabled_sources: &mut Vec<u32>,
    census: &mut CollisionCensus,
) {
    let mut typer = SchemaTyper::new_empty();
    if typer.add_text(COLLISION_ARRAYS).is_err() {
        return;
    }

    for level in &scene.levels {
        if is_excluded_level(&level.name, excluded_levels) {
            continue;
        }
        let candidates: Vec<(i32, String, bool)> = {
            let pkg = defs.packages().get(level.package);
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            let mut found = Vec::new();
            for export in 1..=count {
                let Ok(obj) = pkg.object(export) else {
                    continue;
                };
                if obj.class == 0 {
                    continue;
                }
                let Ok(class_path) = pkg.path_of(obj.class) else {
                    continue;
                };
                let is_static = is_static_blocking_volume_class(&class_path);
                let is_dynamic = !is_static && is_dynamic_blocking_volume_class(&class_path);
                if !is_static && !is_dynamic {
                    continue;
                }
                let Ok(path) = pkg.path_of(export) else {
                    continue;
                };
                if !path.starts_with(PERSISTENT_LEVEL_PREFIX) {
                    continue;
                }
                found.push((export, path, is_dynamic));
            }
            found
        };

        for (export, path, is_dynamic) in candidates {
            let actor_obj = defs
                .load_export(space, level.package, export, PropertyPrefix::PlacedActor)
                .ok();
            let actor_tagged = {
                let pkg = defs.packages().get(level.package);
                match props::read_tagged(pkg, export, PropertyPrefix::PlacedActor.bytes(), &typer) {
                    Ok(t) => t,
                    Err(e) => {
                        bump(&mut census.brushes_refused, format!("blocking volume actor: {e}"));
                        continue;
                    }
                }
            };

            let actor_collide = resolve_volume_bool(&actor_tagged.entries, space, actor_obj, "bCollideActors", true);
            let actor_block = resolve_volume_bool(&actor_tagged.entries, space, actor_obj, "bBlockActors", true);
            let actor_enabled = resolve_volume_bool(&actor_tagged.entries, space, actor_obj, "bEnabled", true);
            let actor_col_type_blocks =
                resolve_volume_collision_type_blocks_pawns(&actor_tagged.entries, space, actor_obj);
            let actor_initially_blocks = actor_collide && actor_block && actor_enabled && actor_col_type_blocks;

            if !is_dynamic && !actor_initially_blocks {
                census.blocking_volumes_skipped = census.blocking_volumes_skipped.saturating_add(1);
                continue;
            }

            let location = match validate_volume_actor_transform(&actor_tagged.entries) {
                Ok(loc) => loc,
                Err(reason) => {
                    bump(&mut census.brushes_refused, reason);
                    continue;
                }
            };

            let comp_export = {
                let pkg = defs.packages().get(level.package);
                find_volume_brush_component(pkg, export, &actor_tagged.entries)
            };
            let Some(comp_export) = comp_export else {
                census.blocking_volumes_skipped = census.blocking_volumes_skipped.saturating_add(1);
                continue;
            };

            let comp_obj = defs
                .load_export(space, level.package, comp_export, PropertyPrefix::Component)
                .ok();
            let comp_tagged = {
                let pkg = defs.packages().get(level.package);
                match props::read_tagged(pkg, comp_export, PropertyPrefix::Component.bytes(), &typer) {
                    Ok(t) => t,
                    Err(e) => {
                        bump(&mut census.brushes_refused, format!("blocking volume component: {e}"));
                        continue;
                    }
                }
            };

            let comp_collide = resolve_volume_bool(&comp_tagged.entries, space, comp_obj, "CollideActors", true);
            let comp_block = resolve_volume_bool(&comp_tagged.entries, space, comp_obj, "BlockActors", true);
            let comp_block_nz =
                resolve_volume_bool(&comp_tagged.entries, space, comp_obj, "BlockNonZeroExtent", true);
            let comp_initially_blocks = comp_collide && comp_block && comp_block_nz;
            if !is_dynamic && !comp_initially_blocks {
                census.blocking_volumes_skipped = census.blocking_volumes_skipped.saturating_add(1);
                continue;
            }

            if let Err(reason) = validate_volume_component_transform(&comp_tagged.entries) {
                bump(&mut census.brushes_refused, reason);
                continue;
            }

            let source = *next_source;
            let mut volume_added = 0usize;

            if let Some(agg_entry) = comp_tagged.entries.iter().find(|e| e.name == "BrushAggGeom") {
                match decode_volume_agg_geom(&agg_entry.value) {
                    Ok(hulls) => {
                        for hull in &hulls {
                            let world_points: Vec<V3> = hull
                                .vertices
                                .iter()
                                .map(|v| [v[0] + location[0], v[1] + location[1], v[2] + location[2]])
                                .collect();
                            match Brush::from_hull(&world_points, &hull.triangles, source) {
                                Ok(brush) => {
                                    brushes.push(brush);
                                    volume_added = volume_added.saturating_add(1);
                                    census.brushes = census.brushes.saturating_add(1);
                                    census.blocking_volume_brushes =
                                        census.blocking_volume_brushes.saturating_add(1);
                                    bump(&mut census.brushes_by_level, level.name.clone());
                                }
                                Err(e) => bump(&mut census.brushes_refused, e.to_string()),
                            }
                        }
                    }
                    Err(reason) => {
                        bump(&mut census.brushes_refused, reason);
                        continue;
                    }
                }
            } else {
                // Fallback when `BrushAggGeom` is absent: check for a volume-owned `Brush` (`Engine.Model`) export.
                let model_ref = actor_tagged
                    .entries
                    .iter()
                    .chain(comp_tagged.entries.iter())
                    .find_map(|e| {
                        (e.name == "Brush")
                            .then_some(&e.value)
                            .and_then(|v| match *v {
                                PropValue::Object(r) if r > 0 => Some(r),
                                _ => None,
                            })
                    });
                if let Some(model_export) = model_ref {
                    let pkg = defs.packages().get(level.package);
                    volume_added = append_volume_brush_model(
                        pkg,
                        export,
                        model_export,
                        location,
                        source,
                        &level.name,
                        brushes,
                        census,
                    );
                }
            }

            if volume_added > 0 {
                if is_dynamic {
                    census.dynamic_blocking_volumes = census.dynamic_blocking_volumes.saturating_add(1);
                    extra_source_labels.insert(source, format!("DynamicBlockingVolume {}:{path}", level.name));
                    dynamic_blocking_volume_sources.insert(path, source);
                    if !(actor_initially_blocks && comp_initially_blocks) {
                        initially_disabled_sources.push(source);
                    }
                } else {
                    census.blocking_volumes = census.blocking_volumes.saturating_add(1);
                    extra_source_labels.insert(source, format!("BlockingVolume {}:{path}", level.name));
                }
                *next_source = next_source.saturating_add(1);
            }
        }
    }
}

/// The mesh's body: resolved from its `body_setup` reference in the holder package, then read.
fn body_of(scene: &Scene, defs: &mut DefStore, mesh: &str, allow_all_shapes: bool) -> BodyState {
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
        Ok(Some((package, index))) => {
            let pkg = defs.packages().get(package);
            let res = if allow_all_shapes {
                read_body_setup_all_shapes(pkg, index)
            } else {
                read_body_setup(pkg, index)
            };
            match res {
                Ok(body) => BodyState::Decoded(body),
                Err(e) => BodyState::Refused {
                    per_poly_shape: matches!(e, CollisionError::PerPolyShape),
                    reason: e.to_string(),
                },
            }
        }
        Ok(None) => BodyState::NoBody,
        Err(e) => BodyState::Refused {
            reason: e.to_string(),
            per_poly_shape: false,
        },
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

    /// Synthetic test for cooked UE3 `BlockingVolume` and `WillowBlockingVolume` collision extraction:
    /// verifies active volumes block pawn sweeps, while `COLLIDE_NoCollision` (enum or byte), `COLLIDE_TouchAll`,
    /// `bBlockActors=false`, `bCollideActors=false`, `bEnabled=false`, non-blocking `BrushComponent`,
    /// `DynamicBlockingVolume`, `PathBlockingVolume`, `TriggerVolume`, unsupported non-identity `Rotation`,
    /// and excluded sublevels NEVER create invisible walls. Also verifies `walk_default()` stays unaffected.
    #[test]
    fn blocking_volume_extraction_filters_inactive_non_blocking_and_dynamic_volumes() {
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
            let mut d = Declarations::new(&["Bool", "Byte", "Float", "Struct", "Object"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let object = d.p.add_import("Core", "Class", core, "Object");
            let component = d.p.add_import("Core", "Class", core, "Component");
            let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
            let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");

            let actor = d.cls("Actor", object);
            d.prop("Bool", actor, "bCollideActors", 0);
            d.prop("Bool", actor, "bBlockActors", 0);
            d.prop("Bool", actor, "bEnabled", 0);
            d.prop("Byte", actor, "CollisionType", 0);
            d.prop("Struct", actor, "Location", vector);
            d.prop("Struct", actor, "Rotation", rotator);
            d.prop("Float", actor, "DrawScale", 0);
            d.prop("Struct", actor, "DrawScale3D", vector);
            let mut actor_cdo = ints(&[0]);
            actor_cdo.extend(d.p.bool_tag("bCollideActors", false));
            actor_cdo.extend(d.p.bool_tag("bBlockActors", false));
            actor_cdo.extend(d.p.bool_tag("bEnabled", true));
            actor_cdo.extend(d.p.byte_tag("CollisionType", 0));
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

            let brush_comp = d.cls("BrushComponent", prim);
            d.default_object(brush_comp, "BrushComponent");

            let brush = d.cls("Brush", actor);
            d.default_object(brush, "Brush");
            let volume = d.cls("Volume", brush);
            d.default_object(volume, "Volume");

            let blocking = d.cls("BlockingVolume", volume);
            let mut blocking_cdo = ints(&[0]);
            blocking_cdo.extend(d.p.bool_tag("bCollideActors", true));
            blocking_cdo.extend(d.p.bool_tag("bBlockActors", true));
            blocking_cdo.extend(d.p.bool_tag("bEnabled", true));
            blocking_cdo.extend(d.p.byte_tag("CollisionType", 2)); // COLLIDE_BlockAll
            blocking_cdo.extend_from_slice(&d.none);
            d.p.add_export(blocking, "Default__BlockingVolume", blocking_cdo);

            let dynamic_bv = d.cls("DynamicBlockingVolume", blocking);
            let mut dyn_cdo = ints(&[0]);
            dyn_cdo.extend(d.p.bool_tag("bCollideActors", true));
            dyn_cdo.extend(d.p.bool_tag("bBlockActors", true));
            dyn_cdo.extend_from_slice(&d.none);
            d.p.add_export(dynamic_bv, "Default__DynamicBlockingVolume", dyn_cdo);

            let path_bv = d.cls("PathBlockingVolume", blocking);
            let mut path_cdo = ints(&[0]);
            path_cdo.extend(d.p.bool_tag("bCollideActors", false));
            path_cdo.extend(d.p.bool_tag("bBlockActors", false));
            path_cdo.extend_from_slice(&d.none);
            d.p.add_export(path_bv, "Default__PathBlockingVolume", path_cdo);

            let trigger_vol = d.cls("TriggerVolume", volume);
            d.default_object(trigger_vol, "TriggerVolume");

            for (name, sup) in [("World", object), ("Level", object)] {
                let cls = d.cls(name, sup);
                d.default_object(cls, name);
            }
            d.build()
        };

        let willow_bytes = {
            let mut d = Declarations::new(&["Bool"]);
            let engine = d.p.add_import("Core", "Package", 0, "Engine");
            let blocking = d.p.add_import("Core", "Class", engine, "BlockingVolume");
            let wbv = d.cls("WillowBlockingVolume", blocking);
            let mut wbv_cdo = ints(&[0]);
            wbv_cdo.extend(d.p.bool_tag("bCollideActors", true));
            wbv_cdo.extend(d.p.bool_tag("bBlockActors", true));
            wbv_cdo.extend(d.p.bool_tag("bEnabled", true));
            wbv_cdo.extend_from_slice(&d.none);
            d.p.add_export(wbv, "Default__WillowBlockingVolume", wbv_cdo);
            d.build()
        };

        // Helper building a 60x200x200 local KConvexElem centered at (0, 0, 100).
        let convex_agg_tag = |p: &mut PackageBuilder| -> Vec<u8> {
            let mut verts = Vec::new();
            for corner in 0..8u32 {
                let x = if corner & 4 == 0 { -30.0f32 } else { 30.0 };
                let y = if corner & 2 == 0 { -100.0f32 } else { 100.0 };
                let z = if corner & 1 == 0 { 0.0f32 } else { 200.0 };
                verts.extend(f32s(&[x, y, z]));
            }
            let mut elem = Vec::new();
            elem.extend(p.array_tag("VertexData", 8, &verts));
            let mut elem_box = Vec::new();
            elem_box.extend(f32s(&[-30.0, -100.0, 0.0]));
            elem_box.extend(f32s(&[30.0, 100.0, 200.0]));
            elem_box.push(1u8); // IsValid = 1
            elem.extend(p.struct_tag("ElemBox", "Box", &elem_box));
            elem.extend(p.none());
            let mut agg = Vec::new();
            agg.extend(p.array_tag("ConvexElems", 1, &elem));
            agg.extend(p.none());
            p.struct_tag("BrushAggGeom", "KAggregateGeom", &agg)
        };

        // Helper building a 60x200x200 local KBoxElem centered at (0, 0, 100).
        let box_agg_tag = |p: &mut PackageBuilder| -> Vec<u8> {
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
            let mut box_elem = Vec::new();
            box_elem.extend(p.struct_tag("TM", "Matrix", &m));
            box_elem.extend(p.float_tag("X", 60.0));
            box_elem.extend(p.float_tag("Y", 200.0));
            box_elem.extend(p.float_tag("Z", 200.0));
            box_elem.extend(p.none());
            let mut agg = Vec::new();
            agg.extend(p.array_tag("BoxElems", 1, &box_elem));
            agg.extend(p.none());
            p.struct_tag("BrushAggGeom", "KAggregateGeom", &agg)
        };

        let make_level_pkg = |include_all_cases: bool| -> Vec<u8> {
            let mut p = PackageBuilder::new_empty();
            p.names(["None"]);
            let engine = p.add_import("Core", "Package", 0, "Engine");
            let willow = p.add_import("Core", "Package", 0, "WillowGame");
            let cls_world = p.add_import("Core", "Class", engine, "World");
            let cls_level = p.add_import("Core", "Class", engine, "Level");
            let cls_bv = p.add_import("Core", "Class", engine, "BlockingVolume");
            let cls_wbv = p.add_import("Core", "Class", willow, "WillowBlockingVolume");
            let cls_dbv = p.add_import("Core", "Class", engine, "DynamicBlockingVolume");
            let cls_pbv = p.add_import("Core", "Class", engine, "PathBlockingVolume");
            let cls_trig = p.add_import("Core", "Class", engine, "TriggerVolume");
            let cls_bc = p.add_import("Core", "Class", engine, "BrushComponent");

            let world = p.add_export(cls_world, "TheWorld", vec![0u8; 4]);
            let mut lvl_exp = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
            lvl_exp.outer = world;
            let level = p.add_export_with(lvl_exp);

            let add_volume = |p: &mut PackageBuilder,
                              cls: i32,
                              name: &str,
                              loc: [f32; 3],
                              extra_actor_tags: Vec<u8>,
                              comp_block_nz: bool,
                              use_box_elem: bool| {
                let actor_exp = p.add_export(cls, name, Vec::new());
                p.set_outer(actor_exp, level);
                let mut comp_body = vec![0u8; 8];
                comp_body.extend(p.bool_tag("CollideActors", true));
                comp_body.extend(p.bool_tag("BlockActors", true));
                comp_body.extend(p.bool_tag("BlockNonZeroExtent", comp_block_nz));
                let agg = if use_box_elem {
                    box_agg_tag(p)
                } else {
                    convex_agg_tag(p)
                };
                comp_body.extend(agg);
                comp_body.extend(p.none());
                let mut comp_exp = Export::new(cls_bc, &format!("BrushComponent_{name}"), comp_body);
                comp_exp.outer = actor_exp;
                let comp_ref = p.add_export_with(comp_exp);

                let mut actor_body = vec![0u8; 26];
                actor_body.extend(p.struct_tag("Location", "Vector", &f32s(&loc)));
                actor_body.extend(p.object_tag("BrushComponent", comp_ref));
                actor_body.extend(extra_actor_tags);
                actor_body.extend(p.none());
                p.set_payload(actor_exp, actor_body);
            };

            if !include_all_cases {
                // Single active blocking volume inside an excluded sublevel (at x = 5000).
                let mut tags = p.bool_tag("bCollideActors", true);
                tags.extend(p.bool_tag("bBlockActors", true));
                add_volume(&mut p, cls_bv, "BlockingVolume_ExcludedSub", [5000.0, 0.0, 0.0], tags, true, false);
                return p.build();
            }

            // 1. Active Engine.BlockingVolume (ConvexElem) at x = 200 -> MUST BLOCK.
            let mut t1 = p.bool_tag("bCollideActors", true);
            t1.extend(p.bool_tag("bBlockActors", true));
            add_volume(&mut p, cls_bv, "BlockingVolume_ActiveConvex", [200.0, 0.0, 0.0], t1, true, false);

            // 2. Active WillowGame.WillowBlockingVolume (BoxElem) at x = 600 -> MUST BLOCK.
            let mut t2 = p.bool_tag("bCollideActors", true);
            t2.extend(p.bool_tag("bBlockActors", true));
            t2.extend(p.enum_tag("CollisionType", "ECollisionType", "COLLIDE_BlockAll"));
            add_volume(&mut p, cls_wbv, "WillowBlockingVolume_ActiveBox", [600.0, 0.0, 0.0], t2, true, true);

            // 3. Active Engine.BlockingVolume relying on Default__BlockingVolume CDO flags at x = 1000 -> MUST BLOCK.
            add_volume(&mut p, cls_bv, "BlockingVolume_CdoDefault", [1000.0, 0.0, 0.0], Vec::new(), true, false);

            // 4. COLLIDE_NoCollision (enum tag) at x = 1400 -> MUST BE SKIPPED.
            let mut t4 = p.bool_tag("bCollideActors", true);
            t4.extend(p.bool_tag("bBlockActors", true));
            t4.extend(p.enum_tag("CollisionType", "ECollisionType", "COLLIDE_NoCollision"));
            add_volume(&mut p, cls_bv, "BlockingVolume_NoColEnum", [1400.0, 0.0, 0.0], t4, true, false);

            // 5. COLLIDE_NoCollision (raw byte = 1) at x = 1800 -> MUST BE SKIPPED.
            let t5 = p.byte_tag("CollisionType", 1);
            add_volume(&mut p, cls_bv, "BlockingVolume_NoColByte", [1800.0, 0.0, 0.0], t5, true, false);

            // 6. COLLIDE_TouchAll at x = 2200 -> MUST BE SKIPPED.
            let t6 = p.enum_tag("CollisionType", "ECollisionType", "COLLIDE_TouchAll");
            add_volume(&mut p, cls_bv, "BlockingVolume_TouchAll", [2200.0, 0.0, 0.0], t6, true, false);

            // 7. bBlockActors = false at x = 2600 -> MUST BE SKIPPED.
            let t7 = p.bool_tag("bBlockActors", false);
            add_volume(&mut p, cls_bv, "BlockingVolume_BlockFalse", [2600.0, 0.0, 0.0], t7, true, false);

            // 8. bCollideActors = false at x = 3000 -> MUST BE SKIPPED.
            let t8 = p.bool_tag("bCollideActors", false);
            add_volume(&mut p, cls_bv, "BlockingVolume_CollideFalse", [3000.0, 0.0, 0.0], t8, true, false);

            // 9. WillowBlockingVolume with bEnabled = false at x = 3400 -> MUST BE SKIPPED.
            let t9 = p.bool_tag("bEnabled", false);
            add_volume(&mut p, cls_wbv, "WillowBlockingVolume_Disabled", [3400.0, 0.0, 0.0], t9, true, false);

            // 10. BrushComponent BlockNonZeroExtent = false at x = 3800 -> MUST BE SKIPPED.
            add_volume(&mut p, cls_bv, "BlockingVolume_CompNoNz", [3800.0, 0.0, 0.0], Vec::new(), false, false);

            // 11. DynamicBlockingVolume (Kismet-toggled) at x = 4200 -> MUST NOT BE EMITTED.
            add_volume(&mut p, cls_dbv, "DynamicBlockingVolume_Gate", [4200.0, 0.0, 0.0], Vec::new(), true, false);

            // 12. PathBlockingVolume & TriggerVolume at x = 4400 / 4600 -> MUST NOT BE EMITTED.
            add_volume(&mut p, cls_pbv, "PathBlockingVolume_Nav", [4400.0, 0.0, 0.0], Vec::new(), true, false);
            add_volume(&mut p, cls_trig, "TriggerVolume_Zone", [4600.0, 0.0, 0.0], Vec::new(), true, false);

            // 13. Non-identity Rotation at x = 4800 -> MUST BE REFUSED (never guessed).
            let rot_bytes: Vec<u8> = [0i32, 16384, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
            let t13 = p.struct_tag("Rotation", "Rotator", &rot_bytes);
            add_volume(&mut p, cls_bv, "BlockingVolume_Rotated", [4800.0, 0.0, 0.0], t13, true, false);

            p.build()
        };

        let main_bytes = make_level_pkg(true);
        let excl_bytes = make_level_pkg(false);

        let scratch = std::env::temp_dir().join(format!(
            "ow-assets-blocking-vol-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        let files: [(&str, &[u8]); 5] = [
            ("Core.upk", &core_bytes),
            ("Engine.upk", &engine_bytes),
            ("WillowGame.upk", &willow_bytes),
            ("VolTest_P.upk", &main_bytes),
            ("VolTest_Outer.upk", &excl_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &scratch,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let main_pkg = defs
            .code_mut()
            .1
            .load(&PackageName::parse("VolTest_P").unwrap())
            .expect("load VolTest_P");
        let excl_pkg = defs
            .code_mut()
            .1
            .load(&PackageName::parse("VolTest_Outer").unwrap())
            .expect("load VolTest_Outer");

        let mut scene = Scene::empty("VolTest_P", SceneAssets::new(&scratch));
        scene.levels.push(SceneLevel { name: "VolTest_P".into(), package: main_pkg });
        scene.levels.push(SceneLevel { name: "VolTest_Outer".into(), package: excl_pkg });

        let mut space = ObjectSpace::new();
        let pawn = Shape::Cylinder { radius: 30.0, half_height: 80.0 };

        // 1. `walk_default()` keeps blocking volumes disabled (H4 `--walk` baseline untouched).
        let walk_col = build_with_options(&scene, &mut defs, &mut space, &CollisionOptions::walk_default());
        assert_eq!(walk_col.census.blocking_volumes, 0);
        assert_eq!(walk_col.census.blocking_volume_brushes, 0);
        assert_eq!(walk_col.world.brushes().len(), 0);
        assert!(walk_col.census.not_yet.iter().any(|(what, _, _)| what == "blocking volumes"));

        // 2. `full_play` (excluding VolTest_Outer) extracts the 3 active static blocking volumes PLUS the
        //    Kismet-toggleable `DynamicBlockingVolume_Gate` (tagged with its dynamic source ID).
        let mut play_col = build_with_options(
            &scene,
            &mut defs,
            &mut space,
            &CollisionOptions::full_play(vec!["voltest_outer".into()]),
        );
        assert_eq!(play_col.census.blocking_volumes, 3, "expected 3 active static blocking volumes");
        assert_eq!(play_col.census.dynamic_blocking_volumes, 1, "expected 1 DynamicBlockingVolume ingested");
        assert_eq!(play_col.census.blocking_volume_brushes, 4);
        assert_eq!(play_col.census.blocking_volumes_skipped, 7, "7 inactive/filtered blocking volumes skipped");
        assert_eq!(
            play_col
                .census
                .brushes_refused
                .get("unsupported blocking volume transform: Rotation")
                .copied(),
            Some(1),
            "rotated volume must be refused rather than guessed"
        );
        assert_eq!(play_col.world.brushes().len(), 4);
        assert!(!play_col.census.not_yet.iter().any(|(what, _, _)| what == "blocking volumes"));
        let labels = play_col.source_labels(&scene);
        assert_eq!(labels.len(), 4);
        assert!(labels[..3].iter().all(|l| l.starts_with("BlockingVolume VolTest_P:")));
        assert!(labels[3].starts_with("DynamicBlockingVolume VolTest_P:"));

        // Active static volumes at x = 200, 600, 1000 MUST block pawn sweeps.
        for &(label, x) in &[
            ("ActiveConvex", 200.0),
            ("ActiveBox", 600.0),
            ("CdoDefault", 1000.0),
        ] {
            let hit = play_col.world.trace(&pawn, [x - 150.0, 0.0, 100.0], [x + 150.0, 0.0, 100.0]);
            assert!(hit.blocked() && hit.fraction < 1.0, "{label} at x={x:?} must block pawn sweep: {hit:?}");
        }

        // DynamicBlockingVolume_Gate at x = 4200 starts active (CDO defaults) and toggles cleanly via API!
        assert!(
            play_col.dynamic_blocking_volume_source("DynamicBlockingVolume_Gate").is_some(),
            "DynamicBlockingVolume_Gate must be registered in dynamic_blocking_volume_sources"
        );
        let hit_dyn_on = play_col.world.trace(&pawn, [4050.0, 0.0, 100.0], [4350.0, 0.0, 100.0]);
        assert!(hit_dyn_on.blocked(), "DynamicBlockingVolume_Gate blocks while enabled");
        assert!(play_col.set_dynamic_blocking_volume_enabled("DynamicBlockingVolume_Gate", false));
        let hit_dyn_off = play_col.world.trace(&pawn, [4050.0, 0.0, 100.0], [4350.0, 0.0, 100.0]);
        assert!(!hit_dyn_off.blocked() && hit_dyn_off.fraction == 1.0, "DynamicBlockingVolume_Gate passable when disabled");
        assert!(play_col.set_dynamic_blocking_volume_enabled("DynamicBlockingVolume_Gate", true));
        assert!(play_col.world.trace(&pawn, [4050.0, 0.0, 100.0], [4350.0, 0.0, 100.0]).blocked());
        // Disable gate again before sweeping neighboring PathNav at x = 4400 (start = 4250 overlaps 4100..4300).
        assert!(play_col.set_dynamic_blocking_volume_enabled("DynamicBlockingVolume_Gate", false));

        // Every filtered, disabled, trigger, rotated, and excluded-level volume MUST stay completely passable!
        for &(label, x) in &[
            ("NoColEnum", 1400.0),
            ("NoColByte", 1800.0),
            ("TouchAll", 2200.0),
            ("BlockFalse", 2600.0),
            ("CollideFalse", 3000.0),
            ("WillowDisabled", 3400.0),
            ("CompNoNz", 3800.0),
            ("PathNav", 4400.0),
            ("TriggerZone", 4600.0),
            ("RotatedRefused", 4800.0),
            ("ExcludedSublevel", 5000.0),
        ] {
            let hit = play_col.world.trace(&pawn, [x - 150.0, 0.0, 100.0], [x + 150.0, 0.0, 100.0]);
            assert!(
                !hit.blocked() && !hit.start_solid && hit.fraction == 1.0,
                "{label} at x={x:?} must NEVER create an invisible wall: {hit:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn refused_body_falls_back_to_per_poly_and_per_source_rigid_transform_moves_sweeps() {
        // 1. Synthetic mesh whose RB_BodySetup has `bPerPolyShape = true` (refused by read_body_setup_all_shapes)
        //    must fall back to `append_mesh_per_poly` when `per_poly_fallback` is true instead of dropping collision.
        let core_bytes = {
            let mut d = Declarations::new(&["Float", "Int"]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            let comp = d.cls("Component", obj);
            d.default_object(comp, "Component");
            d.build()
        };
        let engine_bytes = {
            let mut d = Declarations::new(&["Bool"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let obj = d.p.add_import("Core", "Class", core, "Object");
            let comp_base = d.p.add_import("Core", "Class", core, "Component");
            let actor_comp = d.cls("ActorComponent", comp_base);
            d.default_object(actor_comp, "ActorComponent");
            let prim = d.cls("PrimitiveComponent", actor_comp);
            for b in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                d.prop("Bool", prim, b, 0);
            }
            let mut prim_cdo = ints(&[0]);
            for b in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                prim_cdo.extend(d.p.bool_tag(b, true));
            }
            prim_cdo.extend_from_slice(&d.none);
            d.p.add_export(prim, "Default__PrimitiveComponent", prim_cdo);
            let comp = d.cls("StaticMeshComponent", prim);
            d.default_object(comp, "StaticMeshComponent");
            let rb = d.cls("RB_BodySetup", obj);
            d.default_object(rb, "RB_BodySetup");
            d.build()
        };
        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            p.names(["None"]);
            let eng = p.add_import("Core", "Package", 0, "Engine");
            let cls_smc = p.add_import("Core", "Class", eng, "StaticMeshComponent");
            let cls_rb = p.add_import("Core", "Class", eng, "RB_BodySetup");
            let mut comp_body = vec![0u8; 8];
            comp_body.extend(p.bool_tag("CollideActors", true));
            comp_body.extend(p.bool_tag("BlockActors", true));
            comp_body.extend(p.bool_tag("BlockNonZeroExtent", true));
            comp_body.extend(p.none());
            p.add_export(cls_smc, "StaticMeshComponent_0", comp_body);

            // RB_BodySetup with bPerPolyShape = true -> triggers BodyState::Refused
            let mut convex_el = Vec::new();
            let verts: Vec<f32> = vec![
                0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0,
            ];
            convex_el.extend(p.array_tag("VertexData", 4, &f32s(&verts)));
            convex_el.extend(p.bool_tag("bPerPolyShape", true));
            convex_el.extend(p.none());
            let mut agg = p.array_tag("ConvexElems", 1, &convex_el);
            agg.extend(p.none());
            let mut rb_body = 0i32.to_le_bytes().to_vec();
            rb_body.extend(p.struct_tag("AggGeom", "KAggregateGeom", &agg));
            rb_body.extend(p.none());
            p.add_export(cls_rb, "RB_BodySetup_0", rb_body);
            p.build()
        };

        let scratch = std::env::temp_dir().join(format!("ow-assets-refused-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", &core_bytes),
            ("Engine.upk", &engine_bytes),
            ("RefusedMap_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(&scratch, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
            .expect("synthetic DefStore");
        let pkg = defs.code_mut().1.load(&PackageName::parse("RefusedMap_P").unwrap()).unwrap();

        let mut scene = Scene::empty("RefusedMap_P", SceneAssets::new(&scratch));
        scene.levels.push(SceneLevel { name: "RefusedMap_P".into(), package: pkg });
        let mesh_path = "RefusedMap_P.FloorMesh".to_string();
        let mut lod = MeshLod::default();
        for pos in [
            [-200.0, -200.0, 0.0],
            [200.0, -200.0, 0.0],
            [200.0, 200.0, 0.0],
            [-200.0, 200.0, 0.0],
        ] {
            let mut v = MeshVertex::default();
            v.position = pos;
            v.normal = [0.0, 0.0, 1.0];
            lod.vertices.push(v);
        }
        lod.indices = vec![0, 1, 2, 0, 2, 3];
        let mut sec = MeshSection::default();
        sec.face_count = 2;
        sec.max_vertex = 3;
        sec.enable_collision = true;
        lod.sections.push(sec);
        let mut asset = MeshAsset::default();
        asset.path = mesh_path.clone();
        asset.body_setup = 2; // RB_BodySetup_0
        asset.lods.push(lod);
        scene.meshes.insert(
            mesh_path.clone(),
            SceneMesh {
                holder: Some(Holder { package: pkg, file: "RefusedMap_P".into(), export: 1 }),
                status: MeshStatus::Decoded(asset),
                section_materials: vec![None],
            },
        );
        let key = ExportKey { level: 0, export: 1 };
        scene.placements.insert(
            key,
            Placement {
                path: "TheWorld.PersistentLevel.FloorActor_0.StaticMeshComponent_0".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: mesh_path,
                pose: Pose::Attached {
                    actor: ActorPose {
                        location: [0.0, 0.0, 0.0],
                        rotation: Rotator::default(),
                        draw_scale: 1.0,
                        draw_scale3d: [1.0, 1.0, 1.0],
                    },
                    component: ComponentPose {
                        translation: [0.0, 0.0, 0.0],
                        rotation: Rotator::default(),
                        scale: 1.0,
                        scale3d: [1.0, 1.0, 1.0],
                    },
                },
                materials: Vec::new(),
                hidden: HiddenFlags::default(),
            },
        );

        let mut space = ObjectSpace::new();
        let walk_col = build_with_options(&scene, &mut defs, &mut space, &CollisionOptions::walk_default());
        assert_eq!(walk_col.census.body_refused, 1);
        assert_eq!(walk_col.world.brushes().len(), 0, "walk_default keeps H4 refusal behavior");

        let mut play_col = build_with_options(
            &scene,
            &mut defs,
            &mut space,
            &CollisionOptions::full_play(Vec::new()),
        );
        assert_eq!(play_col.census.body_refused, 1);
        assert_eq!(play_col.census.refused_bodies_rescued_per_poly, 1);
        assert_eq!(play_col.world.brushes().len(), 2, "per-poly fallback must emit LOD 0 triangles");

        let pawn = Shape::Cylinder { radius: 30.0, half_height: 80.0 };
        let hit_floor = play_col.trace(&pawn, [0.0, 0.0, 200.0], [0.0, 0.0, -50.0]);
        assert!(hit_floor.blocked(), "rescued per-poly floor must support pawn");

        // 2. Per-source rigid transform: lift the floor slab by +500 uu along Z and shift +1000 uu along X.
        let src = play_col.placement_source(&key).expect("source assigned");
        let delta = Affine {
            rows: Affine::IDENTITY.rows,
            translation: [1000.0, 0.0, 500.0],
        };
        assert!(play_col.set_source_transform(src, delta));
        assert_eq!(play_col.source_transform(src), Some(delta));

        // Old position (0, 0) is now empty!
        let miss_old = play_col.trace(&pawn, [0.0, 0.0, 200.0], [0.0, 0.0, -50.0]);
        assert!(!miss_old.blocked(), "old rest position must be passable after transform");
        // New position (1000, 0, 500) blocks!
        let hit_new = play_col.trace(&pawn, [1000.0, 0.0, 700.0], [1000.0, 0.0, 400.0]);
        assert!(hit_new.blocked(), "transformed source must block at new location");
        assert!((hit_new.end[2] - 580.0).abs() < 1.0, "expected hit near z=580, got {:?}", hit_new.end);

        // Materialized snapshot world also blocks at new location and misses old!
        let baked = play_col.with_applied_source_transforms();
        assert!(!baked.trace(&pawn, [0.0, 0.0, 200.0], [0.0, 0.0, -50.0]).blocked());
        assert!(baked.trace(&pawn, [1000.0, 0.0, 700.0], [1000.0, 0.0, 400.0]).blocked());

        // Clear transform restores rest position!
        assert!(play_col.clear_source_transform(src));
        assert_eq!(play_col.source_transform(src), None);
        assert!(play_col.trace(&pawn, [0.0, 0.0, 200.0], [0.0, 0.0, -50.0]).blocked());
        assert!(!play_col.trace(&pawn, [1000.0, 0.0, 700.0], [1000.0, 0.0, 400.0]).blocked());

        // 3. B3 regression: disabled source MUST stay disabled across set_source_transform,
        //    set_dynamic_blocking_volume_enabled, clear_source_transform, and with_applied_source_transforms;
        //    and trace_with_source reports exact source with Hit::brush == None on dynamic hits!
        play_col
            .dynamic_blocking_volume_sources
            .insert("DynamicBlockingVolume_FloorGate".into(), src);
        assert!(play_col.set_dynamic_blocking_volume_enabled("DynamicBlockingVolume_FloorGate", false));
        assert!(!play_col.is_source_enabled(src));
        assert!(play_col.set_source_transform(src, delta));
        assert!(
            !play_col.trace(&pawn, [1000.0, 0.0, 700.0], [1000.0, 0.0, 400.0]).blocked(),
            "disabled source must NOT become solid when transformed"
        );
        let baked_disabled = play_col.with_applied_source_transforms();
        assert!(
            !baked_disabled.trace(&pawn, [1000.0, 0.0, 700.0], [1000.0, 0.0, 400.0]).blocked(),
            "baked world must keep disabled transformed source disabled"
        );
        // Re-enabling while transformed immediately activates the transformed dynamic brush!
        assert!(play_col.set_dynamic_blocking_volume_enabled("DynamicBlockingVolume_FloorGate", true));
        assert!(play_col.is_source_enabled(src));
        let (dyn_hit, dyn_src) = play_col.trace_with_source(&pawn, [1000.0, 0.0, 700.0], [1000.0, 0.0, 400.0]);
        assert!(dyn_hit.blocked(), "re-enabled transformed source must block at transformed pose");
        assert_eq!(dyn_src, Some(src), "trace_with_source must return exact dynamic source ID");
        assert_eq!(
            dyn_hit
                .brush
                .and_then(|idx| play_col.world.brushes().get(idx as usize))
                .map(|b| b.source),
            Some(src),
            "remapped Hit::brush must point to the exact original brush in self.world"
        );
        // Disable again, then clear_source_transform: MUST stay disabled at rest pose!
        assert!(play_col.set_dynamic_blocking_volume_enabled("DynamicBlockingVolume_FloorGate", false));
        assert!(play_col.clear_source_transform(src));
        assert!(!play_col.is_source_enabled(src));
        assert!(
            !play_col.trace(&pawn, [0.0, 0.0, 200.0], [0.0, 0.0, -50.0]).blocked(),
            "clear_source_transform must NOT re-enable a logically disabled source"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn no_rb_collision_and_corrupt_bodies_are_never_rescued_to_per_poly() {
        let core_bytes = {
            let mut d = Declarations::new(&["Float", "Int"]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            let comp = d.cls("Component", obj);
            d.default_object(comp, "Component");
            d.build()
        };
        let engine_bytes = {
            let mut d = Declarations::new(&["Bool"]);
            let core = d.p.add_import("Core", "Package", 0, "Core");
            let obj = d.p.add_import("Core", "Class", core, "Object");
            let comp_base = d.p.add_import("Core", "Class", core, "Component");
            let actor_comp = d.cls("ActorComponent", comp_base);
            d.default_object(actor_comp, "ActorComponent");
            let prim = d.cls("PrimitiveComponent", actor_comp);
            for b in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                d.prop("Bool", prim, b, 0);
            }
            let mut prim_cdo = ints(&[0]);
            for b in ["CollideActors", "BlockActors", "BlockNonZeroExtent"] {
                prim_cdo.extend(d.p.bool_tag(b, true));
            }
            prim_cdo.extend_from_slice(&d.none);
            d.p.add_export(prim, "Default__PrimitiveComponent", prim_cdo);
            let comp = d.cls("StaticMeshComponent", prim);
            d.default_object(comp, "StaticMeshComponent");
            let rb = d.cls("RB_BodySetup", obj);
            d.default_object(rb, "RB_BodySetup");
            d.build()
        };
        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            p.names(["None"]);
            let eng = p.add_import("Core", "Package", 0, "Engine");
            let cls_smc = p.add_import("Core", "Class", eng, "StaticMeshComponent");
            let cls_rb = p.add_import("Core", "Class", eng, "RB_BodySetup");
            let mut comp_body = vec![0u8; 8];
            comp_body.extend(p.bool_tag("CollideActors", true));
            comp_body.extend(p.bool_tag("BlockActors", true));
            comp_body.extend(p.bool_tag("BlockNonZeroExtent", true));
            comp_body.extend(p.none());
            p.add_export(cls_smc, "StaticMeshComponent_0", comp_body.clone());
            p.add_export(cls_smc, "StaticMeshComponent_1", comp_body);

            // Export 3: bNoRBCollision = true (must NEVER rescue into per-poly!)
            let verts = [0.0f32, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0];
            let mut c1 = p.array_tag("VertexData", 4, &f32s(&verts));
            c1.extend(p.bool_tag("bNoRBCollision", true));
            c1.extend(p.none());
            let mut agg1 = p.array_tag("ConvexElems", 1, &c1);
            agg1.extend(p.none());
            let mut rb1 = 0i32.to_le_bytes().to_vec();
            rb1.extend(p.struct_tag("AggGeom", "KAggregateGeom", &agg1));
            rb1.extend(p.none());
            p.add_export(cls_rb, "RB_NoRB", rb1);

            // Export 4: Invalid sphere radius = 0.0 (corrupt body: must NEVER rescue into per-poly!)
            let mut m = Vec::new();
            for row in [
                [1.0f32, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ] {
                m.extend(plane(row));
            }
            let mut s2 = p.struct_tag("TM", "Matrix", &m);
            s2.extend(p.float_tag("Radius", 0.0));
            s2.extend(p.none());
            let mut agg2 = p.array_tag("SphereElems", 1, &s2);
            agg2.extend(p.none());
            let mut rb2 = 0i32.to_le_bytes().to_vec();
            rb2.extend(p.struct_tag("AggGeom", "KAggregateGeom", &agg2));
            rb2.extend(p.none());
            p.add_export(cls_rb, "RB_Corrupt", rb2);
            p.build()
        };

        let scratch = std::env::temp_dir().join(format!("ow-assets-b1-no-rescue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", &core_bytes),
            ("Engine.upk", &engine_bytes),
            ("NoRescue_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(&scratch, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
            .expect("synthetic DefStore");
        let pkg = defs.code_mut().1.load(&PackageName::parse("NoRescue_P").unwrap()).unwrap();

        let mut scene = Scene::empty("NoRescue_P", SceneAssets::new(&scratch));
        scene.levels.push(SceneLevel { name: "NoRescue_P".into(), package: pkg });
        for (i, (mesh_name, body_exp)) in [("NoRescue_P.NoRbMesh", 3), ("NoRescue_P.CorruptMesh", 4)]
            .into_iter()
            .enumerate()
        {
            let mut lod = MeshLod::default();
            for pos in [
                [-100.0, -100.0, 0.0],
                [100.0, -100.0, 0.0],
                [100.0, 100.0, 0.0],
                [-100.0, 100.0, 0.0],
            ] {
                let mut v = MeshVertex::default();
                v.position = pos;
                v.normal = [0.0, 0.0, 1.0];
                lod.vertices.push(v);
            }
            lod.indices = vec![0, 1, 2, 0, 2, 3];
            let mut sec = MeshSection::default();
            sec.face_count = 2;
            sec.max_vertex = 3;
            sec.enable_collision = true;
            lod.sections.push(sec);
            let mut asset = MeshAsset::default();
            asset.path = mesh_name.into();
            asset.body_setup = body_exp;
            asset.lods.push(lod);
            scene.meshes.insert(
                mesh_name.into(),
                SceneMesh {
                    holder: Some(Holder { package: pkg, file: "NoRescue_P".into(), export: (i + 1) as i32 }),
                    status: MeshStatus::Decoded(asset),
                    section_materials: vec![None],
                },
            );
            scene.placements.insert(
                ExportKey { level: 0, export: (i + 1) as i32 },
                Placement {
                    path: format!("TheWorld.PersistentLevel.Actor_{i}.StaticMeshComponent_{i}"),
                    owner_class: "Engine.StaticMeshActor".into(),
                    mesh: mesh_name.into(),
                    pose: Pose::Attached {
                        actor: ActorPose {
                            location: [(i as f32) * 500.0, 0.0, 0.0],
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
                    },
                    materials: Vec::new(),
                    hidden: HiddenFlags::default(),
                },
            );
        }

        let mut space = ObjectSpace::new();
        let play_col = build_with_options(
            &scene,
            &mut defs,
            &mut space,
            &CollisionOptions::full_play(Vec::new()),
        );
        assert_eq!(play_col.census.body_refused, 2);
        assert_eq!(
            play_col.census.refused_bodies_rescued_per_poly, 0,
            "bNoRBCollision and corrupt bodies must NEVER be rescued into per-poly collision"
        );
        assert_eq!(play_col.world.brushes().len(), 0);

        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    #[ignore = "requires local installed Borderlands 2 Glacial_P"]
    fn real_install_glacial_p_collision_refused_body_drop_reduction() {
        let root = std::env::var_os("OW_GAME_DIR")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let assets = SceneAssets::new(&cooked);
        let packages = ow_package::store::PackageStore::open(cooked).expect("open PackageStore");
        let mut defs = DefStore::new(packages, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("Glacial_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("load Glacial_P scene");

        let walk_col = build_with_options(&scene, &mut defs, &mut space, &CollisionOptions::walk_default());
        let play_col = build_with_options(
            &scene,
            &mut defs,
            &mut space,
            &CollisionOptions::full_play(Vec::new()),
        );
        let unrescued_play = play_col
            .census
            .body_refused
            .saturating_sub(play_col.census.refused_bodies_rescued_per_poly);
        println!(
            "Glacial_P collision census: walk_default(body_refused={}, meshes_body_refused={:?}) \
             full_play(body_refused={}, rescued_per_poly={}, unrescued_drops={}, meshes_body_refused={:?}, \
             static_blocking_vols={}, dynamic_blocking_vols={})",
            walk_col.census.body_refused,
            walk_col.census.meshes_body_refused,
            play_col.census.body_refused,
            play_col.census.refused_bodies_rescued_per_poly,
            unrescued_play,
            play_col.census.meshes_body_refused,
            play_col.census.blocking_volumes,
            play_col.census.dynamic_blocking_volumes,
        );
        assert!(
            play_col.census.body_refused <= walk_col.census.body_refused,
            "full_play must refuse <= walk_default bodies"
        );
        assert!(
            unrescued_play <= walk_col.census.body_refused,
            "refused-body drops must not increase"
        );
    }
}
