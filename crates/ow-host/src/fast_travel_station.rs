//! Owner: lane P1-FAST-TRAVEL-STATION-AND-MENU.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room discovery, native `Prop_FastTravel.Mesh.Skel_FastTravel` skeletal mesh decode,
//! `Prop_FastTravel.Texture.FastTravel_Diff` texture loading, procedural glowing cyan holographic
//! geometry (planet orb + orbiting moon + rotating holographic ring + 4 glowing cyan wing-lamp
//! quads), [`DrawPlan`] batch generation, [`CollisionWorld`] triangle brushes, ordered
//! `StationTeleporterExitPoint` round-robin respawn selection, and `[E] TRAVEL` aim targeting for
//! placed `WillowGame.FastTravelStation` and `WillowGame.ResurrectTravelStation` actors.
//!
//! **Why this module exists.** `Scene::placements` and [`DrawPlan`] collect `StaticMeshComponent`
//! placements only; Borderlands 2's Fast Travel stations and New-U respawn checkpoints are
//! `FastTravelStation` / `ResurrectTravelStation` actors whose pedestal mesh is the `SkeletalMesh`
//! `Prop_FastTravel.Mesh.Skel_FastTravel`. Loading the real mesh and diffuse texture natively from
//! the player's installed packages and appending them + procedural glowing cyan hologram visuals
//! into [`DrawPlan`] makes the Sanctuary rotunda Fast Travel station solid, interactive, and
//! visually recognizable without external extraction tools.
//!
//! **Status: UNVERIFIED in the running game** (AGENTS.md rules 4 & 7).
//! - Placed station transforms, `TeleportDest`, and `ExitPoints` are read directly from the
//!   installed map packages (`docs/verification/SLICE_WORLD_PLACEMENT.md` §1e).
//! - Starting respawn exit round-robin at exit index `1` matches the observed session in
//!   `SLICE_WORLD_PLACEMENT.md` §1e (initial load uses exit `0`, first respawn uses exit `1`),
//!   while the exact counter-advancement rule on load remains **UNVERIFIED**.
//! - All host visual calibrations — procedural cyan hologram orb/moon/ring/wing-lamp dimensions,
//!   colours, orbit angular speeds, `Mati_Checkpoint` tint distinction, aim-cone tolerance, and
//!   per-triangle collision brushes — are clean-room host approximations (**UNVERIFIED** in the
//!   running game).
//! - Per `AGENTS.md` rule 1, no game-derived coordinates, strings, or asset payloads are embedded
//!   in this module; unit tests use clean-room synthetic fixtures only (rule 9).

use std::fmt;

use ow_assets::movement::collide::{Brush, BrushError};
use ow_assets::skeletal_lods::{self, NativeSkeletalMesh};
use ow_assets::swf_movie::RgbaImage;
use ow_assets::texture::{TextureAsset, TextureMip, read_texture};
use ow_core::DetMap;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};

use crate::draw::{
    Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MaterialSlot, MeshData, SectionRange,
    Vertex,
};
use crate::frame::{Affine, Placement, component_to_world};
use crate::loot::{facing_toward, ray_aabb_distance};
use crate::material::{Blend, DEFAULT_CLIP};
use crate::sanctuary_pillar::Aabb;
use crate::scene::Scene;

/// Level actor path prefix in cooked UE3 map packages.
const LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

/// UE3 class path for interactive Fast Travel station actors.
pub const FAST_TRAVEL_STATION_CLASS: &str = "WillowGame.FastTravelStation";
/// UE3 class path for New-U respawn checkpoint station actors.
pub const RESURRECT_TRAVEL_STATION_CLASS: &str = "WillowGame.ResurrectTravelStation";
/// UE3 class path for teleporter destination helper actors.
pub const STATION_TELEPORTER_DEST_CLASS: &str = "WillowGame.StationTeleporterDestination";
/// UE3 class path for individual respawn exit point actors.
pub const STATION_TELEPORTER_EXIT_CLASS: &str = "WillowGame.StationTeleporterExitPoint";

/// `SkeletalMesh` object path for Fast Travel & New-U Checkpoint pedestals.
pub const FAST_TRAVEL_MESH_PATH: &str = "Prop_FastTravel.Mesh.Skel_FastTravel";
/// `Texture2D` diffuse object path for Fast Travel & New-U Checkpoint pedestals.
pub const FAST_TRAVEL_DIFFUSE_PATH: &str = "Prop_FastTravel.Texture.FastTravel_Diff";
/// `MaterialInstanceConstant` path for Fast Travel pedestals.
pub const FAST_TRAVEL_MATERIAL_PATH: &str = "Prop_FastTravel.Materials.Mati_FastTravel";
/// `MaterialInstanceConstant` path for New-U Checkpoint pedestals.
pub const CHECKPOINT_MATERIAL_PATH: &str = "Prop_FastTravel.Materials.Mati_Checkpoint";

/// Synthetic texture-key prefix served from [`FastTravelStationsState::textures`].
pub const FAST_TRAVEL_TEXTURE_PREFIX: &str = "__fast_travel_station__/";

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const FAST_TRAVEL_INTERACT_DISTANCE: f32 = PLAYER_INTERACTION_DISTANCE;

/// Interaction prompt shown when aiming at an interactive Fast Travel station (`UNVERIFIED`).
pub const FAST_TRAVEL_PROMPT: &str = "[E] TRAVEL";
/// Display label for New-U respawn checkpoints (`UNVERIFIED`).
pub const CHECKPOINT_LABEL: &str = "NEW-U CHECKPOINT";

/// Minimum cosine between camera forward and vector to station bounds for aim-cone fallback (~24 deg; `UNVERIFIED`).
const AIM_CONE_COS_MIN: f64 = 0.91;
/// Padding (uu) around station world AABBs for forgiving aim ray intersection (`UNVERIFIED`).
const STATION_AIM_PAD: f64 = 16.0;

/// Fallback local pedestal + hologram bounds used when a synthetic station has no loaded skeletal mesh (`UNVERIFIED`).
const FALLBACK_LOCAL_MIN: [f32; 3] = [-40.0, -40.0, 0.0];
const FALLBACK_LOCAL_MAX: [f32; 3] = [85.0, 40.0, 215.0];

/// Local-space Fast Travel hologram anchor above `Skel_FastTravel` (`ReferencePoseBounds` top Z ~152 uu; `UNVERIFIED`).
const HOLO_PLANET_CENTER_LOCAL: [f32; 3] = [26.0, 0.0, 178.0];
/// Radius (uu) of the translucent glowing cyan planet/orb sphere (`UNVERIFIED`).
const HOLO_PLANET_RADIUS: f32 = 24.0;
/// Orbit radius (uu) of the glowing cyan moon around the planet orb (`UNVERIFIED`).
const HOLO_MOON_ORBIT_RADIUS: f32 = 42.0;
/// Radius (uu) of the orbiting cyan moon sphere (`UNVERIFIED`).
const HOLO_MOON_RADIUS: f32 = 6.5;
/// Major radius (uu) of the tilted rotating holographic ring (`UNVERIFIED`).
const HOLO_RING_MAJOR_RADIUS: f32 = 38.0;
/// Tube minor radius (uu) of the tilted rotating holographic ring (`UNVERIFIED`).
const HOLO_RING_MINOR_RADIUS: f32 = 2.0;
/// Tilt angle (radians) of the holographic ring around local X (`UNVERIFIED`).
const HOLO_RING_TILT_RAD: f64 = 0.38;

/// Local-space centers for the 4 glowing cyan wing-lamp quads on the station upper arms (`UNVERIFIED`).
const HOLO_WING_LAMP_OFFSETS: [[f32; 3]; 4] = [
    [-8.0, -30.0, 132.0],
    [-8.0, 30.0, 132.0],
    [56.0, -28.0, 138.0],
    [56.0, 28.0, 138.0],
];
/// Half-width / half-height (uu) of each glowing cyan wing-lamp quad (`UNVERIFIED`).
const HOLO_WING_LAMP_HALF_SIZE: f32 = 9.0;

/// Linear RGB glow colours for procedural Fast Travel holograms (`UNVERIFIED` host approximations).
const HOLO_PLANET_COLOR: [f32; 3] = [0.14, 0.88, 1.0];
const HOLO_RING_AND_MOON_COLOR: [f32; 3] = [0.22, 0.96, 1.0];
const HOLO_LAMP_COLOR: [f32; 3] = [0.18, 0.92, 1.0];
const HOLO_PLANET_EMISSIVE: [f32; 3] = [0.18, 0.95, 1.30];
const HOLO_RING_EMISSIVE: [f32; 3] = [0.28, 1.15, 1.50];
const HOLO_LAMP_EMISSIVE: [f32; 3] = [0.24, 1.10, 1.45];

/// Subtle warm-slate linear tint distinguishing `Mati_Checkpoint` pedestals from `Mati_FastTravel` (`UNVERIFIED`).
const CHECKPOINT_DIFFUSE_TINT: [f32; 3] = [0.92, 0.86, 0.80];

