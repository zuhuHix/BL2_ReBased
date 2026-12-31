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

use std::collections::VecDeque;
use std::fmt;

use ow_assets::anim_seq;
use ow_assets::movement::collide::{Brush, BrushError};
use ow_assets::skeletal_lods::{self, NativeSkeletalMesh};
use ow_assets::texture::{PixelFormat, TextureAsset, TextureMip, read_texture};
use ow_core::{DetMap, DetSet};
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin;
use crate::draw::{
    Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MaterialSlot, MeshData, SectionRange,
    Vertex,
};
use crate::fast_travel_station::build_posed_mesh;
use crate::frame::{Affine, Placement, component_to_world};
use crate::material::{Blend, DEFAULT_CLIP, cap_texture_asset_mips};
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
    ///
    /// **Hardening (`UNVERIFIED`):** guards against empty geometry, non-finite transforms/bounds, and duplicate
    /// re-appends (idempotent on reload when `plan.meshes` already contains `self.mesh.path`).
    pub fn append_to_draw_plan(&self, plan: &mut DrawPlan) {
        if self.mesh.vertices.is_empty()
            || self.mesh.indices.is_empty()
            || self.mesh.sections.is_empty()
            || !self.world_affine.is_finite()
            || !self.world_aabb.min.iter().all(|c| c.is_finite())
            || !self.world_aabb.max.iter().all(|c| c.is_finite())
            || (0..3).any(|k| self.world_aabb.min[k] > self.world_aabb.max[k])
        {
            return;
        }
        // Idempotent reload guard: avoid duplicating the pillar mesh/slots/batches if already appended.
        if !self.mesh.path.is_empty() && plan.meshes.iter().any(|m| m.path == self.mesh.path) {
            return;
        }
        let Ok(mesh_id) = u32::try_from(plan.meshes.len()) else {
            return;
        };

        let mirrored = self.world_affine.mirrors();
        let instance = Instance::new(&self.world_affine);
        let base_slot = plan.slots.len();
        let mut pending_batches = Vec::with_capacity(self.mesh.sections.len());

        for (sec_idx, section) in self.mesh.sections.iter().enumerate() {
            if section.index_count == 0 {
                continue;
            }
            let slot_idx = self.section_slots.get(sec_idx).copied().unwrap_or(sec_idx);
            if slot_idx >= SPIRE_SLOTS.len() {
                continue;
            }
            let mat_id = u32::try_from(base_slot + slot_idx).ok();
            let Ok(sec_u32) = u32::try_from(sec_idx) else {
                continue;
            };
            pending_batches.push(Batch::new(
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
        }

        if pending_batches.is_empty() {
            return;
        }

        plan.meshes.push(self.mesh.clone());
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
                extra: None,
            });
        }

        let added_instances = pending_batches.len();
        plan.batches.extend(pending_batches);
        plan.stats.drawn = plan.stats.drawn.saturating_add(1);
        plan.stats.instances = plan.stats.instances.saturating_add(added_instances);
        plan.stats.by_blend[0] = plan.stats.by_blend[0].saturating_add(added_instances);
    }

    /// Builds world-space per-triangle collision brushes from the skinned pillar mesh (skipping degenerate
    /// or non-finite triangles) so the player walks solidly against the central monolith and cannot fall into
    /// the plinth hole.
    pub fn collision_brushes(&self, source: u32) -> Vec<Brush> {
        if !self.world_affine.is_finite()
            || self.mesh.vertices.is_empty()
            || self.mesh.indices.len() < 3
        {
            return Vec::new();
        }
        let mut brushes = Vec::with_capacity(self.mesh.indices.len() / 3);
        let world_pts: Vec<Option<[f64; 3]>> = self
            .mesh
            .vertices
            .iter()
            .map(|v| {
                if !v.position.iter().all(|c| c.is_finite()) {
                    return None;
                }
                let wp = self.world_affine.point([
                    f64::from(v.position[0]),
                    f64::from(v.position[1]),
                    f64::from(v.position[2]),
                ]);
                wp.iter().all(|c| c.is_finite()).then_some(wp)
            })
            .collect();
        for tri in self.mesh.indices.chunks_exact(3) {
            let (Some(Some(a)), Some(Some(b)), Some(Some(c))) = (
                world_pts.get(tri[0] as usize).copied(),
                world_pts.get(tri[1] as usize).copied(),
                world_pts.get(tri[2] as usize).copied(),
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

/// Maximum buffered choreography events kept by [`PillarChoreography`] (`UNVERIFIED` host cap).
pub const MAX_PILLAR_EVENTS: usize = 64;
/// Maximum single-step delta time (seconds) accepted by [`PillarChoreography::step`] (`UNVERIFIED` guard).
pub const MAX_PILLAR_STEP_DT_SEC: f32 = 60.0;
/// Maximum cumulative choreography elapsed time (seconds) to avoid float saturation (`UNVERIFIED` guard).
const MAX_PILLAR_ELAPSED_SEC: f32 = 1.0e9;

/// Monotonic lifecycle stage for the Sanctuary central pillar host choreography state machine
/// (`UNVERIFIED` clean-room host stand-in; zero verbatim game prose).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PillarStage {
    Landed = 0,
    PoweringUp = 1,
    Takeoff = 2,
    Airborne = 3,
}

impl PillarStage {
    /// Strict monotonic stage rank (`0..=3`).
    pub const fn rank(self) -> u8 {
        self as u8
    }
}

/// Bounded event emitted by [`PillarChoreography`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillarEvent {
    StageEntered(PillarStage),
    StageRejected {
        from: PillarStage,
        requested: PillarStage,
    },
    ReloadApplied {
        epoch: u64,
        stage: PillarStage,
    },
}

/// Clean-room choreography state controller for the Sanctuary central pillar (`UNVERIFIED` host stand-in).
///
/// Guarantees:
/// - **Monotonic stage transitions**: only strictly forward advances (`next.rank() > current.rank()`) succeed.
/// - **Reload idempotency**: repeating [`Self::apply_reload_epoch`] with the same epoch is a no-op.
/// - **NaN/Inf timer guards**: non-finite or negative `dt_sec` sanitize to `0.0` and clamp to
///   [`MAX_PILLAR_STEP_DT_SEC`].
/// - **Bounded event queue**: never retains more than [`MAX_PILLAR_EVENTS`] entries (drops oldest).
#[derive(Debug, Clone)]
pub struct PillarChoreography {
    stage: PillarStage,
    stage_elapsed_sec: f32,
    total_elapsed_sec: f32,
    last_reload_epoch: Option<u64>,
    reload_count: u64,
    events: VecDeque<PillarEvent>,
    dropped_events: u64,
}

impl Default for PillarChoreography {
    fn default() -> Self {
        Self::new()
    }
}

impl PillarChoreography {
    /// Creates a new choreography controller starting in [`PillarStage::Landed`].
    pub fn new() -> Self {
        Self {
            stage: PillarStage::Landed,
            stage_elapsed_sec: 0.0,
            total_elapsed_sec: 0.0,
            last_reload_epoch: None,
            reload_count: 0,
            events: VecDeque::new(),
            dropped_events: 0,
        }
    }

    pub const fn stage(&self) -> PillarStage {
        self.stage
    }

    pub const fn stage_elapsed_sec(&self) -> f32 {
        self.stage_elapsed_sec
    }

    pub const fn total_elapsed_sec(&self) -> f32 {
        self.total_elapsed_sec
    }

    pub const fn reload_count(&self) -> u64 {
        self.reload_count
    }

    pub const fn last_reload_epoch(&self) -> Option<u64> {
        self.last_reload_epoch
    }

    pub fn pending_events(&self) -> usize {
        self.events.len()
    }

    pub const fn dropped_events(&self) -> u64 {
        self.dropped_events
    }

    /// Attempts a strictly monotonic stage transition (`next.rank() > self.stage.rank()`).
    /// Returns `true` when entered; backward or duplicate transitions return `false` without
    /// mutating stage or timers.
    pub fn try_advance(&mut self, next: PillarStage) -> bool {
        if next.rank() <= self.stage.rank() {
            self.push_event(PillarEvent::StageRejected {
                from: self.stage,
                requested: next,
            });
            return false;
        }
        self.stage = next;
        self.stage_elapsed_sec = 0.0;
        self.push_event(PillarEvent::StageEntered(next));
        true
    }

    /// Advances choreography timers by `dt_sec`, sanitizing NaN/Inf/negative deltas to `0.0`
    /// and clamping to [`MAX_PILLAR_STEP_DT_SEC`].
    pub fn step(&mut self, dt_sec: f32) {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(MAX_PILLAR_STEP_DT_SEC)
        } else {
            0.0
        };
        if !self.stage_elapsed_sec.is_finite() || self.stage_elapsed_sec < 0.0 {
            self.stage_elapsed_sec = 0.0;
        }
        if !self.total_elapsed_sec.is_finite() || self.total_elapsed_sec < 0.0 {
            self.total_elapsed_sec = 0.0;
        }
        self.stage_elapsed_sec = (self.stage_elapsed_sec + dt).clamp(0.0, MAX_PILLAR_ELAPSED_SEC);
        self.total_elapsed_sec = (self.total_elapsed_sec + dt).clamp(0.0, MAX_PILLAR_ELAPSED_SEC);
    }

    /// Applies an idempotent reload barrier keyed by `epoch`. Calling again with the same `epoch`
    /// returns `false` and leaves stage, timers, counters, and events untouched.
    pub fn apply_reload_epoch(&mut self, epoch: u64) -> bool {
        if self.last_reload_epoch == Some(epoch) {
            return false;
        }
        self.last_reload_epoch = Some(epoch);
        self.reload_count = self.reload_count.saturating_add(1);
        self.push_event(PillarEvent::ReloadApplied {
            epoch,
            stage: self.stage,
        });
        true
    }

    /// Drains all buffered events in FIFO order.
    pub fn drain_events(&mut self) -> Vec<PillarEvent> {
        self.events.drain(..).collect()
    }

    /// Explicitly resets choreography state back to [`PillarStage::Landed`].
    pub fn reset(&mut self) {
        self.stage = PillarStage::Landed;
        self.stage_elapsed_sec = 0.0;
        self.total_elapsed_sec = 0.0;
        self.last_reload_epoch = None;
        self.reload_count = 0;
        self.events.clear();
        self.dropped_events = 0;
    }

    fn push_event(&mut self, event: PillarEvent) {
        if self.events.len() >= MAX_PILLAR_EVENTS {
            self.events.pop_front();
            self.dropped_events = self.dropped_events.saturating_add(1);
        }
        self.events.push_back(event);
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
    let top_end = top_section
        .triangle_count
        .checked_mul(3)
        .and_then(|count| top_section.first_index.checked_add(count))
        .ok_or_else(|| PillarError::UnexpectedShape("Top section index range overflow".into()))?;
    let top_indices = native_mesh
        .mesh
        .indices
        .get(top_section.first_index..top_end)
        .ok_or_else(|| {
            PillarError::UnexpectedShape("Top section index range out of bounds".into())
        })?;
    let top_pts: Vec<[f32; 3]> = top_indices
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
        if !dist.is_finite() {
            return Err(PillarError::Transform(
                "Open frame 0 joint delta is non-finite".into(),
            ));
        }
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

// ------------------------------------------------------------------------------------------------ Sanctuary_Px cloth banners, Moxxi slot machines & pylons

/// Level actor path prefix in cooked UE3 map packages.
const PROP_LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";
/// Sublevel package holding Sanctuary's PhysX cloth banners, streamers, and tarps.
pub const CLOTH_LEVEL: &str = "Sanctuary_Px";
/// Synthetic texture-key prefix served from [`SanctuarySkeletalProps::textures`].
pub const SKELETAL_PROP_TEXTURE_PREFIX: &str = "__sanctuary_props__/";

/// `SkeletalMesh` path for Moxxi's bar slot machines (`Sanctuary_Dynamic`).
pub const SLOT_MACHINE_MESH_PATH: &str = "Prop_Machines.Meshes.Skel_SlotMachine";
/// `InteractiveObjectDefinition` path for Moxxi's bar slot machines (`Sanctuary_Dynamic`).
pub const SLOT_MACHINE_IO_DEF_PATH: &str = "gd_slotmachine.SlotMachine";
/// `SkeletalMesh` path for Sanctuary shield pylon fuel cells (`Sanctuary_Dynamic`).
pub const PYLON_FUEL_CELL_MESH_PATH: &str = "Prop_SancBuildings_02.Meshes.Skel_SanctuaryPylon_FuelCell";
/// `SkeletalMesh` path for Sanctuary's shield generator (`Sanctuary_Dynamic`).
pub const SHIELD_GENERATOR_MESH_PATH: &str = "Prop_SancBuildings_02.Meshes.Skel_SanctuaryShieldGenerator";
/// `SkeletalMesh` path for Crazy Earl's Black Market padlocked steel door (`Sanctuary_Dynamic`).
pub const BLACK_MARKET_DOOR_MESH_PATH: &str = "prop_doors.Meshes.Skel_DoorSlider";
/// `InteractiveObjectDefinition` path suffix for Crazy Earl's Black Market door (`Sanctuary_Dynamic`).
pub const BLACK_MARKET_DOOR_IO_DEF_NAME: &str = "InteractiveObj_CrazyEarl_BlackMarket";
/// `SkeletalMeshComponent` path suffix for Crazy Earl's Black Market door (`Sanctuary_Dynamic`).
pub const BLACK_MARKET_DOOR_COMPONENT_NAME: &str = "SkeletalMeshComponent_195";
/// Placed `WillowPopulationOpportunityPoint` actor path for Crazy Earl's Black Market door (`Sanctuary_Dynamic`).
pub const BLACK_MARKET_DOOR_ACTOR_PATH: &str =
    "TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_8";
/// Observed `SkeletalMeshComponent_195` relative translation on `InteractiveObj_CrazyEarl_BlackMarket`.
const BLACK_MARKET_DOOR_DEFAULT_TRANSLATION: [f32; 3] = [-85.5, 0.0, 0.0];

/// `Sanctuary_Px` cloth banner & streamer `SkeletalMesh` object paths.
pub const CLOTH_BANNER_MESHES: &[&str] = &[
    "Prop_Flags_Px.Meshes.ResistanceBanner02_Cloth",
    "Prop_Flags_Px.Meshes.ResistanceBanner_03_Cloth",
    "Prop_Flags_Px.Meshes.RaceStreamersNoPoles_Cloth",
    "Prop_Flags_Px.Meshes.NewStreamers_03",
];

/// `Sanctuary_Px` cloth tarp `SkeletalMesh` object paths.
pub const CLOTH_TARP_MESHES: &[&str] = &[
    "Prop_Tarps_Px.Meshes.BanditHouse_Cloth",
    "Prop_Tarps_Px.Meshes.BanditHouseExt_BrownCloth",
    "Prop_Tarps_Px.Meshes.FlatTarp_Cloth",
    "Prop_Tarps_Px.Meshes.FlatTarp_Cloth_Loose",
];

/// Maximum texture dimension (px) when decoding skeletal prop diffuse textures (`UNVERIFIED`).
const SKELETAL_PROP_TEXTURE_MAX_DIM: u32 = 512;
/// Subtle clean-room cyan emissive accent on Sanctuary power-core / pylon glow slots (`UNVERIFIED`).
const PYLON_GLOW_EMISSIVE: [f32; 3] = [0.20, 0.72, 1.05];

/// Category of static-posed Sanctuary skeletal prop managed by [`SanctuarySkeletalProps`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SanctuarySkeletalPropKind {
    /// Crimson Raider banners and race streamers from `Sanctuary_Px.upk` (two-sided, masked/opaque, non-solid).
    ClothBanner,
    /// Overhead / exterior cloth tarps from `Sanctuary_Px.upk` (two-sided, non-solid).
    ClothTarp,
    /// Moxxi's bar slot machines (`Prop_Machines.Meshes.Skel_SlotMachine` in `Sanctuary_Dynamic`, solid).
    SlotMachine,
    /// Sanctuary shield pylon fuel cells (`Skel_SanctuaryPylon_FuelCell` in `Sanctuary_Dynamic`, solid).
    PylonFuelCell,
    /// Sanctuary shield generator (`Skel_SanctuaryShieldGenerator` in `Sanctuary_Dynamic`, solid).
    ShieldGenerator,
    /// Crazy Earl's Black Market padlocked steel door (`prop_doors.Meshes.Skel_DoorSlider` in
    /// `Sanctuary_Dynamic`, solid).
    BlackMarketDoor,
}

impl SanctuarySkeletalPropKind {
    /// True when the prop should emit solid movement collision brushes (cloth banners and tarps are non-solid).
    pub const fn is_solid(self) -> bool {
        matches!(
            self,
            SanctuarySkeletalPropKind::SlotMachine
                | SanctuarySkeletalPropKind::PylonFuelCell
                | SanctuarySkeletalPropKind::ShieldGenerator
                | SanctuarySkeletalPropKind::BlackMarketDoor
        )
    }

    /// True when the prop is a PhysX cloth banner, streamer, or tarp from `Sanctuary_Px`.
    pub const fn is_cloth(self) -> bool {
        matches!(
            self,
            SanctuarySkeletalPropKind::ClothBanner | SanctuarySkeletalPropKind::ClothTarp
        )
    }

    /// Host-tuned interaction radius (uu) for interactable Sanctuary skeletal props
    /// (`UNVERIFIED` stand-in; `None` for non-interactive cloth props).
    pub const fn interact_radius_uu(self) -> Option<f64> {
        match self {
            SanctuarySkeletalPropKind::SlotMachine => Some(240.0),
            SanctuarySkeletalPropKind::PylonFuelCell => Some(220.0),
            SanctuarySkeletalPropKind::ShieldGenerator => Some(260.0),
            SanctuarySkeletalPropKind::BlackMarketDoor => Some(240.0),
            SanctuarySkeletalPropKind::ClothBanner | SanctuarySkeletalPropKind::ClothTarp => None,
        }
    }

    /// Neutral display label for interactable Sanctuary skeletal props (`UNVERIFIED`).
    pub const fn interact_label(self) -> Option<&'static str> {
        match self {
            SanctuarySkeletalPropKind::SlotMachine => Some("Slot Machine"),
            SanctuarySkeletalPropKind::PylonFuelCell => Some("Shield Pylon Fuel Cell"),
            SanctuarySkeletalPropKind::ShieldGenerator => Some("Sanctuary Shield Generator"),
            SanctuarySkeletalPropKind::BlackMarketDoor => Some("Black Market Door"),
            SanctuarySkeletalPropKind::ClothBanner | SanctuarySkeletalPropKind::ClothTarp => None,
        }
    }
}