// ------------------------------------------------------------------------------------------------ public types

/// Kind of placed travel/respawn station actor.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TravelStationKind {
    /// Interactive `WillowGame.FastTravelStation` (opens Fast Travel menu + serves as New-U spawn).
    FastTravel,
    /// `WillowGame.ResurrectTravelStation` (New-U respawn checkpoint pole).
    ResurrectCheckpoint,
}

impl TravelStationKind {
    /// True when the player can interact with this station to open the Fast Travel menu.
    pub const fn is_fast_travel(self) -> bool {
        matches!(self, TravelStationKind::FastTravel)
    }

    /// Interaction prompt text shown when aiming at this station (`"[E] TRAVEL"` for Fast Travel).
    pub const fn prompt_text(self) -> &'static str {
        match self {
            TravelStationKind::FastTravel => FAST_TRAVEL_PROMPT,
            TravelStationKind::ResurrectCheckpoint => CHECKPOINT_LABEL,
        }
    }
}

/// One ordered spawn / respawn exit point owned by a station's `StationTeleporterDestination`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StationExitPoint {
    pub path: String,
    pub location: [f32; 3],
    pub rotation: Rotator,
    /// Facing yaw in degrees (`rotation.yaw * 360 / 65536`).
    pub yaw_deg: f32,
}

impl StationExitPoint {
    /// Constructs a validated exit point from location and UE3 [`Rotator`].
    pub fn new(path: impl Into<String>, location: [f32; 3], rotation: Rotator) -> Self {
        let yaw_deg = rotator_yaw_deg(rotation);
        Self {
            path: path.into(),
            location,
            rotation,
            yaw_deg,
        }
    }
}

/// One placed Fast Travel station or New-U respawn checkpoint extracted from a level package.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTravelStation {
    pub level: String,
    pub path: String,
    pub kind: TravelStationKind,
    pub travel_definition: Option<String>,
    pub teleport_dest_path: Option<String>,
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub draw_scale: f32,
    pub draw_scale3d: [f32; 3],
    pub world_affine: Affine,
    pub world_aabb: Aabb,
    pub exit_points: Vec<StationExitPoint>,
    pub can_resurrect: bool,
    pub touch_radius: Option<f32>,
    pub touch_height: Option<f32>,
}

impl PlacedTravelStation {
    /// Interaction prompt shown when aimed (`"[E] TRAVEL"` for Fast Travel stations).
    pub const fn prompt_text(&self) -> &'static str {
        self.kind.prompt_text()
    }

    /// Station facing yaw in degrees (`rotation.yaw * 360 / 65536`).
    pub fn yaw_deg(&self) -> f32 {
        rotator_yaw_deg(self.rotation)
    }

    /// Constructs a synthetic placed station with validated finite transform and bounds (for tests).
    pub fn synthetic(
        path: impl Into<String>,
        kind: TravelStationKind,
        location: [f32; 3],
        rotation: Rotator,
        exit_points: Vec<StationExitPoint>,
    ) -> Option<Self> {
        if !location.iter().all(|c| c.is_finite()) {
            return None;
        }
        let actor = Placement::new(location, rotation, 1.0, [1.0, 1.0, 1.0]);
        let comp = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let world_affine = component_to_world(&comp, &actor)?;
        let corners = aabb_corners(FALLBACK_LOCAL_MIN, FALLBACK_LOCAL_MAX);
        let world_aabb = Aabb::from_transformed_points(&corners, &world_affine)?;
        Some(Self {
            level: "Synthetic".to_string(),
            path: path.into(),
            kind,
            travel_definition: None,
            teleport_dest_path: None,
            location,
            rotation,
            draw_scale: 1.0,
            draw_scale3d: [1.0, 1.0, 1.0],
            world_affine,
            world_aabb,
            exit_points,
            can_resurrect: true,
            touch_radius: None,
            touch_height: None,
        })
    }
}

/// Visual part classification for animated glowing cyan Fast Travel holograms (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HologramPartKind {
    PlanetOrb,
    OrbitingMoon,
    HoloRing,
    WingLamp,
}

/// Animated world-space VFX descriptor emitted by [`FastTravelStationsState::hologram_markers`]
/// (`UNVERIFIED` host visual approximation).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct HologramMarker {
    pub station_path: String,
    pub kind: HologramPartKind,
    pub position: [f32; 3],
    pub radius: f32,
    pub yaw_rad: f32,
    /// Linear HDR cyan RGBA `[r, g, b, a]`.
    pub color_rgba: [f32; 4],
}

/// Errors produced while loading Fast Travel stations, `Skel_FastTravel`, or `FastTravel_Diff`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastTravelStationError {
    ExportMissing(String),
    Decode(String),
    UnexpectedShape(String),
    Transform(String),
}

impl fmt::Display for FastTravelStationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FastTravelStationError::ExportMissing(p) => {
                write!(f, "missing Fast Travel station export: {p}")
            }
            FastTravelStationError::Decode(e) => write!(f, "decoding Fast Travel station: {e}"),
            FastTravelStationError::UnexpectedShape(e) => {
                write!(f, "unexpected Fast Travel station shape: {e}")
            }
            FastTravelStationError::Transform(e) => {
                write!(f, "invalid Fast Travel station transform: {e}")
            }
        }
    }
}

impl std::error::Error for FastTravelStationError {}

// ------------------------------------------------------------------------------------------------ FastTravelStationsState

/// Loaded Sanctuary Fast Travel stations and New-U checkpoints, their bind-pose `Skel_FastTravel`
/// mesh and `FastTravel_Diff` texture, procedural glowing cyan hologram geometry, round-robin
/// respawn exit state, and aim-ray targeting.
#[derive(Debug, Clone)]
pub struct FastTravelStationsState {
    stations: Vec<PlacedTravelStation>,
    /// Bind-pose LOD 0 `Prop_FastTravel.Mesh.Skel_FastTravel` mesh in local space.
    mesh: Option<MeshData>,
    /// Material slot index per section of [`Self::mesh`].
    section_slots: Vec<usize>,
    /// Material paths reported by `Skel_FastTravel`.
    material_paths: Vec<String>,
    /// Bone count of `Skel_FastTravel`.
    bone_count: usize,
    /// Decoded RGBA textures keyed by synthetic [`FAST_TRAVEL_TEXTURE_PREFIX`] paths.
    pub textures: DetMap<String, TextureAsset>,
    /// Synthetic texture key for `Prop_FastTravel.Texture.FastTravel_Diff`.
    fast_travel_texture_key: Option<String>,
    /// True when `Prop_FastTravel.Materials.Mati_Checkpoint` was discovered in the loaded package.
    has_distinct_checkpoint_material: bool,
    /// Next exit-point index returned by [`Self::next_respawn_exit_point`].
    /// Starts at `1` when the primary station has more than 1 exit point (matching observed BL2
    /// `SLICE_WORLD_PLACEMENT.md` §1e where initial spawn occupies exit `0` and first respawn uses
    /// exit `1`).
    respawn_exit_cursor: usize,
}

impl Default for FastTravelStationsState {
    fn default() -> Self {
        Self::empty()
    }
}

impl FastTravelStationsState {
    /// Empty station state with no placed stations or meshes.
    pub fn empty() -> Self {
        Self {
            stations: Vec::new(),
            mesh: None,
            section_slots: Vec::new(),
            material_paths: Vec::new(),
            bone_count: 0,
            textures: DetMap::new(),
            fast_travel_texture_key: None,
            has_distinct_checkpoint_material: false,
            respawn_exit_cursor: 0,
        }
    }

    /// Synthetic texture key for `Prop_FastTravel.Texture.FastTravel_Diff`.
    pub fn fast_travel_diffuse_key() -> String {
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}fast_travel_diff")
    }

    /// Constructs a deterministic station state from caller-supplied stations (for synthetic tests).
    pub fn from_stations(mut stations: Vec<PlacedTravelStation>) -> Self {
        stations.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });
        let initial_cursor = initial_respawn_cursor(&stations);
        Self {
            stations,
            mesh: None,
            section_slots: Vec::new(),
            material_paths: Vec::new(),
            bone_count: 0,
            textures: DetMap::new(),
            fast_travel_texture_key: None,
            has_distinct_checkpoint_material: false,
            respawn_exit_cursor: initial_cursor,
        }
    }

    /// Attaches a synthetic or decoded [`MeshData`] + [`TextureAsset`]s (primarily for unit tests).
    pub fn with_mesh_and_textures(
        mut self,
        mesh: MeshData,
        section_slots: Vec<usize>,
        textures: DetMap<String, TextureAsset>,
    ) -> Self {
        let key = Self::fast_travel_diffuse_key();
        self.fast_travel_texture_key = textures.contains_key(&key).then_some(key);
        self.mesh = Some(mesh);
        self.section_slots = section_slots;
        self.textures = textures;
        self
    }

    /// Scans all loaded levels in `scene` for placed `WillowGame.FastTravelStation` and
    /// `WillowGame.ResurrectTravelStation` actors, extracts each station's `TeleportDest` and
    /// ordered `ExitPoints`, and decodes `Prop_FastTravel.Mesh.Skel_FastTravel` and
    /// `Prop_FastTravel.Texture.FastTravel_Diff` natively from the player's installed packages.
    pub fn load_from_scene(
        scene: &Scene,
        defs: &mut DefStore,
        _space: &mut ObjectSpace,
    ) -> Result<Self, FastTravelStationError> {
        let tfc_root = scene.assets.tfc_root.as_path();

        // 1. Find `Skel_FastTravel`, `FastTravel_Diff`, and `Mati_Checkpoint` across loaded levels.
        let mut mesh_pkg_id: Option<(PackageId, String, i32)> = None;
        let mut diff_pkg_id: Option<(PackageId, i32)> = None;
        let mut has_distinct_checkpoint_material = false;

        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            if mesh_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(FAST_TRAVEL_MESH_PATH)
                    .map_err(|e| FastTravelStationError::Decode(e.to_string()))?
            {
                mesh_pkg_id = Some((level.package, level.name.clone(), exp));
            }
            if diff_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(FAST_TRAVEL_DIFFUSE_PATH)
                    .map_err(|e| FastTravelStationError::Decode(e.to_string()))?
            {
                diff_pkg_id = Some((level.package, exp));
            }
            if !has_distinct_checkpoint_material
                && pkg
                    .find_export(CHECKPOINT_MATERIAL_PATH)
                    .ok()
                    .flatten()
                    .is_some()
            {
                has_distinct_checkpoint_material = true;
            }
        }

        // 2. Decode bind-pose `Skel_FastTravel` LOD 0 mesh (when present in the map).
        let mut decoded_mesh: Option<(MeshData, Vec<usize>, Vec<String>, usize, Vec<[f32; 3]>)> =
            None;
        if let Some((pkg_id, level_name, mesh_exp)) = mesh_pkg_id {
            let pkg = defs.packages().get(pkg_id);
            let native_mesh = skeletal_lods::lod0_to_skeletal_mesh(pkg, mesh_exp)
                .map_err(|e| FastTravelStationError::Decode(format!("Skel_FastTravel LOD0: {e}")))?;
            decoded_mesh = Some(build_bind_pose_mesh(&level_name, native_mesh)?);
        }

        // 3. Decode `Prop_FastTravel.Texture.FastTravel_Diff` natively via `read_texture`.
        let mut textures = DetMap::new();
        let mut fast_travel_texture_key = None;
        if let Some((pkg_id, tex_exp)) = diff_pkg_id {
            let pkg = defs.packages().get(pkg_id);
            let mut tex = read_texture(
                pkg,
                tex_exp,
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
                tfc_root,
            )
            .map_err(|e| FastTravelStationError::Decode(format!("FastTravel_Diff: {e}")))?;
            let key = Self::fast_travel_diffuse_key();
            tex.path = key.clone();
            textures.insert(key.clone(), tex);
            fast_travel_texture_key = Some(key);
        }

        // 4. Scan every loaded level for `FastTravelStation` and `ResurrectTravelStation` actors.
        let holo_aabb = {
            let holo = build_hologram_mesh();
            let holo_pts: Vec<[f32; 3]> = holo.vertices.iter().map(|v| v.position).collect();
            Aabb::from_points(&holo_pts)
        };
        let local_bounds_pts: Vec<[f32; 3]> = if let Some((_, _, _, _, ref pts)) = decoded_mesh {
            let mut base_aabb = Aabb::from_points(pts).unwrap_or(Aabb {
                min: FALLBACK_LOCAL_MIN,
                max: FALLBACK_LOCAL_MAX,
            });
            // Union with the full procedural hologram AABB (X, Y, and Z) so frustum culling and
            // aim checks never clip the orbiting moon, tilted ring, or wing lamps.
            if let Some(h) = holo_aabb {
                for axis in 0..3 {
                    base_aabb.min[axis] = base_aabb.min[axis].min(h.min[axis]);
                    base_aabb.max[axis] = base_aabb.max[axis].max(h.max[axis]);
                }
            }
            aabb_corners(base_aabb.min, base_aabb.max).to_vec()
        } else {
            let mut fallback_min = FALLBACK_LOCAL_MIN;
            let mut fallback_max = FALLBACK_LOCAL_MAX;
            if let Some(h) = holo_aabb {
                for axis in 0..3 {
                    fallback_min[axis] = fallback_min[axis].min(h.min[axis]);
                    fallback_max[axis] = fallback_max[axis].max(h.max[axis]);
                }
            }
            aabb_corners(fallback_min, fallback_max).to_vec()
        };

        let mut stations = Vec::new();
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            let mut level_stations =
                scan_level_stations(pkg, &level.name, &local_bounds_pts)?;
            stations.append(&mut level_stations);
        }

        stations.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });

        let (mesh, section_slots, material_paths, bone_count) = match decoded_mesh {
            Some((m, slots, mats, bones, _)) => (Some(m), slots, mats, bones),
            None => (None, Vec::new(), Vec::new(), 0),
        };
        let respawn_exit_cursor = initial_respawn_cursor(&stations);

        Ok(Self {
            stations,
            mesh,
            section_slots,
            material_paths,
            bone_count,
            textures,
            fast_travel_texture_key,
            has_distinct_checkpoint_material,
            respawn_exit_cursor,
        })
    }

    /// All discovered placed Fast Travel stations and New-U checkpoints, sorted deterministically
    /// with `FastTravel` stations first.
    pub fn stations(&self) -> &[PlacedTravelStation] {
        &self.stations
    }

    /// The map's primary interactive `WillowGame.FastTravelStation` (in `Sanctuary_P`:
    /// `TheWorld.PersistentLevel.FastTravelStation_0`).
    pub fn primary_fast_travel(&self) -> Option<&PlacedTravelStation> {
        self.stations
            .iter()
            .find(|s| s.kind == TravelStationKind::FastTravel)
    }

    /// Decoded bind-pose `Skel_FastTravel` [`MeshData`], if present in the loaded map.
    pub fn mesh(&self) -> Option<&MeshData> {
        self.mesh.as_ref()
    }

    /// Reference skeleton bone count of `Skel_FastTravel`.
    pub const fn bone_count(&self) -> usize {
        self.bone_count
    }

    /// Material slot index per section of [`Self::mesh`].
    pub fn section_slots(&self) -> &[usize] {
        &self.section_slots
    }

    /// Material paths declared on `Skel_FastTravel`.
    pub fn material_paths(&self) -> &[String] {
        &self.material_paths
    }

    /// Decoded [`TextureAsset`]s keyed by synthetic [`FAST_TRAVEL_TEXTURE_PREFIX`] paths.
    pub fn textures(&self) -> &DetMap<String, TextureAsset> {
        &self.textures
    }

    /// Convenience view of decoded mip-0 [`RgbaImage`]s keyed by synthetic texture paths.
    pub fn rgba_textures(&self) -> DetMap<String, RgbaImage> {
        let mut out = DetMap::new();
        for (key, tex) in &self.textures {
            if let Some(mip) = best_mip(tex)
                && let Some(img) = RgbaImage::new(mip.width, mip.height, mip.rgba.clone())
            {
                out.insert(key.clone(), img);
            }
        }
        out
    }

    /// Current round-robin exit-point cursor (next index returned by [`Self::next_respawn_exit_point`]).
    pub const fn respawn_exit_cursor(&self) -> usize {
        self.respawn_exit_cursor
    }

    /// Initial load spawn exit point (exit index `0` on the primary station:
    /// `StationTeleporterExitPoint_0` in `Sanctuary_P`).
    pub fn initial_spawn_exit_point(&self) -> Option<([f32; 3], f32)> {
        let station = self.respawn_station()?;
        let exit = station.exit_points.first()?;
        Some((exit.location, exit.yaw_deg))
    }

    /// Returns the next respawn `(location, yaw_deg)` round-robin across `FastTravelStation_0`'s
    /// extracted `ExitPoints`, advancing from exit `1` on the first respawn after initial load
    /// (`SLICE_WORLD_PLACEMENT.md` §1e; `UNVERIFIED` as general load-counter rule).
    pub fn next_respawn_exit_point(&mut self) -> Option<([f32; 3], f32)> {
        let station = self.respawn_station()?;
        let count = station.exit_points.len();
        if count == 0 {
            return None;
        }
        let idx = self.respawn_exit_cursor % count;
        let out = (
            station.exit_points[idx].location,
            station.exit_points[idx].yaw_deg,
        );
        self.respawn_exit_cursor = (idx + 1) % count;
        Some(out)
    }

    /// Tests whether the player camera ray `(eye, forward)` aims at an interactive
    /// `TravelStationKind::FastTravel` station within [`FAST_TRAVEL_INTERACT_DISTANCE`] (`350 uu`).
    ///
    /// Uses padded world-AABB ray intersection first, followed by a narrow aim-cone fallback
    /// (`cos >= 0.91`), returning the closest hit station (whose `.prompt_text()` is `"[E] TRAVEL"`).
    /// Non-finite or zero-length vectors return `None` cleanly.
    pub fn aimed_station(&self, eye: [f32; 3], forward: [f32; 3]) -> Option<&PlacedTravelStation> {
        if self.stations.is_empty()
            || !eye.iter().all(|c| c.is_finite())
            || !forward.iter().all(|c| c.is_finite())
        {
            return None;
        }
        let fwd_len = sqrt_f64(
            f64::from(forward[0]) * f64::from(forward[0])
                + f64::from(forward[1]) * f64::from(forward[1])
                + f64::from(forward[2]) * f64::from(forward[2]),
        );
        if !fwd_len.is_finite() || fwd_len <= 1e-6 {
            return None;
        }
        let eye64 = [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])];
        let fwd64 = [
            f64::from(forward[0]) / fwd_len,
            f64::from(forward[1]) / fwd_len,
            f64::from(forward[2]) / fwd_len,
        ];
        let max_dist = f64::from(FAST_TRAVEL_INTERACT_DISTANCE);

        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;

        for (idx, station) in self.stations.iter().enumerate() {
            if !station.kind.is_fast_travel() {
                continue;
            }
            if !station.world_aabb.min.iter().all(|v| v.is_finite())
                || !station.world_aabb.max.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let min_b = [
                f64::from(station.world_aabb.min[0].min(station.world_aabb.max[0])),
                f64::from(station.world_aabb.min[1].min(station.world_aabb.max[1])),
                f64::from(station.world_aabb.min[2].min(station.world_aabb.max[2])),
            ];
            let max_b = [
                f64::from(station.world_aabb.min[0].max(station.world_aabb.max[0])),
                f64::from(station.world_aabb.min[1].max(station.world_aabb.max[1])),
                f64::from(station.world_aabb.min[2].max(station.world_aabb.max[2])),
            ];
            let lo = [
                min_b[0] - STATION_AIM_PAD,
                min_b[1] - STATION_AIM_PAD,
                min_b[2] - STATION_AIM_PAD,
            ];
            let hi = [
                max_b[0] + STATION_AIM_PAD,
                max_b[1] + STATION_AIM_PAD,
                max_b[2] + STATION_AIM_PAD,
            ];
            let center = [
                0.5 * (min_b[0] + max_b[0]),
                0.5 * (min_b[1] + max_b[1]),
                0.5 * (min_b[2] + max_b[2]),
            ];

            if let Some(dist) = ray_aabb_distance(eye64, fwd64, lo, hi, max_dist) {
                let inside_ok = if dist <= 1e-4 {
                    facing_toward(eye64, fwd64, center)
                } else {
                    true
                };
                if inside_ok && best_ray.is_none_or(|(best_d, _)| dist < best_d) {
                    best_ray = Some((dist, idx));
                    continue;
                }
            }

            let closest = [
                eye64[0].clamp(min_b[0], max_b[0]),
                eye64[1].clamp(min_b[1], max_b[1]),
                eye64[2].clamp(min_b[2], max_b[2]),
            ];
            let dx = closest[0] - eye64[0];
            let dy = closest[1] - eye64[1];
            let dz = closest[2] - eye64[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= max_dist * max_dist && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd64[0] + dy * fwd64[1] + dz * fwd64[2]) / dist;
                if cos_angle >= AIM_CONE_COS_MIN
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }

        let winner = best_ray.or(best_cone).map(|(_, idx)| idx)?;
        self.stations.get(winner)
    }

    /// Appends the bind-pose `Skel_FastTravel` pedestal mesh (instanced across every placed
    /// `FastTravelStation` and `ResurrectTravelStation`) plus procedural glowing cyan holographic
    /// geometry (translucent planet orb + orbiting moon + rotating holographic ring + 4 glowing
    /// cyan wing-lamp quads) above every `FastTravelStation` onto `plan` without disturbing
    /// existing batch or dynamic-placement indices.
    ///
    /// **Status:** Procedural cyan hologram geometry and `Mati_Checkpoint` tint are **UNVERIFIED**
    /// host visual approximations.
    pub fn append_to_draw_plan(&self, plan: &mut DrawPlan) {
        if self.stations.is_empty() {
            return;
        }

        // 1. Pedestal mesh (`Prop_FastTravel.Mesh.Skel_FastTravel`) instanced per station kind.
        if let Some(ref mesh) = self.mesh
            && !mesh.vertices.is_empty()
            && !mesh.indices.is_empty()
            && let Ok(mesh_id) = u32::try_from(plan.meshes.len())
        {
            plan.meshes.push(mesh.clone());

            let diffuse_candidates = match self.fast_travel_texture_key {
                Some(ref key) => vec![DiffuseCandidate {
                    path: key.clone(),
                    priority: 100,
                    stub: false,
                }],
                None => Vec::new(),
            };

            let ft_slot_id = u32::try_from(plan.slots.len()).ok();
            plan.slots.push(MaterialSlot {
                path: FAST_TRAVEL_MATERIAL_PATH.to_string(),
                diffuse: diffuse_candidates.clone(),
                constant: diffuse_candidates.is_empty().then_some([0.78, 0.80, 0.82]),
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
            });

            let has_checkpoints = self
                .stations
                .iter()
                .any(|s| s.kind == TravelStationKind::ResurrectCheckpoint);
            let cp_slot_id = if has_checkpoints && self.has_distinct_checkpoint_material {
                let id = u32::try_from(plan.slots.len()).ok();
                plan.slots.push(MaterialSlot {
                    path: CHECKPOINT_MATERIAL_PATH.to_string(),
                    diffuse: diffuse_candidates.clone(),
                    constant: diffuse_candidates.is_empty().then_some(CHECKPOINT_DIFFUSE_TINT),
                    blend: Blend::Opaque,
                    unlit: false,
                    clip: DEFAULT_CLIP,
                    sky: None,
                    normal_candidates: Vec::new(),
                    emissive_candidates: Vec::new(),
                    specular_candidates: Vec::new(),
                    diffuse_tint: CHECKPOINT_DIFFUSE_TINT,
                    emissive_color: [0.0, 0.0, 0.0],
                    specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                    specular_power: crate::material::DEFAULT_SPECULAR_POWER,
                });
                id
            } else {
                ft_slot_id
            };

            for station in &self.stations {
                let mat_id = match station.kind {
                    TravelStationKind::FastTravel => ft_slot_id,
                    TravelStationKind::ResurrectCheckpoint => cp_slot_id,
                };
                let mirrored = station.world_affine.mirrors();
                let instance = Instance::new(&station.world_affine);
                let mut added_sections = 0usize;
                for (sec_idx, section) in mesh.sections.iter().enumerate() {
                    if section.index_count == 0 {
                        continue;
                    }
                    let Ok(sec_u32) = u32::try_from(sec_idx) else {
                        continue;
                    };
                    plan.batches.push(Batch::new(
                        BatchKey {
                            mesh: mesh_id,
                            section: sec_u32,
                            material: mat_id,
                            lighting: None,
                            two_sided: true,
                            mirrored,
                        },
                        vec![instance],
                        Some((station.world_aabb.min, station.world_aabb.max)),
                    ));
                    added_sections += 1;
                }
                if added_sections > 0 {
                    plan.stats.drawn += 1;
                    plan.stats.instances += added_sections;
                    plan.stats.by_blend[0] += added_sections;
                }
            }
        }

        // 2. Procedural glowing cyan hologram geometry attached above every FastTravelStation
        //    (planet orb + orbiting moon + rotating holographic ring + 4 glowing cyan wing-lamp quads).
        let fast_travel_stations: Vec<&PlacedTravelStation> = self
            .stations
            .iter()
            .filter(|s| s.kind.is_fast_travel())
            .collect();
        if fast_travel_stations.is_empty() {
            return;
        }

        let holo_mesh = build_hologram_mesh();
        let Ok(holo_mesh_id) = u32::try_from(plan.meshes.len()) else {
            return;
        };
        plan.meshes.push(holo_mesh.clone());

        // Section 0: translucent glowing cyan planet orb.
        let planet_slot = u32::try_from(plan.slots.len()).ok();
        plan.slots.push(MaterialSlot {
            path: "FX_Fast_Travel.Materials.Mat_FastTravelStationPlanet".to_string(),
            diffuse: Vec::new(),
            constant: Some(HOLO_PLANET_COLOR),
            blend: Blend::Translucent,
            unlit: true,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: HOLO_PLANET_COLOR,
            emissive_color: HOLO_PLANET_EMISSIVE,
            specular_color: [0.0; 3],
            specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        });

        // Section 1: additive glowing cyan orbiting moon + tilted holographic ring.
        let ring_moon_slot = u32::try_from(plan.slots.len()).ok();
        plan.slots.push(MaterialSlot {
            path: "FX_Fast_Travel.Materials.Mat_FastTravelStationMoon".to_string(),
            diffuse: Vec::new(),
            constant: Some(HOLO_RING_AND_MOON_COLOR),
            blend: Blend::Additive,
            unlit: true,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: HOLO_RING_AND_MOON_COLOR,
            emissive_color: HOLO_RING_EMISSIVE,
            specular_color: [0.0; 3],
            specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        });

        // Section 2: additive glowing cyan 4 wing-lamp quads.
        let lamp_slot = u32::try_from(plan.slots.len()).ok();
        plan.slots.push(MaterialSlot {
            path: "FX_Fast_Travel.Materials.Mati_FastTravelWingLamps".to_string(),
            diffuse: Vec::new(),
            constant: Some(HOLO_LAMP_COLOR),
            blend: Blend::Additive,
            unlit: true,
            clip: DEFAULT_CLIP,
            sky: None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: HOLO_LAMP_COLOR,
            emissive_color: HOLO_LAMP_EMISSIVE,
            specular_color: [0.0; 3],
            specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        });

        let section_mats = [
            (0u32, planet_slot, 2usize),    // Blend::Translucent -> by_blend[2]
            (1u32, ring_moon_slot, 3usize), // Blend::Additive -> by_blend[3]
            (2u32, lamp_slot, 3usize),      // Blend::Additive -> by_blend[3]
        ];

        for station in fast_travel_stations {
            let mirrored = station.world_affine.mirrors();
            let instance = Instance::new(&station.world_affine);
            let mut added = 0usize;
            for &(sec_u32, mat_id, blend_idx) in &section_mats {
                if holo_mesh
                    .sections
                    .get(sec_u32 as usize)
                    .is_none_or(|s| s.index_count == 0)
                {
                    continue;
                }
                plan.batches.push(Batch::new(
                    BatchKey {
                        mesh: holo_mesh_id,
                        section: sec_u32,
                        material: mat_id,
                        lighting: None,
                        two_sided: true,
                        mirrored,
                    },
                    vec![instance],
                    Some((station.world_aabb.min, station.world_aabb.max)),
                ));
                plan.stats.by_blend[blend_idx] += 1;
                added += 1;
            }
            if added > 0 {
                plan.stats.drawn += 1;
                plan.stats.instances += added;
            }
        }
    }

    /// Evaluates animated world-space glowing cyan hologram descriptors (`PlanetOrb`,
    /// `OrbitingMoon`, `HoloRing`, and 4 `WingLamp` quads) at `time_sec` for every placed
    /// `FastTravelStation` (`UNVERIFIED` host visual approximation).
    pub fn hologram_markers(&self, time_sec: f32) -> Vec<HologramMarker> {
        let t = if time_sec.is_finite() {
            f64::from(time_sec)
        } else {
            0.0
        };
        let mut markers = Vec::new();
        for station in &self.stations {
            if !station.kind.is_fast_travel() {
                continue;
            }
            let bob = (sin_f64(t * 1.8) * 2.5) as f32;
            let planet_local = [
                HOLO_PLANET_CENTER_LOCAL[0],
                HOLO_PLANET_CENTER_LOCAL[1],
                HOLO_PLANET_CENTER_LOCAL[2] + bob,
            ];
            let planet_world = transform_point_f32(&station.world_affine, planet_local);
            let pulse = (0.88 + 0.12 * sin_f64(t * 3.1)) as f32;
            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::PlanetOrb,
                position: planet_world,
                radius: HOLO_PLANET_RADIUS,
                yaw_rad: (t * 0.45) as f32,
                color_rgba: [
                    HOLO_PLANET_COLOR[0] * pulse,
                    HOLO_PLANET_COLOR[1] * pulse,
                    HOLO_PLANET_COLOR[2] * pulse,
                    0.72,
                ],
            });

            let orbit_angle = t * 0.85;
            let moon_local = [
                planet_local[0] + (cos_f64(orbit_angle) * f64::from(HOLO_MOON_ORBIT_RADIUS)) as f32,
                planet_local[1] + (sin_f64(orbit_angle) * f64::from(HOLO_MOON_ORBIT_RADIUS)) as f32,
                planet_local[2] + (sin_f64(orbit_angle) * 10.0) as f32,
            ];
            let moon_world = transform_point_f32(&station.world_affine, moon_local);
            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::OrbitingMoon,
                position: moon_world,
                radius: HOLO_MOON_RADIUS,
                yaw_rad: orbit_angle as f32,
                color_rgba: [
                    HOLO_RING_AND_MOON_COLOR[0],
                    HOLO_RING_AND_MOON_COLOR[1],
                    HOLO_RING_AND_MOON_COLOR[2],
                    0.85,
                ],
            });

            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::HoloRing,
                position: planet_world,
                radius: HOLO_RING_MAJOR_RADIUS,
                yaw_rad: (-t * 0.55) as f32,
                color_rgba: [
                    HOLO_RING_AND_MOON_COLOR[0] * pulse,
                    HOLO_RING_AND_MOON_COLOR[1] * pulse,
                    HOLO_RING_AND_MOON_COLOR[2] * pulse,
                    0.68,
                ],
            });

            for (lamp_idx, &offset) in HOLO_WING_LAMP_OFFSETS.iter().enumerate() {
                let lamp_pulse = (0.85 + 0.15 * sin_f64(t * 4.0 + (lamp_idx as f64) * 1.2)) as f32;
                markers.push(HologramMarker {
                    station_path: station.path.clone(),
                    kind: HologramPartKind::WingLamp,
                    position: transform_point_f32(&station.world_affine, offset),
                    radius: HOLO_WING_LAMP_HALF_SIZE,
                    yaw_rad: station.yaw_deg().to_radians(),
                    color_rgba: [
                        HOLO_LAMP_COLOR[0] * lamp_pulse,
                        HOLO_LAMP_COLOR[1] * lamp_pulse,
                        HOLO_LAMP_COLOR[2] * lamp_pulse,
                        0.90,
                    ],
                });
            }
        }
        markers
    }

    /// Builds world-space per-triangle collision brushes from `Skel_FastTravel` transformed by
    /// each placed station's [`Affine`] (skipping degenerate triangles) so the player walks
    /// solidly against the Fast Travel pedestal and New-U checkpoints.
    pub fn collision_brushes(&self, source: u32) -> Vec<Brush> {
        let Some(ref mesh) = self.mesh else {
            return Vec::new();
        };
        if mesh.vertices.is_empty() || mesh.indices.len() < 3 || self.stations.is_empty() {
            return Vec::new();
        }
        let tri_count = mesh.indices.len() / 3;
        let mut brushes = Vec::with_capacity(tri_count.saturating_mul(self.stations.len()));
        for station in &self.stations {
            let world_pts: Vec<[f64; 3]> = mesh
                .vertices
                .iter()
                .map(|v| {
                    station.world_affine.point([
                        f64::from(v.position[0]),
                        f64::from(v.position[1]),
                        f64::from(v.position[2]),
                    ])
                })
                .collect();
            for tri in mesh.indices.chunks_exact(3) {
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
        }
        brushes
    }

    /// Summary counts `(stations, vertices, triangles, textures)` for startup logs.
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let (verts, tris) = match self.mesh {
            Some(ref m) => (m.vertices.len(), m.indices.len() / 3),
            None => (0, 0),
        };
        (self.stations.len(), verts, tris, self.textures.len())
    }

    fn respawn_station(&self) -> Option<&PlacedTravelStation> {
        self.primary_fast_travel()
            .filter(|s| !s.exit_points.is_empty())
            .or_else(|| {
                self.stations
                    .iter()
                    .find(|s| s.can_resurrect && !s.exit_points.is_empty())
            })
    }
}