/// Resolved material appearance for one skeletal prop material path (`UNVERIFIED` host approximation).
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletalPropMaterialSpec {
    pub material_path: String,
    pub texture_key: Option<String>,
    pub normal_texture_key: Option<String>,
    pub emissive_texture_key: Option<String>,
    pub blend: Blend,
    pub two_sided: bool,
    pub diffuse_tint: [f32; 3],
    pub emissive_color: [f32; 3],
}

fn sanitize_non_neg_rgb(rgb: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    [
        if rgb[0].is_finite() && rgb[0] >= 0.0 {
            rgb[0]
        } else {
            fallback[0]
        },
        if rgb[1].is_finite() && rgb[1] >= 0.0 {
            rgb[1]
        } else {
            fallback[1]
        },
        if rgb[2].is_finite() && rgb[2] >= 0.0 {
            rgb[2]
        } else {
            fallback[2]
        },
    ]
}

impl SkeletalPropMaterialSpec {
    fn to_material_slot(&self) -> MaterialSlot {
        let diffuse_tint = sanitize_non_neg_rgb(self.diffuse_tint, [1.0, 1.0, 1.0]);
        let emissive_color = sanitize_non_neg_rgb(self.emissive_color, [0.0, 0.0, 0.0]);
        let diffuse = match self.texture_key.as_deref() {
            Some(key) if !key.is_empty() => vec![DiffuseCandidate {
                path: key.to_string(),
                priority: 100,
                stub: false,
            }],
            _ => Vec::new(),
        };
        let normal_candidates = match self.normal_texture_key.as_deref() {
            Some(key) if !key.is_empty() => vec![DiffuseCandidate {
                path: key.to_string(),
                priority: 100,
                stub: false,
            }],
            _ => Vec::new(),
        };
        let emissive_candidates = match self.emissive_texture_key.as_deref() {
            Some(key) if !key.is_empty() => vec![DiffuseCandidate {
                path: key.to_string(),
                priority: 100,
                stub: false,
            }],
            _ => Vec::new(),
        };
        let constant = diffuse.is_empty().then_some(diffuse_tint);
        MaterialSlot {
            path: self.material_path.clone(),
            diffuse,
            constant,
            blend: self.blend,
            unlit: false,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates,
            emissive_candidates,
            specular_candidates: Vec::new(),
            diffuse_tint,
            emissive_color,
            specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
            specular_power: crate::material::DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0; 4],
            extra: None,
        }
    }
}

/// Decoded static-posed LOD 0 skeletal mesh entry owned by [`SanctuarySkeletalProps`].
#[derive(Debug, Clone)]
pub struct DecodedSkeletalPropMesh {
    pub mesh_path: String,
    pub mesh: MeshData,
    pub section_slots: Vec<usize>,
    pub default_materials: Vec<String>,
    pub local_positions: Vec<[f32; 3]>,
}

/// One placed static-posed Sanctuary skeletal prop instance (cloth banner/tarp, slot machine, pylon, or shield generator).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedSkeletalProp {
    pub level: String,
    pub actor_path: String,
    pub mesh_path: String,
    pub kind: SanctuarySkeletalPropKind,
    pub world_affine: Affine,
    pub world_aabb: Aabb,
    /// Per-slot material path overrides from the placed component or `InteractiveObjectDefinition`.
    pub material_overrides: Vec<Option<String>>,
}

impl PlacedSkeletalProp {
    /// Constructs a [`PlacedSkeletalProp`] (useful for synthetic tests outside this crate).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        level: impl Into<String>,
        actor_path: impl Into<String>,
        mesh_path: impl Into<String>,
        kind: SanctuarySkeletalPropKind,
        world_affine: Affine,
        world_aabb: Aabb,
        material_overrides: Vec<Option<String>>,
    ) -> Self {
        Self {
            level: level.into(),
            actor_path: actor_path.into(),
            mesh_path: mesh_path.into(),
            kind,
            world_affine,
            world_aabb,
            material_overrides,
        }
    }
}

/// Collection of static-posed Sanctuary skeletal props beyond the central monolith:
/// - `Sanctuary_Px.upk` Crimson Raider cloth banners, race streamers, and tarps
///   (`ResistanceBanner02_Cloth`, `ResistanceBanner_03_Cloth`, `RaceStreamersNoPoles_Cloth`,
///   `NewStreamers_03`, `BanditHouse_Cloth`, `BanditHouseExt_BrownCloth`, `FlatTarp_Cloth`,
///   `FlatTarp_Cloth_Loose`)
/// - Moxxi's bar slot machines (`Prop_Machines.Meshes.Skel_SlotMachine`)
/// - Sanctuary shield pylons & shield generator (`Skel_SanctuaryPylon_FuelCell`,
///   `Skel_SanctuaryShieldGenerator`)
///
/// **Status:** Static bind-pose evaluation, cloth material/tint approximations, and solid collision
/// filtering are clean-room host approximations (**UNVERIFIED** in the running game).
#[derive(Debug, Clone, Default)]
pub struct SanctuarySkeletalProps {
    meshes: DetMap<String, DecodedSkeletalPropMesh>,
    materials: DetMap<String, SkeletalPropMaterialSpec>,
    props: Vec<PlacedSkeletalProp>,
    pub textures: DetMap<String, TextureAsset>,
}

impl SanctuarySkeletalProps {
    /// Empty skeletal-prop collection with zero meshes, placements, or textures.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Constructs a synthetic [`SanctuarySkeletalProps`] collection for clean-room unit tests.
    pub fn from_synthetic(
        meshes: Vec<DecodedSkeletalPropMesh>,
        materials: Vec<SkeletalPropMaterialSpec>,
        mut props: Vec<PlacedSkeletalProp>,
        textures: DetMap<String, TextureAsset>,
    ) -> Self {
        let mut mesh_map = DetMap::new();
        for m in meshes {
            mesh_map.insert(m.mesh_path.to_ascii_lowercase(), m);
        }
        let mut mat_map = DetMap::new();
        for mat in materials {
            mat_map.insert(mat.material_path.to_ascii_lowercase(), mat);
        }
        props.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.actor_path.cmp(&b.actor_path))
        });
        Self {
            meshes: mesh_map,
            materials: mat_map,
            props,
            textures,
        }
    }

    /// Discovers and natively decodes `Sanctuary_Px` cloth banners/tarps, Moxxi's `Skel_SlotMachine`,
    /// `Skel_SanctuaryPylon_FuelCell`, and `Skel_SanctuaryShieldGenerator` from the loaded levels in `scene`.
    ///
    /// Gracefully returns an empty collection on non-Sanctuary or synthetic scenes where none of these
    /// exports exist.
    pub fn load_from_scene(scene: &Scene, defs: &DefStore) -> Self {
        let tfc_root = scene.assets.tfc_root.as_path();
        let mut pkgs: Vec<(&str, &Package)> = Vec::with_capacity(scene.levels.len());
        for level in &scene.levels {
            pkgs.push((level.name.as_str(), defs.packages().get(level.package)));
        }

        let mut raw_placements: Vec<RawPropPlacement> = Vec::new();
        for &(level_name, pkg) in &pkgs {
            if level_name.eq_ignore_ascii_case(CLOTH_LEVEL) {
                scan_sanctuary_px_cloth_actors(pkg, level_name, &mut raw_placements);
            }
            scan_dynamic_skeletal_prop_actors(pkg, level_name, &mut raw_placements);
        }

        if raw_placements.is_empty() {
            return Self::empty();
        }

        let mut meshes: DetMap<String, DecodedSkeletalPropMesh> = DetMap::new();
        let mut materials: DetMap<String, SkeletalPropMaterialSpec> = DetMap::new();
        let mut textures: DetMap<String, TextureAsset> = DetMap::new();
        let mut tex_path_to_key: DetMap<String, String> = DetMap::new();
        let mut props = Vec::new();

        for raw in raw_placements {
            let mesh_key = raw.mesh_path.to_ascii_lowercase();
            if !meshes.contains_key(&mesh_key) {
                if let Some(decoded) = decode_skeletal_prop_mesh(&pkgs, &raw.mesh_path) {
                    meshes.insert(mesh_key.clone(), decoded);
                } else {
                    continue;
                }
            }
            let Some(decoded_mesh) = meshes.get(&mesh_key) else {
                continue;
            };
            let Some(world_aabb) = Aabb::from_transformed_points(&decoded_mesh.local_positions, &raw.world_affine)
            else {
                continue;
            };

            // Resolve default mesh materials and per-instance overrides.
            let slot_count = decoded_mesh
                .default_materials
                .len()
                .max(raw.material_overrides.len())
                .max(1);
            for slot_idx in 0..slot_count {
                let effective_mat = raw
                    .material_overrides
                    .get(slot_idx)
                    .and_then(|o| o.as_deref())
                    .or_else(|| decoded_mesh.default_materials.get(slot_idx).map(String::as_str));
                let Some(mat_path) = effective_mat.filter(|p| !p.is_empty()) else {
                    continue;
                };
                let mat_key = mat_path.to_ascii_lowercase();
                if !materials.contains_key(&mat_key) {
                    let spec = resolve_skeletal_prop_material(
                        &pkgs,
                        tfc_root,
                        mat_path,
                        raw.kind,
                        &mut tex_path_to_key,
                        &mut textures,
                    );
                    materials.insert(mat_key, spec);
                }
            }

            props.push(PlacedSkeletalProp {
                level: raw.level,
                actor_path: raw.actor_path,
                mesh_path: raw.mesh_path,
                kind: raw.kind,
                world_affine: raw.world_affine,
                world_aabb,
                material_overrides: raw.material_overrides,
            });
        }

        props.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.actor_path.cmp(&b.actor_path))
        });

        Self {
            meshes,
            materials,
            props,
            textures,
        }
    }

    pub fn len(&self) -> usize {
        self.props.len()
    }

    pub fn is_empty(&self) -> bool {
        self.props.is_empty()
    }

    pub fn props(&self) -> &[PlacedSkeletalProp] {
        &self.props
    }

    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    pub fn textures(&self) -> &DetMap<String, TextureAsset> {
        &self.textures
    }

    pub fn count_by_kind(&self, kind: SanctuarySkeletalPropKind) -> usize {
        self.props.iter().filter(|p| p.kind == kind).count()
    }

    /// Returns `(actor_path, world_center_uu)` anchors for all placed Sanctuary slot machines so
    /// Wave 14C live-glue can bind visual reels directly to `SlotMachineState`.
    pub fn slot_machine_anchors(&self) -> Vec<(String, [f64; 3])> {
        self.props
            .iter()
            .filter(|p| {
                p.kind == SanctuarySkeletalPropKind::SlotMachine
                    && p.world_aabb.min.iter().all(|c| c.is_finite())
                    && p.world_aabb.max.iter().all(|c| c.is_finite())
                    && (0..3).all(|k| p.world_aabb.min[k] <= p.world_aabb.max[k])
            })
            .map(|p| {
                let c = [
                    0.5 * (f64::from(p.world_aabb.min[0]) + f64::from(p.world_aabb.max[0])),
                    0.5 * (f64::from(p.world_aabb.min[1]) + f64::from(p.world_aabb.max[1])),
                    0.5 * (f64::from(p.world_aabb.min[2]) + f64::from(p.world_aabb.max[2])),
                ];
                (p.actor_path.clone(), c)
            })
            .collect()
    }

    /// Concise startup log summary of discovered Sanctuary cloth banners, tarps, slot machines,
    /// pylons, shield generator, and Crazy Earl's Black Market door.
    pub fn summary(&self) -> String {
        format!(
            "sanctuary skeletal props: {} placed ({} cloth banners, {} cloth tarps, {} slot machines, {} pylons, {} shield gen, {} black market door; {} meshes, {} textures)",
            self.props.len(),
            self.count_by_kind(SanctuarySkeletalPropKind::ClothBanner),
            self.count_by_kind(SanctuarySkeletalPropKind::ClothTarp),
            self.count_by_kind(SanctuarySkeletalPropKind::SlotMachine),
            self.count_by_kind(SanctuarySkeletalPropKind::PylonFuelCell),
            self.count_by_kind(SanctuarySkeletalPropKind::ShieldGenerator),
            self.count_by_kind(SanctuarySkeletalPropKind::BlackMarketDoor),
            self.meshes.len(),
            self.textures.len(),
        )
    }

    /// Appends every decoded static-posed skeletal prop mesh, material slot, and placed instance batch onto
    /// `plan` without disturbing existing batch or dynamic-placement indices.
    ///
    /// Graceful no-op when `self` is empty or a placement's mesh is absent.
    pub fn append_to_draw_plan(&self, plan: &mut DrawPlan) {
        if self.props.is_empty() || self.meshes.is_empty() {
            return;
        }

        let mut mesh_ids: DetMap<String, u32> = DetMap::new();
        let mut mat_slot_ids: DetMap<String, (Option<u32>, Blend, bool)> = DetMap::new();

        for prop in &self.props {
            if !prop.world_affine.is_finite()
                || !prop.world_aabb.min.iter().all(|c| c.is_finite())
                || !prop.world_aabb.max.iter().all(|c| c.is_finite())
                || (0..3).any(|k| prop.world_aabb.min[k] > prop.world_aabb.max[k])
            {
                continue;
            }
            let mesh_key = prop.mesh_path.to_ascii_lowercase();
            let Some(decoded) = self.meshes.get(&mesh_key) else {
                continue;
            };
            if decoded.mesh.vertices.is_empty()
                || decoded.mesh.indices.is_empty()
                || decoded.mesh.sections.is_empty()
            {
                continue;
            }
            // Idempotent reload guard: skip props already represented in plan.batches.
            let prop_bounds = Some((prop.world_aabb.min, prop.world_aabb.max));
            let already_appended = plan.batches.iter().any(|b| {
                b.bounds == prop_bounds
                    && plan
                        .meshes
                        .get(b.key.mesh as usize)
                        .is_some_and(|m| m.path == decoded.mesh.path)
            });
            if already_appended {
                continue;
            }
            let mesh_id = match mesh_ids.get(&mesh_key) {
                Some(&id) => id,
                None => {
                    if let Some(existing_idx) = plan.meshes.iter().position(|m| m.path == decoded.mesh.path)
                        && let Ok(id) = u32::try_from(existing_idx)
                    {
                        mesh_ids.insert(mesh_key.clone(), id);
                        id
                    } else {
                        let Ok(id) = u32::try_from(plan.meshes.len()) else {
                            continue;
                        };
                        plan.meshes.push(decoded.mesh.clone());
                        mesh_ids.insert(mesh_key.clone(), id);
                        id
                    }
                }
            };

            let mirrored = prop.world_affine.mirrors();
            let instance = Instance::new(&prop.world_affine);
            let mut added_sections = 0usize;

            for (sec_idx, section) in decoded.mesh.sections.iter().enumerate() {
                if section.index_count == 0 {
                    continue;
                }
                let Ok(sec_u32) = u32::try_from(sec_idx) else {
                    continue;
                };
                let slot_idx = decoded.section_slots.get(sec_idx).copied().unwrap_or(sec_idx);
                let mat_path = prop
                    .material_overrides
                    .get(slot_idx)
                    .and_then(|o| o.as_deref())
                    .or_else(|| decoded.default_materials.get(slot_idx).map(String::as_str))
                    .unwrap_or("Prop_SancProps.Fallback");
                let mat_key = mat_path.to_ascii_lowercase();

                let (mat_id, blend, two_sided) = *mat_slot_ids.entry(mat_key.clone()).or_insert_with(|| {
                    let spec = self.materials.get(&mat_key).cloned().unwrap_or_else(|| {
                        SkeletalPropMaterialSpec {
                            material_path: mat_path.to_string(),
                            texture_key: None,
                            normal_texture_key: None,
                            emissive_texture_key: None,
                            blend: Blend::Opaque,
                            two_sided: prop.kind.is_cloth(),
                            diffuse_tint: [0.65, 0.65, 0.65],
                            emissive_color: [0.0, 0.0, 0.0],
                        }
                    });
                    let slot = spec.to_material_slot();
                    let id = u32::try_from(plan.slots.len()).ok();
                    plan.slots.push(slot);
                    (id, spec.blend, spec.two_sided || prop.kind.is_cloth())
                });

                plan.batches.push(Batch::new(
                    BatchKey {
                        mesh: mesh_id,
                        section: sec_u32,
                        material: mat_id,
                        lighting: None,
                        two_sided,
                        mirrored,
                    },
                    vec![instance],
                    Some((prop.world_aabb.min, prop.world_aabb.max)),
                ));
                let blend_idx = match blend {
                    Blend::Opaque => 0,
                    Blend::Masked => 1,
                    Blend::Translucent => 2,
                    Blend::Additive => 3,
                    Blend::Modulate => 4,
                };
                if blend_idx < plan.stats.by_blend.len() {
                    plan.stats.by_blend[blend_idx] =
                        plan.stats.by_blend[blend_idx].saturating_add(1);
                }
                added_sections = added_sections.saturating_add(1);
            }

            if added_sections > 0 {
                plan.stats.drawn = plan.stats.drawn.saturating_add(1);
                plan.stats.instances = plan.stats.instances.saturating_add(added_sections);
            }
        }
    }

    /// Builds world-space collision brushes for solid skeletal props (`SlotMachine`, `PylonFuelCell`,
    /// `ShieldGenerator`), skipping non-solid hanging cloth banners and tarps.
    pub fn collision_brushes(&self, source: u32) -> Vec<Brush> {
        let mut brushes = Vec::new();
        for prop in &self.props {
            if !prop.kind.is_solid() || !prop.world_affine.is_finite() {
                continue;
            }
            let Some(decoded) = self.meshes.get(&prop.mesh_path.to_ascii_lowercase()) else {
                continue;
            };
            if decoded.mesh.vertices.is_empty() || decoded.mesh.indices.len() < 3 {
                continue;
            }
            let world_pts: Vec<Option<[f64; 3]>> = decoded
                .mesh
                .vertices
                .iter()
                .map(|v| {
                    if !v.position.iter().all(|c| c.is_finite()) {
                        return None;
                    }
                    let wp = prop.world_affine.point([
                        f64::from(v.position[0]),
                        f64::from(v.position[1]),
                        f64::from(v.position[2]),
                    ]);
                    wp.iter().all(|c| c.is_finite()).then_some(wp)
                })
                .collect();
            for tri in decoded.mesh.indices.chunks_exact(3) {
                let (Some(Some(a)), Some(Some(b)), Some(Some(c))) = (
                    world_pts.get(tri[0] as usize).copied(),
                    world_pts.get(tri[1] as usize).copied(),
                    world_pts.get(tri[2] as usize).copied(),
                ) else {
                    continue;
                };
                if let Ok(brush) = Brush::from_triangle(a, b, c, source) {
                    brushes.push(brush);
                }
            }
        }
        brushes
    }
}