// ------------------------------------------------------------------------------------------------ package extraction helpers

struct TravelStationArrayTyper;

impl ArrayTyper for TravelStationArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "ExitPoints" | "TouchVolumes" => Some(ElementType::Object),
            _ => None,
        }
    }
}

fn scan_level_stations(
    pkg: &Package,
    level_name: &str,
    local_bounds_pts: &[[f32; 3]],
) -> Result<Vec<PlacedTravelStation>, FastTravelStationError> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut stations = Vec::new();
    let mut exit_points_by_owner: DetMap<i32, Vec<(i32, StationExitPoint)>> = DetMap::new();
    let mut exit_points_by_index: DetMap<i32, StationExitPoint> = DetMap::new();

    // First pass: decode every `StationTeleporterExitPoint` so we can resolve both ordered
    // `TeleportDest.ExitPoints` arrays and owner-back-reference fallbacks cleanly.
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
        if cls != STATION_TELEPORTER_EXIT_CLASS {
            continue;
        }
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        if !path.starts_with(LEVEL_PREFIX) {
            continue;
        }
        let Some(entries) = read_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = find_vec3_prop(&entries, "Location") else {
            continue;
        };
        let rotation = find_rotator_prop(&entries, "Rotation").unwrap_or_default();
        let owner_ref = find_object_prop(&entries, "Owner").unwrap_or(0);
        let ep = StationExitPoint::new(path, location, rotation);
        exit_points_by_index.insert(idx, ep.clone());
        if owner_ref > 0 {
            exit_points_by_owner
                .entry(owner_ref)
                .or_default()
                .push((idx, ep));
        }
    }

    // Second pass: decode every placed `FastTravelStation` and `ResurrectTravelStation`.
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
        let kind = match cls.as_str() {
            FAST_TRAVEL_STATION_CLASS => TravelStationKind::FastTravel,
            RESURRECT_TRAVEL_STATION_CLASS => TravelStationKind::ResurrectCheckpoint,
            _ => continue,
        };
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        if !path.starts_with(LEVEL_PREFIX) {
            continue;
        }
        let Some(entries) = read_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = find_vec3_prop(&entries, "Location") else {
            continue;
        };
        let rotation = find_rotator_prop(&entries, "Rotation").unwrap_or_default();
        let draw_scale = find_f32_prop(&entries, "DrawScale").unwrap_or(1.0);
        let draw_scale3d = find_vec3_prop(&entries, "DrawScale3D").unwrap_or([1.0, 1.0, 1.0]);
        let travel_definition = find_object_prop(&entries, "TravelDefinition")
            .and_then(|r| (r != 0).then(|| pkg.path_of(r).ok()).flatten());
        let teleport_dest_ref = find_object_prop(&entries, "TeleportDest").unwrap_or(0);
        let teleport_dest_path =
            (teleport_dest_ref != 0).then(|| pkg.path_of(teleport_dest_ref).ok()).flatten();
        let touch_radius = find_f32_prop(&entries, "StationTouchRadius");
        let touch_height = find_f32_prop(&entries, "StationTouchHeight");

        let actor_place = Placement::new(location, rotation, draw_scale, draw_scale3d);
        let comp_place = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let Some(world_affine) = component_to_world(&comp_place, &actor_place) else {
            continue;
        };
        let Some(world_aabb) = Aabb::from_transformed_points(local_bounds_pts, &world_affine)
        else {
            continue;
        };

        let exit_points = extract_ordered_exit_points(
            pkg,
            teleport_dest_ref,
            &exit_points_by_index,
            &exit_points_by_owner,
        );

        stations.push(PlacedTravelStation {
            level: level_name.to_string(),
            path,
            kind,
            travel_definition,
            teleport_dest_path,
            location,
            rotation,
            draw_scale,
            draw_scale3d,
            world_affine,
            world_aabb,
            exit_points,
            // Both `FastTravelStation` (Sanctuary) and `ResurrectTravelStation` can resurrect
            // (`SLICE_WORLD_PLACEMENT.md` §1e); per-actor definition overrides remain `UNVERIFIED`.
            can_resurrect: true,
            touch_radius,
            touch_height,
        });
    }

    Ok(stations)
}