/// Convenience entry point appending static-posed Sanctuary cloth banners/tarps, Moxxi slot machines,
/// and Sanctuary shield pylons / shield generator onto `plan` (keeping [`SanctuaryPillar::append_to_draw_plan`]
/// 100% backwards-compatible).
pub fn append_sanctuary_skeletal_props_to_draw_plan(
    props: &SanctuarySkeletalProps,
    plan: &mut DrawPlan,
) {
    props.append_to_draw_plan(plan);
}

struct RawPropPlacement {
    level: String,
    actor_path: String,
    mesh_path: String,
    kind: SanctuarySkeletalPropKind,
    world_affine: Affine,
    material_overrides: Vec<Option<String>>,
}

fn skeletal_prop_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "Materials=ObjectProperty\n\
         TextureParameterValues=StructProperty:TextureParameterValue\n\
         VectorParameterValues=StructProperty:VectorParameterValue\n\
         ScalarParameterValues=StructProperty:ScalarParameterValue\n",
    );
    typer
}

fn classify_cloth_mesh(mesh_path: &str) -> Option<SanctuarySkeletalPropKind> {
    if CLOTH_BANNER_MESHES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(mesh_path))
    {
        return Some(SanctuarySkeletalPropKind::ClothBanner);
    }
    if CLOTH_TARP_MESHES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(mesh_path))
    {
        return Some(SanctuarySkeletalPropKind::ClothTarp);
    }
    let lower = mesh_path.to_ascii_lowercase();
    if lower.contains("_cloth") || lower.contains("banner") || lower.contains("streamer") {
        if lower.contains("tarp") || lower.contains("bandithouse") {
            Some(SanctuarySkeletalPropKind::ClothTarp)
        } else {
            Some(SanctuarySkeletalPropKind::ClothBanner)
        }
    } else {
        None
    }
}

fn classify_dynamic_skeletal_mesh(mesh_path: &str) -> Option<SanctuarySkeletalPropKind> {
    if mesh_path.eq_ignore_ascii_case(SLOT_MACHINE_MESH_PATH) {
        Some(SanctuarySkeletalPropKind::SlotMachine)
    } else if mesh_path.eq_ignore_ascii_case(PYLON_FUEL_CELL_MESH_PATH) {
        Some(SanctuarySkeletalPropKind::PylonFuelCell)
    } else if mesh_path.eq_ignore_ascii_case(SHIELD_GENERATOR_MESH_PATH) {
        Some(SanctuarySkeletalPropKind::ShieldGenerator)
    } else if mesh_path.eq_ignore_ascii_case(BLACK_MARKET_DOOR_MESH_PATH) {
        Some(SanctuarySkeletalPropKind::BlackMarketDoor)
    } else {
        None
    }
}

fn prop_entry_vec3(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))?.value else {
        return None;
    };
    let axis = |k: &str, idx: usize| -> Option<f32> {
        if let Some(f) = fields.iter().find(|f| f.name == k)
            && let PropValue::Float(v) = f.value
        {
            return Some(v);
        }
        if let Some(f) = fields.get(idx)
            && let PropValue::Float(v) = f.value
        {
            return Some(v);
        }
        None
    };
    let x = axis("X", 0)?;
    let y = axis("Y", 1)?;
    let z = axis("Z", 2)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn prop_entry_rotator(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))?.value else {
        return None;
    };
    let axis = |k: &str, idx: usize| -> Option<i32> {
        if let Some(f) = fields.iter().find(|f| f.name == k)
            && let PropValue::Int(v) = f.value
        {
            return Some(v);
        }
        if let Some(f) = fields.get(idx)
            && let PropValue::Int(v) = f.value
        {
            return Some(v);
        }
        None
    };
    Some(Rotator {
        pitch: axis("Pitch", 0)?,
        yaw: axis("Yaw", 1)?,
        roll: axis("Roll", 2)?,
    })
}

fn prop_entry_f32(entries: &[PropEntry], name: &str) -> Option<f32> {
    match entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))?.value {
        PropValue::Float(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn prop_entry_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))?.value {
        PropValue::Bool(v) => Some(v),
        _ => None,
    }
}

fn prop_entry_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))?.value {
        PropValue::Object(r) if r != 0 => Some(r),
        _ => None,
    }
}

fn prop_entry_materials(pkg: &Package, entries: &[PropEntry]) -> Vec<Option<String>> {
    let Some(PropValue::Array(items)) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("Materials"))
        .map(|e| &e.value)
    else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| match *item {
            PropValue::Object(r) if r != 0 => pkg.path_of(r).ok(),
            _ => None,
        })
        .collect()
}

fn read_component_entries(pkg: &Package, comp_idx: i32, typer: &SchemaTyper) -> Option<Vec<PropEntry>> {
    for prefix in [
        PropertyPrefix::Component.bytes(),
        PropertyPrefix::Template.bytes(),
        PropertyPrefix::Ordinary.bytes(),
    ] {
        if let Ok(walked) = props::read_tagged(pkg, comp_idx, prefix, typer)
            && !walked.entries.is_empty()
        {
            return Some(walked.entries);
        }
    }
    None
}

fn placement_from_actor_entries(entries: &[PropEntry]) -> Option<Placement> {
    let location = prop_entry_vec3(entries, "Location")?;
    let rotation = prop_entry_rotator(entries, "Rotation").unwrap_or_default();
    let draw_scale = prop_entry_f32(entries, "DrawScale").unwrap_or(1.0);
    let draw_scale3d = prop_entry_vec3(entries, "DrawScale3D").unwrap_or([1.0, 1.0, 1.0]);
    Some(Placement::new(location, rotation, draw_scale, draw_scale3d))
}

fn placement_from_component_entries(entries: &[PropEntry]) -> Placement {
    let translation = prop_entry_vec3(entries, "Translation").unwrap_or([0.0; 3]);
    let rotation = prop_entry_rotator(entries, "Rotation").unwrap_or_default();
    let scale = prop_entry_f32(entries, "Scale").unwrap_or(1.0);
    let scale3d = prop_entry_vec3(entries, "Scale3D").unwrap_or([1.0, 1.0, 1.0]);
    Placement::new(translation, rotation, scale, scale3d)
}

/// Scans `Sanctuary_Px.upk` for placed `Engine.SkeletalMeshActor` cloth banners, streamers, and tarps.
fn scan_sanctuary_px_cloth_actors(pkg: &Package, level_name: &str, out: &mut Vec<RawPropPlacement>) {
    let typer = skeletal_prop_typer();
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);

    // Map each actor export index to its child SkeletalMeshComponent export index.
    let mut comp_by_actor: DetMap<i32, i32> = DetMap::new();
    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.outer <= 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if cls.ends_with("SkeletalMeshComponent") {
            comp_by_actor.entry(entry.outer).or_insert(idx);
        }
    }

    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if !cls.ends_with("SkeletalMeshActor") {
            continue;
        }
        let Ok(actor_path) = pkg.path_of(idx) else {
            continue;
        };
        if !actor_path.starts_with(PROP_LEVEL_PREFIX) {
            continue;
        }
        let Ok(actor_tagged) = props::read_tagged(pkg, idx, PropertyPrefix::PlacedActor.bytes(), &typer) else {
            continue;
        };
        if prop_entry_bool(&actor_tagged.entries, "bHidden").unwrap_or(false) {
            continue;
        }
        let Some(actor_place) = placement_from_actor_entries(&actor_tagged.entries) else {
            continue;
        };
        let Some(comp_idx) = prop_entry_object(&actor_tagged.entries, "SkeletalMeshComponent")
            .filter(|&r| r > 0)
            .or_else(|| comp_by_actor.get(&idx).copied())
        else {
            continue;
        };
        let Some(comp_entries) = read_component_entries(pkg, comp_idx, &typer) else {
            continue;
        };
        if prop_entry_bool(&comp_entries, "HiddenGame").unwrap_or(false) {
            continue;
        }
        let Some(mesh_ref) = prop_entry_object(&comp_entries, "SkeletalMesh") else {
            continue;
        };
        let Ok(mesh_path) = pkg.path_of(mesh_ref) else {
            continue;
        };
        let Some(kind) = classify_cloth_mesh(&mesh_path) else {
            continue;
        };
        let comp_place = placement_from_component_entries(&comp_entries);
        let Some(world_affine) = component_to_world(&comp_place, &actor_place) else {
            continue;
        };
        let material_overrides = prop_entry_materials(pkg, &comp_entries);
        out.push(RawPropPlacement {
            level: level_name.to_string(),
            actor_path,
            mesh_path,
            kind,
            world_affine,
            material_overrides,
        });
    }
}

struct IoSkeletalSpec {
    mesh_path: String,
    kind: SanctuarySkeletalPropKind,
    comp_place: Placement,
    material_overrides: Vec<Option<String>>,
}

/// Scans `Sanctuary_Dynamic` (or any loaded sublevel) for Moxxi's `Pop_SlotMachine` opportunity
/// points, Crazy Earl's `CrazyEarl_BlackMarket` door (`WillowPopulationOpportunityPoint_8` /
/// `InteractiveObj_CrazyEarl_BlackMarket.SkeletalMeshComponent_195` -> `prop_doors.Meshes.Skel_DoorSlider`),
/// and `WillowInteractiveObject` actors backed by `Skel_SanctuaryPylon_FuelCell` or
/// `Skel_SanctuaryShieldGenerator`.
fn scan_dynamic_skeletal_prop_actors(pkg: &Package, level_name: &str, out: &mut Vec<RawPropPlacement>) {
    let typer = skeletal_prop_typer();
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);

    // 1. Index child SkeletalMeshComponents owned by InteractiveObjectDefinition exports in this package.
    let mut io_specs_by_def_idx: DetMap<i32, IoSkeletalSpec> = DetMap::new();
    let mut slot_machine_spec: Option<IoSkeletalSpec> = None;
    let mut black_market_door_spec: Option<IoSkeletalSpec> = None;

    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.outer <= 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if !cls.ends_with("SkeletalMeshComponent") {
            continue;
        }
        let Some(comp_entries) = read_component_entries(pkg, idx, &typer) else {
            continue;
        };
        let comp_path = pkg.path_of(idx).ok().unwrap_or_default();
        let outer_path = pkg.path_of(entry.outer).ok().unwrap_or_default();
        let is_earls_comp = outer_path
            .to_ascii_lowercase()
            .contains(&BLACK_MARKET_DOOR_IO_DEF_NAME.to_ascii_lowercase())
            || (outer_path.to_ascii_lowercase().contains("crazyearl")
                && comp_path
                    .to_ascii_lowercase()
                    .ends_with(&BLACK_MARKET_DOOR_COMPONENT_NAME.to_ascii_lowercase()));

        let mesh_path = match prop_entry_object(&comp_entries, "SkeletalMesh") {
            Some(mesh_ref) => match pkg.path_of(mesh_ref) {
                Ok(p) => p,
                Err(_) => continue,
            },
            None if is_earls_comp => BLACK_MARKET_DOOR_MESH_PATH.to_string(),
            None => continue,
        };
        let Some(kind) = classify_dynamic_skeletal_mesh(&mesh_path) else {
            continue;
        };
        let comp_place = placement_from_component_entries(&comp_entries);
        let material_overrides = prop_entry_materials(pkg, &comp_entries);
        let spec = IoSkeletalSpec {
            mesh_path,
            kind,
            comp_place,
            material_overrides,
        };
        if kind == SanctuarySkeletalPropKind::SlotMachine {
            if slot_machine_spec.is_none()
                || outer_path.eq_ignore_ascii_case(SLOT_MACHINE_IO_DEF_PATH)
            {
                slot_machine_spec = Some(IoSkeletalSpec {
                    mesh_path: spec.mesh_path.clone(),
                    kind: spec.kind,
                    comp_place: spec.comp_place,
                    material_overrides: spec.material_overrides.clone(),
                });
            }
        } else if kind == SanctuarySkeletalPropKind::BlackMarketDoor
            && (black_market_door_spec.is_none() || is_earls_comp)
        {
            black_market_door_spec = Some(IoSkeletalSpec {
                mesh_path: spec.mesh_path.clone(),
                kind: spec.kind,
                comp_place: spec.comp_place,
                material_overrides: spec.material_overrides.clone(),
            });
        }
        // Prefer glowing/powered pylon material override when an IO definition has both off & on components.
        let replace = match io_specs_by_def_idx.get(&entry.outer) {
            None => true,
            Some(_) => spec.material_overrides.iter().any(|m| {
                m.as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains("glow") || p.to_ascii_lowercase().contains("shieldgenerator"))
            }),
        };
        if replace {
            io_specs_by_def_idx.insert(entry.outer, spec);
        }
    }

    let has_door_mesh = level_name.eq_ignore_ascii_case(PILLAR_LEVEL)
        && pkg
            .find_export(BLACK_MARKET_DOOR_MESH_PATH)
            .ok()
            .flatten()
            .is_some();
    if io_specs_by_def_idx.is_empty()
        && slot_machine_spec.is_none()
        && black_market_door_spec.is_none()
        && !has_door_mesh
    {
        return;
    }

    // 2. Scan placed WillowInteractiveObject and WillowPopulationOpportunityPoint actors.
    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        let is_io = cls.ends_with("WillowInteractiveObject");
        let is_pop = cls.ends_with("PopulationOpportunityPoint");
        if !is_io && !is_pop {
            continue;
        }
        let Ok(actor_path) = pkg.path_of(idx) else {
            continue;
        };
        if !actor_path.starts_with(PROP_LEVEL_PREFIX) {
            continue;
        }
        let Ok(actor_tagged) = props::read_tagged(pkg, idx, PropertyPrefix::PlacedActor.bytes(), &typer) else {
            continue;
        };
        let Some(actor_place) = placement_from_actor_entries(&actor_tagged.entries) else {
            continue;
        };

        if is_io {
            if prop_entry_bool(&actor_tagged.entries, "bHidden").unwrap_or(false) {
                continue;
            }
            let Some(def_ref) = prop_entry_object(&actor_tagged.entries, "InteractiveObjectDefinition") else {
                continue;
            };
            let Some(spec) = io_specs_by_def_idx.get(&def_ref) else {
                continue;
            };
            let Some(world_affine) = component_to_world(&spec.comp_place, &actor_place) else {
                continue;
            };
            out.push(RawPropPlacement {
                level: level_name.to_string(),
                actor_path,
                mesh_path: spec.mesh_path.clone(),
                kind: spec.kind,
                world_affine,
                material_overrides: spec.material_overrides.clone(),
            });
        } else if is_pop {
            let pop_path_lower = prop_entry_object(&actor_tagged.entries, "PopulationDef")
                .and_then(|r| pkg.path_of(r).ok())
                .map(|p| p.to_ascii_lowercase());

            if pop_path_lower
                .as_deref()
                .is_some_and(|p| p.contains("pop_slotmachine"))
            {
                if prop_entry_bool(&actor_tagged.entries, "bHidden").unwrap_or(false) {
                    continue;
                }
                let comp_place = slot_machine_spec
                    .as_ref()
                    .map(|s| s.comp_place)
                    .unwrap_or_else(|| Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]));
                let material_overrides = slot_machine_spec
                    .as_ref()
                    .map(|s| s.material_overrides.clone())
                    .unwrap_or_default();
                let Some(world_affine) = component_to_world(&comp_place, &actor_place) else {
                    continue;
                };
                out.push(RawPropPlacement {
                    level: level_name.to_string(),
                    actor_path,
                    mesh_path: SLOT_MACHINE_MESH_PATH.to_string(),
                    kind: SanctuarySkeletalPropKind::SlotMachine,
                    world_affine,
                    material_overrides,
                });
            } else if pop_path_lower
                .as_deref()
                .is_some_and(|p| p.contains("crazyearl") || p.contains("blackmarket"))
                || (level_name.eq_ignore_ascii_case(PILLAR_LEVEL)
                    && actor_path.eq_ignore_ascii_case(BLACK_MARKET_DOOR_ACTOR_PATH)
                    && (black_market_door_spec.is_some() || has_door_mesh))
            {
                let comp_place = black_market_door_spec
                    .as_ref()
                    .map(|s| s.comp_place)
                    .unwrap_or_else(|| {
                        Placement::new(
                            BLACK_MARKET_DOOR_DEFAULT_TRANSLATION,
                            Rotator::default(),
                            1.0,
                            [1.0, 1.0, 1.0],
                        )
                    });
                let material_overrides = black_market_door_spec
                    .as_ref()
                    .map(|s| s.material_overrides.clone())
                    .unwrap_or_default();
                let Some(world_affine) = component_to_world(&comp_place, &actor_place) else {
                    continue;
                };
                out.push(RawPropPlacement {
                    level: level_name.to_string(),
                    actor_path,
                    mesh_path: BLACK_MARKET_DOOR_MESH_PATH.to_string(),
                    kind: SanctuarySkeletalPropKind::BlackMarketDoor,
                    world_affine,
                    material_overrides,
                });
            }
        }
    }
}