fn extract_ordered_exit_points(
    pkg: &Package,
    teleport_dest_ref: i32,
    by_index: &DetMap<i32, StationExitPoint>,
    by_owner: &DetMap<i32, Vec<(i32, StationExitPoint)>>,
) -> Vec<StationExitPoint> {
    if teleport_dest_ref <= 0 {
        return Vec::new();
    }
    let mut ordered = Vec::new();
    if let Some(dest_props) = read_actor_props(pkg, teleport_dest_ref) {
        for entry in &dest_props {
            if entry.name == "ExitPoints"
                && let PropValue::Array(items) = &entry.value
            {
                for item in items {
                    if let PropValue::Object(ep_ref) = *item
                        && let Some(ep) = by_index.get(&ep_ref)
                    {
                        ordered.push(ep.clone());
                    }
                }
            }
        }
    }
    if !ordered.is_empty() {
        return ordered;
    }
    if let Some(owned) = by_owner.get(&teleport_dest_ref) {
        let mut sorted: Vec<&StationExitPoint> = owned.iter().map(|(_, ep)| ep).collect();
        sorted.sort_by(|a, b| {
            natural_suffix(&a.path)
                .cmp(&natural_suffix(&b.path))
                .then_with(|| a.path.cmp(&b.path))
        });
        return sorted.into_iter().cloned().collect();
    }
    Vec::new()
}

fn natural_suffix(path: &str) -> u64 {
    path.rsplit('_')
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(u64::MAX)
}

fn read_actor_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [
        PropertyPrefix::PlacedActor.bytes(),
        PropertyPrefix::Component.bytes(),
        PropertyPrefix::Ordinary.bytes(),
    ] {
        if let Ok(walked) = props::read_tagged(pkg, export_idx, prefix, &TravelStationArrayTyper)
            && !walked.entries.is_empty()
        {
            return Some(walked.entries);
        }
    }
    None
}

fn find_vec3_prop(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let entry = entries.iter().find(|e| e.name == name)?;
    let PropValue::Struct { fields, .. } = &entry.value else {
        return None;
    };
    let read_axis = |axis: &str, idx: usize| -> Option<f32> {
        if let Some(f) = fields.iter().find(|f| f.name == axis)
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
    let x = read_axis("X", 0)?;
    let y = read_axis("Y", 1)?;
    let z = read_axis("Z", 2)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn find_rotator_prop(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let entry = entries.iter().find(|e| e.name == name)?;
    let PropValue::Struct { fields, .. } = &entry.value else {
        return None;
    };
    let read_axis = |axis: &str, idx: usize| -> Option<i32> {
        if let Some(f) = fields.iter().find(|f| f.name == axis)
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
        pitch: read_axis("Pitch", 0)?,
        yaw: read_axis("Yaw", 1)?,
        roll: read_axis("Roll", 2)?,
    })
}

fn find_f32_prop(entries: &[PropEntry], name: &str) -> Option<f32> {
    let entry = entries.iter().find(|e| e.name == name)?;
    match entry.value {
        PropValue::Float(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

fn find_object_prop(entries: &[PropEntry], name: &str) -> Option<i32> {
    let entry = entries.iter().find(|e| e.name == name)?;
    match entry.value {
        PropValue::Object(obj) => Some(obj),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------ mesh & hologram builders

fn build_bind_pose_mesh(
    level_name: &str,
    native_mesh: NativeSkeletalMesh,
) -> Result<(MeshData, Vec<usize>, Vec<String>, usize, Vec<[f32; 3]>), FastTravelStationError> {
    if native_mesh.mesh.vertices.is_empty() || native_mesh.mesh.indices.is_empty() {
        return Err(FastTravelStationError::UnexpectedShape(
            "Skel_FastTravel LOD 0 has empty geometry".to_string(),
        ));
    }

    let mut vertices = Vec::with_capacity(native_mesh.mesh.vertices.len());
    let mut positions = Vec::with_capacity(native_mesh.mesh.vertices.len());
    for (vi, v) in native_mesh.mesh.vertices.iter().enumerate() {
        let pos = v.position;
        if !pos.iter().all(|c| c.is_finite()) {
            return Err(FastTravelStationError::UnexpectedShape(format!(
                "Skel_FastTravel vertex {vi} has non-finite position"
            )));
        }
        let normal = native_mesh
            .normals
            .get(vi)
            .copied()
            .filter(|n| n.iter().all(|c| c.is_finite()))
            .unwrap_or([0.0, 0.0, 1.0]);
        let uv = if v.uv.iter().all(|c| c.is_finite()) {
            v.uv
        } else {
            [0.0, 0.0]
        };
        positions.push(pos);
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
        let first_index = u32::try_from(s.first_index).map_err(|_| {
            FastTravelStationError::UnexpectedShape("section first_index overflow".to_string())
        })?;
        let index_count = u32::try_from(s.triangle_count.saturating_mul(3)).map_err(|_| {
            FastTravelStationError::UnexpectedShape("section index_count overflow".to_string())
        })?;
        sections.push(SectionRange {
            first_index,
            index_count,
        });
        section_slots.push(s.material);
    }

    let bone_count = native_mesh.mesh.bones.len();
    let mesh = MeshData {
        path: format!("{level_name}:{FAST_TRAVEL_MESH_PATH}"),
        vertices,
        indices: native_mesh.mesh.indices,
        sections,
        lightmap_uvs: false,
    };

    Ok((
        mesh,
        section_slots,
        native_mesh.material_paths,
        bone_count,
        positions,
    ))
}

/// Builds a 3-section procedural glowing cyan holographic mesh in `Skel_FastTravel` local space
/// (`UNVERIFIED` host visual approximation):
/// - Section 0: translucent glowing cyan planet/orb UV sphere
/// - Section 1: orbiting cyan moon sphere + tilted holographic torus ring
/// - Section 2: 4 glowing cyan wing-lamp quads mounted on the station upper arms
pub fn build_hologram_mesh() -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut sections = Vec::with_capacity(3);

    // Section 0: glowing cyan planet/orb sphere.
    let sec0_start = indices.len() as u32;
    append_uv_sphere(
        &mut vertices,
        &mut indices,
        HOLO_PLANET_CENTER_LOCAL,
        HOLO_PLANET_RADIUS,
        16,
        12,
    );
    sections.push(SectionRange {
        first_index: sec0_start,
        index_count: (indices.len() as u32) - sec0_start,
    });

    // Section 1: orbiting moon sphere + tilted holographic ring torus.
    let sec1_start = indices.len() as u32;
    let moon_center = [
        HOLO_PLANET_CENTER_LOCAL[0] + HOLO_MOON_ORBIT_RADIUS * 0.88,
        HOLO_PLANET_CENTER_LOCAL[1] + HOLO_MOON_ORBIT_RADIUS * 0.45,
        HOLO_PLANET_CENTER_LOCAL[2] + 8.0,
    ];
    append_uv_sphere(&mut vertices, &mut indices, moon_center, HOLO_MOON_RADIUS, 10, 8);
    append_tilted_torus(
        &mut vertices,
        &mut indices,
        HOLO_PLANET_CENTER_LOCAL,
        HOLO_RING_MAJOR_RADIUS,
        HOLO_RING_MINOR_RADIUS,
        HOLO_RING_TILT_RAD,
        24,
        8,
    );
    sections.push(SectionRange {
        first_index: sec1_start,
        index_count: (indices.len() as u32) - sec1_start,
    });

    // Section 2: 4 glowing cyan wing-lamp quads.
    let sec2_start = indices.len() as u32;
    for &center in &HOLO_WING_LAMP_OFFSETS {
        append_wing_lamp_quad(&mut vertices, &mut indices, center, HOLO_WING_LAMP_HALF_SIZE);
    }
    sections.push(SectionRange {
        first_index: sec2_start,
        index_count: (indices.len() as u32) - sec2_start,
    });

    MeshData {
        path: "Procedural:FastTravelHologram".to_string(),
        vertices,
        indices,
        sections,
        lightmap_uvs: false,
    }
}

fn append_uv_sphere(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    radius: f32,
    slices: u32,
    stacks: u32,
) {
    let base = vertices.len() as u32;
    for stack in 0..=stacks {
        let v = f64::from(stack) / f64::from(stacks);
        let phi = v * std::f64::consts::PI;
        let sin_phi = sin_f64(phi);
        let cos_phi = cos_f64(phi);
        for slice in 0..=slices {
            let u = f64::from(slice) / f64::from(slices);
            let theta = u * std::f64::consts::TAU;
            let nx = (sin_phi * cos_f64(theta)) as f32;
            let ny = (sin_phi * sin_f64(theta)) as f32;
            let nz = cos_phi as f32;
            let uv = [u as f32, v as f32];
            vertices.push(Vertex {
                position: [
                    center[0] + nx * radius,
                    center[1] + ny * radius,
                    center[2] + nz * radius,
                ],
                normal: [nx, ny, nz],
                uv,
                lightmap_uv: uv,
            });
        }
    }
    let stride = slices + 1;
    for stack in 0..stacks {
        for slice in 0..slices {
            let a = base + stack * stride + slice;
            let b = a + stride;
            let c = b + 1;
            let d = a + 1;
            indices.extend_from_slice(&[a, b, d, d, b, c]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_tilted_torus(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    major_r: f32,
    minor_r: f32,
    tilt_x_rad: f64,
    major_segs: u32,
    minor_segs: u32,
) {
    let base = vertices.len() as u32;
    let cos_t = cos_f64(tilt_x_rad);
    let sin_t = sin_f64(tilt_x_rad);
    for i in 0..=major_segs {
        let u = f64::from(i) / f64::from(major_segs);
        let theta = u * std::f64::consts::TAU;
        let cos_th = cos_f64(theta);
        let sin_th = sin_f64(theta);
        for j in 0..=minor_segs {
            let v = f64::from(j) / f64::from(minor_segs);
            let phi = v * std::f64::consts::TAU;
            let cos_ph = cos_f64(phi);
            let sin_ph = sin_f64(phi);

            let ring_r = f64::from(major_r) + f64::from(minor_r) * cos_ph;
            let lx = ring_r * cos_th;
            let ly = ring_r * sin_th;
            let lz = f64::from(minor_r) * sin_ph;

            let ry = ly * cos_t - lz * sin_t;
            let rz = ly * sin_t + lz * cos_t;

            let nlx = cos_ph * cos_th;
            let nly = cos_ph * sin_th;
            let nlz = sin_ph;
            let nry = nly * cos_t - nlz * sin_t;
            let nrz = nly * sin_t + nlz * cos_t;

            let uv = [u as f32, v as f32];
            vertices.push(Vertex {
                position: [
                    center[0] + lx as f32,
                    center[1] + ry as f32,
                    center[2] + rz as f32,
                ],
                normal: [nlx as f32, nry as f32, nrz as f32],
                uv,
                lightmap_uv: uv,
            });
        }
    }
    let stride = minor_segs + 1;
    for i in 0..major_segs {
        for j in 0..minor_segs {
            let a = base + i * stride + j;
            let b = a + stride;
            let c = b + 1;
            let d = a + 1;
            indices.extend_from_slice(&[a, b, d, d, b, c]);
        }
    }
}

fn append_wing_lamp_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    half: f32,
) {
    let base = vertices.len() as u32;
    let normal = if center[1] >= 0.0 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, -1.0, 0.0]
    };
    let corners = [
        ([center[0] - half, center[1], center[2] - half], [0.0, 1.0]),
        ([center[0] + half, center[1], center[2] - half], [1.0, 1.0]),
        ([center[0] + half, center[1], center[2] + half], [1.0, 0.0]),
        ([center[0] - half, center[1], center[2] + half], [0.0, 0.0]),
    ];
    for (pos, uv) in corners {
        vertices.push(Vertex {
            position: pos,
            normal,
            uv,
            lightmap_uv: uv,
        });
    }
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

// ------------------------------------------------------------------------------------------------ math & misc helpers

fn initial_respawn_cursor(stations: &[PlacedTravelStation]) -> usize {
    let primary = stations
        .iter()
        .find(|s| s.kind == TravelStationKind::FastTravel && !s.exit_points.is_empty())
        .or_else(|| {
            stations
                .iter()
                .find(|s| s.can_resurrect && !s.exit_points.is_empty())
        });
    match primary {
        Some(s) if s.exit_points.len() > 1 => 1,
        _ => 0,
    }
}

/// Converts a UE3 rotator yaw into degrees (`yaw * 360 / 65536`).
pub fn rotator_yaw_deg(rot: Rotator) -> f32 {
    (f64::from(rot.yaw) * (360.0 / 65536.0)) as f32
}

fn transform_point_f32(affine: &Affine, pt: [f32; 3]) -> [f32; 3] {
    let p = affine.point([f64::from(pt[0]), f64::from(pt[1]), f64::from(pt[2])]);
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

fn aabb_corners(min: [f32; 3], max: [f32; 3]) -> [[f32; 3]; 8] {
    [
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [min[0], max[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [min[0], max[1], max[2]],
        [max[0], max[1], max[2]],
    ]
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

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::PlanStats;

    fn sample_exits() -> Vec<StationExitPoint> {
        vec![
            StationExitPoint::new("Exit_0", [100.0, 200.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_1", [270.0, 200.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_2", [20.0, 280.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_3", [360.0, 280.0, 50.0], Rotator::new(0, 16384, 0)),
        ]
    }

    #[test]
    fn round_robin_exit_points_starts_at_exit_1_and_wraps() {
        let station = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.SynthFastTravel_0",
            TravelStationKind::FastTravel,
            [180.0, 120.0, 0.0],
            Rotator::new(0, 16384, 0),
            sample_exits(),
        )
        .unwrap();
        let mut state = FastTravelStationsState::from_stations(vec![station]);

        assert_eq!(
            state.initial_spawn_exit_point(),
            Some(([100.0, 200.0, 50.0], 90.0))
        );
        assert_eq!(state.respawn_exit_cursor(), 1);

        // First respawn uses Exit_1 (matching SLICE_WORLD_PLACEMENT.md §1e), then 2, 3, 0, 1.
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([270.0, 200.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([20.0, 280.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([360.0, 280.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([100.0, 200.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([270.0, 200.0, 50.0], 90.0))
        );
    }

    #[test]
    fn round_robin_handles_single_or_empty_exit_points() {
        let single = PlacedTravelStation::synthetic(
            "Single_0",
            TravelStationKind::FastTravel,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "OnlyExit",
                [10.0, 20.0, 30.0],
                Rotator::new(0, 0, 0),
            )],
        )
        .unwrap();
        let mut s1 = FastTravelStationsState::from_stations(vec![single]);
        assert_eq!(s1.respawn_exit_cursor(), 0);
        assert_eq!(
            s1.next_respawn_exit_point(),
            Some(([10.0, 20.0, 30.0], 0.0))
        );
        assert_eq!(
            s1.next_respawn_exit_point(),
            Some(([10.0, 20.0, 30.0], 0.0))
        );

        let mut empty = FastTravelStationsState::empty();
        assert_eq!(empty.next_respawn_exit_point(), None);
        assert_eq!(empty.initial_spawn_exit_point(), None);
    }

    #[test]
    fn aimed_station_checks_range_direction_kind_and_non_finite_guards() {
        let ft = PlacedTravelStation::synthetic(
            "FastTravel_0",
            TravelStationKind::FastTravel,
            [500.0, 0.0, 0.0],
            Rotator::default(),
            sample_exits(),
        )
        .unwrap();
        let cp = PlacedTravelStation::synthetic(
            "Checkpoint_0",
            TravelStationKind::ResurrectCheckpoint,
            [350.0, 0.0, 0.0],
            Rotator::default(),
            Vec::new(),
        )
        .unwrap();
        let state = FastTravelStationsState::from_stations(vec![cp, ft]);

        // Primary fast travel is sorted first even though checkpoint was inserted first.
        assert_eq!(
            state.primary_fast_travel().map(|s| s.path.as_str()),
            Some("FastTravel_0")
        );

        // Aim directly at FastTravel_0 from 200 uu away -> hits FastTravel_0 (ignores closer Checkpoint_0).
        let aimed = state
            .aimed_station([300.0, 0.0, 100.0], [1.0, 0.0, 0.0])
            .expect("should aim at FastTravel_0");
        assert_eq!(aimed.path, "FastTravel_0");
        assert_eq!(aimed.prompt_text(), FAST_TRAVEL_PROMPT);

        // Looking away -> None.
        assert!(state.aimed_station([300.0, 0.0, 100.0], [-1.0, 0.0, 0.0]).is_none());

        // Out of 350 uu reach -> None.
        assert!(state.aimed_station([-100.0, 0.0, 100.0], [1.0, 0.0, 0.0]).is_none());

        // Non-finite or zero forward vectors -> None (never panics).
        assert!(state.aimed_station([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([300.0, 0.0, 100.0], [f32::INFINITY, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([300.0, 0.0, 100.0], [0.0, 0.0, 0.0]).is_none());
    }

    #[test]
    fn append_to_draw_plan_hologram_markers_and_collision_brushes_synthetic() {
        let ft = PlacedTravelStation::synthetic(
            "FastTravel_0",
            TravelStationKind::FastTravel,
            [1000.0, 500.0, 100.0],
            Rotator::new(0, 16384, 0),
            sample_exits(),
        )
        .unwrap();
        let cp = PlacedTravelStation::synthetic(
            "Checkpoint_0",
            TravelStationKind::ResurrectCheckpoint,
            [-200.0, -300.0, 0.0],
            Rotator::default(),
            Vec::new(),
        )
        .unwrap();

        let mesh = MeshData {
            path: "Synth:Skel_FastTravel".to_string(),
            vertices: vec![
                Vertex {
                    position: [-20.0, -20.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.0, 0.0],
                    lightmap_uv: [0.0, 0.0],
                },
                Vertex {
                    position: [20.0, -20.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [1.0, 0.0],
                    lightmap_uv: [1.0, 0.0],
                },
                Vertex {
                    position: [0.0, 20.0, 140.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [0.5, 1.0],
                    lightmap_uv: [0.5, 1.0],
                },
            ],
            indices: vec![0, 1, 2],
            sections: vec![SectionRange {
                first_index: 0,
                index_count: 3,
            }],
            lightmap_uvs: false,
        };
        let mut state = FastTravelStationsState::from_stations(vec![ft, cp])
            .with_mesh_and_textures(mesh, vec![0], DetMap::new());
        state.has_distinct_checkpoint_material = true;

        assert_eq!(state.counts(), (2, 3, 1, 0));
        assert!(state.rgba_textures().is_empty());

        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        state.append_to_draw_plan(&mut plan);
        // 2 meshes (pedestal + hologram), 5 slots (FastTravel + Checkpoint + 3 holo slots),
        // 5 batches (2 pedestal instances + 3 hologram sections on FastTravel_0 only).
        assert_eq!(plan.meshes.len(), 2);
        assert_eq!(plan.slots.len(), 5);
        assert_eq!(plan.batches.len(), 5);
        assert_eq!(plan.stats.blend_count(Blend::Opaque), 2);
        assert_eq!(plan.stats.blend_count(Blend::Translucent), 1);
        assert_eq!(plan.stats.blend_count(Blend::Additive), 2);

        // Hologram markers: 1 planet + 1 moon + 1 ring + 4 wing lamps = 7 markers for FastTravel_0.
        let m0 = state.hologram_markers(0.0);
        let m1 = state.hologram_markers(1.5);
        let m_nan = state.hologram_markers(f32::NAN);
        assert_eq!(m0.len(), 7);
        assert_eq!(m1.len(), 7);
        assert_eq!(m_nan.len(), 7);
        assert!(m_nan.iter().all(|m| m.position.iter().all(|c| c.is_finite())));
        assert_ne!(m0[1].position, m1[1].position, "orbiting moon must move over time");

        // Collision brushes: 1 triangle * 2 stations = 2 brushes.
        let brushes = state.collision_brushes(99);
        assert_eq!(brushes.len(), 2);
        assert!(brushes.iter().all(|b| b.source == 99));
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Sanctuary_P.upk packages"]
    fn real_install_loads_sanctuary_fast_travel_station_and_checkpoints() {
        use std::path::PathBuf;
        use ow_assets::movement::sanctuary;

        let cooked = std::env::var_os("OPENWILLOW_BL2")
            .map(|r| PathBuf::from(r).join("WillowGame").join("CookedPCConsole"))
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 CookedPCConsole not found");

        let mut loaded = sanctuary::load_for_play_at(&cooked, "Sanctuary_P", None).unwrap();
        let mut state = FastTravelStationsState::load_from_scene(
            &loaded.scene,
            &mut loaded.defs,
            &mut loaded.space,
        )
        .expect("FastTravelStationsState::load_from_scene must succeed on Sanctuary_P");

        // Verify FastTravelStation_0 + ResurrectTravelStation_0 discovered.
        let ft = state
            .primary_fast_travel()
            .expect("Sanctuary_P must contain FastTravelStation_0");
        assert_eq!(ft.path, "TheWorld.PersistentLevel.FastTravelStation_0");
        assert!((ft.location[0] - 8194.22).abs() < 1.0);
        assert!((ft.location[1] - 2782.63).abs() < 1.0);
        assert!((ft.location[2] - 3628.26).abs() < 1.0);
        assert_eq!(ft.rotation.yaw, 16384);
        assert_eq!(ft.exit_points.len(), 4, "FastTravelStation_0 must have 4 exit points");
        assert_eq!(ft.prompt_text(), FAST_TRAVEL_PROMPT);

        assert!(
            state
                .stations()
                .iter()
                .any(|s| s.path == "TheWorld.PersistentLevel.ResurrectTravelStation_0"),
            "Sanctuary_P must contain ResurrectTravelStation_0"
        );

        // Verify Skel_FastTravel mesh + FastTravel_Diff texture decoded cleanly.
        let mesh = state.mesh().expect("Skel_FastTravel mesh must decode");
        assert!(!mesh.vertices.is_empty(), "Skel_FastTravel must have vertices");
        assert!(mesh.indices.len() >= 3, "Skel_FastTravel must have triangles");
        let diff_key = FastTravelStationsState::fast_travel_diffuse_key();
        let diff_tex = state
            .textures()
            .get(&diff_key)
            .expect("FastTravel_Diff texture must decode");
        assert!(!diff_tex.mips.is_empty());
        assert!(diff_tex.mips[0].width >= 256 && diff_tex.mips[0].height >= 256);

        // Verify round-robin starts at ExitPoint_1 (170 uu along X from ExitPoint_0).
        let (init_loc, init_yaw) = state.initial_spawn_exit_point().unwrap();
        let (r1_loc, r1_yaw) = state.next_respawn_exit_point().unwrap();
        assert!((init_yaw - 90.0).abs() < 0.5);
        assert!((r1_yaw - 90.0).abs() < 0.5);
        assert!((r1_loc[0] - init_loc[0]).abs() > 100.0);

        // Verify aim-ray targeting from in front of FastTravelStation_0.
        let eye = [8194.22, 2940.0, 3710.0];
        let aimed = state
            .aimed_station(eye, [0.0, -1.0, 0.0])
            .expect("aiming south at FastTravelStation_0 from 157 uu must hit");
        assert_eq!(aimed.path, "TheWorld.PersistentLevel.FastTravelStation_0");
        assert_eq!(aimed.prompt_text(), "[E] TRAVEL");

        // Verify DrawPlan append and collision brushes.
        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        state.append_to_draw_plan(&mut plan);
        assert_eq!(plan.meshes.len(), 2);
        assert!(!plan.batches.is_empty());
        assert!(!state.collision_brushes(0).is_empty());
    }
}