fn decode_skeletal_prop_mesh(
    pkgs: &[(&str, &Package)],
    mesh_path: &str,
) -> Option<DecodedSkeletalPropMesh> {
    let (level_name, pkg, exp) = pkgs.iter().find_map(|&(lname, pkg)| {
        pkg.find_export(mesh_path)
            .ok()
            .flatten()
            .map(|e| (lname, pkg, e))
    })?;
    let native_mesh = skeletal_lods::lod0_to_skeletal_mesh(pkg, exp).ok()?;
    let (mesh, local_positions, section_slots) =
        build_posed_mesh(&format!("{level_name}:{mesh_path}"), &native_mesh, None, None).ok()?;
    Some(DecodedSkeletalPropMesh {
        mesh_path: mesh_path.to_string(),
        mesh,
        section_slots,
        default_materials: native_mesh.material_paths,
        local_positions,
    })
}

fn find_prop_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn parse_prop_linear_rgb(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str| match find_prop_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() && *v >= 0.0 => Some(*v),
        _ => None,
    };
    Some([comp("R")?, comp("G")?, comp("B")?])
}

/// Known fallback diffuse textures for stripped `Sanctuary_Px` / `Sanctuary_Dynamic` skeletal prop materials
/// when the cooked material chain does not carry an explicit `p_Diffuse` parameter (`UNVERIFIED`).
fn fallback_diffuse_texture_for_prop_material(mat_path: &str) -> Option<&'static str> {
    let lower = mat_path.to_ascii_lowercase();
    if lower.contains("mati_slotmachine") || lower.contains("master_slotmachine") {
        Some("Prop_Machines.Textures.SlotMachine_Dif")
    } else if lower.contains("mati_resistancebanners") {
        Some("Prop_RolandsResistance.Texture.ResistanceBanners_DIf")
    } else if lower.contains("redracestreamers") || lower.contains("master_tempwindyflags") {
        Some("Prop_Flags_Px.Textures.WindStreamers_Px_D")
    } else if lower.contains("allnewstreamers") {
        Some("Prop_Flags_Px.Textures.AllNewStreamers_D")
    } else if lower.contains("flattarp") {
        Some("Prop_Tarps_Px.Textures.FlatTarp_Dif")
    } else if lower.contains("bandithouse_ext_px") {
        Some("Prop_Tarps_Px.Textures.BanditHouse_Ext_NoCloth")
    } else if lower.contains("bandithousetarp") {
        Some("Prop_Buildings_02.Textures.BanditHouse_01_Dif")
    } else if lower.contains("sancshieldgeneratorfuelcell") || lower.contains("sancshieldmachinecell") {
        Some("Prop_SancBuildings_02.Textures.SancShieldMachineCell_Dif")
    } else if lower.contains("sancshieldgenerator") {
        Some("Prop_SancBuildings_02.Textures.SancShieldGenerator_Dif")
    } else if lower.contains("sancpyloncel") || lower.contains("sanctuary_pylon") {
        Some("Prop_SancBuildings_02.Textures.SancShieldMachineCell_Dif")
    } else if lower.contains("earlsdoor") || lower.contains("doorslider") {
        Some("prop_doors.Textures.DoorSlider_Dif")
    } else {
        None
    }
}

fn decode_prop_texture_key(
    pkgs: &[(&str, &Package)],
    tfc_root: &std::path::Path,
    tex_path: &str,
    tex_path_to_key: &mut DetMap<String, String>,
    textures: &mut DetMap<String, TextureAsset>,
) -> Option<String> {
    let lower_key = tex_path.to_ascii_lowercase();
    if let Some(existing) = tex_path_to_key.get(&lower_key) {
        return Some(existing.clone());
    }
    let (_, tpkg, texp) = pkgs.iter().find_map(|&(lname, pkg)| {
        pkg.find_export(tex_path)
            .ok()
            .flatten()
            .map(|e| (lname, pkg, e))
    })?;
    let mut decoded = cap_texture_asset_mips(
        read_texture(
            tpkg,
            texp,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            tfc_root,
        )
        .ok()?,
        SKELETAL_PROP_TEXTURE_MAX_DIM,
    );
    let key = format!("{SKELETAL_PROP_TEXTURE_PREFIX}tex_{}", tex_path_to_key.len());
    decoded.path = key.clone();
    textures.insert(key.clone(), decoded);
    tex_path_to_key.insert(lower_key, key.clone());
    Some(key)
}

fn resolve_skeletal_prop_material(
    pkgs: &[(&str, &Package)],
    tfc_root: &std::path::Path,
    mat_path: &str,
    kind: SanctuarySkeletalPropKind,
    tex_path_to_key: &mut DetMap<String, String>,
    textures: &mut DetMap<String, TextureAsset>,
) -> SkeletalPropMaterialSpec {
    let typer = skeletal_prop_typer();
    let mut diffuse_tex_path: Option<String> = None;
    let mut normal_tex_path: Option<String> = None;
    let mut emissive_tex_path: Option<String> = None;
    let mut blend = Blend::Opaque;
    let mut two_sided = kind.is_cloth();
    let mut diffuse_tint = [1.0f32, 1.0, 1.0];
    let mut emissive_color = [0.0f32, 0.0, 0.0];

    // Walk up to 6 Parent hops across loaded scene packages, guarding against multi-hop cycles.
    let mut cur_path = mat_path.to_string();
    let mut visited_mats: DetSet<String> = DetSet::new();
    for _ in 0..6 {
        if !visited_mats.insert(cur_path.to_ascii_lowercase()) {
            break;
        }
        let Some((_, pkg, exp)) = pkgs.iter().find_map(|&(lname, pkg)| {
            pkg.find_export(&cur_path)
                .ok()
                .flatten()
                .map(|e| (lname, pkg, e))
        }) else {
            break;
        };
        let Ok(walked) = props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &typer) else {
            break;
        };

        for entry in &walked.entries {
            if entry.name.eq_ignore_ascii_case("TwoSided")
                && let PropValue::Bool(v) = entry.value
            {
                two_sided = two_sided || v;
            } else if entry.name.eq_ignore_ascii_case("BlendMode")
                && let PropValue::Enum(value) = &entry.value
            {
                if value.eq_ignore_ascii_case("BLEND_Masked") {
                    blend = Blend::Masked;
                } else if value.eq_ignore_ascii_case("BLEND_Translucent") {
                    blend = Blend::Translucent;
                } else if value.eq_ignore_ascii_case("BLEND_Additive") {
                    blend = Blend::Additive;
                }
            } else if entry.name.eq_ignore_ascii_case("TextureParameterValues")
                && let PropValue::Array(items) = &entry.value
            {
                for item in items {
                    if let PropValue::Struct { fields, .. } = item
                        && let Some(PropValue::Name(pname)) = find_prop_struct_field(fields, "ParameterName")
                        && let Some(PropValue::Object(tex_ref)) = find_prop_struct_field(fields, "ParameterValue")
                        && *tex_ref != 0
                        && let Ok(tpath) = pkg.path_of(*tex_ref)
                        && !tpath.to_ascii_lowercase().contains("common_textures.stub")
                    {
                        let pl = pname.to_ascii_lowercase();
                        if diffuse_tex_path.is_none()
                            && (pl == "p_diffuse" || pl == "diffuse" || pl == "p_dif" || pl == "dif")
                        {
                            diffuse_tex_path = Some(tpath);
                        } else if normal_tex_path.is_none()
                            && (pl == "p_normal"
                                || pl == "normal"
                                || pl == "p_nor"
                                || pl == "nor"
                                || pl == "normalmap")
                        {
                            normal_tex_path = Some(tpath);
                        } else if emissive_tex_path.is_none()
                            && (pl == "p_emissive"
                                || pl == "emissive"
                                || pl == "p_emis"
                                || pl == "emis"
                                || pl == "p_glow"
                                || pl == "glow")
                        {
                            emissive_tex_path = Some(tpath);
                        }
                    }
                }
            } else if entry.name.eq_ignore_ascii_case("VectorParameterValues")
                && let PropValue::Array(items) = &entry.value
            {
                for item in items {
                    if let PropValue::Struct { fields, .. } = item
                        && let Some(PropValue::Name(pname)) = find_prop_struct_field(fields, "ParameterName")
                        && let Some(val) = find_prop_struct_field(fields, "ParameterValue")
                        && let Some(rgb) = parse_prop_linear_rgb(val)
                    {
                        let pl = pname.to_ascii_lowercase();
                        if (pl == "tarp_color" || pl == "flag_color_1")
                            && diffuse_tint == [1.0, 1.0, 1.0]
                        {
                            diffuse_tint = [
                                rgb[0].clamp(0.05, 1.0),
                                rgb[1].clamp(0.05, 1.0),
                                rgb[2].clamp(0.05, 1.0),
                            ];
                        } else if kind == SanctuarySkeletalPropKind::BlackMarketDoor
                            && (pl.contains("emissive") || pl.contains("glow"))
                            && emissive_color == [0.0, 0.0, 0.0]
                        {
                            emissive_color = [
                                rgb[0].clamp(0.0, 4.0),
                                rgb[1].clamp(0.0, 4.0),
                                rgb[2].clamp(0.0, 4.0),
                            ];
                        }
                    }
                }
            }
        }

        if let Some(parent_ref) = prop_entry_object(&walked.entries, "Parent")
            && let Ok(parent_path) = pkg.path_of(parent_ref)
            && !parent_path.eq_ignore_ascii_case(&cur_path)
        {
            cur_path = parent_path;
        } else {
            break;
        }
    }

    if diffuse_tex_path.is_none()
        && let Some(fb) = fallback_diffuse_texture_for_prop_material(mat_path)
    {
        diffuse_tex_path = Some(fb.to_string());
    }

    let mat_lower = mat_path.to_ascii_lowercase();
    if matches!(
        kind,
        SanctuarySkeletalPropKind::PylonFuelCell | SanctuarySkeletalPropKind::ShieldGenerator
    ) && (mat_lower.contains("glow") || mat_lower.contains("poweron"))
    {
        emissive_color = PYLON_GLOW_EMISSIVE;
    }

    let texture_key = diffuse_tex_path.as_deref().and_then(|tex_path| {
        decode_prop_texture_key(pkgs, tfc_root, tex_path, tex_path_to_key, textures)
    });
    let normal_texture_key = normal_tex_path.as_deref().and_then(|tex_path| {
        decode_prop_texture_key(pkgs, tfc_root, tex_path, tex_path_to_key, textures)
    });
    let emissive_texture_key = emissive_tex_path.as_deref().and_then(|tex_path| {
        decode_prop_texture_key(pkgs, tfc_root, tex_path, tex_path_to_key, textures)
    });
    if emissive_texture_key.is_some() && emissive_color == [0.0, 0.0, 0.0] {
        emissive_color = [1.0, 1.0, 1.0];
    }

    SkeletalPropMaterialSpec {
        material_path: mat_path.to_string(),
        texture_key,
        normal_texture_key,
        emissive_texture_key,
        blend,
        two_sided,
        diffuse_tint,
        emissive_color,
    }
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

    #[test]
    fn append_sanctuary_skeletal_props_handles_cloth_banners_slot_machines_pylons_and_empty_fallback() {
        use crate::draw::PlanStats;

        let empty_plan = || DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };

        // 1. Graceful no-op fallback when collection is empty.
        let mut plan = empty_plan();
        append_sanctuary_skeletal_props_to_draw_plan(&SanctuarySkeletalProps::empty(), &mut plan);
        assert!(plan.meshes.is_empty());
        assert!(plan.slots.is_empty());
        assert!(plan.batches.is_empty());
        assert_eq!(plan.stats.drawn, 0);

        // 2. Synthetic cloth banner (non-solid, masked, two-sided) + slot machine & pylon (solid, opaque).
        let make_tri_mesh = |path: &str, mat: &str| -> DecodedSkeletalPropMesh {
            let local_positions = vec![
                [-30.0, -20.0, 0.0],
                [30.0, -20.0, 0.0],
                [0.0, 20.0, 120.0],
            ];
            let vertices = local_positions
                .iter()
                .map(|&p| Vertex {
                    position: p,
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.5, 0.5],
                    lightmap_uv: [0.5, 0.5],
                })
                .collect();
            DecodedSkeletalPropMesh {
                mesh_path: path.to_string(),
                mesh: MeshData {
                    path: format!("Synth:{path}"),
                    vertices,
                    indices: vec![0, 1, 2],
                    sections: vec![SectionRange { first_index: 0, index_count: 3 }],
                    lightmap_uvs: false,
                },
                section_slots: vec![0],
                default_materials: vec![mat.to_string()],
                local_positions,
            }
        };

        let banner_mesh = make_tri_mesh(
            "Prop_Flags_Px.Meshes.ResistanceBanner02_Cloth",
            "Prop_Flags_Px.Materials.Mati_ResistanceBanners_Wind",
        );
        let slot_mesh = make_tri_mesh(
            SLOT_MACHINE_MESH_PATH,
            "Prop_Machines.Materials.Mati_SlotMachine",
        );
        let pylon_mesh = make_tri_mesh(
            PYLON_FUEL_CELL_MESH_PATH,
            "Prop_SancBuildings_02.Material.Mati_SancPylonCel_Glow",
        );

        let place = |loc: [f32; 3], scale: f32| {
            let actor = Placement::new(loc, Rotator::default(), scale, [1.0, 1.0, 1.0]);
            let comp = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
            component_to_world(&comp, &actor).unwrap()
        };

        let banner_aff = place([100.0, 200.0, 300.0], 1.0);
        let banner_aabb = Aabb::from_transformed_points(&banner_mesh.local_positions, &banner_aff).unwrap();
        let slot_aff = place([500.0, 200.0, 0.0], 1.2);
        let slot_aabb = Aabb::from_transformed_points(&slot_mesh.local_positions, &slot_aff).unwrap();
        let pylon_aff = place([900.0, 200.0, 0.0], 1.0);
        let pylon_aabb = Aabb::from_transformed_points(&pylon_mesh.local_positions, &pylon_aff).unwrap();

        let props = SanctuarySkeletalProps::from_synthetic(
            vec![banner_mesh, slot_mesh, pylon_mesh],
            vec![
                SkeletalPropMaterialSpec {
                    material_path: "Prop_Flags_Px.Materials.Mati_ResistanceBanners_Wind".into(),
                    texture_key: Some(format!("{SKELETAL_PROP_TEXTURE_PREFIX}tex_0")),
                    normal_texture_key: None,
                    emissive_texture_key: None,
                    blend: Blend::Masked,
                    two_sided: true,
                    diffuse_tint: [1.0, 1.0, 1.0],
                    emissive_color: [0.0, 0.0, 0.0],
                },
                SkeletalPropMaterialSpec {
                    material_path: "Prop_Machines.Materials.Mati_SlotMachine".into(),
                    texture_key: Some(format!("{SKELETAL_PROP_TEXTURE_PREFIX}tex_1")),
                    normal_texture_key: None,
                    emissive_texture_key: None,
                    blend: Blend::Opaque,
                    two_sided: false,
                    diffuse_tint: [1.0, 1.0, 1.0],
                    emissive_color: [0.0, 0.0, 0.0],
                },
                SkeletalPropMaterialSpec {
                    material_path: "Prop_SancBuildings_02.Material.Mati_SancPylonCel_Glow".into(),
                    texture_key: None,
                    normal_texture_key: None,
                    emissive_texture_key: None,
                    blend: Blend::Opaque,
                    two_sided: false,
                    diffuse_tint: [1.0, 1.0, 1.0],
                    emissive_color: PYLON_GLOW_EMISSIVE,
                },
            ],
            vec![
                PlacedSkeletalProp {
                    level: CLOTH_LEVEL.into(),
                    actor_path: "TheWorld.PersistentLevel.SkeletalMeshActor_0".into(),
                    mesh_path: "Prop_Flags_Px.Meshes.ResistanceBanner02_Cloth".into(),
                    kind: SanctuarySkeletalPropKind::ClothBanner,
                    world_affine: banner_aff,
                    world_aabb: banner_aabb,
                    material_overrides: Vec::new(),
                },
                PlacedSkeletalProp {
                    level: PILLAR_LEVEL.into(),
                    actor_path: "TheWorld.PersistentLevel.WillowPopulationOpportunityPoint_16".into(),
                    mesh_path: SLOT_MACHINE_MESH_PATH.into(),
                    kind: SanctuarySkeletalPropKind::SlotMachine,
                    world_affine: slot_aff,
                    world_aabb: slot_aabb,
                    material_overrides: Vec::new(),
                },
                PlacedSkeletalProp {
                    level: PILLAR_LEVEL.into(),
                    actor_path: "TheWorld.PersistentLevel.WillowInteractiveObject_9".into(),
                    mesh_path: PYLON_FUEL_CELL_MESH_PATH.into(),
                    kind: SanctuarySkeletalPropKind::PylonFuelCell,
                    world_affine: pylon_aff,
                    world_aabb: pylon_aabb,
                    material_overrides: Vec::new(),
                },
            ],
            DetMap::new(),
        );

        assert_eq!(props.len(), 3);
        assert_eq!(props.count_by_kind(SanctuarySkeletalPropKind::ClothBanner), 1);
        assert_eq!(props.count_by_kind(SanctuarySkeletalPropKind::SlotMachine), 1);
        assert_eq!(props.count_by_kind(SanctuarySkeletalPropKind::PylonFuelCell), 1);
        assert!((banner_aabb.min[0] - 70.0).abs() < 1e-3 && (banner_aabb.max[2] - 420.0).abs() < 1e-3);
        assert!((slot_aabb.max[2] - 144.0).abs() < 1e-3, "1.2x slot machine scale must scale Z bounds");

        append_sanctuary_skeletal_props_to_draw_plan(&props, &mut plan);
        assert_eq!(plan.meshes.len(), 3);
        assert_eq!(plan.slots.len(), 3);
        assert_eq!(plan.batches.len(), 3);
        assert_eq!(plan.stats.drawn, 3);
        assert_eq!(plan.stats.instances, 3);
        assert_eq!(plan.stats.blend_count(Blend::Masked), 1);
        assert_eq!(plan.stats.blend_count(Blend::Opaque), 2);
        // Cloth banner batch must be two-sided.
        let banner_batch = plan
            .batches
            .iter()
            .find(|b| b.bounds == Some((banner_aabb.min, banner_aabb.max)))
            .expect("cloth banner batch");
        assert!(banner_batch.key.two_sided);

        // Collision brushes are emitted ONLY for solid props (slot machine + pylon), skipping non-solid cloth.
        let brushes = props.collision_brushes(99);
        assert_eq!(brushes.len(), 2);
        assert!(brushes.iter().all(|b| b.source == 99));
    }

    #[test]
    fn classify_cloth_and_dynamic_skeletal_prop_paths() {
        for banner in CLOTH_BANNER_MESHES {
            assert_eq!(classify_cloth_mesh(banner), Some(SanctuarySkeletalPropKind::ClothBanner));
        }
        for tarp in CLOTH_TARP_MESHES {
            assert_eq!(classify_cloth_mesh(tarp), Some(SanctuarySkeletalPropKind::ClothTarp));
        }
        assert_eq!(classify_dynamic_skeletal_mesh(SLOT_MACHINE_MESH_PATH), Some(SanctuarySkeletalPropKind::SlotMachine));
        assert_eq!(classify_dynamic_skeletal_mesh(PYLON_FUEL_CELL_MESH_PATH), Some(SanctuarySkeletalPropKind::PylonFuelCell));
        assert_eq!(classify_dynamic_skeletal_mesh(SHIELD_GENERATOR_MESH_PATH), Some(SanctuarySkeletalPropKind::ShieldGenerator));
        assert_eq!(classify_dynamic_skeletal_mesh(BLACK_MARKET_DOOR_MESH_PATH), Some(SanctuarySkeletalPropKind::BlackMarketDoor));
        assert_eq!(
            fallback_diffuse_texture_for_prop_material("prop_doors.Mati_EarlsDoor"),
            Some("prop_doors.Textures.DoorSlider_Dif")
        );
        assert!(SanctuarySkeletalPropKind::BlackMarketDoor.is_solid());
        assert!(!SanctuarySkeletalPropKind::BlackMarketDoor.is_cloth());
        assert_eq!(classify_dynamic_skeletal_mesh(PILLAR_MESH_PATH), None);
    }

    #[test]
    fn wave25_pillar_and_skeletal_prop_draw_plan_idempotency_and_guards() {
        use crate::draw::PlanStats;

        let empty_plan = || DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };

        let actor = Placement::new(
            PREFLIGHT_LOCATION,
            Rotator::default(),
            PREFLIGHT_DRAW_SCALE,
            [1.0, 1.0, 1.0],
        );
        let comp = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let valid_affine = component_to_world(&comp, &actor).unwrap();
        let aabb = Aabb {
            min: [8290.0, 498.0, 3894.0],
            max: [8558.0, 766.0, 3894.0],
        };

        // Empty mesh produces no orphaned mesh/slots/batches.
        let empty_pillar = SanctuaryPillar {
            mesh: MeshData {
                path: "Synth:EmptyPillar".into(),
                vertices: Vec::new(),
                indices: Vec::new(),
                sections: Vec::new(),
                lightmap_uvs: false,
            },
            section_slots: Vec::new(),
            textures: DetMap::new(),
            slot_texture_keys: (0..4).map(SanctuaryPillar::slot_texture_key).collect(),
            world_affine: valid_affine,
            world_aabb: aabb,
            top_world_aabb: aabb,
            bone_count: EXPECTED_BONES,
            frame0_bind_max_delta_uu: 0.0,
        };
        let mut plan = empty_plan();
        empty_pillar.append_to_draw_plan(&mut plan);
        assert!(plan.meshes.is_empty());
        assert!(plan.slots.is_empty());
        assert!(plan.batches.is_empty());

        // Non-finite affine produces no draw entries and no collision brushes.
        let mut bad_affine = valid_affine;
        bad_affine.translation[0] = f64::NAN;
        let tri_mesh = MeshData {
            path: "Synth:ValidPillar".into(),
            vertices: vec![
                Vertex { position: [-100.0, -100.0, 4000.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [100.0, -100.0, 4000.0], normal: [0.0, 0.0, 1.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0, 100.0, 4000.0], normal: [0.0, 0.0, 1.0], uv: [0.5, 1.0], lightmap_uv: [0.5, 1.0] },
            ],
            indices: vec![0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2],
            sections: vec![
                SectionRange { first_index: 0, index_count: 3 },
                SectionRange { first_index: 3, index_count: 3 },
                SectionRange { first_index: 6, index_count: 3 },
                SectionRange { first_index: 9, index_count: 3 },
            ],
            lightmap_uvs: false,
        };
        let bad_pillar = SanctuaryPillar {
            mesh: tri_mesh.clone(),
            section_slots: vec![0, 1, 2, 3],
            textures: DetMap::new(),
            slot_texture_keys: (0..4).map(SanctuaryPillar::slot_texture_key).collect(),
            world_affine: bad_affine,
            world_aabb: aabb,
            top_world_aabb: aabb,
            bone_count: EXPECTED_BONES,
            frame0_bind_max_delta_uu: 0.0,
        };
        bad_pillar.append_to_draw_plan(&mut plan);
        assert!(plan.meshes.is_empty());
        assert!(bad_pillar.collision_brushes(1).is_empty());

        // Valid pillar appends once and is idempotent on reload re-append.
        let pillar = SanctuaryPillar {
            mesh: tri_mesh,
            section_slots: vec![0, 1, 2, 3],
            textures: DetMap::new(),
            slot_texture_keys: (0..4).map(SanctuaryPillar::slot_texture_key).collect(),
            world_affine: valid_affine,
            world_aabb: aabb,
            top_world_aabb: aabb,
            bone_count: EXPECTED_BONES,
            frame0_bind_max_delta_uu: 0.0,
        };
        pillar.append_to_draw_plan(&mut plan);
        pillar.append_to_draw_plan(&mut plan);
        assert_eq!(plan.meshes.len(), 1);
        assert_eq!(plan.slots.len(), 4);
        assert_eq!(plan.batches.len(), 4);
        assert_eq!(plan.stats.drawn, 1);
        assert_eq!(plan.stats.instances, 4);

        // Skeletal prop reload idempotency + non-finite tint/emissive sanitization.
        let local_positions = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 20.0]];
        let prop_mesh = DecodedSkeletalPropMesh {
            mesh_path: "Prop_Flags_Px.Meshes.SynthBanner_Cloth".into(),
            mesh: MeshData {
                path: "Synth:Banner".into(),
                vertices: local_positions
                    .iter()
                    .map(|&p| Vertex {
                        position: p,
                        normal: [0.0, 0.0, 1.0],
                        uv: [0.0, 0.0],
                        lightmap_uv: [0.0, 0.0],
                    })
                    .collect(),
                indices: vec![0, 1, 2],
                sections: vec![SectionRange { first_index: 0, index_count: 3 }],
                lightmap_uvs: false,
            },
            section_slots: vec![0],
            default_materials: vec!["Prop_Flags_Px.Materials.SynthBanner".into()],
            local_positions: local_positions.clone(),
        };
        let prop_aabb = Aabb::from_transformed_points(&local_positions, &valid_affine).unwrap();
        let props = SanctuarySkeletalProps::from_synthetic(
            vec![prop_mesh],
            vec![SkeletalPropMaterialSpec {
                material_path: "Prop_Flags_Px.Materials.SynthBanner".into(),
                texture_key: Some(format!("{SKELETAL_PROP_TEXTURE_PREFIX}synth_0")),
                normal_texture_key: None,
                emissive_texture_key: None,
                blend: Blend::Masked,
                two_sided: true,
                diffuse_tint: [f32::NAN, -2.0, f32::INFINITY],
                emissive_color: [f32::NEG_INFINITY, f32::NAN, -1.0],
            }],
            vec![PlacedSkeletalProp {
                level: CLOTH_LEVEL.into(),
                actor_path: "TheWorld.PersistentLevel.SkeletalMeshActor_99".into(),
                mesh_path: "Prop_Flags_Px.Meshes.SynthBanner_Cloth".into(),
                kind: SanctuarySkeletalPropKind::ClothBanner,
                world_affine: valid_affine,
                world_aabb: prop_aabb,
                material_overrides: Vec::new(),
            }],
            DetMap::new(),
        );
        let mut prop_plan = empty_plan();
        props.append_to_draw_plan(&mut prop_plan);
        props.append_to_draw_plan(&mut prop_plan);
        assert_eq!(prop_plan.batches.len(), 1);
        assert_eq!(prop_plan.slots.len(), 1);
        assert!(prop_plan.slots[0].diffuse_tint.iter().all(|c| c.is_finite() && *c >= 0.0));
        assert!(prop_plan.slots[0].emissive_color.iter().all(|c| c.is_finite() && *c >= 0.0));
    }

    #[test]
    fn wave36_pillar_and_skeletal_props_reject_inverted_aabb_and_nan_collision_vertices() {
        use crate::draw::PlanStats;

        let empty_plan = || DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        let mut plan = empty_plan();
        let valid_affine = Affine::IDENTITY;
        let valid_aabb = Aabb {
            min: [0.0, 0.0, 0.0],
            max: [100.0, 100.0, 10.0],
        };
        let inverted_aabb = Aabb {
            min: [100.0, 0.0, 0.0],
            max: [0.0, 100.0, 10.0],
        };
        let mesh = MeshData {
            path: "Sanctuary_Dynamic:W36Pillar".into(),
            vertices: vec![
                Vertex { position: [0.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [100.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0, 100.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 1, 2],
            sections: vec![SectionRange { first_index: 0, index_count: 3 }],
            lightmap_uvs: false,
        };
        let bad_pillar = SanctuaryPillar {
            mesh: mesh.clone(),
            section_slots: vec![0],
            textures: DetMap::new(),
            slot_texture_keys: (0..EXPECTED_SECTIONS).map(SanctuaryPillar::slot_texture_key).collect(),
            world_affine: valid_affine,
            world_aabb: inverted_aabb,
            top_world_aabb: inverted_aabb,
            bone_count: EXPECTED_BONES,
            frame0_bind_max_delta_uu: 0.0,
        };
        bad_pillar.append_to_draw_plan(&mut plan);
        assert!(plan.meshes.is_empty());

        let good_pillar = SanctuaryPillar {
            mesh,
            section_slots: vec![0],
            textures: DetMap::new(),
            slot_texture_keys: (0..EXPECTED_SECTIONS).map(SanctuaryPillar::slot_texture_key).collect(),
            world_affine: valid_affine,
            world_aabb: valid_aabb,
            top_world_aabb: valid_aabb,
            bone_count: EXPECTED_BONES,
            frame0_bind_max_delta_uu: 0.0,
        };
        assert_eq!(good_pillar.collision_brushes(1).len(), 1);
        good_pillar.append_to_draw_plan(&mut plan);
        good_pillar.append_to_draw_plan(&mut plan);
        assert_eq!(plan.meshes.len(), 1);
        assert_eq!(plan.batches.len(), 1);

        let nan_mesh = DecodedSkeletalPropMesh {
            mesh_path: SLOT_MACHINE_MESH_PATH.into(),
            mesh: MeshData {
                path: "Sanctuary_Dynamic:W36Slot".into(),
                vertices: vec![
                    Vertex { position: [f32::NAN, 0.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                    Vertex { position: [10.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                    Vertex { position: [0.0, 10.0, 0.0], normal: [0.0, 0.0, 1.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
                ],
                indices: vec![0, 1, 2],
                sections: vec![SectionRange { first_index: 0, index_count: 3 }],
                lightmap_uvs: false,
            },
            section_slots: vec![0],
            default_materials: vec!["Mat_Slot".into()],
            local_positions: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        };
        let props = SanctuarySkeletalProps::from_synthetic(
            vec![nan_mesh],
            vec![SkeletalPropMaterialSpec {
                material_path: "Mat_Slot".into(),
                texture_key: None,
                normal_texture_key: None,
                emissive_texture_key: None,
                blend: Blend::Opaque,
                two_sided: false,
                diffuse_tint: [1.0, 1.0, 1.0],
                emissive_color: [0.0, 0.0, 0.0],
            }],
            vec![
                PlacedSkeletalProp::new(
                    PILLAR_LEVEL,
                    "Slot_Good",
                    SLOT_MACHINE_MESH_PATH,
                    SanctuarySkeletalPropKind::SlotMachine,
                    valid_affine,
                    valid_aabb,
                    Vec::new(),
                ),
                PlacedSkeletalProp::new(
                    PILLAR_LEVEL,
                    "Slot_Bad",
                    SLOT_MACHINE_MESH_PATH,
                    SanctuarySkeletalPropKind::SlotMachine,
                    valid_affine,
                    inverted_aabb,
                    Vec::new(),
                ),
                PlacedSkeletalProp::new(
                    CLOTH_LEVEL,
                    "Banner_NonSolid",
                    SLOT_MACHINE_MESH_PATH,
                    SanctuarySkeletalPropKind::ClothBanner,
                    valid_affine,
                    Aabb {
                        min: [0.0, 0.0, 200.0],
                        max: [100.0, 100.0, 210.0],
                    },
                    Vec::new(),
                ),
            ],
            DetMap::new(),
        );
        assert_eq!(props.slot_machine_anchors().len(), 1);
        assert_eq!(props.slot_machine_anchors()[0].0, "Slot_Good");
        assert!(props.collision_brushes(2).is_empty());
        let mut prop_plan = empty_plan();
        props.append_to_draw_plan(&mut prop_plan);
        let first_batches = prop_plan.batches.len();
        assert_eq!(first_batches, 2);
        props.append_to_draw_plan(&mut prop_plan);
        assert_eq!(prop_plan.batches.len(), first_batches);
    }
}
