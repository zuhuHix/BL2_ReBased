//! Owner: lane P1-FAST-TRAVEL-STATION-AND-MENU (extended by Q1-ACCURATE-FAST-TRAVEL-STATION,
//! WB2-MULTIMAP-FAST-TRAVEL-AND-CARRYOVER, WG1-MULTIMAP-FAST-TRAVEL-STREAMING,
//! PHASE-B1-OPENING-MAPS, STORY-B3-LEVEL-TRAVEL-PORTALS-CARRYOVER,
//! W1-SANCTUARY-SLICE-FT, WD-9-FAST-TRAVEL-ARRIVAL-KISMET).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room discovery, native `Prop_FastTravel.Mesh.Skel_FastTravel` skeletal mesh decode,
//! deployed `"FastTravel_Open_idle"` and closed `"FastTravel_Closed_idle"` pose skinning via
//! `Anim_FastTravel.Animations.Anim_FastTravel`, exact posed `SkeletalMeshSocket` extraction
//! (`FX_Player1Projector..4Projector`, `FX_DataOrb`, plus `Eye` and `MonitorBase`/`MonitorHinge02`
//! visual anchors), 3-stop Hyperion paint compositing from `Mati_FastTravel` / `Mati_Checkpoint`
//! `VectorParameterValues` + `Prop_FastTravel.Texture.FastTravel_Comp` over `FastTravel_Diff`,
//! authentic translucent glowing cyan projector lenses / Eye / DataOrb beam / green front console
//! pad / procedural glowing cyan floating map-name holographic banner, [`DrawPlan`] batch
//! generation, [`CollisionWorld`] triangle brushes, ordered `StationTeleporterExitPoint`
//! round-robin respawn selection, and `[E] TRAVEL` aim targeting for placed
//! `WillowGame.FastTravelStation` and `WillowGame.ResurrectTravelStation` actors.
//!
//! **Why this module exists.** `Scene::placements` and [`DrawPlan`] collect `StaticMeshComponent`
//! placements only; Borderlands 2's Fast Travel stations and New-U respawn checkpoints are
//! `FastTravelStation` / `ResurrectTravelStation` actors whose pedestal mesh is the `SkeletalMesh`
//! `Prop_FastTravel.Mesh.Skel_FastTravel`. Decoding the native mesh, posing Fast Travel stations
//! in `"FastTravel_Open_idle"` and New-U checkpoints in `"FastTravel_Closed_idle"`, compositing
//! `Mati_FastTravel` / `Mati_Checkpoint` 3-stop paint over `FastTravel_Diff` + `FastTravel_Comp`,
//! and attaching alpha-blended holographic projector lenses, console pad, and map-name banner
//! directly to posed sockets/bones makes stations visually faithful and interactive without
//! external extraction tools.
//!
//! **Facing orientation (verified on `Skel_FastTravel` + `FastTravel_Open_idle`):**
//! `Skel_FastTravel`'s front (`MonitorBase`, `Eye`, `EyeLid`, `FrontLid`, `FX_Player1..4Projector`,
//! and `CameraSocket` at `+280 X`, `yaw = 32768`) faces `+X` local (`+Y` local is station-right /
//! viewer-left, `-Y` local is station-left / viewer-right, `+Z` is up in UE3's left-handed frame).
//! Placed with `Rotation.yaw = 16384` (+90 deg -> `+Y` world), viewing from `+Y` looking `-Y`
//! faces the deployed wings, 4 projector pods, green front console pad, circular Eye lens, and
//! floating map-name banner head-on.
//!
//! **Status: UNVERIFIED in the running game** (AGENTS.md rules 4 & 7).
//! - Placed station transforms, `TeleportDest`, `ExitPoints`, `Skel_FastTravel` sockets,
//!   `Anim_FastTravel` sequences, `FastTravel_Diff` / `FastTravel_Comp`, and `Mati_FastTravel` /
//!   `Mati_Checkpoint` `VectorParameterValues` are read directly from the installed map packages.
//! - Starting respawn exit round-robin at exit index `1` matches the observed session in
//!   `docs/verification/SLICE_WORLD_PLACEMENT.md` §1e (initial load uses exit `0`, first respawn
//!   uses exit `1`), while the exact counter-advancement rule on load remains **UNVERIFIED**.
//! - The 3-stop `FastTravel_Comp` side-by-side two-half paint compositing (`u * 0.5` highlight /
//!   shadow map, `u * 0.5 + 0.5` Zone A / Zone B mask) matches the compiled `Master_Player` /
//!   `Master_Gun` paint model and visually reproduces Hyperion yellow/silver/steel (`Mati_FastTravel`)
//!   and warm orange/bronze (`Mati_Checkpoint`), but `Master_FastTravel`'s stripped shader graph
//!   remains **UNVERIFIED** in the running game.
//! - All procedural hologram visual calibrations — projector lens quads, Eye lens, `FX_DataOrb`
//!   beam cone, green console pad texture, SDF-rasterized floating cyan map-name banner, pulse
//!   amplitudes, aim-cone tolerance, and per-triangle collision brushes — are clean-room host
//!   approximations (**UNVERIFIED** in the running game).
//! - Multi-map outpost-to-`.upk` resolution heuristics, installed `FastTravelStationDefinition`
//!   discovery, sorted playable destination discovery (`discover_installed_travel_destinations_sorted`),
//!   map zone biome/level/hint/atmosphere profiles ([`MapBiomeKind`], [`BiomeAtmosphereHint`],
//!   [`MapZoneProfile`], [`map_zone_profile_for`]), opening campaign progression chain and map
//!   probing ([`CampaignZoneNode`], [`OPENING_CAMPAIGN_ZONES`], [`campaign_zone_for_map`],
//!   [`resolve_opening_combat_map`]), warp-tunnel timer state machine ([`FastTravelWarpState`]),
//!   and cross-map [`MapTransitionRequest`] planning / carryover validation, plus physical
//!   zone-to-zone [`LevelTravelPortal`] / [`LevelTravelPortalSet`] / [`LevelTravelTrigger`] /
//!   [`LevelTravelRequest`] gateways (`early_game_level_portals_for_map`,
//!   `extract_level_travel_portals_from_package`) and cross-map [`CampaignTravelCarryover`]
//!   encoding/sanitization, plus stateful Fast Travel network discovery gating, destination
//!   sorting, arrival spawn-point matching, and station deploy/countdown/warp timing transitions
//!   ([`FastTravelNetworkState`], [`FastTravelDestinationSort`], [`ArrivalSpawnMatch`],
//!   [`FastTravelActivationState`]) are clean-room host stand-ins (**UNVERIFIED** in the running
//!   game; map package filenames and Fast Travel / Level Travel station object names are allowed
//!   per `AGENTS.md` rule 1).
//! - Per `AGENTS.md` rule 1, no game-derived coordinates, strings, or asset payloads are embedded
//!   in this module; unit tests use clean-room synthetic fixtures only (rule 9).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_assets::anim_seq;
use ow_assets::movement::collide::{Brush, BrushError};
use ow_assets::skeletal::SkeletalMesh;
use ow_assets::skeletal_lods::{self, NativeSkeletalMesh};
use ow_assets::swf_movie::RgbaImage;
use ow_assets::texture::{PixelFormat, TextureAsset, TextureMip, read_texture};
use ow_core::{DetMap, DetSet};
use ow_core::num::{cos_f64, exp_f64, pow_f32, sin_f64, sqrt_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::PackageId;
use ow_package::package::Package;
use ow_package::props::{
    self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue,
};
use ow_package::schema::SchemaTyper;

use crate::anim::pose::{Pose, Skeleton, Wrap};
use crate::anim::skin;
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
/// UE3 class path for Fast Travel station definition data assets (`Startup.upk` / `GD_FastTravelStations_SF.upk`).
pub const FAST_TRAVEL_STATION_DEF_CLASS: &str = "WillowGame.FastTravelStationDefinition";
/// UE3 class path for physical zone-to-zone Level Travel station actors.
pub const LEVEL_TRAVEL_STATION_CLASS: &str = "WillowGame.LevelTravelStation";
/// UE3 class path for Level Travel station definition data assets.
pub const LEVEL_TRAVEL_STATION_DEF_CLASS: &str = "WillowGame.LevelTravelStationDefinition";
/// UE3 class path for physical Level Travel trigger actors.
pub const LEVEL_TRAVEL_TRIGGER_CLASS: &str = "WillowGame.LevelTravelTrigger";
/// UE3 class path for stock `PlayerStart` spawn actors (`UNVERIFIED` arrival tag binding).
pub const PLAYER_START_CLASS: &str = "Engine.PlayerStart";
/// UE3 class path for Borderlands 2 `WillowPlayerStart` spawn actors (`UNVERIFIED`).
pub const WILLOW_PLAYER_START_CLASS: &str = "WillowGame.WillowPlayerStart";
/// Default proximity radius (uu) for auto-discovering a map's interactive Fast Travel station
/// (`UNVERIFIED` host proximity calibration).
pub const DEFAULT_STATION_DISCOVERY_RADIUS_UU: f32 = 900.0;

/// `SkeletalMesh` object path for Fast Travel & New-U Checkpoint pedestals.
pub const FAST_TRAVEL_MESH_PATH: &str = "Prop_FastTravel.Mesh.Skel_FastTravel";
/// `Texture2D` diffuse object path for Fast Travel & New-U Checkpoint pedestals.
pub const FAST_TRAVEL_DIFFUSE_PATH: &str = "Prop_FastTravel.Texture.FastTravel_Diff";
/// `Texture2D` two-half composite mask/light map paired with `FastTravel_Diff`.
pub const FAST_TRAVEL_COMP_PATH: &str = "Prop_FastTravel.Texture.FastTravel_Comp";
/// `MaterialInstanceConstant` path for Fast Travel pedestals.
pub const FAST_TRAVEL_MATERIAL_PATH: &str = "Prop_FastTravel.Materials.Mati_FastTravel";
/// `MaterialInstanceConstant` path for New-U Checkpoint pedestals.
pub const CHECKPOINT_MATERIAL_PATH: &str = "Prop_FastTravel.Materials.Mati_Checkpoint";
/// `AnimSet` object path containing `FastTravel_Open_idle` and `FastTravel_Closed_idle`.
pub const FAST_TRAVEL_ANIM_SET_PATH: &str = "Anim_FastTravel.Animations.Anim_FastTravel";
/// Deployed open idle sequence name in [`FAST_TRAVEL_ANIM_SET_PATH`].
pub const FAST_TRAVEL_OPEN_SEQUENCE: &str = "FastTravel_Open_idle";
/// Folded/closed idle sequence name in [`FAST_TRAVEL_ANIM_SET_PATH`].
pub const FAST_TRAVEL_CLOSED_SEQUENCE: &str = "FastTravel_Closed_idle";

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
const FALLBACK_LOCAL_MIN: [f32; 3] = [-40.0, -95.0, 0.0];
const FALLBACK_LOCAL_MAX: [f32; 3] = [110.0, 95.0, 285.0];

/// Upper bound on linear RGB components accepted from cooked `VectorParameterValues` (`material.rs`).
const MAX_LINEAR_COLOR_COMPONENT: f32 = 64.0;

/// `SkeletalMeshSocket` names and clean-room zero-offset bone fallbacks on `Skel_FastTravel`.
/// Real socket relative locations are read at runtime from `native_mesh.sockets` (`AGENTS.md` rule 1).
const PROJECTOR_SOCKET_SPECS: [(&str, &str, [f32; 3]); 4] = [
    ("FX_Player1Projector", "R_TopArm02", [0.0, 0.0, 0.0]),
    ("FX_Player2Projector", "L_TopArm02", [0.0, 0.0, 0.0]),
    ("FX_Player3Projector", "R_BottomArm02", [0.0, 0.0, 0.0]),
    ("FX_Player4Projector", "L_BottomArm02", [0.0, 0.0, 0.0]),
];
const DATA_ORB_SOCKET_NAME: &str = "FX_DataOrb";
const DATA_ORB_FALLBACK_BONE: &str = "Antenna3";
/// Clean-room fallback Z offset above `Antenna3` when `FX_DataOrb` socket is absent (`UNVERIFIED`).
const DATA_ORB_FALLBACK_OFFSET: [f32; 3] = [0.0, 0.0, 16.0];

/// Clean-room fallback local offsets used only when a synthetic mesh has no `Skel_FastTravel` sockets/bones (`UNVERIFIED`).
const DEFAULT_PROJECTOR_OFFSETS: [[f32; 3]; 4] = [
    [40.0, 32.0, 145.0],
    [40.0, -32.0, 145.0],
    [40.0, 32.0, 108.0],
    [40.0, -32.0, 108.0],
];
const DEFAULT_EYE_LENS_LOCAL: [f32; 3] = [82.0, 0.0, 204.0];
const DEFAULT_CONSOLE_PAD_LOCAL: [f32; 3] = [100.0, 0.0, 147.0];
const DEFAULT_DATA_ORB_LOCAL: [f32; 3] = [15.0, 0.0, 260.0];
const DEFAULT_HOLO_BANNER_LOCAL: [f32; 3] = [84.0, 0.0, 256.0];

/// Visual sizing constants for authentic alpha-blended Fast Travel holographic elements (`UNVERIFIED`).
const PROJECTOR_LENS_HALF_SIZE: f32 = 6.5;
const EYE_LENS_HALF_SIZE: f32 = 10.5;
const DATA_ORB_LENS_HALF_SIZE: f32 = 8.5;
const DATA_BEAM_BASE_RADIUS: f32 = 5.5;
const DATA_BEAM_TOP_RADIUS: f32 = 15.0;
const DATA_BEAM_HEIGHT: f32 = 32.0;
const CONSOLE_PAD_HALF_SIZE: f32 = 10.5;
const HOLO_BANNER_HEIGHT: f32 = 26.0;
const HOLO_BANNER_MIN_WIDTH: f32 = 64.0;
const HOLO_BANNER_MAX_WIDTH: f32 = 140.0;
const HOLO_BANNER_CHAR_WIDTH: f32 = 11.5;

/// Linear RGB tint & HDR emissive constants for translucent holographic elements (`UNVERIFIED`).
const LENS_TINT: [f32; 3] = [1.15, 1.25, 1.30];
const LENS_EMISSIVE: [f32; 3] = [0.35, 1.15, 1.45];
const BEAM_TINT: [f32; 3] = [0.85, 1.05, 1.15];
const BEAM_EMISSIVE: [f32; 3] = [0.16, 0.72, 0.96];
const CONSOLE_TINT: [f32; 3] = [0.95, 1.15, 0.95];
const CONSOLE_EMISSIVE: [f32; 3] = [0.22, 1.05, 0.42];
const BANNER_TINT: [f32; 3] = [1.15, 1.30, 1.35];
const BANNER_EMISSIVE: [f32; 3] = [0.30, 1.20, 1.45];

/// Marker linear RGB accents (`UNVERIFIED`).
const MARKER_CYAN: [f32; 3] = [0.18, 0.94, 1.0];
const MARKER_GREEN: [f32; 3] = [0.22, 0.96, 0.44];

/// Fallback warm-orange linear tint used for `Mati_Checkpoint` only when `FastTravel_Comp` paint
/// baking is unavailable (`UNVERIFIED`).
const CHECKPOINT_DIFFUSE_TINT: [f32; 3] = [0.92, 0.78, 0.62];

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

    /// Resolves the effective discovery radius (uu) for this station: prefers the cooked actor's
    /// `StationTouchRadius` (`touch_radius`, e.g. `1200 uu` on `Glacial_P` or `2048 uu` on `Ice_P`;
    /// observed in `TravelStation.InitializeFromDefinition`) whenever `fallback_radius_uu > 0.0`,
    /// otherwise falls back to `fallback_radius_uu` (clamped finite non-negative).
    pub fn effective_discovery_radius_uu(&self, fallback_radius_uu: f32) -> f32 {
        if !fallback_radius_uu.is_finite() || fallback_radius_uu < 0.0 {
            return 0.0;
        }
        if fallback_radius_uu > 0.0
            && let Some(r) = self.touch_radius
            && r.is_finite()
            && r > 0.0
        {
            return r;
        }
        fallback_radius_uu
    }

    /// Tests whether `player_pos` lies inside this station's discovery touch volume:
    /// - When cooked `StationTouchHeight` (`touch_height`) is set (> 0), performs a UE3
    ///   `CylinderComponent` check (`horizontal_dist <= effective_radius && |dz| <= touch_height`,
    ///   matching `TravelStation.InitializeFromDefinition` in `WillowGame.upk`).
    /// - Otherwise performs a 3D spherical radius check against [`Self::effective_discovery_radius_uu`].
    ///
    /// Returns `false` cleanly for non-finite `player_pos`, non-finite `self.location`, or
    /// negative/non-finite `fallback_radius_uu`.
    pub fn is_within_discovery_volume(&self, player_pos: [f32; 3], fallback_radius_uu: f32) -> bool {
        if !player_pos.iter().all(|c| c.is_finite())
            || !self.location.iter().all(|c| c.is_finite())
            || !fallback_radius_uu.is_finite()
            || fallback_radius_uu < 0.0
        {
            return false;
        }
        let radius = self.effective_discovery_radius_uu(fallback_radius_uu);
        let max_r_sq = f64::from(radius) * f64::from(radius);
        if !max_r_sq.is_finite() {
            return false;
        }
        let dx = f64::from(player_pos[0]) - f64::from(self.location[0]);
        let dy = f64::from(player_pos[1]) - f64::from(self.location[1]);
        let dz = f64::from(player_pos[2]) - f64::from(self.location[2]);
        if let Some(height) = self.touch_height
            && height.is_finite()
            && height > 0.0
        {
            let horiz_sq = dx * dx + dy * dy;
            return horiz_sq.is_finite() && horiz_sq <= max_r_sq && dz.abs() <= f64::from(height);
        }
        let dist_sq = dx * dx + dy * dy + dz * dz;
        dist_sq.is_finite() && dist_sq <= max_r_sq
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

/// One placed `Engine.PlayerStart` / `WillowGame.WillowPlayerStart` arrival spawn candidate
/// extracted from a cooked level package (`UNVERIFIED` host arrival tag matcher; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedPlayerStart {
    pub level: String,
    pub path: String,
    /// Optional `PlayerStartTag` / `Tag` property decoded from the actor.
    pub tag: Option<String>,
    pub location: [f32; 3],
    pub rotation: Rotator,
    /// Facing yaw in degrees (`rotation.yaw * 360 / 65536`).
    pub yaw_deg: f32,
}

impl PlacedPlayerStart {
    /// Constructs a [`PlacedPlayerStart`] from decoded world transform and optional tag.
    pub fn new(
        level: impl Into<String>,
        path: impl Into<String>,
        tag: Option<String>,
        location: [f32; 3],
        rotation: Rotator,
    ) -> Self {
        let yaw_deg = rotator_yaw_deg(rotation);
        let clean_tag = tag
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("None"));
        Self {
            level: level.into(),
            path: path.into(),
            tag: clean_tag,
            location,
            rotation,
            yaw_deg,
        }
    }

    /// Constructs a validated finite synthetic [`PlacedPlayerStart`] for unit tests.
    pub fn synthetic(
        path: impl Into<String>,
        tag: Option<&str>,
        location: [f32; 3],
        rotation: Rotator,
    ) -> Option<Self> {
        let candidate = Self::new(
            "Synthetic",
            path,
            tag.map(str::to_string),
            location,
            rotation,
        );
        candidate.is_finite().then_some(candidate)
    }

    /// Returns true when both location and yaw are finite.
    pub fn is_finite(&self) -> bool {
        self.location.iter().all(|c| c.is_finite()) && self.yaw_deg.is_finite()
    }
}

/// Three-stop linear RGB colour ramp (shadow / midtone / hilight) read from a
/// `MaterialInstanceConstant` (`Mati_FastTravel` or `Mati_Checkpoint`; `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintZoneRamp {
    pub shadow: [f32; 3],
    pub midtone: [f32; 3],
    pub hilight: [f32; 3],
}

impl PaintZoneRamp {
    /// Evaluates the 3-stop ramp (`Midtone -> Hilight -> Shadow`, matching `weapon_paint_model.py`).
    pub fn eval(&self, high: f32, low: f32) -> [f32; 3] {
        let mh = lerp3(self.midtone, self.hilight, high);
        lerp3(mh, self.shadow, low)
    }
}

/// Decoded 2-zone (`A` / `B`) 3-stop paint parameters for `Master_FastTravel` instances
/// (`Mati_FastTravel`, `Mati_Checkpoint`; `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationPaintParams {
    pub zone_a: PaintZoneRamp,
    pub zone_b: PaintZoneRamp,
    pub highlights_intensity: f32,
    pub shadows_intensity: f32,
}

/// Local-space visual anchors extracted from `Skel_FastTravel`'s posed `FastTravel_Open_idle`
/// sockets and bones (`UNVERIFIED` host visual placement).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StationVisualAnchors {
    /// Four posed projector pod sockets (`FX_Player1Projector..4Projector`).
    pub projectors: [[f32; 3]; 4],
    /// Posed `FX_DataOrb` socket on `Antenna3`.
    pub data_orb: [f32; 3],
    /// Posed `Antenna3` bone translation.
    pub antenna_tip: [f32; 3],
    /// Posed circular Hyperion `Eye` front lens center.
    pub eye_lens: [f32; 3],
    /// Posed front green status console pad center (`MonitorBase` / `L_MonitorHinge02` / `R_MonitorHinge02`).
    pub console_pad: [f32; 3],
    /// Posed floating glowing cyan map-name holographic banner center.
    pub holo_banner: [f32; 3],
    /// Unit local-space front-facing direction (`+X` on `Skel_FastTravel`).
    pub front_dir: [f32; 3],
}

impl Default for StationVisualAnchors {
    fn default() -> Self {
        Self {
            projectors: DEFAULT_PROJECTOR_OFFSETS,
            data_orb: DEFAULT_DATA_ORB_LOCAL,
            antenna_tip: [
                DEFAULT_DATA_ORB_LOCAL[0],
                DEFAULT_DATA_ORB_LOCAL[1],
                DEFAULT_DATA_ORB_LOCAL[2] - DATA_ORB_FALLBACK_OFFSET[2],
            ],
            eye_lens: DEFAULT_EYE_LENS_LOCAL,
            console_pad: DEFAULT_CONSOLE_PAD_LOCAL,
            holo_banner: DEFAULT_HOLO_BANNER_LOCAL,
            front_dir: [1.0, 0.0, 0.0],
        }
    }
}

/// Visual part classification for animated glowing Fast Travel holograms (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HologramPartKind {
    /// Legacy variant retained for enum API compatibility.
    PlanetOrb,
    /// Legacy variant retained for enum API compatibility.
    OrbitingMoon,
    /// Legacy variant retained for enum API compatibility.
    HoloRing,
    /// Legacy variant retained for enum API compatibility.
    WingLamp,
    /// Glowing cyan projector pod lens at `FX_Player1Projector..4Projector`.
    ProjectorLens,
    /// Glowing icy cyan-white circular Hyperion Eye lens on `Eye`.
    EyeLens,
    /// Compact bright cyan-white projector lens at `FX_DataOrb` (`Antenna3`).
    DataOrb,
    /// Translucent cyan projector beam cone emitted from `FX_DataOrb`.
    DataBeam,
    /// Glowing green front console status pad (`MonitorBase` / `MonitorHinge02`).
    ConsolePad,
    /// Floating glowing cyan map-name holographic banner above the station.
    HoloBanner,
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
    /// Linear HDR RGBA `[r, g, b, a]`.
    pub color_rgba: [f32; 4],
}

/// Real-game-calibrated visual beacon hint for a placed Fast Travel station or New-U checkpoint
/// (`01_real_fast_travel_station.png` & `02_real_fast_travel_menu.png`; host visual hints remain
/// `UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StationBeaconVisualHint {
    pub station_path: String,
    pub kind: TravelStationKind,
    pub banner_label: String,
    pub discovered: bool,
    pub within_discovery_volume: bool,
    pub within_interact_distance: bool,
    pub prompt_text: &'static str,
    pub beacon_position: [f32; 3],
    pub eye_lens_position: [f32; 3],
    pub console_pad_position: [f32; 3],
    pub holo_banner_position: [f32; 3],
    pub projector_lens_color_rgba: [f32; 4],
    pub console_pad_color_rgba: [f32; 4],
    /// Normalized `[0.0, 1.0]` intensity of the circular Hyperion Eye projection beam (boosts
    /// when within interact range or when the ECHO Fast Travel menu is open, matching
    /// `02_real_fast_travel_menu.png`).
    pub eye_projection_beam_intensity: f32,
    /// Normalized `[0.0, 1.0]` visibility alpha of the floating cyan map-name hologram sign.
    pub banner_alpha: f32,
    /// Smooth `[0.0, 1.0]` time-varying beacon pulse wave (guaranteed finite).
    pub beacon_pulse: f32,
}

/// Formats the exact Borderlands 2 solo discovery notification message
/// (`WillowGame.int` `[FastTravelStationDiscoveryMessage] StationDiscoveredSolo`).
pub fn format_station_discovered_message(display_name: &str) -> String {
    let trimmed = display_name.trim();
    if trimmed.is_empty() {
        "You Have Discovered Fast Travel Station".to_string()
    } else {
        format!("You Have Discovered Fast Travel Station {trimmed}")
    }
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

/// Loaded Fast Travel stations and New-U checkpoints, their deployed `"FastTravel_Open_idle"` and
/// closed `"FastTravel_Closed_idle"` `Skel_FastTravel` meshes, 3-stop painted `Mati_FastTravel` /
/// `Mati_Checkpoint` textures, authentic translucent holographic lenses / console / map-name
/// banner, round-robin respawn exit state, and aim-ray targeting.
#[derive(Debug, Clone)]
pub struct FastTravelStationsState {
    /// Persistent map stem when loaded via [`Self::load_from_scene`] (e.g. `"SouthernShelf_P"`).
    map_name: Option<String>,
    stations: Vec<PlacedTravelStation>,
    /// Placed `WillowGame.LevelTravelStation` arrival gateways (e.g. `LevelTravelStation_0` /
    /// `WaterfrontToGlacial` on `SouthernShelf_P`) extracted separately from [`Self::stations`] so
    /// Fast Travel pedestal rendering, aim targeting, and collision brushes remain unchanged
    /// (`UNVERIFIED`).
    level_travel_arrivals: Vec<PlacedTravelStation>,
    /// Placed `Engine.PlayerStart` / `WillowGame.WillowPlayerStart` actors extracted from loaded
    /// levels for tag-matched cross-map arrival spawn resolution (`UNVERIFIED`; lane WD-9).
    player_starts: Vec<PlacedPlayerStart>,
    /// Extra actor-level tags (`Tag`, `StationDisplayName`, `OutpostDisplayName`) decoded from
    /// placed station exports, keyed by `station.path` (`UNVERIFIED`; lane WD-9).
    station_tags: DetMap<String, Vec<String>>,
    /// Explicit human-readable display names decoded from placed station exports, keyed by
    /// `station.path` (`UNVERIFIED`; lane WD-9).
    station_display_names: DetMap<String, String>,
    /// Normalized canonical identifiers of Fast Travel stations already discovered on this map
    /// (ensures proximity auto-discovery fires once per station; `UNVERIFIED`; lane WD-9).
    discovered_station_keys: DetSet<String>,
    /// Normalized (ASCII-lowercased) actor paths of hidden Fast Travel stations (`bHidden = True`
    /// or `InteractiveObjectDefinition` containing `FastTravelMachine_Hidden`, e.g.
    /// `Glacial_P.upk` `FastTravelStation_2`). Kept in [`Self::stations`] for arrival/respawn
    /// exit-point resolution, but excluded from rendering, collision, holograms, aim, beacons,
    /// interactive primary queries, and proximity discovery.
    hidden_station_paths: DetSet<String>,
    /// Deployed `"FastTravel_Open_idle"` (or bind-pose fallback) LOD 0 `Skel_FastTravel` mesh.
    mesh: Option<MeshData>,
    /// Closed `"FastTravel_Closed_idle"` (or bind-pose fallback) LOD 0 `Skel_FastTravel` mesh
    /// used for `ResurrectCheckpoint` stations so checkpoints and Fast Travel stations are
    /// visually distinct.
    checkpoint_mesh: Option<MeshData>,
    /// Posed local-space visual anchors extracted from `Skel_FastTravel` sockets and bones.
    anchors: StationVisualAnchors,
    /// Material slot index per section of [`Self::mesh`].
    section_slots: Vec<usize>,
    /// Material paths reported by `Skel_FastTravel`.
    material_paths: Vec<String>,
    /// Bone count of `Skel_FastTravel`.
    bone_count: usize,
    /// Decoded & procedurally generated RGBA textures keyed by [`FAST_TRAVEL_TEXTURE_PREFIX`] paths.
    pub textures: DetMap<String, TextureAsset>,
    /// Synthetic texture key for `Mati_FastTravel`-painted `FastTravel_Diff`.
    fast_travel_texture_key: Option<String>,
    /// Synthetic texture key for `Mati_Checkpoint`-painted `FastTravel_Diff`.
    checkpoint_texture_key: Option<String>,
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
            map_name: None,
            stations: Vec::new(),
            level_travel_arrivals: Vec::new(),
            player_starts: Vec::new(),
            station_tags: DetMap::new(),
            station_display_names: DetMap::new(),
            discovered_station_keys: DetSet::new(),
            hidden_station_paths: DetSet::new(),
            mesh: None,
            checkpoint_mesh: None,
            anchors: StationVisualAnchors::default(),
            section_slots: Vec::new(),
            material_paths: Vec::new(),
            bone_count: 0,
            textures: DetMap::new(),
            fast_travel_texture_key: None,
            checkpoint_texture_key: None,
            has_distinct_checkpoint_material: false,
            respawn_exit_cursor: 0,
        }
    }

    /// Synthetic texture key for `Mati_FastTravel`-composited `Prop_FastTravel.Texture.FastTravel_Diff`.
    pub fn fast_travel_diffuse_key() -> String {
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}fast_travel_diff")
    }

    /// Synthetic texture key for `Mati_Checkpoint`-composited `Prop_FastTravel.Texture.FastTravel_Diff`.
    pub fn checkpoint_diffuse_key() -> String {
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}checkpoint_diff")
    }

    /// Synthetic texture key for the procedural glowing cyan projector lens disc (`Blend::Translucent`).
    pub fn projector_lens_texture_key() -> String {
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}projector_lens")
    }

    /// Synthetic texture key for the procedural translucent cyan `FX_DataOrb` beam cone (`Blend::Translucent`).
    pub fn data_beam_texture_key() -> String {
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}data_beam")
    }

    /// Synthetic texture key for the procedural glowing green front console pad (`Blend::Translucent`).
    pub fn console_pad_texture_key() -> String {
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}console_pad")
    }

    /// Synthetic texture key for the procedural glowing cyan floating map-name holographic banner.
    pub fn holo_sign_texture_key(label: &str) -> String {
        let slug = sanitize_texture_slug(label);
        format!("{FAST_TRAVEL_TEXTURE_PREFIX}holo_sign_{slug}")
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
            map_name: None,
            stations,
            level_travel_arrivals: Vec::new(),
            player_starts: Vec::new(),
            station_tags: DetMap::new(),
            station_display_names: DetMap::new(),
            discovered_station_keys: DetSet::new(),
            hidden_station_paths: DetSet::new(),
            mesh: None,
            checkpoint_mesh: None,
            anchors: StationVisualAnchors::default(),
            section_slots: Vec::new(),
            material_paths: Vec::new(),
            bone_count: 0,
            textures: DetMap::new(),
            fast_travel_texture_key: None,
            checkpoint_texture_key: None,
            has_distinct_checkpoint_material: false,
            respawn_exit_cursor: initial_cursor,
        }
    }

    /// Associates a canonical map stem with this station state (useful for synthetic tests and
    /// map-aware arrival resolution; `UNVERIFIED`).
    pub fn with_map_name(mut self, map_name: impl Into<String>) -> Self {
        let trimmed = map_name.into();
        let clean = trimmed.trim();
        self.map_name = (!clean.is_empty()).then(|| clean.to_string());
        self
    }

    /// Marks a placed station actor path as hidden (`bHidden = True` /
    /// `FastTravelMachine_Hidden`), excluding it from rendering, collision, holograms, aim,
    /// beacons, interactive primary queries, and proximity discovery while retaining its
    /// `exit_points` for arrival and respawn resolution.
    pub fn mark_station_hidden(&mut self, actor_path: impl Into<String>) {
        let raw = actor_path.into();
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            self.hidden_station_paths
                .insert(trimmed.to_ascii_lowercase());
        }
    }

    /// Builder helper marking `actor_path` as hidden.
    pub fn with_hidden_station(mut self, actor_path: impl Into<String>) -> Self {
        self.mark_station_hidden(actor_path);
        self
    }

    /// Returns `true` when `station` is a hidden arrival/respawn anchor (`bHidden = True` or
    /// `InteractiveObjectDefinition` containing `FastTravelMachine_Hidden`).
    pub fn is_station_hidden(&self, station: &PlacedTravelStation) -> bool {
        self.hidden_station_paths
            .contains(&station.path.trim().to_ascii_lowercase())
    }

    /// Attaches placed `LevelTravelStation` arrival entries in deterministic order without altering
    /// [`Self::stations`] (primarily for synthetic tests and map arrival resolution; `UNVERIFIED`).
    pub fn with_level_travel_arrivals(
        mut self,
        mut arrivals: Vec<PlacedTravelStation>,
    ) -> Self {
        arrivals.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        self.level_travel_arrivals = arrivals;
        self
    }

    /// Attaches placed `PlayerStart` arrival entries in deterministic order (primarily for
    /// synthetic tests and tag-matched cross-map arrival resolution; `UNVERIFIED`; lane WD-9).
    pub fn with_player_starts(mut self, mut player_starts: Vec<PlacedPlayerStart>) -> Self {
        player_starts.retain(PlacedPlayerStart::is_finite);
        player_starts.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        self.player_starts = player_starts;
        self
    }

    /// Attaches additional matchable station tags (e.g. cooked `Tag` or display alias) for
    /// `station_path` (`UNVERIFIED`; lane WD-9).
    pub fn with_station_tags(
        mut self,
        station_path: impl Into<String>,
        tags: Vec<String>,
    ) -> Self {
        let path = station_path.into();
        let entry = self.station_tags.entry(path).or_default();
        for tag in tags {
            let trimmed = tag.trim();
            if !trimmed.is_empty()
                && !entry.iter().any(|existing| existing.eq_ignore_ascii_case(trimmed))
            {
                entry.push(trimmed.to_string());
            }
        }
        self
    }

    /// Attaches a synthetic or decoded [`MeshData`] + [`TextureAsset`]s (primarily for unit tests).
    pub fn with_mesh_and_textures(
        mut self,
        mesh: MeshData,
        section_slots: Vec<usize>,
        textures: DetMap<String, TextureAsset>,
    ) -> Self {
        let ft_key = Self::fast_travel_diffuse_key();
        let cp_key = Self::checkpoint_diffuse_key();
        self.fast_travel_texture_key = textures.contains_key(&ft_key).then_some(ft_key);
        self.checkpoint_texture_key = textures.contains_key(&cp_key).then_some(cp_key);
        self.mesh = Some(mesh);
        self.section_slots = section_slots;
        self.textures = textures;
        self
    }

    /// Scans all loaded levels in `scene` for placed `WillowGame.FastTravelStation` and
    /// `WillowGame.ResurrectTravelStation` actors, extracts each station's `TeleportDest` and
    /// ordered `ExitPoints`, decodes `Prop_FastTravel.Mesh.Skel_FastTravel` +
    /// `Anim_FastTravel.Animations.Anim_FastTravel` (deployed `"FastTravel_Open_idle"` for Fast
    /// Travel and folded `"FastTravel_Closed_idle"` for New-U checkpoints), composites
    /// `Mati_FastTravel` / `Mati_Checkpoint` 3-stop paint over `FastTravel_Diff` +
    /// `FastTravel_Comp`, and generates translucent RGBA textures for the projector lenses, beam
    /// cone, console pad, and floating map-name holographic banner.
    ///
    /// Outside `#[cfg(test)]` (and unless `OPENWILLOW_DISABLE_DISK_CACHE=1`), persists and reuses
    /// a versioned binary disk cache under `OPENWILLOW_CACHE_DIR` or `<repo_root>/local/cache/meta_v1/`
    /// validated against sorted `(path, len, mtime)` level + TFC manifests and an FNV-1a 64-bit
    /// checksum (lane W6-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn load_from_scene(
        scene: &Scene,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
    ) -> Result<Self, FastTravelStationError> {
        let disk_dir = ft_default_disk_cache_dir();
        Self::load_from_scene_with_cache_dir(scene, defs, space, disk_dir.as_deref())
    }

    /// Same as [`Self::load_from_scene`], using an explicit on-disk cache directory when
    /// `cache_dir` is `Some` (bypassed when `OPENWILLOW_DISABLE_DISK_CACHE=1`).
    pub fn load_from_scene_with_cache_dir(
        scene: &Scene,
        defs: &mut DefStore,
        _space: &mut ObjectSpace,
        cache_dir: Option<&Path>,
    ) -> Result<Self, FastTravelStationError> {
        let effective_disk_dir = if ft_disk_cache_disabled_by_env() {
            None
        } else {
            cache_dir
        };
        let scene_manifest = effective_disk_dir
            .and_then(|_| build_ft_scene_disk_manifest(scene, defs));
        if let (Some(dir), Some(manifest)) = (effective_disk_dir, scene_manifest.as_ref())
            && let Some(cached) = load_ft_scene_disk_cache(dir, manifest)
        {
            return Ok(cached);
        }

        let tfc_root = scene.assets.tfc_root.as_path();

        // 1. Locate `Skel_FastTravel`, `Anim_FastTravel`, `FastTravel_Diff`, `FastTravel_Comp`,
        //    `Mati_FastTravel`, and `Mati_Checkpoint` across loaded levels.
        let mut mesh_pkg_id: Option<(PackageId, String, i32)> = None;
        let mut anim_pkg_id: Option<PackageId> = None;
        let mut diff_pkg_id: Option<(PackageId, i32)> = None;
        let mut comp_pkg_id: Option<(PackageId, i32)> = None;
        let mut ft_mat_pkg_id: Option<(PackageId, i32)> = None;
        let mut cp_mat_pkg_id: Option<(PackageId, i32)> = None;

        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            if mesh_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(FAST_TRAVEL_MESH_PATH)
                    .map_err(|e| FastTravelStationError::Decode(e.to_string()))?
            {
                mesh_pkg_id = Some((level.package, level.name.clone(), exp));
                if pkg
                    .find_export(FAST_TRAVEL_ANIM_SET_PATH)
                    .ok()
                    .flatten()
                    .is_some()
                {
                    anim_pkg_id = Some(level.package);
                }
            }
            if anim_pkg_id.is_none()
                && pkg
                    .find_export(FAST_TRAVEL_ANIM_SET_PATH)
                    .ok()
                    .flatten()
                    .is_some()
            {
                anim_pkg_id = Some(level.package);
            }
            if diff_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(FAST_TRAVEL_DIFFUSE_PATH)
                    .map_err(|e| FastTravelStationError::Decode(e.to_string()))?
            {
                diff_pkg_id = Some((level.package, exp));
            }
            if comp_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(FAST_TRAVEL_COMP_PATH)
                    .ok()
                    .flatten()
            {
                comp_pkg_id = Some((level.package, exp));
            }
            if ft_mat_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(FAST_TRAVEL_MATERIAL_PATH)
                    .ok()
                    .flatten()
            {
                ft_mat_pkg_id = Some((level.package, exp));
            }
            if cp_mat_pkg_id.is_none()
                && let Some(exp) = pkg
                    .find_export(CHECKPOINT_MATERIAL_PATH)
                    .ok()
                    .flatten()
            {
                cp_mat_pkg_id = Some((level.package, exp));
            }
        }
        let has_distinct_checkpoint_material = cp_mat_pkg_id.is_some();

        // 2. Decode `Skel_FastTravel` LOD 0 and skin into `"FastTravel_Open_idle"` (Fast Travel)
        //    and `"FastTravel_Closed_idle"` (New-U checkpoint), falling back cleanly to bind pose.
        let mut open_mesh: Option<MeshData> = None;
        let mut closed_mesh: Option<MeshData> = None;
        let mut open_positions: Option<Vec<[f32; 3]>> = None;
        let mut closed_positions: Option<Vec<[f32; 3]>> = None;
        let mut section_slots = Vec::new();
        let mut material_paths = Vec::new();
        let mut bone_count = 0usize;
        let mut anchors = StationVisualAnchors::default();

        if let Some((pkg_id, level_name, mesh_exp)) = mesh_pkg_id {
            let pkg = defs.packages().get(pkg_id);
            let native_mesh = skeletal_lods::lod0_to_skeletal_mesh(pkg, mesh_exp)
                .map_err(|e| FastTravelStationError::Decode(format!("Skel_FastTravel LOD0: {e}")))?;

            let anim_set = anim_pkg_id.and_then(|apkg| {
                anim_seq::load_anim_set(defs.packages().get(apkg), FAST_TRAVEL_ANIM_SET_PATH).ok()
            });

            let built = build_open_and_closed_meshes(&level_name, native_mesh, anim_set.as_ref())?;
            open_mesh = Some(built.open_mesh);
            closed_mesh = Some(built.closed_mesh);
            open_positions = Some(built.open_positions);
            closed_positions = Some(built.closed_positions);
            section_slots = built.section_slots;
            material_paths = built.material_paths;
            bone_count = built.bone_count;
            anchors = built.anchors;
        }

        // 3. Decode `FastTravel_Diff`, optional `FastTravel_Comp`, and `Mati_FastTravel` /
        //    `Mati_Checkpoint` 3-stop `VectorParameterValues`, baking Hyperion yellow/silver/steel
        //    and checkpoint orange/bronze diffuse textures.
        let mut textures = DetMap::new();
        let mut fast_travel_texture_key = None;
        let mut checkpoint_texture_key = None;

        if let Some((pkg_id, tex_exp)) = diff_pkg_id {
            let pkg = defs.packages().get(pkg_id);
            let base_diff = read_texture(
                pkg,
                tex_exp,
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
                tfc_root,
            )
            .map_err(|e| FastTravelStationError::Decode(format!("FastTravel_Diff: {e}")))?;

            let comp_tex = comp_pkg_id.and_then(|(cpkg_id, cexp)| {
                read_texture(
                    defs.packages().get(cpkg_id),
                    cexp,
                    PropertyPrefix::Ordinary.bytes(),
                    &NoArrayTypes,
                    tfc_root,
                )
                .ok()
            });

            let ft_paint = ft_mat_pkg_id
                .and_then(|(mpkg, mexp)| read_station_paint_params(defs.packages().get(mpkg), mexp));
            let cp_paint = cp_mat_pkg_id
                .and_then(|(mpkg, mexp)| read_station_paint_params(defs.packages().get(mpkg), mexp));

            let mut ft_diff = base_diff.clone();
            if let (Some(comp), Some(params)) = (comp_tex.as_ref(), ft_paint.as_ref()) {
                composite_station_paint(&mut ft_diff, comp, params);
            }
            let ft_key = Self::fast_travel_diffuse_key();
            ft_diff.path = ft_key.clone();
            textures.insert(ft_key.clone(), ft_diff);
            fast_travel_texture_key = Some(ft_key);

            if let (Some(comp), Some(params)) = (comp_tex.as_ref(), cp_paint.as_ref()) {
                let mut cp_diff = base_diff;
                composite_station_paint(&mut cp_diff, comp, params);
                let cp_key = Self::checkpoint_diffuse_key();
                cp_diff.path = cp_key.clone();
                textures.insert(cp_key.clone(), cp_diff);
                checkpoint_texture_key = Some(cp_key);
            }
        }

        // 4. Compute local bounds for open Fast Travel stations (including hologram lenses, beam,
        //    console pad, and floating map-name banner) and closed New-U checkpoints.
        let holo_aabb = {
            let holo = build_hologram_mesh_for_anchors(&anchors);
            let mut holo_pts: Vec<[f32; 3]> = holo.vertices.iter().map(|v| v.position).collect();
            let banner = build_holo_banner_mesh(&anchors, HOLO_BANNER_MAX_WIDTH);
            holo_pts.extend(banner.vertices.iter().map(|v| v.position));
            Aabb::from_points(&holo_pts)
        };
        let open_bounds_pts = build_local_bounds_corners(open_positions.as_deref(), holo_aabb);
        let closed_bounds_pts = build_local_bounds_corners(
            closed_positions.as_deref().or(open_positions.as_deref()),
            None,
        );

        // 5. Scan every loaded level for `FastTravelStation`, `ResurrectTravelStation`,
        //    `LevelTravelStation` arrival actors, and `PlayerStart` spawn anchors.
        let mut stations = Vec::new();
        let mut level_travel_arrivals = Vec::new();
        let mut player_starts = Vec::new();
        let mut station_tags: DetMap<String, Vec<String>> = DetMap::new();
        let mut station_display_names: DetMap<String, String> = DetMap::new();
        let mut hidden_station_paths: DetSet<String> = DetSet::new();
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            let mut scanned = scan_level_stations(
                pkg,
                &level.name,
                &open_bounds_pts,
                &closed_bounds_pts,
            )?;
            stations.append(&mut scanned.stations);
            level_travel_arrivals.append(&mut scanned.level_travel_arrivals);
            player_starts.append(&mut scanned.player_starts);
            hidden_station_paths.extend(scanned.hidden_station_paths);
            for (path, tags) in scanned.station_tags {
                let entry = station_tags.entry(path).or_default();
                for tag in tags {
                    if !entry.iter().any(|existing| existing.eq_ignore_ascii_case(&tag)) {
                        entry.push(tag);
                    }
                }
            }
            for (path, display) in scanned.station_display_names {
                station_display_names.entry(path).or_insert(display);
            }
        }

        // Supplement with any `PlayerStart` actors already decoded on `scene.player_starts` that
        // were not picked up directly from a level package scan.
        let seen_start_paths: DetSet<String> = player_starts
            .iter()
            .map(|ps| ps.path.to_ascii_lowercase())
            .collect();
        for start in scene.player_starts.values() {
            if !seen_start_paths.contains(&start.path.to_ascii_lowercase()) {
                let candidate = PlacedPlayerStart::new(
                    scene.map.clone(),
                    start.path.clone(),
                    None,
                    start.pose.location,
                    start.pose.rotation,
                );
                if candidate.is_finite() {
                    player_starts.push(candidate);
                }
            }
        }

        stations.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.level.cmp(&b.level))
                .then_with(|| a.path.cmp(&b.path))
        });
        level_travel_arrivals
            .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        player_starts.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));

        // 6. Generate clean alpha-blended procedural RGBA textures for visible Fast Travel visual
        //    elements (projector lenses, top beam cone, green console pad, and per-station
        //    floating cyan map banner).
        let visible_stations: Vec<PlacedTravelStation> = stations
            .iter()
            .filter(|s| !hidden_station_paths.contains(&s.path.trim().to_ascii_lowercase()))
            .cloned()
            .collect();
        populate_procedural_hologram_textures_with_names(
            &visible_stations,
            &station_display_names,
            &mut textures,
        );

        let respawn_exit_cursor = initial_respawn_cursor(&stations);

        let built = Self {
            map_name: Some(scene.map.clone()),
            stations,
            level_travel_arrivals,
            player_starts,
            station_tags,
            station_display_names,
            discovered_station_keys: DetSet::new(),
            hidden_station_paths,
            mesh: open_mesh,
            checkpoint_mesh: closed_mesh,
            anchors,
            section_slots,
            material_paths,
            bone_count,
            textures,
            fast_travel_texture_key,
            checkpoint_texture_key,
            has_distinct_checkpoint_material,
            respawn_exit_cursor,
        };
        if let (Some(dir), Some(manifest)) = (effective_disk_dir, scene_manifest.as_ref()) {
            save_ft_scene_disk_cache(dir, manifest, &built);
        }
        Ok(built)
    }

    /// All discovered placed Fast Travel stations and New-U checkpoints, sorted deterministically
    /// with `FastTravel` stations first.
    pub fn stations(&self) -> &[PlacedTravelStation] {
        &self.stations
    }

    /// Discovered placed `WillowGame.LevelTravelStation` arrival gateways (e.g.
    /// `LevelTravelStation_0` / `WaterfrontToGlacial` on `SouthernShelf_P`), sorted
    /// deterministically by level then path (`UNVERIFIED`).
    pub fn level_travel_arrivals(&self) -> &[PlacedTravelStation] {
        &self.level_travel_arrivals
    }

    /// Discovered placed `Engine.PlayerStart` / `WillowGame.WillowPlayerStart` actors on this map,
    /// sorted deterministically by level then path (`UNVERIFIED`; lane WD-9).
    pub fn player_starts(&self) -> &[PlacedPlayerStart] {
        &self.player_starts
    }

    /// The map's primary visible interactive `WillowGame.FastTravelStation` (in `Sanctuary_P`:
    /// `TheWorld.PersistentLevel.FastTravelStation_0`; in `Glacial_P`: `FastTravelStation_0`
    /// `GlacialIgloo`, skipping hidden `FastTravelStation_2`).
    pub fn primary_fast_travel(&self) -> Option<&PlacedTravelStation> {
        self.stations
            .iter()
            .find(|s| s.kind == TravelStationKind::FastTravel && !self.is_station_hidden(s))
    }

    /// Decoded deployed-open (or bind-pose fallback) `Skel_FastTravel` [`MeshData`], if present.
    pub fn mesh(&self) -> Option<&MeshData> {
        self.mesh.as_ref()
    }

    /// Decoded closed-pose (`FastTravel_Closed_idle`) `Skel_FastTravel` [`MeshData`] used for
    /// `ResurrectCheckpoint` stations, falling back to [`Self::mesh`] if unset.
    pub fn checkpoint_mesh(&self) -> Option<&MeshData> {
        self.checkpoint_mesh.as_ref().or(self.mesh.as_ref())
    }

    /// Posed local-space socket & bone anchors extracted from `Skel_FastTravel`.
    pub fn visual_anchors(&self) -> &StationVisualAnchors {
        &self.anchors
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

    /// Decoded & procedural [`TextureAsset`]s keyed by synthetic [`FAST_TRAVEL_TEXTURE_PREFIX`] paths.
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

    /// Initial load spawn exit point.
    ///
    /// - On `SouthernShelf_P` (when loaded from `SouthernShelf_P` or holding `SouthernShelf*`
    ///   station entries), prefers `WaterfrontToGlacial` / `LevelTravelStation_0` (the dock
    ///   arrival point from Windshear Waste; `UNVERIFIED`) when present, falling back cleanly to
    ///   the primary station's first exit point.
    /// - On `Sanctuary_P` and all other maps, returns exit index `0` on the primary station
    ///   (`StationTeleporterExitPoint_0` in `Sanctuary_P`).
    pub fn initial_spawn_exit_point(&self) -> Option<([f32; 3], f32)> {
        if self.is_southern_shelf_context()
            && let Some(pose) = self.southern_shelf_preferred_arrival_pose()
        {
            return Some(pose);
        }
        if self.is_glacial_context()
            && let Some(pose) = self.glacial_preferred_arrival_pose()
        {
            return Some(pose);
        }
        self.primary_initial_spawn_exit_point()
    }

    /// Map-aware initial arrival exit point (`UNVERIFIED` host arrival preference).
    ///
    /// When `map_name` is `SouthernShelf_P` (matching `SouthernShelf_P` / `SouthernShelf` /
    /// `Southern_Shelf`, ignoring `.upk` and ASCII case), prefers `WaterfrontToGlacial` /
    /// `LevelTravelStation_0` (the dock arrival point from Windshear Waste) across placed
    /// `LevelTravelStation` arrivals and stations before falling back to the map's primary exit
    /// point. When `map_name` is `Glacial_P`, prefers the Windshear Waste opening arrival station
    /// (`GD_FastTravelStations.Zone1.Glacial` / `FastTravelStation_2`) over `GlacialIgloo`
    /// (`FastTravelStation_0`). On all other maps, delegates directly to the primary exit logic.
    pub fn initial_arrival_exit_point(&self, map_name: &str) -> Option<([f32; 3], f32)> {
        if is_southern_shelf_map_name(map_name)
            && let Some(pose) = self.southern_shelf_preferred_arrival_pose()
        {
            return Some(pose);
        }
        if is_glacial_map_name(map_name)
            && let Some(pose) = self.glacial_preferred_arrival_pose()
        {
            return Some(pose);
        }
        self.primary_initial_spawn_exit_point()
    }

    fn primary_initial_spawn_exit_point(&self) -> Option<([f32; 3], f32)> {
        let station = self.respawn_station()?;
        let exit = station
            .exit_points
            .iter()
            .find(|e| is_finite_exit_point(e))
            .or_else(|| station.exit_points.first())?;
        Some((exit.location, exit.yaw_deg))
    }

    fn is_southern_shelf_context(&self) -> bool {
        if self
            .map_name
            .as_deref()
            .is_some_and(is_southern_shelf_map_name)
        {
            return true;
        }
        self.level_travel_arrivals
            .iter()
            .chain(self.stations.iter())
            .any(|s| is_southern_shelf_level_name(&s.level))
    }

    fn southern_shelf_preferred_arrival_match(&self) -> Option<ArrivalSpawnMatch> {
        let all_candidates = || {
            self.level_travel_arrivals
                .iter()
                .chain(self.stations.iter())
        };

        // 1. Prefer an explicit `WaterfrontToGlacial` exit point path first.
        for station in all_candidates() {
            if let Some(exit) = station.exit_points.iter().find(|e| {
                is_finite_exit_point(e) && contains_ascii_ignore_case(&e.path, "WaterfrontToGlacial")
            }) {
                return Some(ArrivalSpawnMatch {
                    station_path: station.path.clone(),
                    exit_point_path: Some(exit.path.clone()),
                    location: exit.location,
                    yaw_deg: exit.yaw_deg,
                    matched_by: ArrivalSpawnMatchKind::MatchedExitTag,
                });
            }
        }

        // 2. Next prefer any station whose `TravelDefinition`, `TeleportDest`, or `path`
        //    identifies `WaterfrontToGlacial`.
        for station in all_candidates() {
            if station_mentions_token(station, "WaterfrontToGlacial")
                && let Some(m) = station_primary_arrival_match(
                    station,
                    ArrivalSpawnMatchKind::MatchedStationPrimaryExit,
                )
            {
                return Some(m);
            }
        }

        // 3. Next prefer `LevelTravelStation_0` (by station path leaf or exit path token).
        for station in all_candidates() {
            let is_lt0 = token_leaf_matches(&station.path, "LevelTravelStation_0")
                || station
                    .teleport_dest_path
                    .as_deref()
                    .is_some_and(|p| contains_ascii_ignore_case(p, "LevelTravelStation_0"));
            if is_lt0
                && let Some(m) = station_primary_arrival_match(
                    station,
                    ArrivalSpawnMatchKind::MatchedStationPrimaryExit,
                )
            {
                return Some(m);
            }
            if let Some(exit) = station.exit_points.iter().find(|e| {
                is_finite_exit_point(e)
                    && contains_ascii_ignore_case(&e.path, "LevelTravelStation_0")
            }) {
                return Some(ArrivalSpawnMatch {
                    station_path: station.path.clone(),
                    exit_point_path: Some(exit.path.clone()),
                    location: exit.location,
                    yaw_deg: exit.yaw_deg,
                    matched_by: ArrivalSpawnMatchKind::MatchedExitTag,
                });
            }
        }

        None
    }

    fn southern_shelf_preferred_arrival_pose(&self) -> Option<([f32; 3], f32)> {
        self.southern_shelf_preferred_arrival_match()
            .map(|m| (m.location, m.yaw_deg))
    }

    fn is_glacial_context(&self) -> bool {
        if self
            .map_name
            .as_deref()
            .is_some_and(is_glacial_map_name)
        {
            return true;
        }
        if self
            .level_travel_arrivals
            .iter()
            .chain(self.stations.iter())
            .any(|s| is_glacial_level_name(&s.level))
        {
            return true;
        }
        self.stations.iter().any(|s| {
            s.travel_definition
                .as_deref()
                .is_some_and(|def| token_leaf_matches(def, "Glacial"))
        })
    }

    fn glacial_preferred_arrival_pose(&self) -> Option<([f32; 3], f32)> {
        let first_finite = |st: &PlacedTravelStation| -> Option<([f32; 3], f32)> {
            let exit = st.exit_points.iter().find(|e| is_finite_exit_point(e))?;
            Some((exit.location, exit.yaw_deg))
        };

        // 1. Prefer the exact `GD_FastTravelStations.Zone1.Glacial` opening snowfield arrival
        //    station over `GlacialIgloo` (`FastTravelStation_0`, 18,500 uu away).
        if let Some(pose) = self
            .stations
            .iter()
            .filter(|s| {
                s.travel_definition
                    .as_deref()
                    .is_some_and(|def| token_leaf_matches(def, "Glacial"))
            })
            .find_map(first_finite)
        {
            return Some(pose);
        }

        // 2. Fallback to `FastTravelStation_2` by actor path leaf.
        if let Some(pose) = self
            .stations
            .iter()
            .filter(|s| token_leaf_matches(&s.path, "FastTravelStation_2"))
            .find_map(first_finite)
        {
            return Some(pose);
        }

        // 3. Fallback to any hidden send-only FastTravel arrival anchor with finite exit points.
        self.stations
            .iter()
            .filter(|s| s.kind.is_fast_travel() && self.is_station_hidden(s))
            .find_map(first_finite)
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
            if !station.kind.is_fast_travel() || self.is_station_hidden(station) {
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

    /// Appends the deployed `"FastTravel_Open_idle"` `Skel_FastTravel` mesh for `FastTravelStation`
    /// actors, the folded `"FastTravel_Closed_idle"` mesh for `ResurrectTravelStation` checkpoints
    /// (with their distinct `Mati_FastTravel` and `Mati_Checkpoint` materials), plus authentic
    /// alpha-blended (`Blend::Translucent`, non-cel-outlined) Fast Travel holographic visuals:
    /// 4 posed projector pod lenses, circular Hyperion Eye lens, compact `FX_DataOrb` lens and
    /// subtle translucent beam cone, green front console status pad, and floating glowing cyan
    /// map-name holographic banner.
    ///
    /// **Status:** Procedural holographic visuals and 3-stop paint compositing are **UNVERIFIED**
    /// host visual approximations.
    pub fn append_to_draw_plan(&self, plan: &mut DrawPlan) {
        if !self.stations.iter().any(|s| !self.is_station_hidden(s)) {
            return;
        }

        // 1. Pedestal meshes (`FastTravel` open pose + `ResurrectCheckpoint` closed pose).
        let open_mesh_id = self
            .mesh
            .as_ref()
            .filter(|m| !m.vertices.is_empty() && !m.indices.is_empty())
            .and_then(|m| {
                let id = u32::try_from(plan.meshes.len()).ok()?;
                plan.meshes.push(m.clone());
                Some(id)
            });

        let has_checkpoints = self.stations.iter().any(|s| {
            s.kind == TravelStationKind::ResurrectCheckpoint && !self.is_station_hidden(s)
        });

        let closed_mesh_id = if has_checkpoints {
            if let Some(cm) = self
                .checkpoint_mesh
                .as_ref()
                .filter(|m| !m.vertices.is_empty() && !m.indices.is_empty())
            {
                u32::try_from(plan.meshes.len()).ok().inspect(|_| {
                    plan.meshes.push(cm.clone());
                })
            } else {
                open_mesh_id
            }
        } else {
            None
        };

        if open_mesh_id.is_some() || closed_mesh_id.is_some() {
            let ft_diffuse = texture_candidate(self.fast_travel_texture_key.as_deref());
            let ft_slot_id = u32::try_from(plan.slots.len()).ok();
            plan.slots.push(MaterialSlot {
                path: FAST_TRAVEL_MATERIAL_PATH.to_string(),
                diffuse: ft_diffuse.clone(),
                constant: ft_diffuse.is_empty().then_some([0.78, 0.80, 0.82]),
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

            let cp_slot_id = if has_checkpoints
                && (self.has_distinct_checkpoint_material || self.checkpoint_texture_key.is_some())
            {
                let (cp_diffuse, cp_tint) = if let Some(ref key) = self.checkpoint_texture_key {
                    (texture_candidate(Some(key.as_str())), [1.0, 1.0, 1.0])
                } else {
                    (ft_diffuse.clone(), CHECKPOINT_DIFFUSE_TINT)
                };
                let id = u32::try_from(plan.slots.len()).ok();
                plan.slots.push(MaterialSlot {
                    path: CHECKPOINT_MATERIAL_PATH.to_string(),
                    diffuse: cp_diffuse.clone(),
                    constant: cp_diffuse.is_empty().then_some(CHECKPOINT_DIFFUSE_TINT),
                    blend: Blend::Opaque,
                    unlit: false,
                    clip: DEFAULT_CLIP,
                    sky: None,
                    normal_candidates: Vec::new(),
                    emissive_candidates: Vec::new(),
                    specular_candidates: Vec::new(),
                    diffuse_tint: cp_tint,
                    emissive_color: [0.0, 0.0, 0.0],
                    specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                    specular_power: crate::material::DEFAULT_SPECULAR_POWER,
                    snow_overlay: [0.0; 4],
                    extra: None,
                });
                id
            } else {
                ft_slot_id
            };

            for station in &self.stations {
                if self.is_station_hidden(station) {
                    continue;
                }
                let (mesh_id, mesh_ref, mat_id) = match station.kind {
                    TravelStationKind::FastTravel => (open_mesh_id, self.mesh.as_ref(), ft_slot_id),
                    TravelStationKind::ResurrectCheckpoint => (
                        closed_mesh_id,
                        self.checkpoint_mesh.as_ref().or(self.mesh.as_ref()),
                        cp_slot_id,
                    ),
                };
                let (Some(mesh_id), Some(mesh)) = (mesh_id, mesh_ref) else {
                    continue;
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

        // 2. Authentic Fast Travel translucent holographic visuals (only on FastTravel stations):
        //    - Section 0: 4 posed projector pod lenses + Hyperion Eye lens + compact FX_DataOrb lens
        //    - Section 1: subtle translucent cyan beam cone at FX_DataOrb
        //    - Section 2: front green status console pad
        let fast_travel_stations: Vec<&PlacedTravelStation> = self
            .stations
            .iter()
            .filter(|s| s.kind.is_fast_travel() && !self.is_station_hidden(s))
            .collect();
        if fast_travel_stations.is_empty() {
            return;
        }

        let holo_mesh = build_hologram_mesh_for_anchors(&self.anchors);
        let Ok(holo_mesh_id) = u32::try_from(plan.meshes.len()) else {
            return;
        };
        plan.meshes.push(holo_mesh.clone());

        let lens_key = Self::projector_lens_texture_key();
        let lens_tex = self
            .textures
            .contains_key(&lens_key)
            .then_some(lens_key.as_str());
        let lens_slot = u32::try_from(plan.slots.len()).ok();
        plan.slots.push(translucent_holo_slot(
            "FX_Fast_Travel.Materials.Mati_FastTravelProjectorLens",
            lens_tex,
            LENS_TINT,
            LENS_EMISSIVE,
        ));

        let beam_key = Self::data_beam_texture_key();
        let beam_tex = self
            .textures
            .contains_key(&beam_key)
            .then_some(beam_key.as_str());
        let beam_slot = u32::try_from(plan.slots.len()).ok();
        plan.slots.push(translucent_holo_slot(
            "FX_Fast_Travel.Materials.Mati_FastTravelDataBeam",
            beam_tex,
            BEAM_TINT,
            BEAM_EMISSIVE,
        ));

        let pad_key = Self::console_pad_texture_key();
        let pad_tex = self
            .textures
            .contains_key(&pad_key)
            .then_some(pad_key.as_str());
        let pad_slot = u32::try_from(plan.slots.len()).ok();
        plan.slots.push(translucent_holo_slot(
            "FX_Fast_Travel.Materials.Mati_FastTravelConsolePad",
            pad_tex,
            CONSOLE_TINT,
            CONSOLE_EMISSIVE,
        ));

        let section_mats = [
            (0u32, lens_slot, 2usize), // Blend::Translucent -> by_blend[2]
            (1u32, beam_slot, 2usize), // Blend::Translucent -> by_blend[2]
            (2u32, pad_slot, 2usize),  // Blend::Translucent -> by_blend[2]
        ];

        // 3. Per-label floating glowing cyan map-name holographic banner quads.
        let mut banner_cache: DetMap<String, (u32, Option<u32>)> = DetMap::new();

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

            // Floating map-name holographic banner resolved from cooked station display name,
            // known BL2 zone display name, or runtime `station.level`.
            let label = self.station_banner_label(station);
            let banner_entry = if let Some(&cached) = banner_cache.get(&label) {
                Some(cached)
            } else if let Ok(banner_mesh_id) = u32::try_from(plan.meshes.len()) {
                let width = banner_width_for_label(&label);
                plan.meshes.push(build_holo_banner_mesh(&self.anchors, width));
                let sign_key = Self::holo_sign_texture_key(&label);
                let sign_tex = self
                    .textures
                    .contains_key(&sign_key)
                    .then_some(sign_key.as_str());
                let sign_slot = u32::try_from(plan.slots.len()).ok();
                plan.slots.push(translucent_holo_slot(
                    &format!("FX_Fast_Travel.Materials.Mati_FastTravelBanner_{label}"),
                    sign_tex,
                    BANNER_TINT,
                    BANNER_EMISSIVE,
                ));
                banner_cache.insert(label, (banner_mesh_id, sign_slot));
                Some((banner_mesh_id, sign_slot))
            } else {
                None
            };

            if let Some((banner_mesh_id, banner_slot)) = banner_entry {
                plan.batches.push(Batch::new(
                    BatchKey {
                        mesh: banner_mesh_id,
                        section: 0,
                        material: banner_slot,
                        lighting: None,
                        two_sided: true,
                        mirrored,
                    },
                    vec![instance],
                    Some((station.world_aabb.min, station.world_aabb.max)),
                ));
                plan.stats.by_blend[2] += 1;
                added += 1;
            }

            if added > 0 {
                plan.stats.drawn += 1;
                plan.stats.instances += added;
            }
        }
    }

    /// Resolves the floating cyan holographic banner label shown above `station`
    /// (`01_real_fast_travel_station.png`: `"Sanctuary"`), preferring cooked `StationSign` /
    /// `StationDisplayName`, then known BL2 zone display name (when not `"Synthetic"`), and
    /// falling back to [`map_display_name`] (`UNVERIFIED`).
    pub fn station_banner_label(&self, station: &PlacedTravelStation) -> String {
        resolve_station_banner_label(station, &self.station_display_names)
    }

    /// Evaluates real-game-calibrated visual beacon hints (4 cyan projector lenses, green thumbs-up
    /// console pad glow, Hyperion Eye projection beam intensity, floating cyan map-name banner
    /// position/label, and per-station discovery/interact proximity) for every placed station at
    /// `(player_pos, time_sec, menu_open)` (`01_real_fast_travel_station.png` &
    /// `02_real_fast_travel_menu.png`; `UNVERIFIED` host approximation).
    pub fn beacon_visual_hints(
        &self,
        player_pos: [f32; 3],
        time_sec: f32,
        menu_open: bool,
    ) -> Vec<StationBeaconVisualHint> {
        let t = if time_sec.is_finite() { f64::from(time_sec) } else { 0.0_f64 };
        let pulse = (0.5 + 0.5 * sin_f64(t * 2.8)) as f32;
        let banner_bob = (sin_f64(t * 1.6) * 1.5) as f32;
        let player_finite = player_pos.iter().all(|c| c.is_finite());

        let mut hints = Vec::with_capacity(self.stations.len());
        for station in &self.stations {
            if self.is_station_hidden(station) {
                continue;
            }
            let is_ft = station.kind.is_fast_travel();
            let canonical_id = self.canonical_station_discovery_id(station);
            let disc_key = normalize_arrival_tag(&canonical_id);
            let discovered = is_ft
                && !disc_key.is_empty()
                && self.discovered_station_keys.contains(&disc_key);
            let within_discovery_volume = is_ft
                && player_finite
                && station.is_within_discovery_volume(player_pos, DEFAULT_STATION_DISCOVERY_RADIUS_UU);
            let within_interact_distance = if player_finite && station.location.iter().all(|c| c.is_finite()) {
                let dx = f64::from(player_pos[0]) - f64::from(station.location[0]);
                let dy = f64::from(player_pos[1]) - f64::from(station.location[1]);
                let dz = f64::from(player_pos[2]) - f64::from(station.location[2]);
                let d_sq = dx * dx + dy * dy + dz * dz;
                let max_d = f64::from(FAST_TRAVEL_INTERACT_DISTANCE);
                d_sq.is_finite() && d_sq <= max_d * max_d
            } else {
                false
            };

            let beacon_position = transform_point_f32(&station.world_affine, self.anchors.data_orb);
            let eye_lens_position = transform_point_f32(&station.world_affine, self.anchors.eye_lens);
            let console_pad_position =
                transform_point_f32(&station.world_affine, self.anchors.console_pad);
            let holo_banner_position = transform_point_f32(
                &station.world_affine,
                [
                    self.anchors.holo_banner[0],
                    self.anchors.holo_banner[1],
                    self.anchors.holo_banner[2] + banner_bob,
                ],
            );
            let glow = 0.88 + 0.12 * pulse;
            let (projector_lens_color_rgba, console_pad_color_rgba, eye_beam, banner_alpha) =
                if is_ft {
                    let lens = [MARKER_CYAN[0] * glow, MARKER_CYAN[1] * glow, MARKER_CYAN[2] * glow, 0.92];
                    let pad = if discovered || within_interact_distance {
                        [MARKER_GREEN[0] * glow, MARKER_GREEN[1] * glow, MARKER_GREEN[2] * glow, 0.92]
                    } else {
                        [0.24 * glow, 0.82 * glow, 0.95 * glow, 0.78]
                    };
                    let beam = if menu_open && within_interact_distance {
                        1.0_f32
                    } else if within_interact_distance {
                        0.65 + 0.15 * pulse
                    } else if within_discovery_volume {
                        0.38 + 0.12 * pulse
                    } else {
                        0.22 + 0.08 * pulse
                    };
                    (lens, pad, beam.clamp(0.0, 1.0), 0.92)
                } else {
                    let dim_orange = [0.95 * glow, 0.55 * glow, 0.18 * glow, 0.65];
                    let hidden_pad = [0.95 * glow, 0.55 * glow, 0.18 * glow, 0.0];
                    (dim_orange, hidden_pad, 0.0_f32, 0.0_f32)
                };

            hints.push(StationBeaconVisualHint {
                station_path: station.path.clone(),
                kind: station.kind,
                banner_label: self.station_banner_label(station),
                discovered,
                within_discovery_volume,
                within_interact_distance,
                prompt_text: station.prompt_text(),
                beacon_position,
                eye_lens_position,
                console_pad_position,
                holo_banner_position,
                projector_lens_color_rgba,
                console_pad_color_rgba,
                eye_projection_beam_intensity: eye_beam,
                banner_alpha,
                beacon_pulse: pulse,
            });
        }
        hints
    }

    /// Evaluates animated world-space glowing holographic descriptors (4 posed `ProjectorLens`
    /// pods, circular `EyeLens`, `DataOrb`, `DataBeam`, front green `ConsolePad`, and floating
    /// cyan `HoloBanner`) at `time_sec` for every placed `FastTravelStation` (`UNVERIFIED`).
    pub fn hologram_markers(&self, time_sec: f32) -> Vec<HologramMarker> {
        let t = if time_sec.is_finite() { f64::from(time_sec) } else { 0.0_f64 };
        let mut markers = Vec::new();
        for station in &self.stations {
            if !station.kind.is_fast_travel() || self.is_station_hidden(station) {
                continue;
            }
            let yaw_rad = station.yaw_deg().to_radians();
            let pulse = (0.90 + 0.10 * sin_f64(t * 2.8)) as f32;
            let banner_bob = (sin_f64(t * 1.6) * 1.5) as f32;

            for (idx, &proj_local) in self.anchors.projectors.iter().enumerate() {
                let p = (0.88 + 0.12 * sin_f64(t * 3.6 + (idx as f64) * 1.1)) as f32;
                markers.push(HologramMarker {
                    station_path: station.path.clone(),
                    kind: HologramPartKind::ProjectorLens,
                    position: transform_point_f32(&station.world_affine, proj_local),
                    radius: PROJECTOR_LENS_HALF_SIZE,
                    yaw_rad,
                    color_rgba: [MARKER_CYAN[0] * p, MARKER_CYAN[1] * p, MARKER_CYAN[2] * p, 0.90],
                });
            }

            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::EyeLens,
                position: transform_point_f32(&station.world_affine, self.anchors.eye_lens),
                radius: EYE_LENS_HALF_SIZE,
                yaw_rad,
                color_rgba: [
                    MARKER_CYAN[0] * pulse,
                    MARKER_CYAN[1] * pulse,
                    MARKER_CYAN[2] * pulse,
                    0.94,
                ],
            });

            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::DataOrb,
                position: transform_point_f32(&station.world_affine, self.anchors.data_orb),
                radius: DATA_ORB_LENS_HALF_SIZE,
                yaw_rad,
                color_rgba: [
                    MARKER_CYAN[0] * pulse,
                    MARKER_CYAN[1] * pulse,
                    MARKER_CYAN[2] * pulse,
                    0.85,
                ],
            });

            let beam_mid_local = [
                self.anchors.data_orb[0],
                self.anchors.data_orb[1],
                self.anchors.data_orb[2] + DATA_BEAM_HEIGHT * 0.5,
            ];
            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::DataBeam,
                position: transform_point_f32(&station.world_affine, beam_mid_local),
                radius: DATA_BEAM_TOP_RADIUS,
                yaw_rad,
                color_rgba: [
                    MARKER_CYAN[0] * pulse,
                    MARKER_CYAN[1] * pulse,
                    MARKER_CYAN[2] * pulse,
                    0.42,
                ],
            });

            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::ConsolePad,
                position: transform_point_f32(&station.world_affine, self.anchors.console_pad),
                radius: CONSOLE_PAD_HALF_SIZE,
                yaw_rad,
                color_rgba: [
                    MARKER_GREEN[0] * pulse,
                    MARKER_GREEN[1] * pulse,
                    MARKER_GREEN[2] * pulse,
                    0.88,
                ],
            });

            let banner_local = [
                self.anchors.holo_banner[0],
                self.anchors.holo_banner[1],
                self.anchors.holo_banner[2] + banner_bob,
            ];
            markers.push(HologramMarker {
                station_path: station.path.clone(),
                kind: HologramPartKind::HoloBanner,
                position: transform_point_f32(&station.world_affine, banner_local),
                radius: HOLO_BANNER_HEIGHT * 0.5,
                yaw_rad,
                color_rgba: [
                    MARKER_CYAN[0] * pulse,
                    MARKER_CYAN[1] * pulse,
                    MARKER_CYAN[2] * pulse,
                    0.92,
                ],
            });
        }
        markers
    }

    /// Builds world-space per-triangle collision brushes from the posed `Skel_FastTravel` mesh
    /// (open pose for `FastTravel` stations, closed pose for `ResurrectCheckpoint` stations)
    /// transformed by each placed station's [`Affine`] (skipping degenerate triangles).
    pub fn collision_brushes(&self, source: u32) -> Vec<Brush> {
        if self.stations.is_empty() {
            return Vec::new();
        }
        let mut brushes = Vec::new();
        for station in &self.stations {
            if self.is_station_hidden(station) {
                continue;
            }
            let mesh = match station.kind {
                TravelStationKind::FastTravel => self.mesh.as_ref(),
                TravelStationKind::ResurrectCheckpoint => {
                    self.checkpoint_mesh.as_ref().or(self.mesh.as_ref())
                }
            };
            let Some(mesh) = mesh else {
                continue;
            };
            if mesh.vertices.is_empty() || mesh.indices.len() < 3 {
                continue;
            }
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

    /// Resolves the best finite arrival spawn point on this map for an incoming Fast Travel or
    /// Level Travel transition (`UNVERIFIED` host stand-in).
    ///
    /// Priority order:
    /// 1. Station matching `target_station_id` (by `travel_definition`, `path`, or
    ///    `teleport_dest_path` leaf token) and an exit matching `target_spawn_tag` (`ExactStationExit`).
    /// 2. Station matching `target_station_id` using its first finite exit point
    ///    (`MatchedStationPrimaryExit`) or finite station location (`StationPedestalFallback`).
    /// 3. Any station owning an exit point whose path/leaf matches `target_spawn_tag` (`MatchedExitTag`).
    /// 4. Primary interactive `FastTravelStation` exit `0` (`PrimaryFastTravelFallback`) or finite
    ///    station location (`StationPedestalFallback`).
    /// 5. First resurrect-capable station's first finite exit point (`ResurrectCheckpointFallback`).
    pub fn resolve_arrival_spawn(
        &self,
        target_station_id: Option<&str>,
        target_spawn_tag: Option<&str>,
    ) -> Option<ArrivalSpawnMatch> {
        let station_tok = target_station_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && !has_unsafe_path_chars(s));
        let tag_tok = target_spawn_tag
            .map(str::trim)
            .filter(|s| !s.is_empty() && !has_unsafe_path_chars(s));

        // 1 & 2. Match target station ID first across placed stations and level-travel arrivals.
        if let Some(target_id) = station_tok {
            if let Some(station) = self
                .stations
                .iter()
                .chain(self.level_travel_arrivals.iter())
                .find(|s| station_matches_identifier(s, target_id))
            {
                if let Some(tag) = tag_tok
                    && let Some(exit) = station
                        .exit_points
                        .iter()
                        .find(|e| is_finite_exit_point(e) && exit_matches_tag(e, tag))
                {
                    return Some(ArrivalSpawnMatch {
                        station_path: station.path.clone(),
                        exit_point_path: Some(exit.path.clone()),
                        location: exit.location,
                        yaw_deg: exit.yaw_deg,
                        matched_by: ArrivalSpawnMatchKind::ExactStationExit,
                    });
                }
                if let Some(m) = station_primary_arrival_match(
                    station,
                    ArrivalSpawnMatchKind::MatchedStationPrimaryExit,
                ) {
                    return Some(m);
                }
            }
        }

        // 3. Match any exit point path/leaf across all loaded stations and level-travel arrivals
        //    against `target_spawn_tag`.
        if let Some(tag) = tag_tok {
            for station in self
                .stations
                .iter()
                .chain(self.level_travel_arrivals.iter())
            {
                if let Some(exit) = station
                    .exit_points
                    .iter()
                    .find(|e| is_finite_exit_point(e) && exit_matches_tag(e, tag))
                {
                    return Some(ArrivalSpawnMatch {
                        station_path: station.path.clone(),
                        exit_point_path: Some(exit.path.clone()),
                        location: exit.location,
                        yaw_deg: exit.yaw_deg,
                        matched_by: ArrivalSpawnMatchKind::MatchedExitTag,
                    });
                }
            }
        }

        // 3a. Match normalized bidirectional portal / station route aliases across loaded stations
        //     and level-travel arrivals (e.g. `SouthernShelfFromGlacial` -> `WaterfrontToGlacial`,
        //     `SanctuaryFromIce` -> `SanctuaryToIce`, `IceFromSanctuary` -> `IceToSanctuary`;
        //     `UNVERIFIED`; lane WD-9).
        if let Some(query) = tag_tok.or(station_tok) {
            let map_hint = self
                .map_name
                .as_deref()
                .or_else(|| {
                    self.level_travel_arrivals
                        .first()
                        .or_else(|| self.stations.first())
                        .map(|s| s.level.as_str())
                })
                .unwrap_or("");
            let candidates = expand_arrival_candidate_tokens(map_hint, Some(query), None);
            for tok in &candidates {
                for station in self
                    .level_travel_arrivals
                    .iter()
                    .chain(self.stations.iter())
                {
                    if let Some(exit) = station
                        .exit_points
                        .iter()
                        .find(|e| is_finite_exit_point(e) && exit_matches_normalized_token(e, tok, false))
                    {
                        return Some(ArrivalSpawnMatch {
                            station_path: station.path.clone(),
                            exit_point_path: Some(exit.path.clone()),
                            location: exit.location,
                            yaw_deg: exit.yaw_deg,
                            matched_by: ArrivalSpawnMatchKind::MatchedExitTag,
                        });
                    }
                    if station_matches_token_exact_or_sub(self, station, tok, false)
                        && let Some(m) = station_primary_arrival_match(
                            station,
                            ArrivalSpawnMatchKind::MatchedStationPrimaryExit,
                        )
                    {
                        return Some(m);
                    }
                }
            }
        }

        // 3b. On `SouthernShelf_P` (or when targeting `SouthernShelf_P` without a more specific
        //     station/tag match), prefer `WaterfrontToGlacial` / `LevelTravelStation_0` (the dock
        //     arrival from Windshear Waste; `UNVERIFIED`) ahead of generic fast-travel exits.
        let want_shelf_dock = station_tok.is_some_and(is_southern_shelf_map_name)
            || (station_tok.is_none() && tag_tok.is_none() && self.is_southern_shelf_context());
        if want_shelf_dock
            && let Some(m) = self.southern_shelf_preferred_arrival_match()
        {
            return Some(m);
        }

        // 4. Primary interactive Fast Travel station fallback (exit 0 -> finite station location).
        if let Some(primary) = self.primary_fast_travel() {
            if let Some(exit) = primary.exit_points.iter().find(|e| is_finite_exit_point(e)) {
                return Some(ArrivalSpawnMatch {
                    station_path: primary.path.clone(),
                    exit_point_path: Some(exit.path.clone()),
                    location: exit.location,
                    yaw_deg: exit.yaw_deg,
                    matched_by: ArrivalSpawnMatchKind::PrimaryFastTravelFallback,
                });
            }
            if primary.location.iter().all(|c| c.is_finite()) {
                let yaw = primary.yaw_deg();
                if yaw.is_finite() {
                    return Some(ArrivalSpawnMatch {
                        station_path: primary.path.clone(),
                        exit_point_path: None,
                        location: primary.location,
                        yaw_deg: yaw,
                        matched_by: ArrivalSpawnMatchKind::StationPedestalFallback,
                    });
                }
            }
        }

        // 5. Resurrect checkpoint station fallback.
        for station in &self.stations {
            if !station.can_resurrect {
                continue;
            }
            if let Some(exit) = station.exit_points.iter().find(|e| is_finite_exit_point(e)) {
                return Some(ArrivalSpawnMatch {
                    station_path: station.path.clone(),
                    exit_point_path: Some(exit.path.clone()),
                    location: exit.location,
                    yaw_deg: exit.yaw_deg,
                    matched_by: ArrivalSpawnMatchKind::ResurrectCheckpointFallback,
                });
            }
        }

        None
    }

    /// Convenience wrapper resolving the arrival spawn point directly from a
    /// [`MapTransitionRequest`] and optional [`CampaignTravelCarryover`] (`UNVERIFIED`).
    pub fn resolve_arrival_for_transition(
        &self,
        req: &MapTransitionRequest,
        carryover: Option<&CampaignTravelCarryover>,
    ) -> Option<ArrivalSpawnMatch> {
        let spawn_tag = carryover.and_then(|c| c.target_spawn_tag.as_deref());
        self.resolve_arrival_spawn(Some(req.target_station_id.as_str()), spawn_tag)
    }

    /// Auto-discovers interactive `FastTravelStation` actors whose discovery volume encloses
    /// `player_pos` (honoring each station's cooked `StationTouchRadius` & `StationTouchHeight`
    /// cylinder when present, else `radius_uu`), recording each discovered station once
    /// (idempotent) and returning newly discovered station display names in deterministic order
    /// for HUD notification and save persistence (`UNVERIFIED` host proximity rule; lane WD-9).
    ///
    /// Non-finite `player_pos` or negative/non-finite `radius_uu` inputs return an empty `Vec`
    /// cleanly without mutating discovery state.
    pub fn discover_nearby_stations(
        &mut self,
        player_pos: [f32; 3],
        radius_uu: f32,
    ) -> Vec<String> {
        if !player_pos.iter().all(|c| c.is_finite()) || !radius_uu.is_finite() || radius_uu < 0.0 {
            return Vec::new();
        }

        let mut newly_discovered = Vec::new();
        for station in &self.stations {
            if !station.kind.is_fast_travel()
                || self.is_station_hidden(station)
                || !station.is_within_discovery_volume(player_pos, radius_uu)
            {
                continue;
            }
            let canonical_id = self.canonical_station_discovery_id(station);
            let key = normalize_arrival_tag(&canonical_id);
            if key.is_empty() {
                continue;
            }
            if self.discovered_station_keys.insert(key) {
                newly_discovered.push(self.station_discovery_display_name(station, &canonical_id));
            }
        }
        newly_discovered
    }

    /// Auto-discovers nearby interactive `FastTravelStation` actors whose discovery volume
    /// encloses `player_pos` (honoring cooked `StationTouchRadius` & `StationTouchHeight` when
    /// present, else `radius_uu`) AND unlocks each newly discovered station as a travelable
    /// destination inside `network`, returning newly discovered station display names for HUD
    /// notification + save persistence (`UNVERIFIED`; lane WD-9).
    pub fn discover_nearby_stations_into_network(
        &mut self,
        player_pos: [f32; 3],
        radius_uu: f32,
        network: &mut FastTravelNetworkState,
    ) -> Vec<String> {
        if !player_pos.iter().all(|c| c.is_finite()) || !radius_uu.is_finite() || radius_uu < 0.0 {
            return Vec::new();
        }

        let mut newly_discovered = Vec::new();
        for station in &self.stations {
            if !station.kind.is_fast_travel()
                || self.is_station_hidden(station)
                || !station.is_within_discovery_volume(player_pos, radius_uu)
            {
                continue;
            }
            let canonical_id = self.canonical_station_discovery_id(station);
            let key = normalize_arrival_tag(&canonical_id);
            if key.is_empty() {
                continue;
            }
            let display_name = self.station_discovery_display_name(station, &canonical_id);
            if self.discovered_station_keys.insert(key) {
                let map_hint = self
                    .map_name
                    .as_deref()
                    .filter(|m| !m.trim().is_empty())
                    .unwrap_or(station.level.as_str());
                network.unlock_discovered_station_entry(&canonical_id, &display_name, map_hint);
                newly_discovered.push(display_name);
            }
        }
        newly_discovered
    }

    /// Hydrates already-discovered station identifiers (e.g. from `PlayerSaveGame` /
    /// `CampaignTravelCarryover`) so approaching a previously unlocked station does not re-emit
    /// duplicate discovery notifications (`UNVERIFIED`; lane WD-9).
    pub fn seed_discovered_stations<I, S>(&mut self, station_ids: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for raw in station_ids {
            let trimmed = raw.as_ref().trim();
            if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
                continue;
            }
            let stripped = strip_station_tag_prefix(trimmed);
            let norm = normalize_arrival_tag(stripped);
            if !norm.is_empty() {
                self.discovered_station_keys.insert(norm.clone());
            }
            // Also latch any placed Fast Travel station on this map matching the seeded token.
            for station in &self.stations {
                if !station.kind.is_fast_travel() {
                    continue;
                }
                let canonical_id = self.canonical_station_discovery_id(station);
                let station_norm = normalize_arrival_tag(&canonical_id);
                let display_norm =
                    normalize_arrival_tag(&self.station_discovery_display_name(station, &canonical_id));
                if station_norm == norm
                    || display_norm == norm
                    || self.station_matches_normalized_token(station, stripped)
                {
                    if !station_norm.is_empty() {
                        self.discovered_station_keys.insert(station_norm);
                    }
                }
            }
        }
    }

    /// Returns all discovered canonical station identifiers on this map in deterministic sorted
    /// order for save persistence (`UNVERIFIED`; lane WD-9).
    pub fn discovered_station_ids(&self) -> Vec<String> {
        let mut out: DetSet<String> = DetSet::new();
        for station in &self.stations {
            if !station.kind.is_fast_travel() {
                continue;
            }
            let canonical_id = self.canonical_station_discovery_id(station);
            let key = normalize_arrival_tag(&canonical_id);
            if !key.is_empty() && self.discovered_station_keys.contains(&key) {
                out.insert(canonical_id);
            }
        }
        out.into_iter().collect()
    }

    /// Returns all normalized discovered station keys tracked across this map and any seeded
    /// save-game discoveries, in deterministic sorted order (`UNVERIFIED`).
    pub fn all_discovered_station_keys(&self) -> Vec<String> {
        self.discovered_station_keys.iter().cloned().collect()
    }

    /// Returns true if `station_id_or_path` has been discovered on this map (`UNVERIFIED`; lane WD-9).
    pub fn is_station_discovered(&self, station_id_or_path: &str) -> bool {
        let trimmed = station_id_or_path.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        let stripped = strip_station_tag_prefix(trimmed);
        let norm = normalize_arrival_tag(stripped);
        if norm.is_empty() {
            return false;
        }
        if self.discovered_station_keys.contains(&norm) {
            return true;
        }
        self.stations.iter().any(|station| {
            if !station.kind.is_fast_travel() {
                return false;
            }
            let canonical_id = self.canonical_station_discovery_id(station);
            let key = normalize_arrival_tag(&canonical_id);
            let display = self.station_discovery_display_name(station, &canonical_id);
            !key.is_empty()
                && self.discovered_station_keys.contains(&key)
                && (normalize_arrival_tag(&display) == norm
                    || self.station_matches_normalized_token(station, stripped))
        })
    }

    /// Clean, deterministic arrival-spawn resolution for cross-map portal and Fast Travel
    /// transitions (`UNVERIFIED` host stand-in; lane WD-9).
    ///
    /// Resolves exact matching cooked `LevelTravelStation`, `FastTravelStation`, `PlayerStart`, or
    /// `StationTeleporterExitPoint` spawn poses using normalized station/portal tag matching across
    /// `Glacial_P` <-> `SouthernShelf_P` <-> `Ice_P` <-> `Sanctuary_P` (and any synthetic map),
    /// falling back safely to the map's primary station / `PlayerStart` / sanitized `fallback_spawn`
    /// without ever dropping the player at an uninitialized origin or behind a locked gate.
    pub fn resolve_arrival_pose(&self, request: &ArrivalSpawnRequest) -> ArrivalSpawnPose {
        resolve_arrival_pose_inner(self, request)
    }

    /// Convenience wrapper over [`Self::resolve_arrival_pose`] accepting `(target_map, arrival_tag,
    /// fallback_spawn)` directly (`UNVERIFIED`; lane WD-9).
    pub fn resolve_arrival_spawn_for_map(
        &self,
        target_map: &str,
        arrival_tag: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> ArrivalSpawnPose {
        let req = ArrivalSpawnRequest::new(target_map, arrival_tag, fallback_spawn);
        self.resolve_arrival_pose(&req)
    }

    fn canonical_station_discovery_id(&self, station: &PlacedTravelStation) -> String {
        if let Some(def) = station.travel_definition.as_deref()
            && let Some(leaf) = extract_safe_leaf_token(def)
        {
            return leaf.to_string();
        }
        let level_ref = self
            .map_name
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or(station.level.as_str());
        if let Some(spec) = lookup_known_zone_spec(level_ref) {
            if let Some(&(sid, _, _)) = EARLY_CAMPAIGN_TRAVEL_NODES
                .iter()
                .find(|&&(_, _, map_stem)| map_stem.eq_ignore_ascii_case(spec.map_stem))
            {
                return sid.to_string();
            }
            return strip_ascii_suffix_ignore_case(spec.map_stem, "_P")
                .unwrap_or(spec.map_stem)
                .to_string();
        }
        station
            .path
            .rsplit('.')
            .next()
            .unwrap_or(&station.path)
            .trim()
            .to_string()
    }

    fn station_discovery_display_name(
        &self,
        station: &PlacedTravelStation,
        canonical_id: &str,
    ) -> String {
        if let Some(explicit) = self.station_display_names.get(&station.path)
            && !explicit.trim().is_empty()
        {
            return explicit.trim().to_string();
        }
        if let Some(&(_, display, _)) = EARLY_CAMPAIGN_TRAVEL_NODES
            .iter()
            .find(|&&(sid, _, _)| sid.eq_ignore_ascii_case(canonical_id))
        {
            return display.to_string();
        }
        if let Some(def) = station.travel_definition.as_deref()
            && let Some(leaf) = extract_safe_leaf_token(def)
        {
            if let Some(spec) = lookup_known_zone_spec(leaf) {
                return spec.display_name.to_string();
            }
            return map_display_name(leaf);
        }
        if !station.level.eq_ignore_ascii_case("Synthetic")
            && let Some(spec) = lookup_known_zone_spec(&station.level)
        {
            return spec.display_name.to_string();
        }
        if let Some(map_name) = self.map_name.as_deref()
            && let Some(spec) = lookup_known_zone_spec(map_name)
        {
            return spec.display_name.to_string();
        }
        if !canonical_id.is_empty() {
            map_display_name(canonical_id)
        } else {
            map_display_name(&station.level)
        }
    }

    fn station_matches_normalized_token(
        &self,
        station: &PlacedTravelStation,
        token: &str,
    ) -> bool {
        if station_matches_identifier(station, token) {
            return true;
        }
        let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
        if target_norm.is_empty() {
            return false;
        }
        let check_field = |raw: &str| -> bool {
            let full_norm = normalize_arrival_tag(raw);
            let leaf = raw.rsplit('.').next().unwrap_or(raw);
            let leaf_norm = normalize_arrival_tag(leaf);
            let leaf_no_p = strip_ascii_suffix_ignore_case(leaf, "_P")
                .map(normalize_arrival_tag)
                .unwrap_or_default();
            full_norm == target_norm
                || leaf_norm == target_norm
                || (!leaf_no_p.is_empty() && leaf_no_p == target_norm)
                || (target_norm.len() >= 5 && leaf_norm.contains(&target_norm))
        };
        if check_field(&station.path) {
            return true;
        }
        if station
            .travel_definition
            .as_deref()
            .is_some_and(check_field)
        {
            return true;
        }
        if station
            .teleport_dest_path
            .as_deref()
            .is_some_and(check_field)
        {
            return true;
        }
        if let Some(tags) = self.station_tags.get(&station.path)
            && tags.iter().any(|t| check_field(t))
        {
            return true;
        }
        if let Some(display) = self.station_display_names.get(&station.path)
            && check_field(display)
        {
            return true;
        }
        false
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

fn material_instance_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "VectorParameterValues=StructProperty:VectorParameterValue\n\
         ScalarParameterValues=StructProperty:ScalarParameterValue\n",
    );
    typer
}

/// Reads 3-stop `p_AColor{Shadow,Midtone,Hilight}` and `p_BColor{Shadow,Midtone,Hilight}` linear
/// RGB parameters from a `MaterialInstanceConstant` export (`Mati_FastTravel` / `Mati_Checkpoint`).
pub fn read_station_paint_params(pkg: &Package, export_idx: i32) -> Option<StationPaintParams> {
    let typer = material_instance_typer();
    let walked = props::read_tagged(pkg, export_idx, PropertyPrefix::Ordinary.bytes(), &typer).ok()?;
    parse_station_paint_params(&walked.entries)
}

/// Parses 3-stop `VectorParameterValues` / `ScalarParameterValues` entries into [`StationPaintParams`].
pub fn parse_station_paint_params(entries: &[PropEntry]) -> Option<StationPaintParams> {
    let mut vectors: Vec<(String, [f32; 3])> = Vec::new();
    let mut scalars: Vec<(String, f32)> = Vec::new();

    for entry in entries {
        if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(val) = find_struct_field(fields, "ParameterValue")
                    && let Some(rgb) = parse_linear_color(val)
                {
                    vectors.push((param_name.clone(), rgb));
                }
            }
        } else if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_struct_field(fields, "ParameterName")
                    && let Some(PropValue::Float(v)) = find_struct_field(fields, "ParameterValue")
                    && v.is_finite()
                {
                    scalars.push((param_name.clone(), *v));
                }
            }
        }
    }

    if vectors.is_empty() {
        return None;
    }

    let find_vec = |name: &str, fb: [f32; 3]| -> [f32; 3] {
        vectors
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };
    let find_sca = |name: &str, fb: f32| -> f32 {
        scalars
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };

    let zone = |prefix: &str| {
        let mid = find_vec(&format!("p_{prefix}ColorMidtone"), [1.0, 1.0, 1.0]);
        let hi = find_vec(&format!("p_{prefix}ColorHilight"), mid);
        let sh = find_vec(&format!("p_{prefix}ColorShadow"), mid);
        PaintZoneRamp {
            shadow: sh,
            midtone: mid,
            hilight: hi,
        }
    };

    Some(StationPaintParams {
        zone_a: zone("A"),
        zone_b: zone("B"),
        highlights_intensity: find_sca("p_HighlightsIntensity", 1.0).clamp(0.0, 4.0),
        shadows_intensity: find_sca("p_ShadowsIntensity", 1.0).clamp(0.0, 4.0),
    })
}

/// Composites `Master_FastTravel`'s 3-stop two-zone (`A` / `B`) paint model onto a decoded
/// `FastTravel_Diff` [`TextureAsset`] using the side-by-side two-half `FastTravel_Comp` texture:
/// - Left half (`u * 0.5`): `R = highlight map`, `G = shadow map`
/// - Right half (`u * 0.5 + 0.5`): `R = Zone A mask`, `G = Zone B mask`
///
/// Unmasked pixels (`Zone A == 0` and `Zone B == 0`) remain untouched so bare steel wing plates,
/// hazard decals, and interior machinery retain their authored `FastTravel_Diff` detail
/// (**UNVERIFIED** clean-room host approximation).
pub fn composite_station_paint(
    diffuse: &mut TextureAsset,
    comp: &TextureAsset,
    params: &StationPaintParams,
) {
    let srgb_to_linear: [f32; 256] = std::array::from_fn(|i| srgb_u8_to_linear(i as u8));
    const LUT_STEPS: usize = 4096;
    let linear_to_srgb_lut: Vec<u8> = (0..=LUT_STEPS)
        .map(|i| linear_to_srgb_u8(i as f32 / LUT_STEPS as f32))
        .collect();
    let to_srgb = |v: f32| -> u8 {
        let q = trunc_i32_f64(f64::from(v.clamp(0.0, 1.0)) * (LUT_STEPS as f64) + 0.5);
        let idx = q.clamp(0, LUT_STEPS as i32) as usize;
        linear_to_srgb_lut[idx]
    };

    for d_mip in &mut diffuse.mips {
        if d_mip.width == 0 || d_mip.height == 0 {
            continue;
        }
        let Some(c_mip) = comp
            .mips
            .iter()
            .find(|m| {
                m.width == d_mip.width
                    && m.height == d_mip.height
                    && (m.width as usize)
                        .checked_mul(m.height as usize)
                        .and_then(|n| n.checked_mul(4))
                        .is_some_and(|need| m.rgba.len() >= need)
            })
            .or_else(|| best_mip(comp))
        else {
            continue;
        };
        if c_mip.width == 0 || c_mip.height == 0 {
            continue;
        }
        let dw = d_mip.width as usize;
        let dh = d_mip.height as usize;
        let cw = c_mip.width as usize;
        let ch = c_mip.height as usize;
        let Some(d_needed) = dw.checked_mul(dh).and_then(|n| n.checked_mul(4)) else {
            continue;
        };
        let Some(c_needed) = cw.checked_mul(ch).and_then(|n| n.checked_mul(4)) else {
            continue;
        };
        if d_mip.rgba.len() < d_needed || c_mip.rgba.len() < c_needed {
            continue;
        }
        let same_dim = cw == dw && ch == dh;
        let half_cw = (cw / 2).max(1);

        for y in 0..dh {
            let cy = if same_dim {
                y
            } else {
                ((y as u64 * ch as u64) / dh as u64) as usize
            };
            let c_row = cy * cw;
            let d_row = y * dw;
            for x in 0..dw {
                let cx = if same_dim {
                    x
                } else {
                    ((x as u64 * cw as u64) / dw as u64) as usize
                };
                let cx_light = (cx / 2).min(half_cw - 1);
                let cx_zone = (half_cw + cx / 2).min(cw - 1);

                let zone_off = (c_row + cx_zone) * 4;
                let za_w = f32::from(c_mip.rgba[zone_off]) / 255.0;
                let zb_w = f32::from(c_mip.rgba[zone_off + 1]) / 255.0;
                if za_w <= 1e-3 && zb_w <= 1e-3 {
                    continue;
                }

                let light_off = (c_row + cx_light) * 4;
                let high = (f32::from(c_mip.rgba[light_off]) / 255.0 * params.highlights_intensity)
                    .clamp(0.0, 1.0);
                let low = (f32::from(c_mip.rgba[light_off + 1]) / 255.0 * params.shadows_intensity)
                    .clamp(0.0, 1.0);

                let mut paint = [1.0f32, 1.0, 1.0];
                if za_w > 1e-3 {
                    paint = lerp3(paint, params.zone_a.eval(high, low), za_w);
                }
                if zb_w > 1e-3 {
                    paint = lerp3(paint, params.zone_b.eval(high, low), zb_w);
                }

                let d_off = (d_row + x) * 4;
                let dr = srgb_to_linear[usize::from(d_mip.rgba[d_off])] * paint[0];
                let dg = srgb_to_linear[usize::from(d_mip.rgba[d_off + 1])] * paint[1];
                let db = srgb_to_linear[usize::from(d_mip.rgba[d_off + 2])] * paint[2];
                d_mip.rgba[d_off] = to_srgb(dr);
                d_mip.rgba[d_off + 1] = to_srgb(dg);
                d_mip.rgba[d_off + 2] = to_srgb(db);
            }
        }
    }
}

fn find_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn parse_linear_color(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str| match find_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() && *v >= 0.0 => {
            Some(v.clamp(0.0, MAX_LINEAR_COLOR_COMPONENT))
        }
        _ => None,
    };
    Some([comp("R")?, comp("G")?, comp("B")?])
}

fn is_fast_travel_station_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("FastTravelStation")
        || leaf.eq_ignore_ascii_case("WillowFastTravelStation")
        || leaf.eq_ignore_ascii_case("FastTravelStationObject")
        || leaf.eq_ignore_ascii_case("WillowFastTravelStationObject")
}

fn is_resurrect_travel_station_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("ResurrectTravelStation")
        || leaf.eq_ignore_ascii_case("WillowResurrectTravelStation")
}

fn is_level_travel_station_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("LevelTravelStation")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStation")
        || leaf.eq_ignore_ascii_case("LevelTravelStationObject")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStationObject")
}

fn is_player_start_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("PlayerStart")
        || leaf.eq_ignore_ascii_case("WillowPlayerStart")
        || (leaf.len() > "PlayerStart".len()
            && leaf[leaf.len() - "PlayerStart".len()..].eq_ignore_ascii_case("PlayerStart"))
}

struct ScannedLevelStations {
    stations: Vec<PlacedTravelStation>,
    level_travel_arrivals: Vec<PlacedTravelStation>,
    player_starts: Vec<PlacedPlayerStart>,
    station_tags: DetMap<String, Vec<String>>,
    station_display_names: DetMap<String, String>,
    hidden_station_paths: DetSet<String>,
}

fn scan_level_stations(
    pkg: &Package,
    level_name: &str,
    open_bounds_pts: &[[f32; 3]],
    closed_bounds_pts: &[[f32; 3]],
) -> Result<ScannedLevelStations, FastTravelStationError> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut stations = Vec::new();
    let mut level_travel_arrivals = Vec::new();
    let mut player_starts = Vec::new();
    let mut station_tags: DetMap<String, Vec<String>> = DetMap::new();
    let mut station_display_names: DetMap<String, String> = DetMap::new();
    let mut hidden_station_paths: DetSet<String> = DetSet::new();
    let mut exit_points_by_owner: DetMap<i32, Vec<(i32, StationExitPoint)>> = DetMap::new();
    let mut exit_points_by_index: DetMap<i32, StationExitPoint> = DetMap::new();

    // First pass: decode every `StationTeleporterExitPoint` and `PlayerStart` actor.
    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.name.starts_with("Default__") {
            continue;
        }
        let Ok(cls_obj) = pkg.object(entry.class) else {
            continue;
        };
        let is_exit = cls_obj.name == "StationTeleporterExitPoint"
            && pkg
                .path_of(entry.class)
                .ok()
                .is_some_and(|cls| cls == STATION_TELEPORTER_EXIT_CLASS);
        let is_start = !is_exit && is_player_start_class(&cls_obj.name);
        if !is_exit && !is_start {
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
        if is_exit {
            let owner_ref = find_object_prop(&entries, "Owner").unwrap_or(0);
            let ep = StationExitPoint::new(path, location, rotation);
            exit_points_by_index.insert(idx, ep.clone());
            if owner_ref > 0 {
                exit_points_by_owner
                    .entry(owner_ref)
                    .or_default()
                    .push((idx, ep));
            }
        } else {
            let tag = find_text_prop(&entries, "PlayerStartTag")
                .or_else(|| find_text_prop(&entries, "Tag"))
                .map(str::to_string);
            let start = PlacedPlayerStart::new(level_name, path, tag, location, rotation);
            if start.is_finite() {
                player_starts.push(start);
            }
        }
    }

    // Second pass: decode every placed `FastTravelStation`, `ResurrectTravelStation`, and
    // `LevelTravelStation` arrival gateway.
    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.name.starts_with("Default__") {
            continue;
        }
        let Ok(cls_obj) = pkg.object(entry.class) else {
            continue;
        };
        let (is_level_travel, kind) = if is_fast_travel_station_class(&cls_obj.name) {
            (false, TravelStationKind::FastTravel)
        } else if is_resurrect_travel_station_class(&cls_obj.name) {
            (false, TravelStationKind::ResurrectCheckpoint)
        } else if is_level_travel_station_class(&cls_obj.name) {
            (true, TravelStationKind::ResurrectCheckpoint)
        } else {
            continue;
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
        let travel_def_ref = find_object_prop(&entries, "TravelDefinition")
            .filter(|r| *r != 0)
            .or_else(|| find_object_prop(&entries, "StationDefinition").filter(|r| *r != 0))
            .or_else(|| find_object_prop(&entries, "TravelStationDefinition").filter(|r| *r != 0));
        let travel_definition = travel_def_ref
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| {
                find_text_prop(&entries, "TravelDefinition")
                    .or_else(|| find_text_prop(&entries, "StationDefinition"))
                    .or_else(|| find_text_prop(&entries, "TravelStationDefinition"))
                    .map(str::to_string)
            });
        let teleport_dest_ref = find_object_prop(&entries, "TeleportDest").unwrap_or(0);
        let teleport_dest_path = (teleport_dest_ref != 0)
            .then(|| pkg.path_of(teleport_dest_ref).ok())
            .flatten();
        let touch_radius = find_f32_prop(&entries, "StationTouchRadius");
        let touch_height = find_f32_prop(&entries, "StationTouchHeight");
        let actor_hidden = find_bool_prop(&entries, "bHidden").unwrap_or(false);
        let io_def_hidden = find_object_prop(&entries, "InteractiveObjectDefinition")
            .filter(|r| *r != 0)
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| {
                find_text_prop(&entries, "InteractiveObjectDefinition").map(str::to_string)
            })
            .is_some_and(|p| p.to_ascii_lowercase().contains("fasttravelmachine_hidden"));
        if !is_level_travel && (actor_hidden || io_def_hidden) {
            hidden_station_paths.insert(path.trim().to_ascii_lowercase());
        }

        // Record actor-level tags and optional display name for normalized arrival matching and
        // proximity discovery (`UNVERIFIED`; lane WD-9).
        let mut extra_tags = Vec::new();
        for prop_name in ["Tag", "StationTag", "DestinationTag", "ArrivalTag"] {
            if let Some(val) = find_text_prop(&entries, prop_name) {
                let trimmed = val.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                    extra_tags.push(trimmed.to_string());
                }
            }
        }
        let mut explicit_display = find_text_prop(&entries, "StationDisplayName")
            .or_else(|| find_text_prop(&entries, "OutpostDisplayName"))
            .or_else(|| find_text_prop(&entries, "StationSign"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
        if let Some(def_ref) = travel_def_ref
            && def_ref > 0
            && let Some(def_entries) = read_travel_def_props(pkg, def_ref)
        {
            if explicit_display.is_none() {
                explicit_display = find_text_prop(&def_entries, "StationDisplayName")
                    .or_else(|| find_text_prop(&def_entries, "OutpostDisplayName"))
                    .or_else(|| find_text_prop(&def_entries, "StationSign"))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
            }
            if let Some(lvl) = find_text_prop(&def_entries, "StationLevelName")
                .or_else(|| find_text_prop(&def_entries, "LevelName"))
            {
                let trimmed = lvl.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                    extra_tags.push(trimmed.to_string());
                }
            }
        }
        if !extra_tags.is_empty() {
            station_tags.insert(path.clone(), extra_tags);
        }
        if let Some(disp) = explicit_display {
            station_display_names.insert(path.clone(), disp);
        }

        let actor_place = Placement::new(location, rotation, draw_scale, draw_scale3d);
        let comp_place = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let Some(world_affine) = component_to_world(&comp_place, &actor_place) else {
            continue;
        };
        let bounds_pts = match kind {
            TravelStationKind::FastTravel => open_bounds_pts,
            TravelStationKind::ResurrectCheckpoint => closed_bounds_pts,
        };
        let Some(world_aabb) = Aabb::from_transformed_points(bounds_pts, &world_affine) else {
            continue;
        };

        let exit_points = extract_ordered_exit_points(
            pkg,
            teleport_dest_ref,
            &exit_points_by_index,
            &exit_points_by_owner,
        );

        let placed = PlacedTravelStation {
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
            can_resurrect: !is_level_travel,
            touch_radius,
            touch_height,
        };
        if is_level_travel {
            level_travel_arrivals.push(placed);
        } else {
            stations.push(placed);
        }
    }

    Ok(ScannedLevelStations {
        stations,
        level_travel_arrivals,
        player_starts,
        station_tags,
        station_display_names,
        hidden_station_paths,
    })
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
    // Fallback: if `TeleportDest` exists with a finite `Location` but has no `ExitPoints`
    // array or owned `StationTeleporterExitPoint` actors, use the destination actor's own pose
    // instead of dropping back to the station/door pivot (`UNVERIFIED`).
    if let Some(dest_props) = read_actor_props(pkg, teleport_dest_ref)
        && let Some(location) = find_vec3_prop(&dest_props, "Location")
        && location.iter().all(|c| c.is_finite())
    {
        let rotation = find_rotator_prop(&dest_props, "Rotation").unwrap_or_default();
        let dest_path = pkg
            .path_of(teleport_dest_ref)
            .unwrap_or_else(|_| format!("TeleportDest_{teleport_dest_ref}"));
        return vec![StationExitPoint::new(dest_path, location, rotation)];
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

// ------------------------------------------------------------------------------------------------ skeletal posing & socket extraction

struct BuiltStationMeshes {
    open_mesh: MeshData,
    closed_mesh: MeshData,
    open_positions: Vec<[f32; 3]>,
    closed_positions: Vec<[f32; 3]>,
    section_slots: Vec<usize>,
    material_paths: Vec<String>,
    bone_count: usize,
    anchors: StationVisualAnchors,
}

fn sample_named_sequence(
    skeleton: &Skeleton,
    mesh: &SkeletalMesh,
    anim_set: Option<&ow_assets::animation::AnimSet>,
    seq_name: &str,
) -> Option<Pose> {
    let set = anim_set?;
    let seq_idx = set
        .sequences
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(seq_name))?;
    let clip = set.bind(seq_idx, mesh).ok()?;
    skeleton.sample(&clip, 0.0, Wrap::Loop).ok()
}

fn build_open_and_closed_meshes(
    level_name: &str,
    native_mesh: NativeSkeletalMesh,
    anim_set: Option<&ow_assets::animation::AnimSet>,
) -> Result<BuiltStationMeshes, FastTravelStationError> {
    if native_mesh.mesh.vertices.is_empty() || native_mesh.mesh.indices.is_empty() {
        return Err(FastTravelStationError::UnexpectedShape(
            "Skel_FastTravel LOD 0 has empty geometry".to_string(),
        ));
    }

    let skeleton = Skeleton::new(&native_mesh.mesh).ok();
    let open_pose = skeleton.as_ref().map(|skel| {
        sample_named_sequence(skel, &native_mesh.mesh, anim_set, FAST_TRAVEL_OPEN_SEQUENCE)
            .unwrap_or_else(|| skel.bind_pose())
    });
    let closed_pose = skeleton.as_ref().map(|skel| {
        sample_named_sequence(
            skel,
            &native_mesh.mesh,
            anim_set,
            FAST_TRAVEL_CLOSED_SEQUENCE,
        )
        .unwrap_or_else(|| skel.bind_pose())
    });

    let (open_mesh, open_positions, section_slots) = build_posed_mesh(
        &format!("{level_name}:{FAST_TRAVEL_MESH_PATH}"),
        &native_mesh,
        skeleton.as_ref(),
        open_pose.as_ref(),
    )?;
    let (closed_mesh, closed_positions, _) = build_posed_mesh(
        &format!("{level_name}:{FAST_TRAVEL_MESH_PATH}:Closed"),
        &native_mesh,
        skeleton.as_ref(),
        closed_pose.as_ref(),
    )?;

    let anchors = match (skeleton.as_ref(), open_pose.as_ref()) {
        (Some(skel), Some(pose)) => {
            extract_station_anchors(&native_mesh, skel, pose, &open_positions)
        }
        _ => StationVisualAnchors::default(),
    };

    Ok(BuiltStationMeshes {
        open_mesh,
        closed_mesh,
        open_positions,
        closed_positions,
        section_slots,
        material_paths: native_mesh.material_paths,
        bone_count: native_mesh.mesh.bones.len(),
        anchors,
    })
}

/// Skins a [`NativeSkeletalMesh`] into a static [`MeshData`] at `pose` (or bind pose when `pose`
/// is `None`), rotating authored per-vertex normals by the blended bone rotation matrices and
/// falling back to smooth area-weighted vertex normals if any normal degenerates.
pub fn build_posed_mesh(
    mesh_path: &str,
    native_mesh: &NativeSkeletalMesh,
    skeleton: Option<&Skeleton>,
    pose: Option<&Pose>,
) -> Result<(MeshData, Vec<[f32; 3]>, Vec<usize>), FastTravelStationError> {
    if native_mesh.mesh.vertices.is_empty() || native_mesh.mesh.indices.is_empty() {
        return Err(FastTravelStationError::UnexpectedShape(
            "skeletal mesh has empty geometry".to_string(),
        ));
    }

    let (positions, normals) = match (skeleton, pose) {
        (Some(skel), Some(p)) if skel.bone_count() == p.model.len() => {
            let matrices = skin::skin_matrices(skel, p);
            let pts = skin::skin(&native_mesh.mesh, &matrices)
                .map_err(|e| FastTravelStationError::Decode(format!("skinning pose: {e}")))?;
            let nrms = skin_normals(&native_mesh.mesh, &native_mesh.normals, &matrices, &pts);
            (pts, nrms)
        }
        _ => {
            let mut pts = Vec::with_capacity(native_mesh.mesh.vertices.len());
            let mut nrms = Vec::with_capacity(native_mesh.mesh.vertices.len());
            for (vi, v) in native_mesh.mesh.vertices.iter().enumerate() {
                if !v.position.iter().all(|c| c.is_finite()) {
                    return Err(FastTravelStationError::UnexpectedShape(format!(
                        "vertex {vi} has non-finite position"
                    )));
                }
                pts.push(v.position);
                let n = native_mesh
                    .normals
                    .get(vi)
                    .copied()
                    .and_then(|n| normalize_vec3_f64([f64::from(n[0]), f64::from(n[1]), f64::from(n[2])]))
                    .unwrap_or([0.0, 0.0, 1.0]);
                nrms.push(n);
            }
            (pts, nrms)
        }
    };

    let mut vertices = Vec::with_capacity(native_mesh.mesh.vertices.len());
    for (vi, v) in native_mesh.mesh.vertices.iter().enumerate() {
        let pos = positions[vi];
        if !pos.iter().all(|c| c.is_finite()) {
            return Err(FastTravelStationError::UnexpectedShape(format!(
                "posed vertex {vi} has non-finite position"
            )));
        }
        let uv = if v.uv.iter().all(|c| c.is_finite()) {
            v.uv
        } else {
            [0.0, 0.0]
        };
        vertices.push(Vertex {
            position: pos,
            normal: normals[vi],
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

    let mesh = MeshData {
        path: mesh_path.to_string(),
        vertices,
        indices: native_mesh.mesh.indices.clone(),
        sections,
        lightmap_uvs: false,
    };

    Ok((mesh, positions, section_slots))
}

/// Transforms authored per-vertex normals by linear-blended bone rotation matrices (preserving hard
/// mechanical creases) and falls back to smooth area-weighted vertex normals whenever an authored
/// normal is missing or degenerates.
pub fn skin_normals(
    mesh: &SkeletalMesh,
    bind_normals: &[[f32; 3]],
    matrices: &[Affine],
    posed_positions: &[[f32; 3]],
) -> Vec<[f32; 3]> {
    let mut smooth_fallback: Option<Vec<[f32; 3]>> = None;
    let mut out = Vec::with_capacity(mesh.vertices.len());

    for (vi, v) in mesh.vertices.iter().enumerate() {
        let authored = bind_normals
            .get(vi)
            .copied()
            .filter(|n| n.iter().all(|c| c.is_finite()));
        let mut rotated = None;
        if let Some(n) = authored {
            let n64 = [f64::from(n[0]), f64::from(n[1]), f64::from(n[2])];
            let mut acc = [0.0f64; 3];
            for inf in &v.influences {
                if let Some(m) = matrices.get(inf.bone) {
                    let r = rotate_dir(m, n64);
                    let w = f64::from(inf.weight);
                    acc[0] += w * r[0];
                    acc[1] += w * r[1];
                    acc[2] += w * r[2];
                }
            }
            rotated = normalize_vec3_f64(acc);
        }

        if let Some(unit) = rotated {
            out.push(unit);
        } else {
            let smooth = smooth_fallback
                .get_or_insert_with(|| compute_smooth_vertex_normals(posed_positions, &mesh.indices));
            out.push(smooth.get(vi).copied().unwrap_or([0.0, 0.0, 1.0]));
        }
    }

    out
}

fn rotate_dir(m: &Affine, d: [f64; 3]) -> [f64; 3] {
    let r = m.rows;
    [
        d[0] * r[0][0] + d[1] * r[1][0] + d[2] * r[2][0],
        d[0] * r[0][1] + d[1] * r[1][1] + d[2] * r[2][1],
        d[0] * r[0][2] + d[1] * r[1][2] + d[2] * r[2][2],
    ]
}

fn normalize_vec3_f64(v: [f64; 3]) -> Option<[f32; 3]> {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    let len = sqrt_f64(len_sq);
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let out = [(v[0] / len) as f32, (v[1] / len) as f32, (v[2] / len) as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

fn compute_smooth_vertex_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut accum = vec![[0.0f64; 3]; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (ia, ib, ic) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (Some(&pa), Some(&pb), Some(&pc)) = (
            positions.get(ia),
            positions.get(ib),
            positions.get(ic),
        ) else {
            continue;
        };
        let ab = [
            f64::from(pb[0]) - f64::from(pa[0]),
            f64::from(pb[1]) - f64::from(pa[1]),
            f64::from(pb[2]) - f64::from(pa[2]),
        ];
        let ac = [
            f64::from(pc[0]) - f64::from(pa[0]),
            f64::from(pc[1]) - f64::from(pa[1]),
            f64::from(pc[2]) - f64::from(pa[2]),
        ];
        // UE3 index winding gives `ac x ab` aligned with outward face normals (`frame.rs`).
        let n = [
            ac[1] * ab[2] - ac[2] * ab[1],
            ac[2] * ab[0] - ac[0] * ab[2],
            ac[0] * ab[1] - ac[1] * ab[0],
        ];
        for idx in [ia, ib, ic] {
            accum[idx][0] += n[0];
            accum[idx][1] += n[1];
            accum[idx][2] += n[2];
        }
    }
    accum
        .into_iter()
        .map(|a| normalize_vec3_f64(a).unwrap_or([0.0, 0.0, 1.0]))
        .collect()
}

/// Evaluates posed local-space positions of `Skel_FastTravel`'s real `SkeletalMeshSocket`
/// attachments (`FX_Player1Projector..4Projector`, `FX_DataOrb`) and front visual bones (`Eye`,
/// `MonitorBase`/`L_MonitorHinge02`/`R_MonitorHinge02`, `EyeLid`, `Antenna3`), falling back
/// cleanly to bone names and then defaults when sockets or bones are absent.
pub fn extract_station_anchors(
    native_mesh: &NativeSkeletalMesh,
    skeleton: &Skeleton,
    pose: &Pose,
    posed_positions: &[[f32; 3]],
) -> StationVisualAnchors {
    let find_bone = |name: &str| -> Option<usize> {
        skeleton
            .names
            .iter()
            .position(|b| b.eq_ignore_ascii_case(name))
    };

    let resolve_socket = |socket_name: &str, fallback_bone: &str, fallback_rel: [f32; 3]| -> Option<[f32; 3]> {
        if let Some(sock) = native_mesh
            .sockets
            .iter()
            .find(|s| s.socket_name.eq_ignore_ascii_case(socket_name))
            && let Some(bi) = find_bone(&sock.bone_name)
            && let Some(m) = pose.model.get(bi)
        {
            let p = transform_point_f32(m, sock.relative_location);
            if p.iter().all(|c| c.is_finite()) {
                return Some(p);
            }
        }
        let bi = find_bone(fallback_bone)?;
        let m = pose.model.get(bi)?;
        let p = transform_point_f32(m, fallback_rel);
        p.iter().all(|c| c.is_finite()).then_some(p)
    };

    let mut projectors = DEFAULT_PROJECTOR_OFFSETS;
    for (idx, &(sock_name, fb_bone, fb_rel)) in PROJECTOR_SOCKET_SPECS.iter().enumerate() {
        if let Some(p) = resolve_socket(sock_name, fb_bone, fb_rel) {
            // Offset 0.6 uu along `+X` so lens discs sit cleanly proud of each projector housing.
            projectors[idx] = [p[0] + 0.6, p[1], p[2]];
        }
    }

    let antenna_tip = find_bone(DATA_ORB_FALLBACK_BONE)
        .and_then(|bi| pose.bone_position(bi))
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
        .filter(|p| p.iter().all(|c| c.is_finite()));

    let data_orb = resolve_socket(
        DATA_ORB_SOCKET_NAME,
        DATA_ORB_FALLBACK_BONE,
        DATA_ORB_FALLBACK_OFFSET,
    )
    .unwrap_or_else(|| {
        antenna_tip
            .map(|t| [t[0], t[1], t[2] + DATA_ORB_FALLBACK_OFFSET[2]])
            .unwrap_or(DEFAULT_DATA_ORB_LOCAL)
    });

    let antenna_tip_resolved = antenna_tip.unwrap_or([
        data_orb[0],
        data_orb[1],
        data_orb[2] - DATA_ORB_FALLBACK_OFFSET[2],
    ]);

    // Compute posed front face of `Eye` from its influenced vertices when present.
    let eye_aabb = find_bone("Eye").and_then(|bi| bone_vertex_aabb(&native_mesh.mesh, posed_positions, &[bi]));
    let eye_lens = if let Some(aabb) = eye_aabb {
        [
            aabb.max[0] + 0.8,
            0.5 * (aabb.min[1] + aabb.max[1]),
            0.5 * (aabb.min[2] + aabb.max[2]),
        ]
    } else if let Some(bi) = find_bone("Eye")
        && let Some(p) = pose.bone_position(bi)
        && p.iter().all(|c| c.is_finite() && (*c as f32).is_finite())
    {
        [(p[0] as f32) + 16.0, p[1] as f32, p[2] as f32]
    } else {
        DEFAULT_EYE_LENS_LOCAL
    };

    // Compute posed front console pad center from `L_MonitorHinge02` & `R_MonitorHinge02` (or `MonitorBase`).
    let hinge_bones: Vec<usize> = ["L_MonitorHinge02", "R_MonitorHinge02"]
        .iter()
        .filter_map(|name| find_bone(name))
        .collect();
    let console_pad = if let Some(aabb) =
        (!hinge_bones.is_empty()).then(|| bone_vertex_aabb(&native_mesh.mesh, posed_positions, &hinge_bones)).flatten()
    {
        [
            0.5 * (aabb.min[0] + aabb.max[0]) + 1.0,
            0.5 * (aabb.min[1] + aabb.max[1]),
            0.5 * (aabb.min[2] + aabb.max[2]),
        ]
    } else if let Some(bi) = find_bone("MonitorBase")
        && let Some(p) = pose.bone_position(bi)
        && p.iter().all(|c| c.is_finite() && (*c as f32).is_finite())
    {
        [(p[0] as f32) + 6.0, p[1] as f32, (p[2] as f32) + 14.0]
    } else {
        DEFAULT_CONSOLE_PAD_LOCAL
    };

    // Place floating map-name holographic banner right above the station's front head (`EyeLid` /
    // `TopHull`, staying below interior rotunda ceilings) when those bones exist, falling back to
    // `Antenna3 + 28 uu` when head bones are absent.
    let eyelid_aabb =
        find_bone("EyeLid").and_then(|bi| bone_vertex_aabb(&native_mesh.mesh, posed_positions, &[bi]));
    let holo_banner = if let Some(lid) = eyelid_aabb {
        [
            eye_lens[0] + 2.5,
            eye_lens[1],
            lid.max[2] + 16.0,
        ]
    } else if let Some(tip) = antenna_tip {
        [tip[0], tip[1], tip[2] + 28.0]
    } else {
        DEFAULT_HOLO_BANNER_LOCAL
    };

    StationVisualAnchors {
        projectors,
        data_orb,
        antenna_tip: antenna_tip_resolved,
        eye_lens,
        console_pad,
        holo_banner,
        front_dir: [1.0, 0.0, 0.0],
    }
}

fn bone_vertex_aabb(
    mesh: &SkeletalMesh,
    posed_positions: &[[f32; 3]],
    bones: &[usize],
) -> Option<Aabb> {
    let mut pts = Vec::new();
    for (vi, v) in mesh.vertices.iter().enumerate() {
        if v.influences
            .iter()
            .any(|inf| inf.weight > 0.25 && bones.contains(&inf.bone))
            && let Some(&pos) = posed_positions.get(vi)
        {
            pts.push(pos);
        }
    }
    Aabb::from_points(&pts)
}

// ------------------------------------------------------------------------------------------------ hologram & banner geometry builders

/// Builds the authentic 3-section translucent Fast Travel holographic mesh using default anchors
/// (`UNVERIFIED` host visual approximation):
/// - Section 0: 4 projector pod lens quads + circular Eye lens quad + compact `FX_DataOrb` lens
/// - Section 1: subtle open-ended translucent cyan beam cone at `FX_DataOrb`
/// - Section 2: front green status console pad quad
pub fn build_hologram_mesh() -> MeshData {
    build_hologram_mesh_for_anchors(&StationVisualAnchors::default())
}

/// Builds the authentic 3-section translucent Fast Travel holographic mesh anchored to `anchors`
/// (`UNVERIFIED` host visual approximation).
pub fn build_hologram_mesh_for_anchors(anchors: &StationVisualAnchors) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut sections = Vec::with_capacity(3);

    // Section 0: 4 posed projector pod lenses + Eye lens + compact FX_DataOrb crossed lenses.
    let sec0_start = indices.len() as u32;
    for &center in &anchors.projectors {
        append_front_quad(
            &mut vertices,
            &mut indices,
            center,
            PROJECTOR_LENS_HALF_SIZE,
            PROJECTOR_LENS_HALF_SIZE,
        );
    }
    append_front_quad(
        &mut vertices,
        &mut indices,
        anchors.eye_lens,
        EYE_LENS_HALF_SIZE,
        EYE_LENS_HALF_SIZE,
    );
    append_front_quad(
        &mut vertices,
        &mut indices,
        anchors.data_orb,
        DATA_ORB_LENS_HALF_SIZE,
        DATA_ORB_LENS_HALF_SIZE,
    );
    append_side_quad(
        &mut vertices,
        &mut indices,
        anchors.data_orb,
        DATA_ORB_LENS_HALF_SIZE,
        DATA_ORB_LENS_HALF_SIZE,
    );
    sections.push(SectionRange {
        first_index: sec0_start,
        index_count: (indices.len() as u32) - sec0_start,
    });

    // Section 1: subtle translucent cyan beam cone at FX_DataOrb.
    let sec1_start = indices.len() as u32;
    append_open_beam_cone(
        &mut vertices,
        &mut indices,
        anchors.data_orb,
        DATA_BEAM_BASE_RADIUS,
        DATA_BEAM_TOP_RADIUS,
        DATA_BEAM_HEIGHT,
        12,
    );
    sections.push(SectionRange {
        first_index: sec1_start,
        index_count: (indices.len() as u32) - sec1_start,
    });

    // Section 2: front green status console pad quad facing +X local.
    let sec2_start = indices.len() as u32;
    append_front_quad(
        &mut vertices,
        &mut indices,
        anchors.console_pad,
        CONSOLE_PAD_HALF_SIZE,
        CONSOLE_PAD_HALF_SIZE,
    );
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

/// Builds a single front-facing translucent quad for the floating glowing cyan map-name banner.
pub fn build_holo_banner_mesh(anchors: &StationVisualAnchors, width: f32) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let safe_w = if width.is_finite() {
        width.clamp(HOLO_BANNER_MIN_WIDTH, HOLO_BANNER_MAX_WIDTH)
    } else {
        HOLO_BANNER_MIN_WIDTH
    };
    let half_w = safe_w * 0.5;
    let half_h = HOLO_BANNER_HEIGHT * 0.5;
    append_front_quad(&mut vertices, &mut indices, anchors.holo_banner, half_w, half_h);
    let index_count = indices.len() as u32;
    MeshData {
        path: "Procedural:FastTravelHoloBanner".to_string(),
        vertices,
        indices,
        sections: vec![SectionRange {
            first_index: 0,
            index_count,
        }],
        lightmap_uvs: false,
    }
}

/// Emits a quad facing `+X` local with viewer-consistent left-to-right UVs in UE3's left-handed
/// frame (`+Y` = viewer left `u=0`, `-Y` = viewer right `u=1`, `+Z` = top `v=0`, `-Z` = bottom `v=1`).
fn append_front_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    half_w: f32,
    half_h: f32,
) {
    let base = vertices.len() as u32;
    let normal = [1.0, 0.0, 0.0];
    let corners = [
        ([center[0], center[1] + half_w, center[2] - half_h], [0.0, 1.0]), // bottom-left
        ([center[0], center[1] - half_w, center[2] - half_h], [1.0, 1.0]), // bottom-right
        ([center[0], center[1] - half_w, center[2] + half_h], [1.0, 0.0]), // top-right
        ([center[0], center[1] + half_w, center[2] + half_h], [0.0, 0.0]), // top-left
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

/// Emits a vertical crossed quad facing `+Y` local so the compact `FX_DataOrb` lens reads cleanly
/// from oblique side angles as well as head-on.
fn append_side_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    half_w: f32,
    half_h: f32,
) {
    let base = vertices.len() as u32;
    let normal = [0.0, 1.0, 0.0];
    let corners = [
        ([center[0] - half_w, center[1], center[2] - half_h], [0.0, 1.0]),
        ([center[0] + half_w, center[1], center[2] - half_h], [1.0, 1.0]),
        ([center[0] + half_w, center[1], center[2] + half_h], [1.0, 0.0]),
        ([center[0] - half_w, center[1], center[2] + half_h], [0.0, 0.0]),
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

fn append_open_beam_cone(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    base_center: [f32; 3],
    base_radius: f32,
    top_radius: f32,
    height: f32,
    segs: u32,
) {
    let base = vertices.len() as u32;
    let slope_len = sqrt_f64(
        f64::from(height) * f64::from(height)
            + f64::from(top_radius - base_radius) * f64::from(top_radius - base_radius),
    )
    .max(1e-6);
    let nz = (-f64::from(top_radius - base_radius) / slope_len) as f32;
    let nr = (f64::from(height) / slope_len) as f32;

    for i in 0..=segs {
        let u = f64::from(i) / f64::from(segs);
        let theta = u * std::f64::consts::TAU;
        let c = cos_f64(theta) as f32;
        let s = sin_f64(theta) as f32;
        let normal = [c * nr, s * nr, nz];

        vertices.push(Vertex {
            position: [
                base_center[0] + c * base_radius,
                base_center[1] + s * base_radius,
                base_center[2],
            ],
            normal,
            uv: [u as f32, 1.0],
            lightmap_uv: [u as f32, 1.0],
        });
        vertices.push(Vertex {
            position: [
                base_center[0] + c * top_radius,
                base_center[1] + s * top_radius,
                base_center[2] + height,
            ],
            normal,
            uv: [u as f32, 0.0],
            lightmap_uv: [u as f32, 0.0],
        });
    }

    for i in 0..segs {
        let a = base + i * 2;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        indices.extend_from_slice(&[a, c, b, b, c, d]);
    }
}

// ------------------------------------------------------------------------------------------------ procedural alpha textures & holographic map banner

/// Derives a human-readable holographic banner label from a cooked UE3 level name at runtime
/// (e.g., `"Sanctuary_P"` -> `"Sanctuary"`, `"SouthernShelf_P"` -> `"Southern Shelf"`).
pub fn map_display_name(level_name: &str) -> String {
    let base = level_name
        .rsplit([':', '/', '\\', '.'])
        .next()
        .unwrap_or(level_name)
        .trim();

    let mut stem = base.to_string();
    for suffix in ["_Dynamic", "_Light", "_Audio", "_Combat", "_Terrain", "_SF", "_P"] {
        let bytes = stem.as_bytes();
        let sbytes = suffix.as_bytes();
        if bytes.len() > sbytes.len()
            && bytes[bytes.len() - sbytes.len()..].eq_ignore_ascii_case(sbytes)
        {
            stem.truncate(bytes.len() - sbytes.len());
            break;
        }
    }

    let mut out = String::with_capacity(stem.len() + 4);
    let mut prev_lower = false;
    let mut start_of_word = true;
    for ch in stem.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            prev_lower = false;
            start_of_word = true;
            continue;
        }
        if prev_lower && ch.is_ascii_uppercase() && !out.ends_with(' ') {
            out.push(' ');
            start_of_word = true;
        }
        if start_of_word {
            out.push(ch.to_ascii_uppercase());
            start_of_word = false;
        } else {
            out.push(ch);
        }
        prev_lower = ch.is_ascii_lowercase();
    }

    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Fast Travel".to_string()
    } else {
        trimmed.to_string()
    }
}

fn banner_width_for_label(label: &str) -> f32 {
    let chars = label.chars().count().max(4) as f32;
    (chars * HOLO_BANNER_CHAR_WIDTH + 12.0).clamp(HOLO_BANNER_MIN_WIDTH, HOLO_BANNER_MAX_WIDTH)
}

fn sanitize_texture_slug(label: &str) -> String {
    let mut slug = String::with_capacity(label.len());
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "station".to_string()
    } else {
        trimmed.to_string()
    }
}

fn resolve_station_banner_label(
    station: &PlacedTravelStation,
    station_display_names: &DetMap<String, String>,
) -> String {
    if let Some(explicit) = station_display_names.get(&station.path)
        && !explicit.trim().is_empty()
    {
        return explicit.trim().to_string();
    }
    if let Some(def) = station.travel_definition.as_deref()
        && let Some(leaf) = extract_safe_leaf_token(def)
    {
        if leaf.eq_ignore_ascii_case("GlacialIgloo") {
            return "Claptrap's Place".to_string();
        }
        if let Some(spec) = lookup_known_zone_spec(leaf) {
            return spec.display_name.to_string();
        }
    }
    if !station.level.eq_ignore_ascii_case("Synthetic")
        && let Some(spec) = lookup_known_zone_spec(&station.level)
    {
        return spec.display_name.to_string();
    }
    map_display_name(&station.level)
}

#[cfg(test)]
fn populate_procedural_hologram_textures(
    stations: &[PlacedTravelStation],
    textures: &mut DetMap<String, TextureAsset>,
) {
    let empty_names = DetMap::new();
    populate_procedural_hologram_textures_with_names(stations, &empty_names, textures);
}

fn populate_procedural_hologram_textures_with_names(
    stations: &[PlacedTravelStation],
    station_display_names: &DetMap<String, String>,
    textures: &mut DetMap<String, TextureAsset>,
) {
    if !stations.iter().any(|s| s.kind.is_fast_travel()) {
        return;
    }

    let lens_key = FastTravelStationsState::projector_lens_texture_key();
    textures
        .entry(lens_key.clone())
        .or_insert_with(|| build_projector_lens_texture(&lens_key));

    let beam_key = FastTravelStationsState::data_beam_texture_key();
    textures
        .entry(beam_key.clone())
        .or_insert_with(|| build_data_beam_texture(&beam_key));

    let pad_key = FastTravelStationsState::console_pad_texture_key();
    textures
        .entry(pad_key.clone())
        .or_insert_with(|| build_console_pad_texture(&pad_key));

    for station in stations.iter().filter(|s| s.kind.is_fast_travel()) {
        let label = resolve_station_banner_label(station, station_display_names);
        let sign_key = FastTravelStationsState::holo_sign_texture_key(&label);
        textures
            .entry(sign_key.clone())
            .or_insert_with(|| rasterize_holo_banner_texture(&sign_key, &label));
    }
}

/// Generates a `64x64` RGBA radial glowing cyan-white projector lens texture with smooth alpha
/// falloff to `0` at the border (ensuring alpha blending without cel-ink outlines).
pub fn build_projector_lens_texture(path: &str) -> TextureAsset {
    const SIZE: u32 = 64;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let half = f64::from(SIZE) * 0.5;
    for y in 0..SIZE {
        let dy = (f64::from(y) + 0.5 - half) / half;
        for x in 0..SIZE {
            let dx = (f64::from(x) + 0.5 - half) / half;
            let r = sqrt_f64(dx * dx + dy * dy);
            let off = ((y * SIZE + x) * 4) as usize;
            if r >= 0.98 {
                continue;
            }
            let core = exp_f64(-(r * r) / 0.10);
            let halo = exp_f64(-(r * r) / 0.34);
            let edge_fade = ((0.98 - r) / 0.22).clamp(0.0, 1.0);
            let alpha = ((core * 0.95 + halo * 0.65) * edge_fade).clamp(0.0, 1.0);
            let cr = (0.14 + 0.84 * core).clamp(0.0, 1.0);
            let cg = (0.86 + 0.14 * core).clamp(0.0, 1.0);
            let cb = 1.0;
            rgba[off] = f64_to_u8(cr);
            rgba[off + 1] = f64_to_u8(cg);
            rgba[off + 2] = f64_to_u8(cb);
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }
    rgba_texture_asset(path, SIZE, SIZE, rgba)
}

/// Generates a `64x64` RGBA subtle translucent cyan projector beam texture fading cleanly to
/// `alpha = 0` along its top tip and silhouette edges.
pub fn build_data_beam_texture(path: &str) -> TextureAsset {
    const SIZE: u32 = 64;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        let v = (f64::from(y) + 0.5) / f64::from(SIZE); // 0 at top tip, 1 at base emitter
        let v_fade = v * v;
        for x in 0..SIZE {
            let u = (f64::from(x) + 0.5) / f64::from(SIZE);
            let band = 0.72 + 0.28 * sin_f64(u * std::f64::consts::TAU * 3.0);
            let alpha = (0.38 * v_fade * band).clamp(0.0, 0.45);
            let off = ((y * SIZE + x) * 4) as usize;
            rgba[off] = f64_to_u8(0.18 + 0.25 * v_fade);
            rgba[off + 1] = f64_to_u8(0.88 + 0.10 * v_fade);
            rgba[off + 2] = 255;
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }
    rgba_texture_asset(path, SIZE, SIZE, rgba)
}

/// Generates a `128x128` RGBA glowing green front status console screen texture matching the
/// Fast Travel station's illuminated green console pad (`UNVERIFIED` host approximation).
pub fn build_console_pad_texture(path: &str) -> TextureAsset {
    const SIZE: u32 = 128;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let inv = 1.0 / f64::from(SIZE);
    for y in 0..SIZE {
        let ny = (f64::from(y) + 0.5) * inv * 2.0 - 1.0; // -1..1
        for x in 0..SIZE {
            let nx = (f64::from(x) + 0.5) * inv * 2.0 - 1.0;
            let off = ((y * SIZE + x) * 4) as usize;
            let ax = nx.abs();
            let ay = ny.abs();
            if ax > 0.94 || ay > 0.94 {
                continue;
            }
            // Outer rounded-box soft glow + bright green glass backing.
            let box_edge = ax.max(ay);
            let frame_glow = exp_f64(-((box_edge - 0.80) * (box_edge - 0.80)) / 0.004);
            let inner_glass = if box_edge < 0.82 { 0.36 } else { 0.0 };

            // Two glowing side indicator tabs (left/right middle).
            let side_bar = if ax > 0.60 && ax < 0.86 && ay < 0.18 {
                0.85
            } else {
                0.0
            };

            // Central circular emblem + glowing green thumbs-up silhouette matching
            // `01_real_fast_travel_station.png` (`UNVERIFIED` procedural shape).
            let r = sqrt_f64(nx * nx + ny * ny);
            let circle_ring = exp_f64(-((r - 0.44) * (r - 0.44)) / 0.0045);
            let emblem_fill = if r < 0.38 { 0.62 } else { 0.0 };
            // Thumbs-up palm box + raised thumb stroke (`y` increases downward).
            let in_cuff = nx > -0.22 && nx < -0.10 && ny > -0.02 && ny < 0.22;
            let in_palm = nx > -0.09 && nx < 0.19 && ny > -0.03 && ny < 0.21;
            let thumb_d = dist_point_to_segment(nx, ny, -0.04, -0.02, 0.02, -0.22);
            let thumb_glow = exp_f64(-(thumb_d * thumb_d) / 0.0042);
            let icon_glow = if in_cuff || in_palm {
                0.92f64.max(thumb_glow)
            } else {
                thumb_glow
            };

            let intensity = (inner_glass
                + frame_glow * 0.70
                + side_bar
                + circle_ring * 0.78
                + emblem_fill * 0.40
                + icon_glow * 0.96)
                .clamp(0.0, 1.0);
            let edge_mask = ((0.94 - box_edge) / 0.10).clamp(0.0, 1.0);
            let alpha = (intensity * edge_mask).clamp(0.0, 0.92);

            let cr = (0.14 + 0.56 * icon_glow + 0.16 * emblem_fill).clamp(0.0, 1.0);
            let cg = (0.74 + 0.26 * (frame_glow.max(icon_glow).max(emblem_fill))).clamp(0.0, 1.0);
            let cb = (0.26 + 0.30 * icon_glow).clamp(0.0, 1.0);
            rgba[off] = f64_to_u8(cr);
            rgba[off + 1] = f64_to_u8(cg);
            rgba[off + 2] = f64_to_u8(cb);
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }
    rgba_texture_asset(path, SIZE, SIZE, rgba)
}

/// Procedurally rasterizes `label` into a `512x128` alpha-blended glowing cyan holographic banner
/// [`TextureAsset`] using clean geometric SDF stroke polylines + soft cyan outer halo (zero
/// embedded bitmaps or hardcoded map names; works for any level name).
pub fn rasterize_holo_banner_texture(path: &str, label: &str) -> TextureAsset {
    const W: u32 = 512;
    const H: u32 = 128;

    let chars: Vec<char> = label.chars().take(24).collect();
    let count = chars.len().max(1);

    // Compute centered horizontal glyph layout in pixel coordinates.
    let margin_x = 26.0f64;
    let usable_w = f64::from(W) - 2.0 * margin_x;
    let raw_step = usable_w / (count as f64);
    let step = raw_step.clamp(18.0, 50.0);
    let glyph_w = step * 0.76;
    let glyph_h = (step * 1.48).clamp(44.0, 74.0);
    let total_w = (count as f64 - 1.0) * step + glyph_w;
    let start_x = (f64::from(W) - total_w) * 0.5;
    let top_y = (f64::from(H) - glyph_h) * 0.5;

    // Collect world-pixel stroke segments for every glyph in the string.
    let mut segments: Vec<[f64; 4]> = Vec::with_capacity(count * 6);
    for (idx, &ch) in chars.iter().enumerate() {
        let ox = start_x + (idx as f64) * step;
        let is_lower = ch.is_ascii_lowercase();
        let (y0, h) = if is_lower {
            (top_y + glyph_h * 0.24, glyph_h * 0.76)
        } else {
            (top_y, glyph_h)
        };
        push_glyph_segments(ch, ox, y0, glyph_w, h, &mut segments);
    }

    let mut rgba = vec![0u8; (W * H * 4) as usize];
    if segments.is_empty() {
        return rgba_texture_asset(path, W, H, rgba);
    }

    let core_r = (glyph_h * 0.044).clamp(2.0, 3.2);
    let halo_sigma = (glyph_h * 0.068).clamp(3.0, 4.8);
    let max_d = core_r + halo_sigma * 2.1;
    let max_d_sq = max_d * max_d;

    for py in 0..H {
        let fy = f64::from(py) + 0.5;
        let row = (py * W) as usize;
        for px in 0..W {
            let fx = f64::from(px) + 0.5;
            let mut min_d_sq = max_d_sq;
            for seg in &segments {
                // Fast bounding-box rejection per segment.
                let min_x = seg[0].min(seg[2]) - max_d;
                let max_x = seg[0].max(seg[2]) + max_d;
                if fx < min_x || fx > max_x {
                    continue;
                }
                let min_y = seg[1].min(seg[3]) - max_d;
                let max_y = seg[1].max(seg[3]) + max_d;
                if fy < min_y || fy > max_y {
                    continue;
                }
                let d_sq = dist_sq_point_to_segment(fx, fy, seg[0], seg[1], seg[2], seg[3]);
                if d_sq < min_d_sq {
                    min_d_sq = d_sq;
                }
            }
            if min_d_sq >= max_d_sq {
                continue;
            }
            let d = sqrt_f64(min_d_sq);
            let core_cov = ((core_r + 0.9 - d) / 1.3).clamp(0.0, 1.0);
            // Bright cyan-mint rim around a softly translucent teal-blue stroke interior,
            // matching the outlined neon lettering in `01_real_fast_travel_station.png`.
            let rim_band = exp_f64(-((d - core_r * 0.92) * (d - core_r * 0.92)) / 2.2);
            let rim_glow = if d > core_r {
                let t = (d - core_r) / halo_sigma;
                exp_f64(-(t * t))
            } else {
                1.0
            };
            // Subtle holographic scanline modulation for Borderlands 2 ECHO/Fast-Travel feel.
            let scan = if (py & 1) == 0 { 1.0 } else { 0.88 };
            let alpha = ((core_cov * 0.94 + rim_band * 0.35 + (1.0 - core_cov) * rim_glow * 0.52)
                * scan)
                .clamp(0.0, 1.0);
            if alpha <= 0.025 {
                continue;
            }
            let cr = (0.10 + 0.38 * core_cov + 0.32 * rim_band).clamp(0.0, 1.0);
            let cg = (0.80 + 0.14 * core_cov + 0.06 * rim_band).clamp(0.0, 1.0);
            let cb = (0.90 + 0.10 * core_cov.max(rim_band)).clamp(0.0, 1.0);
            let off = (row + px as usize) * 4;
            rgba[off] = f64_to_u8(cr);
            rgba[off + 1] = f64_to_u8(cg);
            rgba[off + 2] = f64_to_u8(cb);
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }

    rgba_texture_asset(path, W, H, rgba)
}

/// Decodes symbolic polyline strings (space-separated polylines of `-`-joined `xy` pairs on an
/// `a..i` x `a..m` grid where `c = 0.0` top and `k = 1.0` baseline) into pixel-space segments.
fn push_glyph_segments(ch: char, ox: f64, y0: f64, gw: f64, gh: f64, out: &mut Vec<[f64; 4]>) {
    let decode_pt = |pair: &str| -> Option<(f64, f64)> {
        let mut bs = pair.bytes();
        let bx = bs.next()?;
        let by = bs.next()?;
        if !bx.is_ascii_lowercase() || !by.is_ascii_lowercase() {
            return None;
        }
        let x = f64::from(bx - b'a') / 8.0;
        let y = (f64::from(by - b'a') - 2.0) / 8.0;
        Some((ox + x * gw, y0 + y * gh))
    };
    for poly in glyph_polylines(ch).split_whitespace() {
        let mut prev: Option<(f64, f64)> = None;
        for pt in poly.split('-') {
            if let Some(cur) = decode_pt(pt) {
                if let Some(p) = prev {
                    out.push([p.0, p.1, cur.0, cur.1]);
                }
                prev = Some(cur);
            }
        }
    }
}

/// Clean geometric sans-serif polylines for procedural holographic banner lettering (`A-Z`,
/// `a-z`, `0-9`, `-`, `'`). Coordinates use lowercase grid letters (`x` in `a..i`, `y` in `a..m`
/// with `c` = top, `k` = baseline, `a` = ascender, `m` = descender).
fn glyph_polylines(ch: char) -> &'static str {
    match ch {
        'A' => "ak-dc-fc-ik bh-hh",
        'B' => "bc-bk bc-gc-he-gg-bc gg-hi-gk-bk",
        'C' => "hd-gc-cc-bd-bj-ck-gk-hj",
        'D' => "bc-bk bc-fc-he-hi-fk-bk",
        'E' => "bc-bk bc-hc bg-gg bk-hk",
        'F' => "bc-bk bc-hc bg-gg",
        'G' => "hd-gc-cc-bd-bj-ck-hk-hg-eg",
        'H' => "bc-bk hc-hk bg-hg",
        'I' => "cc-gc ec-ek ck-gk",
        'J' => "hc-hi-gk-ck-bi",
        'K' => "bc-bk hc-bg df-hk",
        'L' => "bc-bk-hk",
        'M' => "ak-ac-eg-ic-ik",
        'N' => "bk-bc-hk-hc",
        'O' | '0' => "cc-gc-hd-hj-gk-ck-bj-bd-cc",
        'P' => "bk-bc-gc-hd-hf-gg-bg",
        'Q' => "cc-gc-hd-hj-gk-ck-bj-bd-cc fh-il",
        'R' => "bk-bc-gc-hd-hf-gg-bg eg-hk",
        'S' | '5' => "hd-gc-cc-bd-bf-cg-gg-hh-hj-gk-ck-bj",
        'T' => "ac-ic ec-ek",
        'U' => "bc-bj-ck-gk-hj-hc",
        'V' => "bc-ek-hc",
        'W' => "ac-ck-ef-gk-ic",
        'X' => "bc-hk hc-bk",
        'Y' => "bc-eg-hc eg-ek",
        'Z' => "bc-hc-bk-hk",
        // Complete geometric lowercase letters matching BL2's rounded-square Fast Travel title style.
        'a' => "cd-gd-he-hk hg-cg-bh-bj-ck-hk",
        'b' => "ba-bk bd-gd-he-hj-gk-bk",
        'c' => "he-gd-cd-be-bj-ck-gk-hj",
        'd' => "ha-hk hd-cd-be-bj-ck-hk",
        'e' => "bh-hh-he-gd-cd-be-bj-ck-gk-hj",
        'f' => "ga-ea-db-dk bd-gd",
        'g' => "hd-cd-be-bi-cj-hj hd-hl-gm-cm",
        'h' => "ba-bk bf-cd-gd-he-hk",
        'i' => "eb-ec ed-ek",
        'j' => "fb-fc fd-fl-em-cm",
        'k' => "ba-bk hd-bh eg-hk",
        'l' => "ea-ej-fk-gk",
        'm' => "bk-bd be-cd-ed-ee-ek ee-fd-gd-he-hk",
        'n' => "bk-bd be-cd-gd-he-hk",
        'o' => "cd-gd-he-hj-gk-ck-bj-be-cd",
        'p' => "bd-bm bd-gd-he-hj-gk-bk",
        'q' => "hd-hm hd-cd-be-bj-ck-hk",
        'r' => "bk-bd bf-dd-hd",
        's' => "he-gd-cd-be-bf-cg-gg-hh-hj-gk-ck-bj",
        't' => "ea-ej-fk-hk bd-hd",
        'u' => "bd-bj-ck-gk-hj hd-hk",
        'v' => "bd-ek-hd",
        'w' => "bd-ck-ef-gk-hd",
        'x' => "bd-hk hd-bk",
        'y' => "bd-bi-cj-hj hd-hl-gm-cm",
        'z' => "bd-hd-bk-hk",
        '1' => "cd-ec-ek ck-gk",
        '2' => "bd-cc-gc-hd-hf-bk-hk",
        '3' => "bc-gc-hd-gg-dg gg-hi-gk-bk",
        '4' => "gk-gc-bh-hh",
        '6' => "gc-cc-bd-bj-ck-gk-hj-hh-gg-bg",
        '7' => "bc-hc-dk",
        '8' => "cc-gc-hd-gg-cg-bd-cc cg-bi-ck-gk-hi-gg",
        '9' => "ck-gk-hj-hd-gc-cc-bd-bf-cg-hg",
        '-' => "bg-hg",
        '\'' => "ec-de",
        _ => "",
    }
}

fn dist_sq_point_to_segment(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq <= 1e-12 {
        0.0
    } else {
        (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0)
    };
    let cx = x1 + t * dx;
    let cy = y1 + t * dy;
    let ex = px - cx;
    let ey = py - cy;
    ex * ex + ey * ey
}

fn dist_point_to_segment(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    sqrt_f64(dist_sq_point_to_segment(px, py, x1, y1, x2, y2))
}

fn blank_rgba_texture_template() -> &'static TextureAsset {
    static TEMPLATE: OnceLock<TextureAsset> = OnceLock::new();
    TEMPLATE.get_or_init(|| {
        // Build a minimal valid 832/46 1-export 1x1 PF_A8R8G8B8 Texture2D package in memory so
        // procedural RGBA TextureAssets can be cloned cleanly without exposing internal constructors.
        let names = [
            "None",
            "Core",
            "Class",
            "Texture2D",
            "Format",
            "ByteProperty",
            "EPixelFormat",
            "PF_A8R8G8B8",
            "ProceduralTex",
        ];
        let mut table = Vec::new();
        for name in names {
            let len = (name.len() + 1) as i32;
            table.extend_from_slice(&len.to_le_bytes());
            table.extend_from_slice(name.as_bytes());
            table.push(0);
            table.extend_from_slice(&[0u8; 8]);
        }
        let header_size: usize = 48;
        let imports_at = header_size + table.len();
        // One import: Core.Class -> Texture2D (index -1).
        for word in [1i32, 0, 2, 0, 0, 3, 0] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        let exports_at = header_size + table.len();
        let payload_at = exports_at + 68;

        // Export payload: 4-byte NetIndex + Format ByteProperty + None + 16 zero bytes + 1x1 BGRA mip.
        let mut payload = Vec::new();
        payload.extend_from_slice(&0u32.to_le_bytes());
        // Tag: Format (4), ByteProperty (5), size=8, idx=0, detail=EPixelFormat (6), value=PF_A8R8G8B8 (7).
        for word in [4i32, 0, 5, 0, 8, 0, 6, 0, 7, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        // None terminator (name 0, number 0).
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        // 16-byte pre-mip header + mip count (1) + flags (0) + decoded (4) + stored (4) + offset (0) + 4 px + w (1) + h (1).
        payload.extend_from_slice(&[0u8; 16]);
        for word in [1u32, 0, 4, 4, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.extend_from_slice(&[0u8; 4]);
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());

        // Export row (68 bytes): class=-1, super=0, outer=0, name=8, number=0, archetype=0, flags=0.
        for word in [-1i32, 0, 0, 8, 0, 0] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        table.extend_from_slice(&0u64.to_le_bytes());
        for word in [payload.len() as i32, payload_at as i32, 0, 0] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        table.extend_from_slice(&[0u8; 20]);
        table.extend_from_slice(&payload);

        let version_word: u32 = 832 | (46 << 16);
        let summary_words: [u32; 12] = [
            0x9e2a_83c1,
            version_word,
            header_size as u32,
            0,
            0,
            names.len() as u32,
            header_size as u32,
            1,
            exports_at as u32,
            1,
            imports_at as u32,
            0,
        ];
        let mut data = Vec::with_capacity(header_size + table.len());
        for w in summary_words {
            data.extend_from_slice(&w.to_le_bytes());
        }
        data.extend_from_slice(&table);

        let pkg = Package::from_decoded(PathBuf::new(), "procedural_fast_travel".to_string(), data)
            .expect("minimal 1x1 procedural Texture2D package must parse");
        read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new("."))
            .expect("minimal 1x1 procedural Texture2D export must decode")
    })
}

fn rgba_texture_asset(path: &str, width: u32, height: u32, rgba: Vec<u8>) -> TextureAsset {
    let mut tex = blank_rgba_texture_template().clone();
    tex.path = path.to_string();
    tex.format = PixelFormat::A8R8G8B8;
    tex.cache_name.clear();
    tex.serialized_mip_count = 1;
    tex.mips.truncate(1);
    if let Some(mip) = tex.mips.first_mut() {
        let byte_len = u32::try_from(rgba.len()).unwrap_or(u32::MAX);
        mip.index = 0;
        mip.flags = 0;
        mip.decoded_bytes = byte_len;
        mip.stored_bytes = byte_len;
        mip.offset = 0;
        mip.width = width;
        mip.height = height;
        mip.rgba = rgba;
    }
    tex
}

// ------------------------------------------------------------------------------------------------ multi-map travel resolution & discovery (UNVERIFIED host stand-in)

/// Clean-room table mapping Borderlands 2 Fast Travel station / outpost object names to their
/// canonical base-game persistent map package stems (`<MapName>_P`, without `.upk`).
///
/// Object names and map package filenames are permitted by `AGENTS.md` rule 1.
/// **Status: UNVERIFIED** host stand-in (live cross-map transition carryover is unverified in the
/// running game).
const KNOWN_STATION_TO_MAP: &[(&str, &str)] = &[
    ("Sanctuary", "Sanctuary_P"),
    ("SanctuaryAir", "SanctuaryAir_P"),
    ("Sanctuary_Hole", "Sanctuary_Hole_P"),
    ("SanctuaryHole", "Sanctuary_Hole_P"),
    ("SouthernShelf", "SouthernShelf_P"),
    ("SouthernShelfTown", "SouthernShelf_P"),
    ("LiarsBerg", "SouthernShelf_P"),
    ("Glacial", "Glacial_P"),
    ("GlacialIgloo", "Glacial_P"),
    ("GlacialIntro", "Glacial_P"),
    ("WindshearWaste", "Glacial_P"),
    ("ClaptrapsPlace", "Glacial_P"),
    ("IceEast", "Ice_P"),
    ("ThreeHornsDivide", "Ice_P"),
    ("Ice", "Ice_P"),
    ("IceWest", "Frost_P"),
    ("ThreeHornsValley", "Frost_P"),
    ("Frost", "Frost_P"),
    ("IceCanyon", "IceCanyon_P"),
    ("GoshDam", "Dam_P"),
    ("Dam", "Dam_P"),
    ("DamTop", "DamTop_P"),
    ("Interlude", "Interlude_P"),
    ("TundraExpress", "TundraExpress_P"),
    ("TundraExpressSecret", "TundraExpress_P"),
    ("Wilhelm", "TundraTrain_P"),
    ("TundraTrain", "TundraTrain_P"),
    ("TheFridge", "Fridge_P"),
    ("Fridge", "Fridge_P"),
    ("Outwash", "Outwash_P"),
    ("Grass", "Grass_P"),
    ("Grass_A", "Grass_P"),
    ("Grass_B", "Grass_P"),
    ("Grass_C", "Grass_P"),
    ("Caverns", "Caverns_P"),
    ("PandoraPark", "PandoraPark_P"),
    ("Cliffs", "Grass_Cliffs_P"),
    ("Grass_Cliffs", "Grass_Cliffs_P"),
    ("Cliffs_Boss", "Boss_Cliffs_P"),
    ("Boss_Cliffs", "Boss_Cliffs_P"),
    ("Lynchwood", "Grass_Lynchwood_P"),
    ("Grass_Lynchwood", "Grass_Lynchwood_P"),
    ("HyperionCity", "HyperionCity_P"),
    ("Ash", "Ash_P"),
    ("CraterLake", "CraterLake_P"),
    ("OnFireStone", "Fyrestone_P"),
    ("Fyrestone", "Fyrestone_P"),
    ("FyrestoneOneWay", "Stockade_P"),
    ("Stockade", "Stockade_P"),
    ("FinalBossAscent", "FinalBossAscent_P"),
    ("SouthpawFactory", "SouthpawFactory_P"),
    ("Cove", "Cove_P"),
    ("Luckys", "Luckys_P"),
    ("HypInterlude", "HypInterlude_P"),
    ("Boss_Volcano", "Boss_Volcano_P"),
    ("Volcano_Boss_A", "Boss_Volcano_P"),
    ("Volcano_Boss_B", "Boss_Volcano_P"),
];

/// Raw `FastTravelStationDefinition` properties decoded from a UE3 package (`Startup.upk`,
/// `GD_FastTravelStations_SF.upk`, or a synthetic test fixture).
///
/// **Status: UNVERIFIED** in the running game (property extraction is structural only).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedTravelDef {
    /// Full UE3 object path of the export (e.g. `"GD_FastTravelStations.Sanctuary.Sanctuary"`).
    pub export_path: String,
    /// Leaf station object name (e.g. `"Sanctuary"`, `"IceEast"`, `"GlacialIgloo"`).
    pub station_id: String,
    /// Display label from `StationDisplayName`, `OutpostDisplayName`, `StationSign`, or fallback.
    pub display_name: String,
    /// Persistent map package name from `StationLevelName` / `LevelName` (without `.upk`).
    pub level_name: String,
    /// True when `bInitiallyActive` is set on the definition export.
    pub initially_active: bool,
    /// True when `bSendOnly` is set (one-way exit station that is not a normal destination).
    pub send_only: bool,
}

/// One resolved or installed Fast Travel destination mapped to its persistent map `.upk` package
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledTravelDestination {
    /// Station / outpost identifier (e.g. `"Sanctuary"`, `"SouthernShelf"`, `"ThreeHornsDivide"`,
    /// `"WindshearWaste"`).
    pub station_id: String,
    /// Human-readable outpost display name.
    pub display_name: String,
    /// Canonical persistent map package name without `.upk` (e.g. `"Sanctuary_P"`,
    /// `"SouthernShelf_P"`, `"Ice_P"`, `"Glacial_P"`).
    pub map_package_name: String,
    /// Resolved `<cooked_dir>/<map_package_name>.upk` path when present on disk.
    pub upk_path: Option<PathBuf>,
    /// True when this destination's map matches the currently loaded map.
    pub is_current_map: bool,
    /// True when `<map_package_name>.upk` exists on disk under `cooked_dir`.
    pub installed: bool,
}

/// Validated cross-map (or same-map) Fast Travel transition plan (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTransitionRequest {
    /// Canonical target map package name without `.upk` (e.g. `"SouthernShelf_P"`).
    pub target_map_name: String,
    /// Target station / outpost identifier.
    pub target_station_id: String,
    /// Human-readable target display name.
    pub target_display_name: String,
    /// Target `<cooked_dir>/<target_map_name>.upk` path.
    pub target_upk_path: PathBuf,
    /// True when the destination resolves to the currently loaded map (in-map warp).
    pub is_same_map: bool,
}

impl MapTransitionRequest {
    /// Builds a deterministic [`ArrivalSpawnRequest`] for the destination map from this
    /// transition request and optional [`CampaignTravelCarryover`] (`UNVERIFIED`; lane WD-9).
    pub fn to_arrival_spawn_request(
        &self,
        source_map: Option<&str>,
        carryover: Option<&CampaignTravelCarryover>,
        fallback_spawn: ([f32; 3], f32),
    ) -> ArrivalSpawnRequest {
        let carryover_tag = carryover
            .and_then(|c| c.target_spawn_tag.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let station_tag = {
            let trimmed = self.target_station_id.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        };
        let arrival_tag = carryover_tag.or(station_tag);
        let travel_kind = if let Some(tag) = arrival_tag {
            infer_arrival_travel_kind(tag, source_map.is_some())
        } else if source_map.is_some() {
            ArrivalTravelKind::LevelPortal
        } else {
            ArrivalTravelKind::FastTravelStation
        };
        ArrivalSpawnRequest {
            target_map: self.target_map_name.clone(),
            arrival_tag: arrival_tag.map(str::to_string),
            source_map: source_map
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            travel_kind,
            fallback_spawn,
        }
    }
}

// ------------------------------------------------------------------------------------------------ map zone profiles & warp sequence state (lane WG1; UNVERIFIED host stand-in)

/// High-level biome / environment classification for Borderlands 2 maps
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapBiomeKind {
    SanctuaryHub,
    GlacialSnow,
    Tundra,
    AridBadlands,
    Industrial,
    CaveFacility,
    FrontEnd,
}

/// Host-side linear lighting and atmosphere tint hints for a [`MapBiomeKind`]
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeAtmosphereHint {
    /// Ambient sky/fill linear RGB tint (`UNVERIFIED`).
    pub ambient_tint: [f32; 3],
    /// Directional sunlight linear RGB tint (`UNVERIFIED`).
    pub sun_tint: [f32; 3],
    /// Distance / height fog linear RGB tint (`UNVERIFIED`).
    pub fog_tint: [f32; 3],
    /// Baseline fog density scalar in `[0.0, 1.0]` (`UNVERIFIED`).
    pub fog_density: f32,
    /// Snowfall / cold-air particle intensity in `[0.0, 1.0]` (`UNVERIFIED`).
    pub snowfall_intensity: f32,
}

impl MapBiomeKind {
    /// Concise display label for menus and zone subtitles (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            MapBiomeKind::SanctuaryHub => "Sanctuary Hub",
            MapBiomeKind::GlacialSnow => "Glacial Snow",
            MapBiomeKind::Tundra => "Tundra",
            MapBiomeKind::AridBadlands => "Arid Badlands",
            MapBiomeKind::Industrial => "Industrial",
            MapBiomeKind::CaveFacility => "Cave Facility",
            MapBiomeKind::FrontEnd => "Front End",
        }
    }

    /// Host-side biome lighting and atmosphere stand-in profile (`UNVERIFIED`).
    pub const fn atmosphere_hint(self) -> BiomeAtmosphereHint {
        match self {
            MapBiomeKind::GlacialSnow => BiomeAtmosphereHint {
                ambient_tint: [0.76, 0.86, 1.0],
                sun_tint: [0.92, 0.96, 1.0],
                fog_tint: [0.72, 0.82, 0.94],
                fog_density: 0.35,
                snowfall_intensity: 0.75,
            },
            MapBiomeKind::Tundra => BiomeAtmosphereHint {
                ambient_tint: [0.78, 0.84, 0.92],
                sun_tint: [0.95, 0.94, 0.90],
                fog_tint: [0.68, 0.75, 0.82],
                fog_density: 0.28,
                snowfall_intensity: 0.30,
            },
            MapBiomeKind::AridBadlands => BiomeAtmosphereHint {
                ambient_tint: [0.94, 0.84, 0.72],
                sun_tint: [1.0, 0.92, 0.78],
                fog_tint: [0.86, 0.74, 0.60],
                fog_density: 0.22,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::Industrial => BiomeAtmosphereHint {
                ambient_tint: [0.80, 0.82, 0.86],
                sun_tint: [0.98, 0.94, 0.88],
                fog_tint: [0.64, 0.66, 0.70],
                fog_density: 0.25,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::CaveFacility => BiomeAtmosphereHint {
                ambient_tint: [0.58, 0.66, 0.74],
                sun_tint: [0.82, 0.86, 0.92],
                fog_tint: [0.42, 0.48, 0.54],
                fog_density: 0.42,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::SanctuaryHub => BiomeAtmosphereHint {
                ambient_tint: [0.88, 0.90, 0.94],
                sun_tint: [1.0, 0.96, 0.90],
                fog_tint: [0.78, 0.82, 0.88],
                fog_density: 0.18,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::FrontEnd => BiomeAtmosphereHint {
                ambient_tint: [0.85, 0.88, 0.92],
                sun_tint: [1.0, 0.95, 0.88],
                fog_tint: [0.74, 0.78, 0.84],
                fog_density: 0.20,
                snowfall_intensity: 0.0,
            },
        }
    }
}

/// Host-side zone profile metadata for a Borderlands 2 map (**UNVERIFIED** host stand-in;
/// lane WG1 / PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Map package stems and zone names are permitted by `AGENTS.md` rule 1; biome buckets,
/// recommended levels, music cues, vehicle/link flags, and enemy archetype hints are own-words
/// clean-room stand-ins (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapZoneProfile {
    /// Canonical map package stem without `.upk` (e.g. `"Sanctuary_P"`, `"Glacial_P"`).
    pub map_stem: String,
    /// Human-readable display name for the zone (e.g. `"Sanctuary"`, `"Windshear Waste"`).
    pub display_name: String,
    /// High-level biome classification (`UNVERIFIED`).
    pub biome: MapBiomeKind,
    /// Recommended Normal Mode level (`UNVERIFIED` host stand-in).
    pub recommended_level: u8,
    /// True for non-hostile hubs and front-end menus (`UNVERIFIED`).
    pub is_safe_hub: bool,
    /// True when the zone supports Catch-A-Ride vehicles (`UNVERIFIED` host stand-in).
    pub supports_vehicles: bool,
    /// Ordered adjacent / Fast Travel linked map stems (`UNVERIFIED` host stand-in).
    pub linked_travel_maps: Vec<String>,
    /// Clean-room host music track hint (`UNVERIFIED`).
    pub default_music_track_hint: String,
    /// Clean-room host enemy archetype hint, or `None` for safe hubs / front-end (`UNVERIFIED`).
    pub default_enemy_archetype_hint: Option<String>,
}

impl MapZoneProfile {
    /// Concise subtitle summarizing biome and level/hub status (`UNVERIFIED` host wording).
    pub fn subtitle(&self) -> String {
        if self.biome == MapBiomeKind::FrontEnd {
            format!("{} • Menu", self.biome.label())
        } else if self.is_safe_hub {
            format!("{} • Safe Hub", self.biome.label())
        } else {
            format!("{} • Lv. {}", self.biome.label(), self.recommended_level)
        }
    }

    /// Host-side biome lighting and atmosphere stand-in profile (`UNVERIFIED`).
    pub const fn atmosphere_hint(&self) -> BiomeAtmosphereHint {
        self.biome.atmosphere_hint()
    }
}

struct KnownZoneSpec {
    map_stem: &'static str,
    display_name: &'static str,
    biome: MapBiomeKind,
    recommended_level: u8,
    is_safe_hub: bool,
    supports_vehicles: bool,
    linked_maps: &'static [&'static str],
    music_hint: &'static str,
    enemy_hint: Option<&'static str>,
    story_rank: u16,
    aliases: &'static [&'static str],
}

/// Clean-room table of major Borderlands 2 map zone profiles (`UNVERIFIED` host stand-in;
/// map package stems and zone names are allowed per `AGENTS.md` rule 1).
const KNOWN_MAP_ZONE_SPECS: &[KnownZoneSpec] = &[
    KnownZoneSpec {
        map_stem: "Glacial_P",
        display_name: "Windshear Waste",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 1,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["SouthernShelf_P"],
        music_hint: "glacial_ambient",
        enemy_hint: Some("bullymong"),
        story_rank: 10,
        aliases: &[
            "Glacial_P",
            "Glacial",
            "GlacialIntro_P",
            "GlacialIntro",
            "GlacialIgloo",
            "WindshearWaste",
            "Claptrap's Place",
            "ClaptrapsPlace",
        ],
    },
    KnownZoneSpec {
        map_stem: "SouthernShelf_P",
        display_name: "Southern Shelf",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 4,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Glacial_P", "Cove_P", "Ice_P", "Sanctuary_P"],
        music_hint: "southern_shelf_ambient",
        enemy_hint: Some("bandit_marauder"),
        story_rank: 20,
        aliases: &[
            "SouthernShelf_P",
            "SouthernShelf",
            "SouthernShelfTown",
            "LiarsBerg",
            "Liar's Berg",
        ],
    },
    KnownZoneSpec {
        map_stem: "Cove_P",
        display_name: "Southern Shelf Bay",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 6,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["SouthernShelf_P"],
        music_hint: "southern_shelf_bay_ambient",
        enemy_hint: Some("bandit_psycho"),
        story_rank: 30,
        aliases: &["Cove_P", "Cove", "SouthernShelfBay"],
    },
    KnownZoneSpec {
        map_stem: "Ice_P",
        display_name: "Three Horns Divide",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 7,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["SouthernShelf_P", "Sanctuary_P", "Frost_P"],
        music_hint: "three_horns_ambient",
        enemy_hint: Some("bullymong"),
        story_rank: 40,
        aliases: &[
            "Ice_P",
            "Ice",
            "IceEast",
            "IceEast_P",
            "ThreeHornsDivide",
            "ThreeHornsDivide_P",
            "Three Horns - Divide",
        ],
    },
    KnownZoneSpec {
        map_stem: "Sanctuary_P",
        display_name: "Sanctuary",
        biome: MapBiomeKind::SanctuaryHub,
        recommended_level: 1,
        is_safe_hub: true,
        supports_vehicles: false,
        linked_maps: &["Ice_P", "SouthernShelf_P", "Glacial_P"],
        music_hint: "sanctuary_hub",
        enemy_hint: None,
        story_rank: 50,
        aliases: &["Sanctuary_P", "Sanctuary", "SanctuaryAir_P", "SanctuaryAir"],
    },
    KnownZoneSpec {
        map_stem: "IceCanyon_P",
        display_name: "Frostburn Canyon",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 9,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Ice_P"],
        music_hint: "frostburn_canyon_ambient",
        enemy_hint: Some("bandit_psycho"),
        story_rank: 60,
        aliases: &["IceCanyon_P", "IceCanyon", "FrostburnCanyon"],
    },
    KnownZoneSpec {
        map_stem: "Frost_P",
        display_name: "Three Horns Valley",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 9,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["Ice_P", "Interlude_P"],
        music_hint: "three_horns_ambient",
        enemy_hint: Some("skag"),
        story_rank: 70,
        aliases: &["Frost_P", "Frost", "IceWest", "IceWest_P", "ThreeHornsValley"],
    },
    KnownZoneSpec {
        map_stem: "Dam_P",
        display_name: "Bloodshot Stronghold",
        biome: MapBiomeKind::Industrial,
        recommended_level: 11,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Ice_P", "DamTop_P"],
        music_hint: "bloodshot_industrial",
        enemy_hint: Some("bandit_psycho"),
        story_rank: 80,
        aliases: &["Dam_P", "Dam", "GoshDam", "BloodshotStronghold"],
    },
    KnownZoneSpec {
        map_stem: "DamTop_P",
        display_name: "Bloodshot Ramparts",
        biome: MapBiomeKind::Industrial,
        recommended_level: 12,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Dam_P"],
        music_hint: "bloodshot_industrial",
        enemy_hint: Some("hyperion_loader"),
        story_rank: 90,
        aliases: &["DamTop_P", "DamTop", "BloodshotRamparts"],
    },
    KnownZoneSpec {
        map_stem: "TundraExpress_P",
        display_name: "Tundra Express",
        biome: MapBiomeKind::Tundra,
        recommended_level: 13,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Ice_P"],
        music_hint: "tundra_express_ambient",
        enemy_hint: Some("varkid"),
        story_rank: 100,
        aliases: &["TundraExpress_P", "TundraExpress", "TundraExpressSecret"],
    },
    KnownZoneSpec {
        map_stem: "Interlude_P",
        display_name: "The Dust",
        biome: MapBiomeKind::AridBadlands,
        recommended_level: 14,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["Frost_P"],
        music_hint: "dust_badlands_ambient",
        enemy_hint: Some("spiderant"),
        story_rank: 110,
        aliases: &["Interlude_P", "Interlude", "TheDust"],
    },
    KnownZoneSpec {
        map_stem: "Sanctuary_Hole_P",
        display_name: "Sanctuary Hole",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 16,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Fridge_P"],
        music_hint: "cave_facility_ambient",
        enemy_hint: Some("bandit_marauder"),
        story_rank: 120,
        aliases: &["Sanctuary_Hole_P", "Sanctuary_Hole", "SanctuaryHole"],
    },
    KnownZoneSpec {
        map_stem: "Fridge_P",
        display_name: "The Fridge",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 17,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Sanctuary_Hole_P", "Grass_P"],
        music_hint: "cave_facility_ambient",
        enemy_hint: Some("rat_scavenger"),
        story_rank: 130,
        aliases: &["Fridge_P", "Fridge", "TheFridge"],
    },
    KnownZoneSpec {
        map_stem: "Caverns_P",
        display_name: "Caustic Caverns",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 17,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Sanctuary_Hole_P"],
        music_hint: "cave_facility_ambient",
        enemy_hint: Some("varkid"),
        story_rank: 140,
        aliases: &["Caverns_P", "Caverns", "CausticCaverns"],
    },
    KnownZoneSpec {
        map_stem: "Grass_P",
        display_name: "The Highlands",
        biome: MapBiomeKind::Tundra,
        recommended_level: 18,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["Fridge_P", "HyperionCity_P"],
        music_hint: "highlands_tundra_ambient",
        enemy_hint: Some("hyperion_loader"),
        story_rank: 150,
        aliases: &["Grass_P", "Grass", "Grass_A", "Grass_B", "Grass_C"],
    },
    KnownZoneSpec {
        map_stem: "HyperionCity_P",
        display_name: "Opportunity",
        biome: MapBiomeKind::Industrial,
        recommended_level: 22,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Grass_P"],
        music_hint: "hyperion_industrial",
        enemy_hint: Some("hyperion_loader"),
        story_rank: 160,
        aliases: &["HyperionCity_P", "HyperionCity", "Opportunity"],
    },
    KnownZoneSpec {
        map_stem: "Fyrestone_P",
        display_name: "Arid Nexus Badlands",
        biome: MapBiomeKind::AridBadlands,
        recommended_level: 27,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &[],
        music_hint: "arid_badlands_ambient",
        enemy_hint: Some("skag"),
        story_rank: 170,
        aliases: &["Fyrestone_P", "Fyrestone", "OnFireStone"],
    },
    KnownZoneSpec {
        map_stem: "Menumap",
        display_name: "Main Menu",
        biome: MapBiomeKind::FrontEnd,
        recommended_level: 1,
        is_safe_hub: true,
        supports_vehicles: false,
        linked_maps: &[],
        music_hint: "frontend_title",
        enemy_hint: None,
        story_rank: u16::MAX,
        aliases: &["Menumap", "Menumap_P", "FakeEntry", "FakeEntry_P"],
    },
];

fn normalize_zone_lookup_token(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let after_sep = trimmed
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    if after_sep.is_empty() {
        return None;
    }
    let without_ext = strip_ascii_suffix_ignore_case(after_sep, ".upk")
        .or_else(|| strip_ascii_suffix_ignore_case(after_sep, ".umap"))
        .unwrap_or(after_sep);
    let leaf = without_ext
        .rsplit('.')
        .next()
        .unwrap_or(without_ext)
        .trim();
    (!leaf.is_empty()).then_some(leaf)
}

fn lookup_known_zone_spec(map_name: &str) -> Option<&'static KnownZoneSpec> {
    let token = normalize_zone_lookup_token(map_name)?;
    KNOWN_MAP_ZONE_SPECS.iter().find(|spec| {
        spec.aliases
            .iter()
            .any(|alias| token.eq_ignore_ascii_case(alias))
            || token.eq_ignore_ascii_case(spec.display_name)
    })
}

/// Returns true when `map_name` matches one of the known BL2 map zone specs (`UNVERIFIED`).
pub fn is_known_map_zone(map_name: &str) -> bool {
    lookup_known_zone_spec(map_name).is_some()
}

/// Returns the campaign progression rank for `map_name`, or `u16::MAX` for unknown / menu maps
/// (`UNVERIFIED` host stand-in ordering).
pub fn map_story_order_rank(map_name: &str) -> u16 {
    lookup_known_zone_spec(map_name).map_or(u16::MAX, |spec| spec.story_rank)
}

/// Returns true when `map_name` refers to a non-playable front-end or engine entry map
/// (`Menumap`, `FakeEntry`, with or without `_P` / `.upk`; `UNVERIFIED` host filter).
pub fn is_non_playable_menu_map(map_name: &str) -> bool {
    let Some(token) = normalize_zone_lookup_token(map_name) else {
        return false;
    };
    let base = strip_ascii_suffix_ignore_case(token, "_P").unwrap_or(token);
    base.eq_ignore_ascii_case("Menumap") || base.eq_ignore_ascii_case("FakeEntry")
}

/// Resolves a [`MapZoneProfile`] for `map_name` with case-insensitive matching across canonical
/// BL2 map stems, `.upk` paths, and station aliases, falling back safely to a generic profile
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn map_zone_profile_for(map_name: &str) -> MapZoneProfile {
    if let Some(spec) = lookup_known_zone_spec(map_name) {
        return MapZoneProfile {
            map_stem: spec.map_stem.to_string(),
            display_name: spec.display_name.to_string(),
            biome: spec.biome,
            recommended_level: spec.recommended_level,
            is_safe_hub: spec.is_safe_hub,
            supports_vehicles: spec.supports_vehicles,
            linked_travel_maps: spec.linked_maps.iter().map(|s| (*s).to_string()).collect(),
            default_music_track_hint: spec.music_hint.to_string(),
            default_enemy_archetype_hint: spec.enemy_hint.map(str::to_string),
        };
    }

    let token = normalize_zone_lookup_token(map_name);
    let (map_stem, display_name) = match token {
        Some(tok) if is_safe_package_stem(tok) => {
            (normalize_map_stem_casing(tok), map_display_name(tok))
        }
        Some(tok) => ("Unknown".to_string(), map_display_name(tok)),
        None => ("Unknown".to_string(), "Unknown Zone".to_string()),
    };

    MapZoneProfile {
        map_stem,
        display_name,
        biome: MapBiomeKind::AridBadlands,
        recommended_level: 1,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_travel_maps: Vec::new(),
        default_music_track_hint: "pandora_ambient".to_string(),
        default_enemy_archetype_hint: Some("bandit_marauder".to_string()),
    }
}

// ------------------------------------------------------------------------------------------------ opening campaign progression chain & map resolver (lane PHASE-B1-OPENING-MAPS; UNVERIFIED host stand-in)

/// One node in the opening Borderlands 2 campaign progression chain
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Map package stems and zone display names are permitted by `AGENTS.md` rule 1; recommended
/// levels, combat/vehicle flags, progression links, and `fallback_spawn_uu` are clean-room host
/// stand-ins (`UNVERIFIED` in the running game — live spawns are always read dynamically from
/// installed `PlayerStart` / `FastTravelStation` actors via `sanctuary::spawn`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CampaignZoneNode {
    /// Canonical persistent map package stem without `.upk` (`"Glacial_P"`, `"SouthernShelf_P"`,
    /// `"Ice_P"`, `"Sanctuary_P"`).
    pub map_name: &'static str,
    /// Human-readable display name (`"Windshear Waste"`, `"Southern Shelf"`,
    /// `"Three Horns - Divide"`, `"Sanctuary"`).
    pub display_name: &'static str,
    /// Recommended Normal Mode level (`UNVERIFIED` host stand-in).
    pub recommended_level: u8,
    /// True for active combat zones; false for safe hubs such as Sanctuary (`UNVERIFIED`).
    pub is_combat_zone: bool,
    /// True when the zone includes Catch-A-Ride vehicle stations (`UNVERIFIED`).
    pub supports_vehicles: bool,
    /// Previous map stem in the opening campaign progression chain, if any (`UNVERIFIED`).
    pub prev_campaign_map: Option<&'static str>,
    /// Next map stem in the opening campaign progression chain, if any (`UNVERIFIED`).
    pub next_campaign_map: Option<&'static str>,
    /// Linked adjacent / Fast Travel target map stems (`UNVERIFIED`).
    pub linked_travel_maps: &'static [&'static str],
    /// High-level biome classification (`UNVERIFIED`).
    pub biome: MapBiomeKind,
    /// Clean-room elevated origin spawn fallback in Unreal units used only when a map lacks
    /// decoded `PlayerStart` / `FastTravelStation` spawns (`UNVERIFIED` host stand-in; never
    /// game-derived coordinates per `AGENTS.md` rule 1).
    pub fallback_spawn_uu: [f64; 3],
    /// Accepted lookup aliases (matched case-insensitively with optional `_P` / `.upk` stripping).
    pub aliases: &'static [&'static str],
}

impl CampaignZoneNode {
    /// True when this zone exposes a Catch-A-Ride vehicle station (`UNVERIFIED` host stand-in).
    pub const fn has_catch_a_ride(&self) -> bool {
        self.supports_vehicles
    }

    /// Host-side biome lighting and atmosphere stand-in profile (`UNVERIFIED`).
    pub const fn atmosphere_hint(&self) -> BiomeAtmosphereHint {
        self.biome.atmosphere_hint()
    }

    /// Resolves the next [`CampaignZoneNode`] in the opening campaign sequence, if any (`UNVERIFIED`).
    pub fn next_zone(&self) -> Option<&'static CampaignZoneNode> {
        self.next_campaign_map.and_then(campaign_zone_for_map)
    }

    /// Resolves the previous [`CampaignZoneNode`] in the opening campaign sequence, if any (`UNVERIFIED`).
    pub fn prev_zone(&self) -> Option<&'static CampaignZoneNode> {
        self.prev_campaign_map.and_then(campaign_zone_for_map)
    }
}

/// Ordered opening Borderlands 2 campaign zone progression chain:
/// **Windshear Waste (`Glacial_P` / `GlacialIntro_P`) -> Southern Shelf (`SouthernShelf_P`) ->
/// Three Horns - Divide (`Ice_P` / `ThreeHornsDivide_P`) -> Sanctuary (`Sanctuary_P`)**
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
pub const OPENING_CAMPAIGN_ZONES: &[CampaignZoneNode] = &[
    CampaignZoneNode {
        map_name: "Glacial_P",
        display_name: "Windshear Waste",
        recommended_level: 1,
        is_combat_zone: true,
        supports_vehicles: false,
        prev_campaign_map: None,
        next_campaign_map: Some("SouthernShelf_P"),
        linked_travel_maps: &["SouthernShelf_P"],
        biome: MapBiomeKind::GlacialSnow,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &[
            "Glacial_P",
            "Glacial",
            "GlacialIntro_P",
            "GlacialIntro",
            "GlacialIgloo",
            "WindshearWaste",
            "Windshear Waste",
            "Claptrap's Place",
            "ClaptrapsPlace",
        ],
    },
    CampaignZoneNode {
        map_name: "SouthernShelf_P",
        display_name: "Southern Shelf",
        recommended_level: 4,
        is_combat_zone: true,
        supports_vehicles: false,
        prev_campaign_map: Some("Glacial_P"),
        next_campaign_map: Some("Ice_P"),
        linked_travel_maps: &["Glacial_P", "Ice_P", "Sanctuary_P"],
        biome: MapBiomeKind::GlacialSnow,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &[
            "SouthernShelf_P",
            "SouthernShelf",
            "SouthernShelfTown",
            "LiarsBerg",
            "Liar's Berg",
            "Southern Shelf",
        ],
    },
    CampaignZoneNode {
        map_name: "Ice_P",
        display_name: "Three Horns - Divide",
        recommended_level: 7,
        is_combat_zone: true,
        supports_vehicles: true,
        prev_campaign_map: Some("SouthernShelf_P"),
        next_campaign_map: Some("Sanctuary_P"),
        linked_travel_maps: &["SouthernShelf_P", "Sanctuary_P"],
        biome: MapBiomeKind::GlacialSnow,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &[
            "Ice_P",
            "Ice",
            "IceEast",
            "IceEast_P",
            "ThreeHornsDivide_P",
            "ThreeHornsDivide",
            "Three Horns - Divide",
            "Three Horns Divide",
        ],
    },
    CampaignZoneNode {
        map_name: "Sanctuary_P",
        display_name: "Sanctuary",
        recommended_level: 1,
        is_combat_zone: false,
        supports_vehicles: false,
        prev_campaign_map: Some("Ice_P"),
        next_campaign_map: None,
        linked_travel_maps: &["Ice_P", "SouthernShelf_P", "Glacial_P"],
        biome: MapBiomeKind::SanctuaryHub,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &["Sanctuary_P", "Sanctuary", "SanctuaryAir_P", "SanctuaryAir"],
    },
];

/// Looks up the opening campaign [`CampaignZoneNode`] for `map_name` with case-insensitive
/// matching across canonical map stems, `.upk` paths, UE3 object paths, display names, and
/// optional `_P` suffix normalization (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS,
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn campaign_zone_for_map(map_name: &str) -> Option<&'static CampaignZoneNode> {
    let token = normalize_zone_lookup_token(map_name)?;
    let token_base = strip_ascii_suffix_ignore_case(token, "_P").unwrap_or(token);
    if token_base.is_empty() {
        return None;
    }

    OPENING_CAMPAIGN_ZONES.iter().find(|node| {
        let map_base = strip_ascii_suffix_ignore_case(node.map_name, "_P").unwrap_or(node.map_name);
        token.eq_ignore_ascii_case(node.map_name)
            || token_base.eq_ignore_ascii_case(map_base)
            || token.eq_ignore_ascii_case(node.display_name)
            || node.aliases.iter().any(|alias| {
                let alias_base = strip_ascii_suffix_ignore_case(alias, "_P").unwrap_or(alias);
                token.eq_ignore_ascii_case(alias) || token_base.eq_ignore_ascii_case(alias_base)
            })
    })
}

/// Probes an installed Borderlands 2 `CookedPCConsole` directory case-insensitively via
/// [`ow_core::install::resolve`] for the opening combat map packages (`SouthernShelf_P.upk`,
/// `GlacialIntro_P.upk`, `Glacial_P.upk`) and returns the first installed map package stem
/// (without `.upk`) so the host can safely jump into an installed opening combat zone
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn resolve_opening_combat_map(cooked: &Path) -> Option<String> {
    const CANDIDATES: [&str; 3] = ["SouthernShelf_P", "GlacialIntro_P", "Glacial_P"];
    for stem in CANDIDATES {
        let file_name = format!("{stem}.upk");
        if let Ok(Some(path)) = ow_core::install::resolve(cooked, &file_name)
            && path.is_file()
        {
            return Some(stem.to_string());
        }
    }
    None
}

/// Probes an installed Borderlands 2 `CookedPCConsole` directory case-insensitively via
/// [`ow_core::install::resolve`] starting from Windshear Waste (`GlacialIntro_P.upk`,
/// `Glacial_P.upk`) and falling back to `SouthernShelf_P.upk`, returning the first installed map
/// package stem (without `.upk`) (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS,
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn resolve_opening_intro_map(cooked: &Path) -> Option<String> {
    const CANDIDATES: [&str; 3] = ["GlacialIntro_P", "Glacial_P", "SouthernShelf_P"];
    for stem in CANDIDATES {
        let file_name = format!("{stem}.upk");
        if let Ok(Some(path)) = ow_core::install::resolve(cooked, &file_name)
            && path.is_file()
        {
            return Some(stem.to_string());
        }
    }
    None
}

/// Default duration (seconds) of the Fast Travel blue warp-tunnel fade-in before map reload
/// (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_WARP_TUNNEL_IN_SECS: f32 = 1.25;

/// Default duration (seconds) of the post-arrival blue/white flash decay after spawning in a map
/// (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_WARP_ARRIVAL_FLASH_SECS: f32 = 0.65;

/// Pure host transition timer state machine for Borderlands 2's Fast Travel warp tunnel
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Lifecycle:
/// `Idle` -> `WarpTunnelIn { elapsed_s, duration_s, request }` -> `ReadyToLoad { request }`
/// -> `ArrivalFlash { elapsed_s, duration_s }` -> `Idle`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum FastTravelWarpState {
    /// No warp sequence in progress.
    #[default]
    Idle,
    /// Blue Fast Travel warp tunnel ramping in before handing off `request` to `main.rs`.
    WarpTunnelIn {
        elapsed_s: f32,
        duration_s: f32,
        request: MapTransitionRequest,
    },
    /// Warp tunnel reached full opacity and `request` is ready for the host map-reload loop.
    ReadyToLoad {
        request: MapTransitionRequest,
    },
    /// Post-arrival bright flash fading out in the destination map.
    ArrivalFlash {
        elapsed_s: f32,
        duration_s: f32,
    },
}

impl FastTravelWarpState {
    /// Starts a new warp-tunnel ramp into `request` over `duration_s` seconds (falling back to
    /// [`DEFAULT_WARP_TUNNEL_IN_SECS`] when `duration_s` is non-finite or `<= 0.0`).
    pub fn start_warp(&mut self, request: MapTransitionRequest, duration_s: f32) {
        let safe_duration = if duration_s.is_finite() && duration_s > 0.0 {
            duration_s
        } else {
            DEFAULT_WARP_TUNNEL_IN_SECS
        };
        *self = FastTravelWarpState::WarpTunnelIn {
            elapsed_s: 0.0,
            duration_s: safe_duration,
            request,
        };
    }

    /// Starts the post-arrival flash fade-out over `duration_s` seconds (falling back to
    /// [`DEFAULT_WARP_ARRIVAL_FLASH_SECS`] when `duration_s` is non-finite or `<= 0.0`).
    pub fn begin_arrival_flash(&mut self, duration_s: f32) {
        let safe_duration = if duration_s.is_finite() && duration_s > 0.0 {
            duration_s
        } else {
            DEFAULT_WARP_ARRIVAL_FLASH_SECS
        };
        *self = FastTravelWarpState::ArrivalFlash {
            elapsed_s: 0.0,
            duration_s: safe_duration,
        };
    }

    /// Cancels any active warp or arrival flash and returns to [`Self::Idle`].
    pub fn cancel(&mut self) {
        *self = FastTravelWarpState::Idle;
    }

    /// Advances the warp sequence timer by `dt_s` seconds (NaN-safe, ignores non-finite or
    /// non-positive `dt_s`).
    pub fn advance(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let state = std::mem::take(self);
        *self = match state {
            FastTravelWarpState::Idle => FastTravelWarpState::Idle,
            FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                request,
            } => {
                let safe_dur = if duration_s.is_finite() && duration_s > 0.0 {
                    duration_s
                } else {
                    DEFAULT_WARP_TUNNEL_IN_SECS
                };
                let safe_elapsed = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_elapsed + dt_s;
                if !next.is_finite() || next >= safe_dur {
                    FastTravelWarpState::ReadyToLoad { request }
                } else {
                    FastTravelWarpState::WarpTunnelIn {
                        elapsed_s: next,
                        duration_s: safe_dur,
                        request,
                    }
                }
            }
            FastTravelWarpState::ReadyToLoad { request } => {
                FastTravelWarpState::ReadyToLoad { request }
            }
            FastTravelWarpState::ArrivalFlash {
                elapsed_s,
                duration_s,
            } => {
                let safe_dur = if duration_s.is_finite() && duration_s > 0.0 {
                    duration_s
                } else {
                    DEFAULT_WARP_ARRIVAL_FLASH_SECS
                };
                let safe_elapsed = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_elapsed + dt_s;
                if !next.is_finite() || next >= safe_dur {
                    FastTravelWarpState::Idle
                } else {
                    FastTravelWarpState::ArrivalFlash {
                        elapsed_s: next,
                        duration_s: safe_dur,
                    }
                }
            }
        };
    }

    /// Consumes and returns the ready [`MapTransitionRequest`] when in [`Self::ReadyToLoad`],
    /// resetting the state to [`Self::Idle`].
    pub fn take_ready_request(&mut self) -> Option<MapTransitionRequest> {
        if matches!(self, FastTravelWarpState::ReadyToLoad { .. }) {
            match std::mem::take(self) {
                FastTravelWarpState::ReadyToLoad { request } => Some(request),
                _ => None,
            }
        } else {
            None
        }
    }

    /// Borrows the ready [`MapTransitionRequest`] when in [`Self::ReadyToLoad`].
    pub fn ready_request(&self) -> Option<&MapTransitionRequest> {
        match self {
            FastTravelWarpState::ReadyToLoad { request } => Some(request),
            _ => None,
        }
    }

    /// Borrows the pending [`MapTransitionRequest`] during [`Self::WarpTunnelIn`] or
    /// [`Self::ReadyToLoad`].
    pub fn pending_request(&self) -> Option<&MapTransitionRequest> {
        match self {
            FastTravelWarpState::WarpTunnelIn { request, .. }
            | FastTravelWarpState::ReadyToLoad { request } => Some(request),
            _ => None,
        }
    }

    /// True when no warp transition is active.
    pub const fn is_idle(&self) -> bool {
        matches!(self, FastTravelWarpState::Idle)
    }

    /// True when any warp or arrival flash phase is active.
    pub const fn is_active(&self) -> bool {
        !self.is_idle()
    }

    /// True when the warp tunnel has completed and the transition request is ready to load.
    pub const fn is_ready_to_load(&self) -> bool {
        matches!(self, FastTravelWarpState::ReadyToLoad { .. })
    }

    /// Clamped `[0.0, 1.0]` opacity for the blue Fast Travel warp tunnel overlay (NaN-safe).
    pub fn tunnel_alpha(&self) -> f32 {
        match self {
            FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                let raw = *elapsed_s / *duration_s;
                if raw.is_finite() {
                    raw.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
            FastTravelWarpState::ReadyToLoad { .. } => 1.0,
            FastTravelWarpState::Idle | FastTravelWarpState::ArrivalFlash { .. } => 0.0,
        }
    }

    /// Clamped `[0.0, 1.0]` opacity for the post-arrival flash fade-out overlay (NaN-safe).
    pub fn arrival_flash_alpha(&self) -> f32 {
        match self {
            FastTravelWarpState::ArrivalFlash {
                elapsed_s,
                duration_s,
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                let raw = *elapsed_s / *duration_s;
                if !raw.is_finite() {
                    return 0.0;
                }
                (1.0 - raw.clamp(0.0, 1.0)).clamp(0.0, 1.0)
            }
            FastTravelWarpState::Idle
            | FastTravelWarpState::WarpTunnelIn { .. }
            | FastTravelWarpState::ReadyToLoad { .. } => 0.0,
        }
    }

    /// Starts a warp tunnel using [`DEFAULT_WARP_TUNNEL_IN_SECS`] (`UNVERIFIED` host timing).
    pub fn start_warp_default(&mut self, request: MapTransitionRequest) {
        self.start_warp(request, DEFAULT_WARP_TUNNEL_IN_SECS);
    }

    /// Starts the post-arrival flash fade-out using [`DEFAULT_WARP_ARRIVAL_FLASH_SECS`] (`UNVERIFIED`).
    pub fn begin_arrival_flash_default(&mut self) {
        self.begin_arrival_flash(DEFAULT_WARP_ARRIVAL_FLASH_SECS);
    }

    /// Remaining seconds in the current timed warp phase (`0.0` when idle, ready, or non-finite).
    pub fn remaining_secs(&self) -> f32 {
        match self {
            FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                ..
            }
            | FastTravelWarpState::ArrivalFlash {
                elapsed_s,
                duration_s,
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*duration_s - *elapsed_s).max(0.0)
            }
            FastTravelWarpState::Idle | FastTravelWarpState::ReadyToLoad { .. } => 0.0,
        }
    }

    /// Short human-readable label for the active warp phase (`UNVERIFIED` host telemetry).
    pub const fn phase_label(&self) -> &'static str {
        match self {
            FastTravelWarpState::Idle => "idle",
            FastTravelWarpState::WarpTunnelIn { .. } => "warp_tunnel_in",
            FastTravelWarpState::ReadyToLoad { .. } => "ready_to_load",
            FastTravelWarpState::ArrivalFlash { .. } => "arrival_flash",
        }
    }
}

/// Extracts `FastTravelStationDefinition` exports (`StationLevelName` / `LevelName`,
/// `StationDisplayName` / `OutpostDisplayName` / `StationSign`, `bInitiallyActive`, `bSendOnly`)
/// from a decoded [`Package`] in deterministic export order.
///
/// **Status: UNVERIFIED** in the running game (clean-room structural property read).
pub fn extract_travel_definitions_from_package(pkg: &Package) -> Vec<ExtractedTravelDef> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut defs = Vec::new();

    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(cls_obj) = pkg.object(entry.class) else {
            continue;
        };
        if cls_obj.name != "FastTravelStationDefinition" {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if !is_fast_travel_def_class(&cls) {
            continue;
        }
        let Some(entries) = read_travel_def_props(pkg, idx) else {
            continue;
        };

        let raw_level = find_text_prop(&entries, "StationLevelName")
            .or_else(|| find_text_prop(&entries, "LevelName"));
        let Some(raw_level) = raw_level else {
            continue;
        };
        let raw_level = raw_level.trim();
        if raw_level.is_empty() || has_unsafe_path_chars(raw_level) {
            continue;
        }
        let level_stem = strip_ascii_suffix_ignore_case(raw_level, ".upk").unwrap_or(raw_level);
        if !is_safe_package_stem(level_stem) {
            continue;
        }
        let level_name = normalize_map_stem_casing(level_stem);

        let export_path = pkg.path_of(idx).unwrap_or_else(|_| entry.name.clone());
        let station_id = entry.name.trim().to_string();
        if station_id.is_empty() || has_unsafe_path_chars(&station_id) {
            continue;
        }

        let display_name = find_text_prop(&entries, "StationDisplayName")
            .or_else(|| find_text_prop(&entries, "OutpostDisplayName"))
            .or_else(|| find_text_prop(&entries, "StationSign"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| map_display_name(&level_name));

        let initially_active = find_bool_prop(&entries, "bInitiallyActive").unwrap_or(false);
        let send_only = find_bool_prop(&entries, "bSendOnly").unwrap_or(false);

        defs.push(ExtractedTravelDef {
            export_path,
            station_id,
            display_name,
            level_name,
            initially_active,
            send_only,
        });
    }

    defs.sort_by(|a, b| {
        a.export_path
            .to_ascii_lowercase()
            .cmp(&b.export_path.to_ascii_lowercase())
            .then_with(|| a.station_id.cmp(&b.station_id))
    });
    defs
}

/// Resolves a Fast Travel menu entry's `(location_id, outpost_name)` to its canonical
/// `<MapName>_P` package name and checks whether `<cooked_dir>/<MapName>_P.upk` exists on disk
/// when `cooked_dir` is provided (**UNVERIFIED** host stand-in).
///
/// Rejects empty inputs and any path traversal or unsafe path characters (`..`, `/`, `\`, NUL, `:`)
/// cleanly by returning `None`.
pub fn resolve_travel_map_package(
    location_id: &str,
    outpost_name: &str,
    cooked_dir: Option<&Path>,
) -> Option<InstalledTravelDestination> {
    let loc_trimmed = location_id.trim();
    let outpost_trimmed = outpost_name.trim();

    if loc_trimmed.is_empty() && outpost_trimmed.is_empty() {
        return None;
    }
    if has_unsafe_path_chars(loc_trimmed) || has_unsafe_path_chars(outpost_trimmed) {
        return None;
    }

    let loc_token = if loc_trimmed.is_empty() {
        None
    } else {
        extract_safe_leaf_token(loc_trimmed)
    };
    let outpost_token = if outpost_trimmed.is_empty() {
        None
    } else {
        extract_safe_leaf_token(outpost_trimmed)
    };

    // If a non-empty `location_id` was supplied, it must yield a valid safe token (prevents
    // malformed or non-ASCII `location_id` values from silently falling through).
    if !loc_trimmed.is_empty() && loc_token.is_none() {
        return None;
    }

    let primary_token = loc_token.or(outpost_token)?;
    let secondary_token = outpost_token;

    // Resolve the canonical map package stem and optional on-disk `.upk` path.
    let (map_package_name, upk_path) =
        resolve_tokens_to_map_package(primary_token, secondary_token, cooked_dir)?;

    let station_id_raw = strip_ascii_suffix_ignore_case(primary_token, "_P").unwrap_or(primary_token);
    let station_id = if station_id_raw.is_empty() {
        primary_token.to_string()
    } else {
        station_id_raw.to_string()
    };

    let display_name = if !outpost_trimmed.is_empty() {
        if outpost_trimmed.contains(' ') {
            outpost_trimmed.to_string()
        } else {
            map_display_name(outpost_trimmed)
        }
    } else {
        map_display_name(&station_id)
    };

    let installed = upk_path.is_some();
    Some(InstalledTravelDestination {
        station_id,
        display_name,
        map_package_name,
        upk_path,
        is_current_map: false,
        installed,
    })
}

/// Deterministically discovers installed Fast Travel destinations in `cooked_dir`, reading real
/// `FastTravelStationDefinition` exports from `Startup.upk` (and `GD_FastTravelStations_SF.upk`
/// when present) plus any remaining installed `*_P.upk` map packages on disk (**UNVERIFIED** host
/// stand-in).
///
/// Entries are sorted deterministically (using `DetMap`, never std random-state maps) and
/// destinations whose map matches `current_map` are marked `is_current_map: true`. Outside
/// `#[cfg(test)]` (and unless `OPENWILLOW_DISABLE_DISK_CACHE=1`), persists and reuses a versioned
/// binary disk cache under `OPENWILLOW_CACHE_DIR` or `<repo_root>/local/cache/meta_v1/`.
pub fn discover_installed_travel_destinations(
    cooked_dir: &Path,
    current_map: &str,
) -> Vec<InstalledTravelDestination> {
    let disk_dir = ft_default_disk_cache_dir();
    discover_installed_travel_destinations_with_cache_dir(
        cooked_dir,
        current_map,
        disk_dir.as_deref(),
    )
}

/// Same as [`discover_installed_travel_destinations`], using an explicit on-disk cache directory
/// when `cache_dir` is `Some` (bypassed when `OPENWILLOW_DISABLE_DISK_CACHE=1`).
pub fn discover_installed_travel_destinations_with_cache_dir(
    cooked_dir: &Path,
    current_map: &str,
    cache_dir: Option<&Path>,
) -> Vec<InstalledTravelDestination> {
    let upk_index = scan_cooked_upk_index(cooked_dir);
    if upk_index.is_empty() {
        return Vec::new();
    }

    let current_canonical = canonicalize_current_map(current_map, &upk_index);

    let effective_disk_dir = if ft_disk_cache_disabled_by_env() {
        None
    } else {
        cache_dir
    };
    let dest_manifest = effective_disk_dir
        .map(|_| build_ft_dest_disk_manifest(cooked_dir, &upk_index));
    if let (Some(dir), Some(manifest)) = (effective_disk_dir, dest_manifest.as_ref())
        && let Some(mut cached) = load_ft_dest_disk_cache(dir, manifest)
    {
        for dest in &mut cached {
            dest.is_current_map = current_canonical
                .as_deref()
                .is_some_and(|cur| cur.eq_ignore_ascii_case(&dest.map_package_name));
        }
        return cached;
    }

    // 1. Read real `FastTravelStationDefinition` exports from `Startup.upk` (and
    //    `GD_FastTravelStations_SF.upk` when present).
    let mut extracted_defs = Vec::new();
    for def_pkg_key in ["startup", "gd_fasttravelstations_sf"] {
        if let Some((_, pkg_path)) = upk_index.get(def_pkg_key)
            && let Ok(pkg) = Package::load(pkg_path)
        {
            extracted_defs.extend(extract_travel_definitions_from_package(&pkg));
        }
    }

    let mut destinations: Vec<InstalledTravelDestination> = Vec::new();
    let mut seen_station_map: DetMap<(String, String), ()> = DetMap::new();
    let mut covered_maps: DetMap<String, ()> = DetMap::new();

    for def in extracted_defs {
        if def.send_only {
            continue;
        }
        let Some((disk_stem, disk_path)) = lookup_upk_in_index(&def.level_name, &upk_index) else {
            continue;
        };
        let map_lower = disk_stem.to_ascii_lowercase();
        let dedup_key = (def.station_id.to_ascii_lowercase(), map_lower.clone());
        if seen_station_map.contains_key(&dedup_key) {
            continue;
        }
        seen_station_map.insert(dedup_key, ());
        covered_maps.insert(map_lower.clone(), ());

        destinations.push(InstalledTravelDestination {
            station_id: def.station_id,
            display_name: def.display_name,
            map_package_name: disk_stem,
            upk_path: Some(disk_path),
            is_current_map: false,
            installed: true,
        });
    }

    // 2. Include any remaining installed `*_P.upk` map files not already covered by a loaded
    //    `FastTravelStationDefinition` (handles synthetic directories without `Startup.upk` and
    //    extra base-game / DLC persistent maps).
    for (stem_lower, (disk_stem, disk_path)) in &upk_index {
        if covered_maps.contains_key(stem_lower) {
            continue;
        }
        let Some(base_id) = strip_ascii_suffix_ignore_case(disk_stem, "_P") else {
            continue;
        };
        if base_id.is_empty() || !is_safe_package_stem(disk_stem) {
            continue;
        }
        destinations.push(InstalledTravelDestination {
            station_id: base_id.to_string(),
            display_name: map_display_name(disk_stem),
            map_package_name: disk_stem.clone(),
            upk_path: Some(disk_path.clone()),
            is_current_map: false,
            installed: true,
        });
    }

    destinations.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
            .then_with(|| {
                a.station_id
                    .to_ascii_lowercase()
                    .cmp(&b.station_id.to_ascii_lowercase())
            })
            .then_with(|| {
                a.map_package_name
                    .to_ascii_lowercase()
                    .cmp(&b.map_package_name.to_ascii_lowercase())
            })
    });

    if let (Some(dir), Some(manifest)) = (effective_disk_dir, dest_manifest.as_ref()) {
        save_ft_dest_disk_cache(dir, manifest, &destinations);
    }

    for dest in &mut destinations {
        dest.is_current_map = current_canonical
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(&dest.map_package_name));
    }
    destinations
}

/// Deterministically discovers installed playable Fast Travel destinations in `cooked_dir`,
/// filtering out non-playable front-end / engine entry maps (`Menumap`, `FakeEntry`) and sorting
/// deterministically with Sanctuary first, then alphabetical by display name
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn discover_installed_travel_destinations_sorted(
    cooked_dir: &Path,
) -> Vec<InstalledTravelDestination> {
    let disk_dir = ft_default_disk_cache_dir();
    discover_installed_travel_destinations_sorted_with_cache_dir(cooked_dir, disk_dir.as_deref())
}

/// Same as [`discover_installed_travel_destinations_sorted`], using an explicit on-disk cache
/// directory when `cache_dir` is `Some` (bypassed when `OPENWILLOW_DISABLE_DISK_CACHE=1`).
pub fn discover_installed_travel_destinations_sorted_with_cache_dir(
    cooked_dir: &Path,
    cache_dir: Option<&Path>,
) -> Vec<InstalledTravelDestination> {
    let mut destinations: Vec<InstalledTravelDestination> =
        discover_installed_travel_destinations_with_cache_dir(cooked_dir, "", cache_dir)
            .into_iter()
            .filter(|dest| {
                !is_non_playable_menu_map(&dest.map_package_name)
                    && !is_non_playable_menu_map(&dest.station_id)
            })
            .collect();

    destinations.sort_by(|a, b| {
        let a_is_sanctuary = a.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
        let b_is_sanctuary = b.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
        b_is_sanctuary
            .cmp(&a_is_sanctuary)
            .then_with(|| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
            })
            .then_with(|| {
                a.station_id
                    .to_ascii_lowercase()
                    .cmp(&b.station_id.to_ascii_lowercase())
            })
            .then_with(|| {
                a.map_package_name
                    .to_ascii_lowercase()
                    .cmp(&b.map_package_name.to_ascii_lowercase())
            })
    });
    destinations
}

// ------------------------------------------------------------------------------------------------ Versioned on-disk meta caches

/// Versioned binary disk caches for Fast Travel destination discovery (`OWFTDS01`) and per-map
/// station meshes/textures/exit points (`OWFTST01`) (lane W6-4, AI-assisted (Antigravity /
/// Gemini 4 Neon); `UNVERIFIED` host cache format).
const FT_DEST_DISK_CACHE_MAGIC: &[u8; 8] = b"OWFTDS01";
const FT_SCENE_DISK_CACHE_MAGIC: &[u8; 8] = b"OWFTST01";
const FT_DISK_CACHE_VERSION: u32 = 2;
const FT_DISK_CACHE_HEADER_LEN: usize = 8 + 4 + 8;
const FT_DEST_DISK_CACHE_MAX_BYTES: u64 = 16 * 1024 * 1024;
const FT_SCENE_DISK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;
const FT_DISK_CACHE_MAX_SOURCES: usize = 512;
const FT_DISK_CACHE_MAX_DESTS: usize = 4_096;
const FT_DISK_CACHE_MAX_STATIONS: usize = 1_024;
const FT_DISK_CACHE_MAX_EXITS: usize = 256;
const FT_DISK_CACHE_MAX_VERTS: usize = 262_144;
const FT_DISK_CACHE_MAX_INDICES: usize = 1_048_576;
const FT_DISK_CACHE_MAX_SECTIONS: usize = 1_024;
const FT_DISK_CACHE_MAX_TEXTURES: usize = 256;
const FT_DISK_CACHE_MAX_MIPS: usize = 32;
const FT_DISK_CACHE_MAX_RGBA_BYTES: usize = 32 * 1024 * 1024;
const FT_DISK_CACHE_MAX_STR_BYTES: usize = 16 * 1024;

static FT_DISK_CACHE_SEQ: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
static FT_DEST_DISK_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static FT_SCENE_DISK_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

fn ft_fnv1a_64(bytes: &[u8]) -> u64 {
    const PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b_u128;
    const PRIME_64: u64 = 0x0000_0100_0000_01b3_u64;
    let mut h0 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    let mut h1 = 0x9e37_79b9_7f4a_7c15_bf58_476d_1ce4_e5b9_u128;
    let mut h2 = 0x94d0_49bb_1331_11eb_cbf2_9ce4_8422_2325_u128;
    let mut h3 = 0xff51_afd7_ed55_8ccd_c4ce_b9fe_1a85_ec53_u128;
    let (blocks, rem_bytes) = bytes.as_chunks::<16>();
    let (quads, rem_blocks) = blocks.as_chunks::<4>();
    for &[b0, b1, b2, b3] in quads {
        h0 = (h0 ^ u128::from_le_bytes(b0)).wrapping_mul(PRIME_128);
        h1 = (h1 ^ u128::from_le_bytes(b1)).wrapping_mul(PRIME_128);
        h2 = (h2 ^ u128::from_le_bytes(b2)).wrapping_mul(PRIME_128);
        h3 = (h3 ^ u128::from_le_bytes(b3)).wrapping_mul(PRIME_128);
    }
    let mut acc = h0 ^ h1.rotate_left(29) ^ h2.rotate_left(61) ^ h3.rotate_left(97);
    for &b in rem_blocks {
        acc = (acc ^ u128::from_le_bytes(b)).wrapping_mul(PRIME_128);
    }
    let mut hash = (acc as u64) ^ ((acc >> 64) as u64) ^ (bytes.len() as u64);
    for &b in rem_bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(PRIME_64);
    }
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xff51_afd7_ed55_8ccd_u64);
    hash ^= hash >> 33;
    hash
}

fn ft_system_time_to_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => i128::try_from(dur.as_nanos()).unwrap_or(i128::MAX),
        Err(err) => {
            let neg = i128::try_from(err.duration().as_nanos()).unwrap_or(i128::MAX);
            -neg
        }
    }
}

fn ft_parse_disable_disk_cache_flag(val: Option<&std::ffi::OsStr>) -> bool {
    val.and_then(|s| s.to_str())
        .map(str::trim)
        .is_some_and(|s| matches!(s, "1" | "true" | "TRUE" | "yes" | "YES"))
}

fn ft_disk_cache_disabled_by_env() -> bool {
    ft_parse_disable_disk_cache_flag(std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE").as_deref())
}

fn ft_find_repo_root_from(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    for _ in 0..16 {
        let dir = cur?;
        if dir.join("Cargo.toml").is_file() && dir.join("crates").is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

fn ft_resolve_default_disk_cache_dir_from(
    disable_env: Option<&std::ffi::OsStr>,
    cache_dir_env: Option<&std::ffi::OsStr>,
    cwd: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    if ft_parse_disable_disk_cache_flag(disable_env) {
        return None;
    }
    if let Some(dir) = cache_dir_env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let repo_root = cwd
        .and_then(ft_find_repo_root_from)
        .or_else(|| exe_dir.and_then(ft_find_repo_root_from))?;
    Some(repo_root.join("local").join("cache").join("meta_v1"))
}

fn ft_default_disk_cache_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        let disable = std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE");
        let explicit_env = std::env::var_os("OPENWILLOW_CACHE_DIR");
        let cwd = std::env::current_dir().ok();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        ft_resolve_default_disk_cache_dir_from(
            disable.as_deref(),
            explicit_env.as_deref(),
            cwd.as_deref(),
            exe_dir.as_deref(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FtDiskSourceEntry {
    path: String,
    file_len: u64,
    modified_nanos: i128,
}

fn ft_normalize_path_string(path: &Path) -> String {
    let norm = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    norm.to_string_lossy().into_owned()
}

fn ft_stat_existing_file(path: &Path) -> Option<FtDiskSourceEntry> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified_nanos = meta
        .modified()
        .ok()
        .map(ft_system_time_to_nanos)
        .unwrap_or(0);
    Some(FtDiskSourceEntry {
        path: ft_normalize_path_string(path),
        file_len: meta.len(),
        modified_nanos,
    })
}

struct FtBinWriter {
    buf: Vec<u8>,
}

impl FtBinWriter {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_bool(&mut self, v: bool) {
        self.write_u8(u8::from(v));
    }

    fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_i128(&mut self, v: i128) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_f32(&mut self, v: f32) {
        self.write_u32(v.to_bits());
    }

    fn write_f64(&mut self, v: f64) {
        self.write_u64(v.to_bits());
    }

    fn write_vec3_f32(&mut self, v: [f32; 3]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
        self.write_f32(v[2]);
    }

    fn write_vec2_f32(&mut self, v: [f32; 2]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
    }

    fn write_rotator(&mut self, r: Rotator) {
        self.write_i32(r.pitch);
        self.write_i32(r.yaw);
        self.write_i32(r.roll);
    }

    fn write_str(&mut self, s: &str) -> Option<()> {
        if s.len() > FT_DISK_CACHE_MAX_STR_BYTES {
            return None;
        }
        self.write_u32(u32::try_from(s.len()).ok()?);
        self.buf.extend_from_slice(s.as_bytes());
        Some(())
    }

    fn write_opt_str(&mut self, s: Option<&str>) -> Option<()> {
        match s {
            Some(text) => {
                self.write_u8(1);
                self.write_str(text)
            }
            None => {
                self.write_u8(0);
                Some(())
            }
        }
    }

    fn write_opt_f32(&mut self, v: Option<f32>) {
        match v {
            Some(f) => {
                self.write_u8(1);
                self.write_f32(f);
            }
            None => self.write_u8(0),
        }
    }
}

struct FtBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> FtBinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.remaining() < n {
            return None;
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn read_bool(&mut self) -> Option<bool> {
        match self.read_u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn read_i32(&mut self) -> Option<i32> {
        let b: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(i32::from_le_bytes(b))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let b: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    }

    fn read_u64(&mut self) -> Option<u64> {
        let b: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(b))
    }

    fn read_i128(&mut self) -> Option<i128> {
        let b: [u8; 16] = self.take(16)?.try_into().ok()?;
        Some(i128::from_le_bytes(b))
    }

    fn read_f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.read_u32()?))
    }

    fn read_f64(&mut self) -> Option<f64> {
        Some(f64::from_bits(self.read_u64()?))
    }

    fn read_vec3_f32(&mut self) -> Option<[f32; 3]> {
        Some([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    fn read_rotator(&mut self) -> Option<Rotator> {
        Some(Rotator::new(
            self.read_i32()?,
            self.read_i32()?,
            self.read_i32()?,
        ))
    }

    fn read_str(&mut self) -> Option<String> {
        let len = usize::try_from(self.read_u32()?).ok()?;
        if len > FT_DISK_CACHE_MAX_STR_BYTES {
            return None;
        }
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_string)
    }

    fn read_opt_str(&mut self) -> Option<Option<String>> {
        match self.read_u8()? {
            0 => Some(None),
            1 => Some(Some(self.read_str()?)),
            _ => None,
        }
    }

    fn read_opt_f32(&mut self) -> Option<Option<f32>> {
        match self.read_u8()? {
            0 => Some(None),
            1 => Some(Some(self.read_f32()?)),
            _ => None,
        }
    }
}

fn ft_write_atomic_cache_file(path: &Path, bytes: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ft_cache.bin");
    let seq = FT_DISK_CACHE_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let tmp_path = parent.join(format!("{file_name}.{}.{seq}.tmp", std::process::id()));
    if fs::write(&tmp_path, bytes).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return;
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp_path, path).is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
    }
}

// ---- Installed destinations cache (`OWFTDS01`) ----

#[derive(Debug, Clone, PartialEq, Eq)]
struct FtDestDiskManifest {
    cache_key_hash: u64,
    upk_index_count: u32,
    upk_index_hash: u64,
    sources: Vec<FtDiskSourceEntry>,
}

fn build_ft_dest_disk_manifest(
    cooked_dir: &Path,
    upk_index: &DetMap<String, (String, PathBuf)>,
) -> FtDestDiskManifest {
    let cooked_norm = ft_normalize_path_string(cooked_dir);
    let cache_key_hash = ft_fnv1a_64(cooked_norm.as_bytes());

    let mut idx_buf = Vec::with_capacity(upk_index.len().saturating_mul(32));
    for (stem_lower, (disk_stem, disk_path)) in upk_index {
        idx_buf.extend_from_slice(stem_lower.as_bytes());
        idx_buf.push(0);
        idx_buf.extend_from_slice(disk_stem.as_bytes());
        idx_buf.push(0);
        idx_buf.extend_from_slice(disk_path.to_string_lossy().as_bytes());
        idx_buf.push(0);
    }

    let mut sources = Vec::new();
    for def_pkg_key in ["startup", "gd_fasttravelstations_sf"] {
        if let Some((_, pkg_path)) = upk_index.get(def_pkg_key)
            && let Some(entry) = ft_stat_existing_file(pkg_path)
        {
            sources.push(entry);
        }
    }
    sources.sort();
    sources.dedup();

    FtDestDiskManifest {
        cache_key_hash,
        upk_index_count: u32::try_from(upk_index.len()).unwrap_or(u32::MAX),
        upk_index_hash: ft_fnv1a_64(&idx_buf),
        sources,
    }
}

fn ft_dest_disk_cache_path(cache_dir: &Path, manifest: &FtDestDiskManifest) -> PathBuf {
    cache_dir.join(format!("ft_destinations_{:016x}.bin", manifest.cache_key_hash))
}

fn encode_ft_dest_disk_cache(
    manifest: &FtDestDiskManifest,
    dests: &[InstalledTravelDestination],
) -> Option<Vec<u8>> {
    if manifest.sources.len() > FT_DISK_CACHE_MAX_SOURCES || dests.len() > FT_DISK_CACHE_MAX_DESTS {
        return None;
    }
    let mut body = FtBinWriter::new();
    body.write_u32(manifest.upk_index_count);
    body.write_u64(manifest.upk_index_hash);
    body.write_u32(u32::try_from(manifest.sources.len()).ok()?);
    for src in &manifest.sources {
        body.write_str(&src.path)?;
        body.write_u64(src.file_len);
        body.write_i128(src.modified_nanos);
    }
    body.write_u32(u32::try_from(dests.len()).ok()?);
    for d in dests {
        body.write_str(&d.station_id)?;
        body.write_str(&d.display_name)?;
        body.write_str(&d.map_package_name)?;
        body.write_opt_str(d.upk_path.as_deref().map(|p| p.to_string_lossy()).as_deref())?;
        body.write_bool(d.installed);
    }

    let total_len = FT_DISK_CACHE_HEADER_LEN.checked_add(body.buf.len())?;
    if total_len as u64 > FT_DEST_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let checksum = ft_fnv1a_64(&body.buf);
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(FT_DEST_DISK_CACHE_MAGIC);
    out.extend_from_slice(&FT_DISK_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&body.buf);
    Some(out)
}

fn decode_ft_dest_disk_cache(
    raw: &[u8],
    expected: &FtDestDiskManifest,
) -> Option<Vec<InstalledTravelDestination>> {
    if raw.len() < FT_DISK_CACHE_HEADER_LEN || raw.len() as u64 > FT_DEST_DISK_CACHE_MAX_BYTES {
        return None;
    }
    if &raw[0..8] != FT_DEST_DISK_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    if version != FT_DISK_CACHE_VERSION {
        return None;
    }
    let stored_checksum = u64::from_le_bytes(raw[12..20].try_into().ok()?);
    let body = &raw[FT_DISK_CACHE_HEADER_LEN..];
    if ft_fnv1a_64(body) != stored_checksum {
        return None;
    }

    let mut r = FtBinReader::new(body);
    if r.read_u32()? != expected.upk_index_count || r.read_u64()? != expected.upk_index_hash {
        return None;
    }
    let src_count = usize::try_from(r.read_u32()?).ok()?;
    if src_count != expected.sources.len() || src_count > FT_DISK_CACHE_MAX_SOURCES {
        return None;
    }
    for exp in &expected.sources {
        let p = r.read_str()?;
        let len = r.read_u64()?;
        let mtime = r.read_i128()?;
        if p != exp.path || len != exp.file_len || mtime != exp.modified_nanos {
            return None;
        }
    }

    let dest_count = usize::try_from(r.read_u32()?).ok()?;
    if dest_count > FT_DISK_CACHE_MAX_DESTS || r.remaining() < dest_count.saturating_mul(14) {
        return None;
    }
    let mut out = Vec::with_capacity(dest_count);
    for _ in 0..dest_count {
        let station_id = r.read_str()?;
        let display_name = r.read_str()?;
        let map_package_name = r.read_str()?;
        let upk_path = r.read_opt_str()?.map(PathBuf::from);
        let installed = r.read_bool()?;
        out.push(InstalledTravelDestination {
            station_id,
            display_name,
            map_package_name,
            upk_path,
            is_current_map: false,
            installed,
        });
    }
    if r.remaining() != 0 {
        return None;
    }
    Some(out)
}

fn load_ft_dest_disk_cache(
    cache_dir: &Path,
    manifest: &FtDestDiskManifest,
) -> Option<Vec<InstalledTravelDestination>> {
    let path = ft_dest_disk_cache_path(cache_dir, manifest);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > FT_DEST_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    let dests = decode_ft_dest_disk_cache(&raw, manifest)?;
    #[cfg(test)]
    FT_DEST_DISK_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Some(dests)
}

fn save_ft_dest_disk_cache(
    cache_dir: &Path,
    manifest: &FtDestDiskManifest,
    dests: &[InstalledTravelDestination],
) {
    if let Some(bytes) = encode_ft_dest_disk_cache(manifest, dests) {
        let path = ft_dest_disk_cache_path(cache_dir, manifest);
        ft_write_atomic_cache_file(&path, &bytes);
    }
}

// ---- Per-map FastTravelStationsState cache (`OWFTST01`) ----

#[derive(Debug, Clone, PartialEq, Eq)]
struct FtSceneDiskManifest {
    cache_key_hash: u64,
    scene_map: String,
    level_order_hash: u64,
    player_starts_hash: u64,
    sources: Vec<FtDiskSourceEntry>,
}

fn build_ft_scene_disk_manifest(scene: &Scene, defs: &DefStore) -> Option<FtSceneDiskManifest> {
    if scene.levels.is_empty() {
        return None;
    }
    let mut sources: Vec<FtDiskSourceEntry> = Vec::with_capacity(scene.levels.len() + 8);
    let mut order_buf: Vec<u8> = Vec::new();
    let mut key_buf: Vec<u8> = Vec::new();
    key_buf.extend_from_slice(scene.map.as_bytes());
    key_buf.push(0);

    for level in &scene.levels {
        let pkg = defs.packages().get(level.package);
        // Skip disk cache cleanly for synthetic in-memory packages not backed by a real file.
        let src = ft_stat_existing_file(&pkg.source)?;
        order_buf.extend_from_slice(level.name.as_bytes());
        order_buf.push(0);
        order_buf.extend_from_slice(src.path.as_bytes());
        order_buf.push(0);
        key_buf.extend_from_slice(src.path.as_bytes());
        key_buf.push(0);
        sources.push(src);
    }

    // Track `*.tfc` files in `tfc_root` so texture streaming edits invalidate cached painted diffuse maps.
    let tfc_root = scene.assets.tfc_root.as_path();
    if let Ok(read_dir) = fs::read_dir(tfc_root) {
        for entry in read_dir.flatten() {
            let fname = entry.file_name();
            if fname
                .to_str()
                .is_some_and(|n| strip_ascii_suffix_ignore_case(n, ".tfc").is_some())
            {
                let p = entry.path();
                if let Some(src) = ft_stat_existing_file(&p) {
                    sources.push(src);
                }
            }
        }
    }
    sources.sort();
    sources.dedup();

    // Deterministic digest of `scene.player_starts` (`OrderedMap` iteration order).
    let mut ps_buf: Vec<u8> = Vec::new();
    for (k, start) in scene.player_starts.iter() {
        ps_buf.extend_from_slice(&k.level.to_le_bytes());
        ps_buf.extend_from_slice(&k.export.to_le_bytes());
        ps_buf.extend_from_slice(start.path.as_bytes());
        ps_buf.push(0);
        for c in start.pose.location {
            ps_buf.extend_from_slice(&c.to_bits().to_le_bytes());
        }
        ps_buf.extend_from_slice(&start.pose.rotation.pitch.to_le_bytes());
        ps_buf.extend_from_slice(&start.pose.rotation.yaw.to_le_bytes());
        ps_buf.extend_from_slice(&start.pose.rotation.roll.to_le_bytes());
    }

    Some(FtSceneDiskManifest {
        cache_key_hash: ft_fnv1a_64(&key_buf),
        scene_map: scene.map.clone(),
        level_order_hash: ft_fnv1a_64(&order_buf),
        player_starts_hash: ft_fnv1a_64(&ps_buf),
        sources,
    })
}

fn ft_scene_disk_cache_path(cache_dir: &Path, manifest: &FtSceneDiskManifest) -> PathBuf {
    let slug = sanitize_texture_slug(&manifest.scene_map);
    cache_dir.join(format!("ft_scene_{slug}_{:016x}.bin", manifest.cache_key_hash))
}

fn write_placed_station(w: &mut FtBinWriter, st: &PlacedTravelStation) -> Option<()> {
    w.write_str(&st.level)?;
    w.write_str(&st.path)?;
    w.write_u8(match st.kind {
        TravelStationKind::FastTravel => 0,
        TravelStationKind::ResurrectCheckpoint => 1,
    });
    w.write_opt_str(st.travel_definition.as_deref())?;
    w.write_opt_str(st.teleport_dest_path.as_deref())?;
    w.write_vec3_f32(st.location);
    w.write_rotator(st.rotation);
    w.write_f32(st.draw_scale);
    w.write_vec3_f32(st.draw_scale3d);
    for row in st.world_affine.rows {
        for c in row {
            w.write_f64(c);
        }
    }
    for c in st.world_affine.translation {
        w.write_f64(c);
    }
    w.write_vec3_f32(st.world_aabb.min);
    w.write_vec3_f32(st.world_aabb.max);
    if st.exit_points.len() > FT_DISK_CACHE_MAX_EXITS {
        return None;
    }
    w.write_u32(u32::try_from(st.exit_points.len()).ok()?);
    for ep in &st.exit_points {
        w.write_str(&ep.path)?;
        w.write_vec3_f32(ep.location);
        w.write_rotator(ep.rotation);
        w.write_f32(ep.yaw_deg);
    }
    w.write_bool(st.can_resurrect);
    w.write_opt_f32(st.touch_radius);
    w.write_opt_f32(st.touch_height);
    Some(())
}

fn read_placed_station(r: &mut FtBinReader<'_>) -> Option<PlacedTravelStation> {
    let level = r.read_str()?;
    let path = r.read_str()?;
    let kind = match r.read_u8()? {
        0 => TravelStationKind::FastTravel,
        1 => TravelStationKind::ResurrectCheckpoint,
        _ => return None,
    };
    let travel_definition = r.read_opt_str()?;
    let teleport_dest_path = r.read_opt_str()?;
    let location = r.read_vec3_f32()?;
    let rotation = r.read_rotator()?;
    let draw_scale = r.read_f32()?;
    let draw_scale3d = r.read_vec3_f32()?;
    let mut rows = [[0.0f64; 3]; 3];
    for row in &mut rows {
        for c in row {
            *c = r.read_f64()?;
        }
    }
    let translation = [r.read_f64()?, r.read_f64()?, r.read_f64()?];
    let world_affine = Affine { rows, translation };
    let world_aabb = Aabb {
        min: r.read_vec3_f32()?,
        max: r.read_vec3_f32()?,
    };
    let exit_count = usize::try_from(r.read_u32()?).ok()?;
    if exit_count > FT_DISK_CACHE_MAX_EXITS || r.remaining() < exit_count.saturating_mul(32) {
        return None;
    }
    let mut exit_points = Vec::with_capacity(exit_count);
    for _ in 0..exit_count {
        let ep_path = r.read_str()?;
        let ep_loc = r.read_vec3_f32()?;
        let ep_rot = r.read_rotator()?;
        let ep_yaw = r.read_f32()?;
        exit_points.push(StationExitPoint {
            path: ep_path,
            location: ep_loc,
            rotation: ep_rot,
            yaw_deg: ep_yaw,
        });
    }
    let can_resurrect = r.read_bool()?;
    let touch_radius = r.read_opt_f32()?;
    let touch_height = r.read_opt_f32()?;
    Some(PlacedTravelStation {
        level,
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
        can_resurrect,
        touch_radius,
        touch_height,
    })
}

fn write_opt_mesh_data(w: &mut FtBinWriter, mesh: Option<&MeshData>) -> Option<()> {
    let Some(m) = mesh else {
        w.write_u8(0);
        return Some(());
    };
    if m.vertices.len() > FT_DISK_CACHE_MAX_VERTS
        || m.indices.len() > FT_DISK_CACHE_MAX_INDICES
        || m.sections.len() > FT_DISK_CACHE_MAX_SECTIONS
    {
        return None;
    }
    w.write_u8(1);
    w.write_str(&m.path)?;
    w.write_bool(m.lightmap_uvs);
    w.write_u32(u32::try_from(m.vertices.len()).ok()?);
    for v in &m.vertices {
        w.write_vec3_f32(v.position);
        w.write_vec3_f32(v.normal);
        w.write_vec2_f32(v.uv);
        w.write_vec2_f32(v.lightmap_uv);
    }
    w.write_u32(u32::try_from(m.indices.len()).ok()?);
    for &idx in &m.indices {
        w.write_u32(idx);
    }
    w.write_u32(u32::try_from(m.sections.len()).ok()?);
    for sec in &m.sections {
        w.write_u32(sec.first_index);
        w.write_u32(sec.index_count);
    }
    Some(())
}

fn read_opt_mesh_data(r: &mut FtBinReader<'_>) -> Option<Option<MeshData>> {
    match r.read_u8()? {
        0 => Some(None),
        1 => {
            let path = r.read_str()?;
            let lightmap_uvs = r.read_bool()?;
            let vert_count = usize::try_from(r.read_u32()?).ok()?;
            let vert_bytes = vert_count.checked_mul(40)?;
            if vert_count > FT_DISK_CACHE_MAX_VERTS || r.remaining() < vert_bytes {
                return None;
            }
            let raw_verts = r.take(vert_bytes)?;
            let (vfields, _) = raw_verts.as_chunks::<4>();
            let (vrows, _) = vfields.as_chunks::<10>();
            let mut vertices = Vec::with_capacity(vert_count);
            for &[px, py, pz, nx, ny, nz, u, v, lu, lv] in vrows {
                vertices.push(Vertex {
                    position: [
                        f32::from_le_bytes(px),
                        f32::from_le_bytes(py),
                        f32::from_le_bytes(pz),
                    ],
                    normal: [
                        f32::from_le_bytes(nx),
                        f32::from_le_bytes(ny),
                        f32::from_le_bytes(nz),
                    ],
                    uv: [f32::from_le_bytes(u), f32::from_le_bytes(v)],
                    lightmap_uv: [f32::from_le_bytes(lu), f32::from_le_bytes(lv)],
                });
            }
            let idx_count = usize::try_from(r.read_u32()?).ok()?;
            let idx_bytes = idx_count.checked_mul(4)?;
            if idx_count > FT_DISK_CACHE_MAX_INDICES || r.remaining() < idx_bytes {
                return None;
            }
            let raw_indices = r.take(idx_bytes)?;
            let (iwords, _) = raw_indices.as_chunks::<4>();
            let mut indices = Vec::with_capacity(idx_count);
            for &w in iwords {
                indices.push(u32::from_le_bytes(w));
            }
            let sec_count = usize::try_from(r.read_u32()?).ok()?;
            if sec_count > FT_DISK_CACHE_MAX_SECTIONS || r.remaining() < sec_count.saturating_mul(8) {
                return None;
            }
            let mut sections = Vec::with_capacity(sec_count);
            for _ in 0..sec_count {
                sections.push(SectionRange {
                    first_index: r.read_u32()?,
                    index_count: r.read_u32()?,
                });
            }
            Some(Some(MeshData {
                path,
                vertices,
                indices,
                sections,
                lightmap_uvs,
            }))
        }
        _ => None,
    }
}

fn write_texture_asset(w: &mut FtBinWriter, tex: &TextureAsset) -> Option<()> {
    if tex.mips.len() > FT_DISK_CACHE_MAX_MIPS {
        return None;
    }
    w.write_str(&tex.path)?;
    let fmt_tag = match tex.format {
        PixelFormat::Dxt1 => 0u8,
        PixelFormat::Dxt5 => 1u8,
        PixelFormat::A8R8G8B8 => 2u8,
        PixelFormat::G8 => 3u8,
        _ => return None,
    };
    w.write_u8(fmt_tag);
    w.write_str(&tex.cache_name)?;
    w.write_u32(u32::try_from(tex.serialized_mip_count).ok()?);
    w.write_u32(u32::try_from(tex.mips.len()).ok()?);
    for mip in &tex.mips {
        if mip.rgba.len() > FT_DISK_CACHE_MAX_RGBA_BYTES {
            return None;
        }
        w.write_u32(u32::try_from(mip.index).ok()?);
        w.write_u32(mip.flags);
        w.write_u32(mip.decoded_bytes);
        w.write_u32(mip.stored_bytes);
        w.write_u32(mip.offset);
        w.write_u32(mip.width);
        w.write_u32(mip.height);
        w.write_u32(u32::try_from(mip.rgba.len()).ok()?);
        w.buf.extend_from_slice(&mip.rgba);
    }
    Some(())
}

fn read_texture_asset(r: &mut FtBinReader<'_>) -> Option<TextureAsset> {
    let path = r.read_str()?;
    let format = match r.read_u8()? {
        0 => PixelFormat::Dxt1,
        1 => PixelFormat::Dxt5,
        2 => PixelFormat::A8R8G8B8,
        3 => PixelFormat::G8,
        _ => return None,
    };
    let cache_name = r.read_str()?;
    let serialized_mip_count = usize::try_from(r.read_u32()?).ok()?;
    let mip_count = usize::try_from(r.read_u32()?).ok()?;
    if mip_count > FT_DISK_CACHE_MAX_MIPS || r.remaining() < mip_count.saturating_mul(32) {
        return None;
    }
    let template = blank_rgba_texture_template();
    let mip_template = template.mips.first()?.clone();
    let mut tex = template.clone();
    tex.path = path;
    tex.format = format;
    tex.cache_name = cache_name;
    tex.serialized_mip_count = serialized_mip_count;
    tex.mips.clear();
    tex.mips.reserve(mip_count);
    for _ in 0..mip_count {
        let index = usize::try_from(r.read_u32()?).ok()?;
        let flags = r.read_u32()?;
        let decoded_bytes = r.read_u32()?;
        let stored_bytes = r.read_u32()?;
        let offset = r.read_u32()?;
        let width = r.read_u32()?;
        let height = r.read_u32()?;
        let rgba_len = usize::try_from(r.read_u32()?).ok()?;
        if rgba_len > FT_DISK_CACHE_MAX_RGBA_BYTES {
            return None;
        }
        let rgba = r.take(rgba_len)?.to_vec();
        let mut mip = mip_template.clone();
        mip.index = index;
        mip.flags = flags;
        mip.decoded_bytes = decoded_bytes;
        mip.stored_bytes = stored_bytes;
        mip.offset = offset;
        mip.width = width;
        mip.height = height;
        mip.rgba = rgba;
        tex.mips.push(mip);
    }
    Some(tex)
}

fn encode_ft_scene_disk_cache(
    manifest: &FtSceneDiskManifest,
    state: &FastTravelStationsState,
) -> Option<Vec<u8>> {
    if manifest.sources.len() > FT_DISK_CACHE_MAX_SOURCES
        || state.stations.len() > FT_DISK_CACHE_MAX_STATIONS
        || state.level_travel_arrivals.len() > FT_DISK_CACHE_MAX_STATIONS
        || state.player_starts.len() > FT_DISK_CACHE_MAX_STATIONS
        || state.textures.len() > FT_DISK_CACHE_MAX_TEXTURES
    {
        return None;
    }

    let mut body = FtBinWriter::new();
    body.write_str(&manifest.scene_map)?;
    body.write_u64(manifest.level_order_hash);
    body.write_u64(manifest.player_starts_hash);
    body.write_u32(u32::try_from(manifest.sources.len()).ok()?);
    for src in &manifest.sources {
        body.write_str(&src.path)?;
        body.write_u64(src.file_len);
        body.write_i128(src.modified_nanos);
    }

    body.write_opt_str(state.map_name.as_deref())?;

    body.write_u32(u32::try_from(state.stations.len()).ok()?);
    for st in &state.stations {
        write_placed_station(&mut body, st)?;
    }
    body.write_u32(u32::try_from(state.level_travel_arrivals.len()).ok()?);
    for st in &state.level_travel_arrivals {
        write_placed_station(&mut body, st)?;
    }

    body.write_u32(u32::try_from(state.player_starts.len()).ok()?);
    for ps in &state.player_starts {
        body.write_str(&ps.level)?;
        body.write_str(&ps.path)?;
        body.write_opt_str(ps.tag.as_deref())?;
        body.write_vec3_f32(ps.location);
        body.write_rotator(ps.rotation);
        body.write_f32(ps.yaw_deg);
    }

    body.write_u32(u32::try_from(state.station_tags.len()).ok()?);
    for (path, tags) in &state.station_tags {
        body.write_str(path)?;
        body.write_u32(u32::try_from(tags.len()).ok()?);
        for t in tags {
            body.write_str(t)?;
        }
    }
    body.write_u32(u32::try_from(state.station_display_names.len()).ok()?);
    for (path, name) in &state.station_display_names {
        body.write_str(path)?;
        body.write_str(name)?;
    }

    write_opt_mesh_data(&mut body, state.mesh.as_ref())?;
    write_opt_mesh_data(&mut body, state.checkpoint_mesh.as_ref())?;

    for p in state.anchors.projectors {
        body.write_vec3_f32(p);
    }
    body.write_vec3_f32(state.anchors.data_orb);
    body.write_vec3_f32(state.anchors.antenna_tip);
    body.write_vec3_f32(state.anchors.eye_lens);
    body.write_vec3_f32(state.anchors.console_pad);
    body.write_vec3_f32(state.anchors.holo_banner);
    body.write_vec3_f32(state.anchors.front_dir);

    body.write_u32(u32::try_from(state.section_slots.len()).ok()?);
    for &slot in &state.section_slots {
        body.write_u32(u32::try_from(slot).ok()?);
    }
    body.write_u32(u32::try_from(state.material_paths.len()).ok()?);
    for mp in &state.material_paths {
        body.write_str(mp)?;
    }
    body.write_u32(u32::try_from(state.bone_count).ok()?);

    body.write_u32(u32::try_from(state.textures.len()).ok()?);
    for (key, tex) in &state.textures {
        body.write_str(key)?;
        write_texture_asset(&mut body, tex)?;
    }
    body.write_opt_str(state.fast_travel_texture_key.as_deref())?;
    body.write_opt_str(state.checkpoint_texture_key.as_deref())?;
    body.write_bool(state.has_distinct_checkpoint_material);
    body.write_u32(u32::try_from(state.respawn_exit_cursor).ok()?);
    if state.hidden_station_paths.len() > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    body.write_u32(u32::try_from(state.hidden_station_paths.len()).ok()?);
    for hidden_path in &state.hidden_station_paths {
        body.write_str(hidden_path)?;
    }

    let total_len = FT_DISK_CACHE_HEADER_LEN.checked_add(body.buf.len())?;
    if total_len as u64 > FT_SCENE_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let checksum = ft_fnv1a_64(&body.buf);
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(FT_SCENE_DISK_CACHE_MAGIC);
    out.extend_from_slice(&FT_DISK_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&body.buf);
    Some(out)
}

fn decode_ft_scene_disk_cache(
    raw: &[u8],
    expected: &FtSceneDiskManifest,
) -> Option<FastTravelStationsState> {
    if raw.len() < FT_DISK_CACHE_HEADER_LEN || raw.len() as u64 > FT_SCENE_DISK_CACHE_MAX_BYTES {
        return None;
    }
    if &raw[0..8] != FT_SCENE_DISK_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    if version != FT_DISK_CACHE_VERSION {
        return None;
    }
    let stored_checksum = u64::from_le_bytes(raw[12..20].try_into().ok()?);
    let body = &raw[FT_DISK_CACHE_HEADER_LEN..];
    if ft_fnv1a_64(body) != stored_checksum {
        return None;
    }

    let mut r = FtBinReader::new(body);
    if r.read_str()? != expected.scene_map
        || r.read_u64()? != expected.level_order_hash
        || r.read_u64()? != expected.player_starts_hash
    {
        return None;
    }
    let src_count = usize::try_from(r.read_u32()?).ok()?;
    if src_count != expected.sources.len() || src_count > FT_DISK_CACHE_MAX_SOURCES {
        return None;
    }
    for exp in &expected.sources {
        let p = r.read_str()?;
        let len = r.read_u64()?;
        let mtime = r.read_i128()?;
        if p != exp.path || len != exp.file_len || mtime != exp.modified_nanos {
            return None;
        }
    }

    let map_name = r.read_opt_str()?;

    let st_count = usize::try_from(r.read_u32()?).ok()?;
    if st_count > FT_DISK_CACHE_MAX_STATIONS || r.remaining() < st_count.saturating_mul(160) {
        return None;
    }
    let mut stations = Vec::with_capacity(st_count);
    for _ in 0..st_count {
        stations.push(read_placed_station(&mut r)?);
    }

    let arr_count = usize::try_from(r.read_u32()?).ok()?;
    if arr_count > FT_DISK_CACHE_MAX_STATIONS || r.remaining() < arr_count.saturating_mul(160) {
        return None;
    }
    let mut level_travel_arrivals = Vec::with_capacity(arr_count);
    for _ in 0..arr_count {
        level_travel_arrivals.push(read_placed_station(&mut r)?);
    }

    let ps_count = usize::try_from(r.read_u32()?).ok()?;
    if ps_count > FT_DISK_CACHE_MAX_STATIONS || r.remaining() < ps_count.saturating_mul(36) {
        return None;
    }
    let mut player_starts = Vec::with_capacity(ps_count);
    for _ in 0..ps_count {
        player_starts.push(PlacedPlayerStart {
            level: r.read_str()?,
            path: r.read_str()?,
            tag: r.read_opt_str()?,
            location: r.read_vec3_f32()?,
            rotation: r.read_rotator()?,
            yaw_deg: r.read_f32()?,
        });
    }

    let tag_map_count = usize::try_from(r.read_u32()?).ok()?;
    if tag_map_count > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    let mut station_tags: DetMap<String, Vec<String>> = DetMap::new();
    for _ in 0..tag_map_count {
        let path = r.read_str()?;
        let t_count = usize::try_from(r.read_u32()?).ok()?;
        if t_count > 256 {
            return None;
        }
        let mut tags = Vec::with_capacity(t_count);
        for _ in 0..t_count {
            tags.push(r.read_str()?);
        }
        station_tags.insert(path, tags);
    }

    let disp_count = usize::try_from(r.read_u32()?).ok()?;
    if disp_count > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    let mut station_display_names: DetMap<String, String> = DetMap::new();
    for _ in 0..disp_count {
        let path = r.read_str()?;
        let name = r.read_str()?;
        station_display_names.insert(path, name);
    }

    let mesh = read_opt_mesh_data(&mut r)?;
    let checkpoint_mesh = read_opt_mesh_data(&mut r)?;

    let anchors = StationVisualAnchors {
        projectors: [
            r.read_vec3_f32()?,
            r.read_vec3_f32()?,
            r.read_vec3_f32()?,
            r.read_vec3_f32()?,
        ],
        data_orb: r.read_vec3_f32()?,
        antenna_tip: r.read_vec3_f32()?,
        eye_lens: r.read_vec3_f32()?,
        console_pad: r.read_vec3_f32()?,
        holo_banner: r.read_vec3_f32()?,
        front_dir: r.read_vec3_f32()?,
    };

    let slot_count = usize::try_from(r.read_u32()?).ok()?;
    if slot_count > FT_DISK_CACHE_MAX_SECTIONS || r.remaining() < slot_count.saturating_mul(4) {
        return None;
    }
    let mut section_slots = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        section_slots.push(usize::try_from(r.read_u32()?).ok()?);
    }

    let mat_count = usize::try_from(r.read_u32()?).ok()?;
    if mat_count > FT_DISK_CACHE_MAX_SECTIONS {
        return None;
    }
    let mut material_paths = Vec::with_capacity(mat_count);
    for _ in 0..mat_count {
        material_paths.push(r.read_str()?);
    }
    let bone_count = usize::try_from(r.read_u32()?).ok()?;

    let tex_count = usize::try_from(r.read_u32()?).ok()?;
    if tex_count > FT_DISK_CACHE_MAX_TEXTURES {
        return None;
    }
    let mut textures: DetMap<String, TextureAsset> = DetMap::new();
    for _ in 0..tex_count {
        let key = r.read_str()?;
        let tex = read_texture_asset(&mut r)?;
        textures.insert(key, tex);
    }

    let fast_travel_texture_key = r.read_opt_str()?;
    let checkpoint_texture_key = r.read_opt_str()?;
    let has_distinct_checkpoint_material = r.read_bool()?;
    let respawn_exit_cursor = usize::try_from(r.read_u32()?).ok()?;
    let hidden_count = usize::try_from(r.read_u32()?).ok()?;
    if hidden_count > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    let mut hidden_station_paths: DetSet<String> = DetSet::new();
    for _ in 0..hidden_count {
        hidden_station_paths.insert(r.read_str()?);
    }

    if r.remaining() != 0 {
        return None;
    }
    Some(FastTravelStationsState {
        map_name,
        stations,
        level_travel_arrivals,
        player_starts,
        station_tags,
        station_display_names,
        discovered_station_keys: DetSet::new(),
        hidden_station_paths,
        mesh,
        checkpoint_mesh,
        anchors,
        section_slots,
        material_paths,
        bone_count,
        textures,
        fast_travel_texture_key,
        checkpoint_texture_key,
        has_distinct_checkpoint_material,
        respawn_exit_cursor,
    })
}

fn load_ft_scene_disk_cache(
    cache_dir: &Path,
    manifest: &FtSceneDiskManifest,
) -> Option<FastTravelStationsState> {
    let path = ft_scene_disk_cache_path(cache_dir, manifest);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > FT_SCENE_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    let state = decode_ft_scene_disk_cache(&raw, manifest)?;
    #[cfg(test)]
    FT_SCENE_DISK_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Some(state)
}

fn save_ft_scene_disk_cache(
    cache_dir: &Path,
    manifest: &FtSceneDiskManifest,
    state: &FastTravelStationsState,
) {
    if let Some(bytes) = encode_ft_scene_disk_cache(manifest, state) {
        let path = ft_scene_disk_cache_path(cache_dir, manifest);
        ft_write_atomic_cache_file(&path, &bytes);
    }
}

/// Validates and plans a Fast Travel transition from `current_map` to `(location_id, outpost_name)`
/// against `cooked_dir` (**UNVERIFIED** host stand-in).
///
/// - Rejects empty strings and path-traversal / unsafe characters (`..`, `/`, `\`, NUL, `:`).
/// - Returns `Ok(MapTransitionRequest { is_same_map: true, .. })` when the destination resolves to
///   `current_map` (preserving existing in-Sanctuary fast-travel warp).
/// - Returns `Ok(MapTransitionRequest { is_same_map: false, .. })` when `<target_map_name>.upk`
///   exists inside `cooked_dir`, and `Err(...)` if the target map package is not installed.
pub fn plan_fast_travel_transition(
    current_map: &str,
    location_id: &str,
    outpost_name: &str,
    cooked_dir: &Path,
) -> Result<MapTransitionRequest, String> {
    let current_trimmed = current_map.trim();
    if current_trimmed.is_empty() {
        return Err("current map name is empty".to_string());
    }
    if has_unsafe_path_chars(current_trimmed)
        || has_unsafe_path_chars(location_id)
        || has_unsafe_path_chars(outpost_name)
    {
        return Err("fast travel path contains forbidden traversal or separator characters".to_string());
    }
    if location_id.trim().is_empty() && outpost_name.trim().is_empty() {
        return Err("fast travel destination is empty".to_string());
    }

    let current_token = extract_safe_leaf_token(current_trimmed)
        .ok_or_else(|| format!("invalid current map identifier '{current_trimmed}'"))?;
    let (current_canonical, _) =
        resolve_tokens_to_map_package(current_token, None, Some(cooked_dir))
            .ok_or_else(|| format!("cannot resolve current map '{current_trimmed}'"))?;

    let dest = resolve_travel_map_package(location_id, outpost_name, Some(cooked_dir)).ok_or_else(
        || {
            format!(
                "cannot resolve fast travel destination (location_id='{location_id}', outpost_name='{outpost_name}')"
            )
        },
    )?;

    if !is_safe_package_stem(&dest.map_package_name) {
        return Err(format!(
            "resolved map package name '{}' failed path safety check",
            dest.map_package_name
        ));
    }

    let is_same_map = dest.map_package_name.eq_ignore_ascii_case(&current_canonical);
    if is_same_map {
        let target_upk_path = dest
            .upk_path
            .unwrap_or_else(|| cooked_dir.join(format!("{}.upk", dest.map_package_name)));
        return Ok(MapTransitionRequest {
            target_map_name: dest.map_package_name,
            target_station_id: dest.station_id,
            target_display_name: dest.display_name,
            target_upk_path,
            is_same_map: true,
        });
    }

    let Some(target_upk_path) = dest.upk_path.filter(|p| p.is_file() && p.parent() == Some(cooked_dir))
    else {
        return Err(format!(
            "target map package '{}.upk' is not installed in '{}'",
            dest.map_package_name,
            cooked_dir.display()
        ));
    };

    Ok(MapTransitionRequest {
        target_map_name: dest.map_package_name,
        target_station_id: dest.station_id,
        target_display_name: dest.display_name,
        target_upk_path,
        is_same_map: false,
    })
}

fn is_fast_travel_def_class(cls: &str) -> bool {
    cls == FAST_TRAVEL_STATION_DEF_CLASS
        || cls == "FastTravelStationDefinition"
        || cls.ends_with(".FastTravelStationDefinition")
}

fn read_travel_def_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::Ordinary.bytes(), 0usize] {
        if let Ok(walked) = props::read_tagged(pkg, export_idx, prefix, &NoArrayTypes)
            && !walked.entries.is_empty()
        {
            return Some(walked.entries);
        }
    }
    None
}

fn find_text_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    let entry = entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))?;
    match &entry.value {
        PropValue::Str(s) | PropValue::Name(s) => Some(s.as_str()),
        _ => None,
    }
}

fn find_bool_prop(entries: &[PropEntry], name: &str) -> Option<bool> {
    let entry = entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))?;
    match entry.value {
        PropValue::Bool(b) => Some(b),
        _ => None,
    }
}

/// Returns true if `raw` contains any path traversal (`..`), separator (`/`, `\`), NUL, or drive
/// delimiter (`:`). Pure byte/char check: panic-free on arbitrary UTF-8.
fn has_unsafe_path_chars(raw: &str) -> bool {
    raw.contains("..")
        || raw
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | '\0' | ':'))
}

/// Strips an ASCII `suffix` from `s` case-insensitively without slicing inside multi-byte UTF-8.
fn strip_ascii_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    debug_assert!(suffix.is_ascii());
    let sb = s.as_bytes();
    let suf = suffix.as_bytes();
    if sb.len() >= suf.len() && sb[sb.len() - suf.len()..].eq_ignore_ascii_case(suf) {
        s.get(..sb.len() - suf.len())
    } else {
        None
    }
}

/// Returns true when `stem` is a safe single filename stem (`[A-Za-z0-9_-]+`).
fn is_safe_package_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Extracts a safe leaf identifier from a UE3 object path or package name (stripping optional
/// `.upk` suffix first so `"Sanctuary_P.upk"` keeps `"Sanctuary_P"` intact).
fn extract_safe_leaf_token(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
        return None;
    }
    let without_upk = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    if without_upk.is_empty() {
        return None;
    }
    let mut leaf = without_upk;
    if without_upk.contains('.') {
        for seg in without_upk.split('.') {
            if !is_safe_package_stem(seg) {
                return None;
            }
            leaf = seg;
        }
    }
    is_safe_package_stem(leaf).then_some(leaf)
}

fn lookup_known_station_map(token: &str) -> Option<&'static str> {
    for &(station, map_pkg) in KNOWN_STATION_TO_MAP {
        if token.eq_ignore_ascii_case(station) || token.eq_ignore_ascii_case(map_pkg) {
            return Some(map_pkg);
        }
    }
    None
}

fn lookup_known_map_package(stem: &str) -> Option<&'static str> {
    for &(_, map_pkg) in KNOWN_STATION_TO_MAP {
        if stem.eq_ignore_ascii_case(map_pkg) {
            return Some(map_pkg);
        }
    }
    None
}

fn normalize_map_stem_casing(stem: &str) -> String {
    if let Some(known) = lookup_known_map_package(stem) {
        return known.to_string();
    }
    if let Some(prefix) = strip_ascii_suffix_ignore_case(stem, "_P")
        && !prefix.is_empty()
    {
        return format!("{prefix}_P");
    }
    stem.to_string()
}

fn resolve_tokens_to_map_package(
    primary_token: &str,
    secondary_token: Option<&str>,
    cooked_dir: Option<&Path>,
) -> Option<(String, Option<PathBuf>)> {
    if !is_safe_package_stem(primary_token) {
        return None;
    }

    let explicit_p = strip_ascii_suffix_ignore_case(primary_token, "_P")
        .is_some_and(|prefix| !prefix.is_empty());

    // Build an ordered list of candidate map package stems (without `.upk`).
    let mut candidates: Vec<String> = Vec::with_capacity(4);
    let mut push_unique = |cand: String| {
        if is_safe_package_stem(&cand)
            && !candidates
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&cand))
        {
            candidates.push(cand);
        }
    };

    if explicit_p {
        // Explicit `_P` package name (e.g. `"Sanctuary_P"`, `"sanctuary_p.upk"`, `"IceEast_P"`).
        push_unique(normalize_map_stem_casing(primary_token));
    } else {
        // Check direct `<token>_P` on disk first when `cooked_dir` is provided, so synthetic or
        // custom `<Token>_P.upk` fixtures work immediately; otherwise prefer known BL2 aliases.
        if cooked_dir.is_some() {
            push_unique(format!("{primary_token}_P"));
        }
        if let Some(known) = lookup_known_station_map(primary_token) {
            push_unique(known.to_string());
        }
        if let Some(sec) = secondary_token
            && is_safe_package_stem(sec)
        {
            if let Some(known) = lookup_known_station_map(sec) {
                push_unique(known.to_string());
            } else if strip_ascii_suffix_ignore_case(sec, "_P")
                .is_some_and(|prefix| !prefix.is_empty())
            {
                push_unique(normalize_map_stem_casing(sec));
            }
        }
        push_unique(format!("{primary_token}_P"));
    }

    let default_stem = candidates.first()?.clone();

    if let Some(dir) = cooked_dir {
        for cand in &candidates {
            if let Some((disk_stem, disk_path)) = find_installed_upk_in_dir(dir, cand) {
                return Some((disk_stem, Some(disk_path)));
            }
        }
        // Not installed on disk: prefer the known BL2 alias when one exists (e.g.
        // `"ThreeHornsDivide"` -> `"Ice_P"` instead of `"ThreeHornsDivide_P"`).
        if !explicit_p {
            if let Some(known) = lookup_known_station_map(primary_token) {
                return Some((known.to_string(), None));
            }
            if let Some(sec) = secondary_token
                && let Some(known) = lookup_known_station_map(sec)
            {
                return Some((known.to_string(), None));
            }
        }
    }

    Some((default_stem, None))
}

fn find_installed_upk_in_dir(cooked_dir: &Path, map_stem: &str) -> Option<(String, PathBuf)> {
    if !is_safe_package_stem(map_stem) {
        return None;
    }
    // Check directory entries deterministically so case-insensitive matching works on both
    // case-sensitive and case-insensitive filesystems and recovers the exact on-disk casing.
    if let Ok(entries) = std::fs::read_dir(cooked_dir) {
        let mut matched: Option<(String, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = strip_ascii_suffix_ignore_case(file_name, ".upk") else {
                continue;
            };
            if stem.eq_ignore_ascii_case(map_stem) && path.is_file() {
                let candidate = (stem.to_string(), path);
                if matched
                    .as_ref()
                    .is_none_or(|(prev, _)| candidate.0 < *prev)
                {
                    matched = Some(candidate);
                }
            }
        }
        if matched.is_some() {
            return matched;
        }
    }

    let direct = cooked_dir.join(format!("{map_stem}.upk"));
    direct
        .is_file()
        .then(|| (map_stem.to_string(), direct))
}

fn scan_cooked_upk_index(cooked_dir: &Path) -> DetMap<String, (String, PathBuf)> {
    let mut index: DetMap<String, (String, PathBuf)> = DetMap::new();
    let Ok(entries) = std::fs::read_dir(cooked_dir) else {
        return index;
    };
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let file_name_os = entry.file_name();
        let Some(file_name) = file_name_os.to_str() else {
            continue;
        };
        let Some(stem) = strip_ascii_suffix_ignore_case(file_name, ".upk") else {
            continue;
        };
        if !is_safe_package_stem(stem) {
            continue;
        }
        let path = entry.path();
        let is_file = match entry.file_type() {
            Ok(ft) if ft.is_file() => true,
            Ok(ft) if ft.is_symlink() => path.is_file(),
            Ok(_) => false,
            Err(_) => path.is_file(),
        };
        if !is_file {
            continue;
        }
        files.push((stem.to_string(), path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (stem, path) in files {
        index
            .entry(stem.to_ascii_lowercase())
            .or_insert((stem, path));
    }
    index
}

fn lookup_upk_in_index(
    raw_level: &str,
    upk_index: &DetMap<String, (String, PathBuf)>,
) -> Option<(String, PathBuf)> {
    let stem = strip_ascii_suffix_ignore_case(raw_level.trim(), ".upk").unwrap_or(raw_level.trim());
    if !is_safe_package_stem(stem) {
        return None;
    }
    if let Some(found) = upk_index.get(&stem.to_ascii_lowercase()) {
        return Some(found.clone());
    }
    let with_p = if strip_ascii_suffix_ignore_case(stem, "_P").is_some() {
        stem.to_ascii_lowercase()
    } else {
        format!("{}_p", stem.to_ascii_lowercase())
    };
    upk_index.get(&with_p).cloned()
}

fn canonicalize_current_map(
    current_map: &str,
    upk_index: &DetMap<String, (String, PathBuf)>,
) -> Option<String> {
    let token = extract_safe_leaf_token(current_map)?;
    if let Some((disk_stem, _)) = lookup_upk_in_index(token, upk_index) {
        return Some(disk_stem);
    }
    if let Some(known) = lookup_known_station_map(token) {
        if let Some((disk_stem, _)) = lookup_upk_in_index(known, upk_index) {
            return Some(disk_stem);
        }
        return Some(known.to_string());
    }
    if strip_ascii_suffix_ignore_case(token, "_P").is_some() {
        Some(normalize_map_stem_casing(token))
    } else {
        Some(format!("{token}_P"))
    }
}

// ------------------------------------------------------------------------------------------------ draw-slot & math helpers

fn texture_candidate(path: Option<&str>) -> Vec<DiffuseCandidate> {
    match path {
        Some(p) => vec![DiffuseCandidate {
            path: p.to_string(),
            priority: 100,
            stub: false,
        }],
        None => Vec::new(),
    }
}

fn translucent_holo_slot(
    mat_path: &str,
    tex_path: Option<&str>,
    tint: [f32; 3],
    emissive: [f32; 3],
) -> MaterialSlot {
    let candidates = texture_candidate(tex_path);
    MaterialSlot {
        path: mat_path.to_string(),
        diffuse: candidates.clone(),
        constant: candidates.is_empty().then_some(tint),
        blend: Blend::Translucent,
        unlit: true,
        clip: DEFAULT_CLIP,
        sky: None,
        normal_candidates: Vec::new(),
        emissive_candidates: candidates,
        specular_candidates: Vec::new(),
        diffuse_tint: tint,
        emissive_color: emissive,
        specular_color: [0.0; 3],
        specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        snow_overlay: [0.0; 4],
        extra: None,
    }
}

fn build_local_bounds_corners(
    mesh_positions: Option<&[[f32; 3]]>,
    extra: Option<Aabb>,
) -> Vec<[f32; 3]> {
    let mut aabb = mesh_positions
        .and_then(Aabb::from_points)
        .unwrap_or(Aabb {
            min: FALLBACK_LOCAL_MIN,
            max: FALLBACK_LOCAL_MAX,
        });
    if let Some(h) = extra {
        for axis in 0..3 {
            aabb.min[axis] = aabb.min[axis].min(h.min[axis]);
            aabb.max[axis] = aabb.max[axis].max(h.max[axis]);
        }
    }
    aabb_corners(aabb.min, aabb.max).to_vec()
}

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

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let inv = 1.0 - t;
    [
        a[0] * inv + b[0] * t,
        a[1] * inv + b[1] * t,
        a[2] * inv + b[2] * t,
    ]
}

fn srgb_u8_to_linear(v: u8) -> f32 {
    pow_f32(f32::from(v) / 255.0, 2.2)
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let s = pow_f32(v.clamp(0.0, 1.0), 1.0 / 2.2);
    f64_to_u8(f64::from(s))
}

fn f64_to_u8(v: f64) -> u8 {
    let q = trunc_i32_f64(v.clamp(0.0, 1.0) * 255.0 + 0.5);
    q.clamp(0, 255) as u8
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

// ------------------------------------------------------------------------------------------------ physical level travel portals (lane STORY-B3; UNVERIFIED host stand-in)

/// Clean-room host story flag unlocked once Knuckle Dragger is defeated and Claptrap's eye is
/// recovered in Windshear Waste (`Glacial_P`; **UNVERIFIED** host stand-in).
pub const STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED: &str = "story_knuckle_dragger_defeated";
/// Clean-room host story flag unlocked once Captain Flynt is defeated at Claptrap's Ship dock in
/// Southern Shelf (`SouthernShelf_P`; **UNVERIFIED** host stand-in).
pub const STORY_FLAG_CAPTAIN_FLYNT_DEFEATED: &str = "story_captain_flynt_defeated";
/// Clean-room host story flag unlocked once the Sanctuary Power Core is installed at the Three
/// Horns Divide gate (`Ice_P`; **UNVERIFIED** host stand-in).
pub const STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED: &str = "story_sanctuary_power_core_installed";

/// Default trigger radius (uu) for physical zone-transition gateways (**UNVERIFIED** host calibration).
pub const DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU: f32 = 280.0;
/// Default post-arrival debounce cooldown (seconds) preventing immediate bounce-back upon zone
/// entry (**UNVERIFIED** host calibration).
pub const DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS: f32 = 2.0;
/// Default post-trigger cooldown (seconds) preventing duplicate travel requests across consecutive
/// frames (**UNVERIFIED** host calibration).
pub const DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS: f32 = 1.5;

/// Exit hysteresis factor for walk-in portal arrival latches (`UNVERIFIED` host calibration).
const WALKIN_EXIT_HYSTERESIS_FACTOR: f64 = 1.15;

/// Maximum accepted radius (uu) for a single level travel trigger (**UNVERIFIED** safety cap).
const MAX_LEVEL_TRAVEL_TRIGGER_RADIUS_UU: f32 = 10_000.0;

/// One physical zone-to-zone travel gateway (e.g. a glowing blue `LevelTravelStation` doorway,
/// gate, or ship dock between adjacent Borderlands 2 maps).
///
/// **Status: UNVERIFIED** in the running game (lane STORY-B3, AI-assisted (Antigravity / Gemini 4
/// Neon)). When extracted from a cooked `.upk` package via
/// [`extract_level_travel_portals_from_package`], `position` and `source_export_path` come from
/// the package; built-in entries from [`early_game_level_portals_for_map`] use clean-room
/// `UNVERIFIED` stand-in coordinates only (never game-derived coordinates per `AGENTS.md` rule 1).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LevelTravelPortal {
    /// Deterministic unique portal identifier within a map (e.g. `"glacial_to_southern_shelf"`).
    pub id: String,
    /// Human-readable portal action label (e.g. `"Travel to Southern Shelf"`).
    pub label: String,
    /// Canonical source map package stem without `.upk` (e.g. `"Glacial_P"`).
    pub source_map: String,
    /// Canonical destination map package stem without `.upk` (e.g. `"SouthernShelf_P"`).
    pub destination_map: String,
    /// Logical arrival spawn tag on the destination map (e.g. `"SouthernShelfFromGlacial"`).
    pub destination_spawn_tag: String,
    /// World-space portal trigger origin `[x, y, z]` in Unreal units.
    pub position: [f32; 3],
    /// Spherical trigger radius in Unreal units (`> 0.0`).
    pub trigger_radius_uu: f32,
    /// True when the player must press `[E]` inside range; false for walk-in proximity triggers.
    pub interact_required: bool,
    /// Optional story progression flag that must be present in `completed_story_flags` to unlock
    /// this gateway (e.g. `Some("story_knuckle_dragger_defeated")`).
    pub locked_by_story_flag: Option<String>,
    /// Optional human-readable lock reason shown when `locked_by_story_flag` is unmet
    /// (e.g. `Some("Defeat Knuckle Dragger")`).
    pub locked_hint: Option<String>,
    /// True when decoded from a cooked `ow_package::Package`; false for built-in stand-ins.
    pub from_cooked_package: bool,
    /// Full UE3 export path when decoded from a cooked package.
    pub source_export_path: Option<String>,
}

impl LevelTravelPortal {
    /// Constructs a clean-room synthetic or built-in [`LevelTravelPortal`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        source_map: impl Into<String>,
        destination_map: impl Into<String>,
        destination_spawn_tag: impl Into<String>,
        position: [f32; 3],
        trigger_radius_uu: f32,
        interact_required: bool,
        locked_by_story_flag: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            source_map: source_map.into(),
            destination_map: destination_map.into(),
            destination_spawn_tag: destination_spawn_tag.into(),
            position,
            trigger_radius_uu,
            interact_required,
            locked_by_story_flag,
            locked_hint: None,
            from_cooked_package: false,
            source_export_path: None,
        }
    }

    /// Attaches an explicit human-readable lock hint (e.g. `"Defeat Knuckle Dragger"`).
    pub fn with_locked_hint(mut self, hint: impl Into<String>) -> Self {
        let trimmed = hint.into().trim().to_string();
        self.locked_hint = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    /// Returns the reciprocal arrival spawn tag for walking back from `destination_map` to
    /// `source_map` through the paired return portal (e.g. `"Glacial_P" -> "SouthernShelf_P"`
    /// yields `"GlacialFromSouthernShelf"`; `UNVERIFIED`; lane WD-9).
    pub fn return_arrival_tag(&self) -> String {
        return_portal_arrival_tag(&self.source_map, &self.destination_map)
    }

    /// Returns true when the portal has finite geometry, a positive bounded trigger radius, and
    /// safe non-empty identifiers.
    pub fn is_valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.destination_map.trim().is_empty()
            && is_safe_package_stem(self.destination_map.trim())
            && self.position.iter().all(|c| c.is_finite())
            && self.trigger_radius_uu.is_finite()
            && self.trigger_radius_uu > 0.0
            && self.trigger_radius_uu <= MAX_LEVEL_TRAVEL_TRIGGER_RADIUS_UU
    }

    /// Returns true when `completed_story_flags` satisfies this portal's optional story lock.
    pub fn is_unlocked<I, S>(&self, completed_story_flags: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let Some(required) = self.locked_by_story_flag.as_deref().map(str::trim) else {
            return true;
        };
        if required.is_empty() {
            return true;
        }
        completed_story_flags
            .into_iter()
            .any(|flag| flag.as_ref().trim().eq_ignore_ascii_case(required))
    }

    fn is_unlocked_normalized(&self, normalized_flags: &DetSet<String>) -> bool {
        let Some(required) = self.locked_by_story_flag.as_deref().map(str::trim) else {
            return true;
        };
        if required.is_empty() {
            return true;
        }
        normalized_flags.contains(&required.to_ascii_lowercase())
    }

    /// Computes squared Euclidean distance in `f64` from `player_pos` to this portal's origin,
    /// returning `None` if either position contains NaN or infinity.
    pub fn distance_sq_to(&self, player_pos: [f32; 3]) -> Option<f64> {
        if !player_pos.iter().all(|c| c.is_finite()) || !self.position.iter().all(|c| c.is_finite())
        {
            return None;
        }
        let dx = f64::from(player_pos[0]) - f64::from(self.position[0]);
        let dy = f64::from(player_pos[1]) - f64::from(self.position[1]);
        let dz = f64::from(player_pos[2]) - f64::from(self.position[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        dist_sq.is_finite().then_some(dist_sq)
    }

    /// Computes Euclidean distance in Unreal units from `player_pos` to this portal's origin via
    /// `ow_core::num::sqrt_f64`, returning `None` for non-finite inputs.
    pub fn distance_to(&self, player_pos: [f32; 3]) -> Option<f32> {
        let d2 = self.distance_sq_to(player_pos)?;
        let d = sqrt_f64(d2) as f32;
        d.is_finite().then_some(d)
    }

    /// Formats the active HUD prompt when the player is within this portal's trigger radius
    /// (`UNVERIFIED` host wording):
    /// - Locked: `"LOCKED: <reason>"`
    /// - Unlocked & interact-required: `"[E] <label>"` (unless `label` already begins with `[E]`)
    /// - Unlocked & walk-in: `"<label>"`
    pub fn hud_prompt(&self, unlocked: bool) -> String {
        if !unlocked {
            let reason = self
                .locked_hint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    self.locked_by_story_flag
                        .as_deref()
                        .map(humanize_story_flag)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Story Progression Required".to_string())
                });
            return format!("LOCKED: {reason}");
        }

        let label = self.label.trim();
        if self.interact_required {
            if label.len() >= 3 && label.as_bytes()[..3].eq_ignore_ascii_case(b"[e]") {
                label.to_string()
            } else if label.is_empty() {
                format!("[E] Travel to {}", map_display_name(&self.destination_map))
            } else {
                format!("[E] {label}")
            }
        } else if label.is_empty() {
            format!("Travel to {}", map_display_name(&self.destination_map))
        } else {
            label.to_string()
        }
    }
}

/// Emitted when the player activates an unlocked physical [`LevelTravelPortal`]
/// (**UNVERIFIED** host stand-in; lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelTravelRequest {
    /// Canonical destination persistent map stem without `.upk` (e.g. `"SouthernShelf_P"`).
    pub destination_map: String,
    /// Logical arrival spawn tag on the destination map (e.g. `"SouthernShelfFromGlacial"`).
    pub destination_spawn_tag: String,
    /// Triggered portal's unique identifier.
    pub portal_id: String,
    /// Triggered portal's human-readable label.
    pub portal_label: String,
}

impl LevelTravelRequest {
    /// Converts this physical portal request into a validated [`MapTransitionRequest`] against
    /// `cooked_dir` so `ow-host` can reuse its cross-map transition and warp-tunnel pipeline
    /// (**UNVERIFIED** host stand-in).
    pub fn to_map_transition_request(
        &self,
        current_map: &str,
        cooked_dir: &Path,
    ) -> Result<MapTransitionRequest, String> {
        let display = map_zone_profile_for(&self.destination_map).display_name;
        plan_fast_travel_transition(current_map, &self.destination_map, &display, cooked_dir)
    }

    /// Returns the canonical return arrival spawn tag for walking back from `destination_map` to
    /// `source_map` (`UNVERIFIED`; lane WD-9).
    pub fn return_arrival_tag(&self, source_map: &str) -> String {
        return_portal_arrival_tag(source_map, &self.destination_map)
    }

    /// Builds a portal [`ArrivalSpawnRequest`] carrying this request's exact destination map,
    /// arrival spawn tag, and `source_map` (`UNVERIFIED`; lane WD-9).
    pub fn to_arrival_spawn_request(
        &self,
        source_map: &str,
        fallback_spawn: ([f32; 3], f32),
    ) -> ArrivalSpawnRequest {
        let tag = {
            let trimmed = self.destination_spawn_tag.trim();
            if trimmed.is_empty() {
                canonical_portal_arrival_tag(source_map, &self.destination_map)
            } else {
                trimmed.to_string()
            }
        };
        ArrivalSpawnRequest::for_portal(source_map, &self.destination_map, Some(tag.as_str()), fallback_spawn)
    }
}

/// Per-frame proximity & activation evaluation returned by [`LevelTravelPortalSet::update`]
/// (**UNVERIFIED** host stand-in; lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelTravelTrigger {
    /// Active HUD prompt when inside a portal's trigger radius
    /// (e.g. `Some("[E] Travel to Southern Shelf")` or `Some("LOCKED: Defeat Knuckle Dragger")`).
    pub prompt: Option<String>,
    /// Emitted zone-transition request when an unlocked portal was activated and not debounced.
    pub request: Option<LevelTravelRequest>,
    /// Identifier of the closest portal currently inside trigger radius, if any.
    pub nearby_portal_id: Option<String>,
    /// True when the nearby portal is currently locked by an unmet story flag.
    pub locked: bool,
    /// True when activation is currently suppressed by arrival or trigger debounce.
    pub debounced: bool,
}

impl LevelTravelTrigger {
    /// Empty trigger result (no portal in range).
    pub const fn empty() -> Self {
        Self {
            prompt: None,
            request: None,
            nearby_portal_id: None,
            locked: false,
            debounced: false,
        }
    }

    /// True when this update emitted a [`LevelTravelRequest`].
    pub const fn has_request(&self) -> bool {
        self.request.is_some()
    }

    /// Splits this trigger result into `(active_hud_prompt, level_travel_request)`.
    pub fn into_pair(self) -> (Option<String>, Option<LevelTravelRequest>) {
        (self.prompt, self.request)
    }
}

/// Active set of physical [`LevelTravelPortal`] gateways for the current map, managing proximity
/// prompts, story-flag locks, NaN/Inf position guards, and post-arrival / post-trigger debounce
/// (**UNVERIFIED** host stand-in; lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone)]
pub struct LevelTravelPortalSet {
    portals: Vec<LevelTravelPortal>,
    cooldown_remaining_s: f32,
    trigger_cooldown_s: f32,
    arrival_suppressed_portals: DetSet<usize>,
}

impl Default for LevelTravelPortalSet {
    fn default() -> Self {
        Self::empty()
    }
}

impl LevelTravelPortalSet {
    /// Empty portal set with no gateways.
    pub fn empty() -> Self {
        Self {
            portals: Vec::new(),
            cooldown_remaining_s: 0.0,
            trigger_cooldown_s: DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS,
            arrival_suppressed_portals: DetSet::new(),
        }
    }

    /// Builds a deterministic portal set from caller-supplied portals, discarding invalid or
    /// non-finite entries and sorting deterministically by `id`.
    pub fn new(portals: Vec<LevelTravelPortal>) -> Self {
        let mut valid: Vec<LevelTravelPortal> =
            portals.into_iter().filter(LevelTravelPortal::is_valid).collect();
        valid.sort_by(|a, b| {
            a.id.to_ascii_lowercase()
                .cmp(&b.id.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.destination_map.cmp(&b.destination_map))
        });
        Self {
            portals: valid,
            cooldown_remaining_s: 0.0,
            trigger_cooldown_s: DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS,
            arrival_suppressed_portals: DetSet::new(),
        }
    }

    /// Builds a portal set from built-in early-game campaign portal stand-ins for `map_stem`
    /// (**UNVERIFIED** host stand-in coordinates).
    pub fn for_map_builtin(map_stem: &str) -> Self {
        Self::new(early_game_level_portals_for_map(map_stem))
    }

    /// Extracts cooked `LevelTravelStation` / `LevelTravelTrigger` actors from `pkg` when present,
    /// merging known early-game story-flag locks onto matching routes and falling back cleanly to
    /// [`early_game_level_portals_for_map`] when `pkg` is `None` or contains no usable portals
    /// (**UNVERIFIED** host stand-in).
    pub fn from_package_or_builtin(pkg: Option<&Package>, map_stem: &str) -> Self {
        let extracted = pkg
            .map(|p| extract_level_travel_portals_from_package(p, map_stem))
            .unwrap_or_default();
        if extracted.is_empty() {
            return Self::for_map_builtin(map_stem);
        }
        Self::new(merge_builtin_story_locks(extracted, map_stem))
    }

    /// Extracts cooked `LevelTravelStation` / `LevelTravelTrigger` actors across every loaded
    /// level in `scene`, falling back cleanly to [`early_game_level_portals_for_map`] if none are
    /// present (**UNVERIFIED** host stand-in).
    pub fn from_scene_or_builtin(scene: &Scene, defs: &DefStore, map_stem: &str) -> Self {
        let mut extracted = Vec::new();
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            extracted.extend(extract_level_travel_portals_from_package(pkg, map_stem));
        }
        if extracted.is_empty() {
            return Self::for_map_builtin(map_stem);
        }
        Self::new(merge_builtin_story_locks(extracted, map_stem))
    }

    /// Sets an initial post-arrival debounce cooldown (seconds), falling back cleanly to
    /// [`DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS`] on non-finite or negative input.
    pub fn with_arrival_debounce(mut self, seconds: f32) -> Self {
        self.cooldown_remaining_s =
            sanitize_nonneg_secs(seconds, DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS);
        self
    }

    /// Configures the cooldown applied after a portal triggers a [`LevelTravelRequest`].
    pub fn with_trigger_cooldown(mut self, seconds: f32) -> Self {
        self.trigger_cooldown_s = sanitize_nonneg_secs(seconds, DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS);
        self
    }

    /// Records that the player just arrived at `spawn_pos` on this map: starts a time-based
    /// debounce cooldown AND latches any walk-in portal currently enclosing `spawn_pos` until the
    /// player exits its trigger volume (preventing accidental bounce-back on spawn).
    pub fn mark_arrived_at(&mut self, spawn_pos: [f32; 3], debounce_s: f32) {
        let safe_debounce = sanitize_nonneg_secs(debounce_s, DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS);
        if safe_debounce > self.cooldown_remaining_s {
            self.cooldown_remaining_s = safe_debounce;
        }
        if !spawn_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        for (idx, portal) in self.portals.iter().enumerate() {
            if !portal.interact_required
                && let Some(dist_sq) = portal.distance_sq_to(spawn_pos)
            {
                let r = f64::from(portal.trigger_radius_uu) * WALKIN_EXIT_HYSTERESIS_FACTOR;
                if dist_sq <= r * r {
                    self.arrival_suppressed_portals.insert(idx);
                }
            }
        }
    }

    /// Sets the debounce cooldown directly (non-finite or negative values clamp to `0.0`).
    pub fn set_cooldown(&mut self, seconds: f32) {
        self.cooldown_remaining_s = if seconds.is_finite() && seconds > 0.0 {
            seconds.min(60.0)
        } else {
            0.0
        };
    }

    /// Remaining debounce cooldown in seconds (`0.0` when clear).
    pub fn cooldown_remaining_s(&self) -> f32 {
        self.cooldown_remaining_s
    }

    /// Advances the debounce timer by `dt_s` seconds (NaN, infinity, and non-positive values are
    /// ignored safely).
    pub fn tick(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let next = self.cooldown_remaining_s - dt_s;
        self.cooldown_remaining_s = if next.is_finite() && next > 0.0 {
            next
        } else {
            0.0
        };
    }

    /// Read-only view of all active portals in deterministic order.
    pub fn portals(&self) -> &[LevelTravelPortal] {
        &self.portals
    }

    /// Looks up a portal by `id` (case-insensitive).
    pub fn find_portal(&self, id: &str) -> Option<&LevelTravelPortal> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.portals
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(trimmed))
    }

    /// Evaluates proximity to all portals for `player_pos`, returning the active HUD prompt
    /// (`Some("[E] Travel to Southern Shelf")` or `Some("LOCKED: Defeat Knuckle Dragger")`) and,
    /// when an unlocked portal is activated and debounce is clear, a [`LevelTravelRequest`].
    ///
    /// Non-finite (`NaN`/`Inf`) `player_pos` inputs return [`LevelTravelTrigger::empty`] cleanly
    /// without panicking or mutating debounce state.
    pub fn update<I, S>(
        &mut self,
        player_pos: [f32; 3],
        interact_pressed: bool,
        completed_story_flags: I,
    ) -> LevelTravelTrigger
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if !player_pos.iter().all(|c| c.is_finite()) {
            return LevelTravelTrigger::empty();
        }

        // Release any walk-in arrival latch once the player steps clearly outside its trigger zone.
        if !self.arrival_suppressed_portals.is_empty() {
            let mut to_release = Vec::new();
            for (idx, portal) in self.portals.iter().enumerate() {
                if self.arrival_suppressed_portals.contains(&idx)
                    && let Some(dist_sq) = portal.distance_sq_to(player_pos)
                {
                    let release_r = f64::from(portal.trigger_radius_uu) * WALKIN_EXIT_HYSTERESIS_FACTOR;
                    if dist_sq > release_r * release_r {
                        to_release.push(idx);
                    }
                }
            }
            for idx in to_release {
                self.arrival_suppressed_portals.remove(&idx);
            }
        }

        // Pick the closest valid portal whose spherical trigger encloses `player_pos`.
        let mut best: Option<(usize, f64)> = None;
        for (idx, portal) in self.portals.iter().enumerate() {
            if !portal.is_valid() {
                continue;
            }
            let Some(dist_sq) = portal.distance_sq_to(player_pos) else {
                continue;
            };
            let radius = f64::from(portal.trigger_radius_uu);
            if dist_sq <= radius * radius {
                let replace = match best {
                    None => true,
                    Some((best_idx, best_d2)) => {
                        dist_sq < best_d2
                            || (dist_sq == best_d2 && portal.id < self.portals[best_idx].id)
                    }
                };
                if replace {
                    best = Some((idx, dist_sq));
                }
            }
        }

        let Some((portal_idx, _)) = best else {
            return LevelTravelTrigger::empty();
        };

        let normalized_flags: DetSet<String> = completed_story_flags
            .into_iter()
            .filter_map(|f| {
                let trimmed = f.as_ref().trim();
                (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase())
            })
            .collect();

        let portal = &self.portals[portal_idx];
        let unlocked = portal.is_unlocked_normalized(&normalized_flags);
        let prompt = Some(portal.hud_prompt(unlocked));
        let portal_id = portal.id.clone();

        if !unlocked {
            return LevelTravelTrigger {
                prompt,
                request: None,
                nearby_portal_id: Some(portal_id),
                locked: true,
                debounced: false,
            };
        }

        let timer_debounced = self.cooldown_remaining_s > 0.0;
        let walkin_suppressed =
            !portal.interact_required && self.arrival_suppressed_portals.contains(&portal_idx);
        if timer_debounced || walkin_suppressed {
            return LevelTravelTrigger {
                prompt,
                request: None,
                nearby_portal_id: Some(portal_id),
                locked: false,
                debounced: true,
            };
        }

        let activated = if portal.interact_required {
            interact_pressed
        } else {
            true
        };

        if !activated {
            return LevelTravelTrigger {
                prompt,
                request: None,
                nearby_portal_id: Some(portal_id),
                locked: false,
                debounced: false,
            };
        }

        let request = LevelTravelRequest {
            destination_map: portal.destination_map.clone(),
            destination_spawn_tag: portal.destination_spawn_tag.clone(),
            portal_id: portal.id.clone(),
            portal_label: portal.label.clone(),
        };
        let is_walkin = !portal.interact_required;
        self.cooldown_remaining_s = self.trigger_cooldown_s;
        if is_walkin {
            self.arrival_suppressed_portals.insert(portal_idx);
        }

        LevelTravelTrigger {
            prompt,
            request: Some(request),
            nearby_portal_id: Some(portal_id),
            locked: false,
            debounced: false,
        }
    }
}

/// Returns the built-in early-game campaign [`LevelTravelPortal`] stand-ins for `map_stem`
/// (**UNVERIFIED** stand-in coordinates until matched against cooked `LevelTravelStation` actors;
/// lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Covers the opening Borderlands 2 progression graph:
/// - `GlacialIntro_P` / `Glacial_P` (Windshear Waste) <-> `SouthernShelf_P` (Southern Shelf)
/// - `SouthernShelf_P` (Claptrap's Ship dock) -> `Ice_P` (Three Horns Divide)
/// - `Ice_P` (Three Horns Divide Sanctuary Gate) <-> `Sanctuary_P` (Sanctuary)
/// - `SouthernShelf_P` <-> `Frost_P` (Three Horns Valley, optional) and `Ice_P` <-> `Frost_P`
///
/// Per `AGENTS.md` rule 1, coordinates below are clean-room synthetic host stand-ins (never
/// game-derived coordinates).
pub fn early_game_level_portals_for_map(map_stem: &str) -> Vec<LevelTravelPortal> {
    let canonical = canonicalize_portal_map_stem(map_stem);
    match canonical.as_str() {
        "Glacial_P" => vec![
            LevelTravelPortal::new(
                "glacial_to_southern_shelf",
                "Travel to Southern Shelf",
                "Glacial_P",
                "SouthernShelf_P",
                "SouthernShelfFromGlacial",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [4600.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                Some(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Knuckle Dragger"),
        ],
        "SouthernShelf_P" => vec![
            LevelTravelPortal::new(
                "southern_shelf_ship_to_ice",
                "Travel to Three Horns Divide",
                "SouthernShelf_P",
                "Ice_P",
                "IceFromSouthernShelf",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [7000.0, 200.0, 120.0],
                320.0,
                true,
                Some(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Captain Flynt"),
            LevelTravelPortal::new(
                "southern_shelf_to_frost",
                "Travel to Three Horns Valley",
                "SouthernShelf_P",
                "Frost_P",
                "FrostFromSouthernShelf",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [5200.0, -1400.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                Some(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Captain Flynt"),
            LevelTravelPortal::new(
                "southern_shelf_to_glacial",
                "Travel to Windshear Waste",
                "SouthernShelf_P",
                "Glacial_P",
                "GlacialFromSouthernShelf",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [-600.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
        ],
        "Ice_P" => vec![
            LevelTravelPortal::new(
                "ice_to_frost",
                "Travel to Three Horns Valley",
                "Ice_P",
                "Frost_P",
                "FrostFromIce",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [1400.0, -2400.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
            LevelTravelPortal::new(
                "ice_to_sanctuary",
                "Travel to Sanctuary",
                "Ice_P",
                "Sanctuary_P",
                "SanctuaryFromIce",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [3600.0, 0.0, 120.0],
                300.0,
                true,
                Some(STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED.to_string()),
            )
            .with_locked_hint("Install Sanctuary Power Core"),
            LevelTravelPortal::new(
                "ice_to_southern_shelf",
                "Travel to Southern Shelf",
                "Ice_P",
                "SouthernShelf_P",
                "SouthernShelfFromIce",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [-800.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
        ],
        "Sanctuary_P" => vec![LevelTravelPortal::new(
            "sanctuary_to_ice",
            "Travel to Three Horns Divide",
            "Sanctuary_P",
            "Ice_P",
            "IceFromSanctuary",
            // UNVERIFIED clean-room stand-in coordinate (not game-derived).
            [0.0, -1800.0, 120.0],
            DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
            true,
            None,
        )],
        "Frost_P" => vec![
            LevelTravelPortal::new(
                "frost_to_ice",
                "Travel to Three Horns Divide",
                "Frost_P",
                "Ice_P",
                "IceFromFrost",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [2200.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
            LevelTravelPortal::new(
                "frost_to_southern_shelf",
                "Travel to Southern Shelf",
                "Frost_P",
                "SouthernShelf_P",
                "SouthernShelfFromFrost",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [-600.0, 400.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
        ],
        _ => Vec::new(),
    }
}

/// Extracts physical `LevelTravelStation` / `WillowLevelTravelStation` / `LevelTravelTrigger`
/// actors from a decoded [`Package`] in deterministic order (**UNVERIFIED** in the running game;
/// clean-room structural property read, lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Returns an empty vector cleanly if `pkg` contains no level-travel portal exports or if required
/// transform / destination properties are missing or unsafe.
pub fn extract_level_travel_portals_from_package(
    pkg: &Package,
    source_map: &str,
) -> Vec<LevelTravelPortal> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let canonical_source = canonicalize_portal_map_stem(source_map);
    let mut portals = Vec::new();

    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.name.starts_with("Default__") {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if !is_level_travel_actor_class(&cls) {
            continue;
        }
        let Ok(export_path) = pkg.path_of(idx) else {
            continue;
        };
        let Some(entries) = read_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = find_vec3_prop(&entries, "Location") else {
            continue;
        };

        // Optional linked `LevelTravelStationDefinition` / `TravelStationDefinition` export inside
        // the same package.
        let travel_def_ref = find_object_prop(&entries, "TravelDefinition")
            .filter(|r| *r != 0)
            .or_else(|| find_object_prop(&entries, "StationDefinition").filter(|r| *r != 0))
            .or_else(|| find_object_prop(&entries, "TravelStationDefinition").filter(|r| *r != 0))
            .unwrap_or(0);
        let travel_def_path = (travel_def_ref != 0)
            .then(|| pkg.path_of(travel_def_ref).ok())
            .flatten()
            .or_else(|| {
                find_text_prop(&entries, "TravelDefinition")
                    .or_else(|| find_text_prop(&entries, "StationDefinition"))
                    .or_else(|| find_text_prop(&entries, "TravelStationDefinition"))
                    .map(str::to_string)
            });
        let def_entries = (travel_def_ref > 0)
            .then(|| read_travel_def_props(pkg, travel_def_ref))
            .flatten();

        let dest_station_path = find_object_prop(&entries, "DestinationStation")
            .and_then(|r| (r != 0).then(|| pkg.path_of(r).ok()).flatten())
            .or_else(|| find_text_prop(&entries, "DestinationStation").map(str::to_string))
            .or_else(|| {
                def_entries.as_deref().and_then(|d| {
                    find_object_prop(d, "DestinationStation")
                        .and_then(|r| (r != 0).then(|| pkg.path_of(r).ok()).flatten())
                        .or_else(|| find_text_prop(d, "DestinationStation").map(str::to_string))
                })
            });

        let raw_dest_level = find_text_prop(&entries, "DestinationMap")
            .or_else(|| find_text_prop(&entries, "DestinationLevel"))
            .or_else(|| {
                def_entries.as_deref().and_then(|d| {
                    find_text_prop(d, "DestinationMap")
                        .or_else(|| find_text_prop(d, "DestinationLevel"))
                })
            })
            .or_else(|| {
                // Only use `StationLevelName` / `LevelName` on the actor itself if it differs from
                // the current source map (in UE3 `TravelDefinition.LevelName` names the station's
                // own host map rather than its destination).
                find_text_prop(&entries, "StationLevelName")
                    .or_else(|| find_text_prop(&entries, "LevelName"))
                    .filter(|lvl| !canonicalize_portal_map_stem(lvl).eq_ignore_ascii_case(&canonical_source))
            });

        let destination_map = infer_portal_destination_map(
            raw_dest_level,
            dest_station_path.as_deref(),
            travel_def_path.as_deref(),
            &entry.name,
            &canonical_source,
        );
        let Some(destination_map) = destination_map else {
            continue;
        };
        if !is_safe_package_stem(&destination_map)
            || destination_map.eq_ignore_ascii_case(&canonical_source)
        {
            continue;
        }

        let radius = find_f32_prop(&entries, "StationTouchRadius")
            .or_else(|| find_f32_prop(&entries, "TriggerRadius"))
            .or_else(|| find_f32_prop(&entries, "TouchRadius"))
            .filter(|r| r.is_finite() && *r > 0.0 && *r <= MAX_LEVEL_TRAVEL_TRIGGER_RADIUS_UU)
            .unwrap_or(DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU);

        let is_trigger_class = cls.to_ascii_lowercase().contains("trigger");
        let interact_required = find_bool_prop(&entries, "bInteractRequired")
            .or_else(|| find_bool_prop(&entries, "bRequireInteract"))
            .unwrap_or(!is_trigger_class);

        let locked_by_story_flag = find_text_prop(&entries, "LockedByStoryFlag")
            .or_else(|| find_text_prop(&entries, "RequiredStoryFlag"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let locked_hint = find_text_prop(&entries, "LockedHint")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let destination_spawn_tag = find_text_prop(&entries, "DestinationSpawnTag")
            .or_else(|| find_text_prop(&entries, "DestinationTag"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                dest_station_path
                    .as_deref()
                    .and_then(extract_safe_leaf_token)
                    .map(str::to_string)
            })
            .or_else(|| {
                travel_def_path
                    .as_deref()
                    .and_then(extract_safe_leaf_token)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                let dest_base = strip_ascii_suffix_ignore_case(&destination_map, "_P")
                    .unwrap_or(&destination_map);
                let src_base = strip_ascii_suffix_ignore_case(&canonical_source, "_P")
                    .unwrap_or(&canonical_source);
                format!("{dest_base}From{src_base}")
            });

        let dest_display = map_zone_profile_for(&destination_map).display_name;
        let label = find_text_prop(&entries, "PortalLabel")
            .or_else(|| find_text_prop(&entries, "Label"))
            .or_else(|| find_text_prop(&entries, "StationDisplayName"))
            .or_else(|| find_text_prop(&entries, "OutpostDisplayName"))
            .or_else(|| {
                def_entries.as_deref().and_then(|d| {
                    find_text_prop(d, "StationDisplayName")
                        .or_else(|| find_text_prop(d, "OutpostDisplayName"))
                })
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Travel to {dest_display}"));

        let id = travel_def_path
            .as_deref()
            .and_then(extract_safe_leaf_token)
            .map(|leaf| format!("{}_{}", entry.name, leaf))
            .unwrap_or_else(|| entry.name.clone());

        let portal = LevelTravelPortal {
            id,
            label,
            source_map: canonical_source.clone(),
            destination_map,
            destination_spawn_tag,
            position: location,
            trigger_radius_uu: radius,
            interact_required,
            locked_by_story_flag,
            locked_hint,
            from_cooked_package: true,
            source_export_path: Some(export_path),
        };
        if portal.is_valid() {
            portals.push(portal);
        }
    }

    portals.sort_by(|a, b| {
        a.id.to_ascii_lowercase()
            .cmp(&b.id.to_ascii_lowercase())
            .then_with(|| a.source_export_path.cmp(&b.source_export_path))
    });
    portals
}

fn is_level_travel_actor_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("LevelTravelStation")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStation")
        || leaf.eq_ignore_ascii_case("LevelTravelStationObject")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStationObject")
        || leaf.eq_ignore_ascii_case("LevelTravelTrigger")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelTrigger")
}

fn canonicalize_portal_map_stem(map_stem: &str) -> String {
    if let Some(spec) = lookup_known_zone_spec(map_stem) {
        return spec.map_stem.to_string();
    }
    if let Some(tok) = normalize_zone_lookup_token(map_stem)
        && is_safe_package_stem(tok)
    {
        return normalize_map_stem_casing(tok);
    }
    "Unknown".to_string()
}

fn infer_portal_destination_map(
    raw_dest_level: Option<&str>,
    dest_station_path: Option<&str>,
    travel_def_path: Option<&str>,
    export_name: &str,
    canonical_source: &str,
) -> Option<String> {
    if let Some(raw) = raw_dest_level {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if has_unsafe_path_chars(trimmed) {
                return None;
            }
            if let Some(known) = lookup_portal_destination_alias(trimmed) {
                return Some(known.to_string());
            }
            if let Some(spec) = lookup_known_zone_spec(trimmed) {
                return Some(spec.map_stem.to_string());
            }
            if let Some(dest) = resolve_travel_map_package(trimmed, "", None) {
                return Some(dest.map_package_name);
            }
            let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
            if is_safe_package_stem(stem) {
                return Some(normalize_map_stem_casing(stem));
            }
            return None;
        }
    }

    // Try `<Source>To<Dest>` naming conventions (e.g. `SanctuaryToIce`, `GlacialToWaterfront`,
    // `IceToFrost2`) preferring `TravelDefinition` and actor export name before `DestinationStation`
    // (which often names the return station on the destination map, e.g. `IceToSanctuary`), and
    // skipping any candidate that would self-loop back to `canonical_source`.
    for candidate in [travel_def_path, Some(export_name), dest_station_path]
        .into_iter()
        .flatten()
    {
        let Some(leaf) = extract_safe_leaf_token(candidate) else {
            continue;
        };
        let resolved = if let Some(after_to) = extract_destination_after_to(leaf) {
            if let Some(known) = lookup_portal_destination_alias(after_to) {
                Some(known.to_string())
            } else if let Some(spec) = lookup_known_zone_spec(after_to) {
                Some(spec.map_stem.to_string())
            } else if let Some(known) = lookup_known_station_map(after_to) {
                Some(known.to_string())
            } else if is_safe_package_stem(after_to) {
                Some(normalize_map_stem_casing(&format!("{after_to}_P")))
            } else {
                None
            }
        } else if let Some(known) = lookup_portal_destination_alias(leaf) {
            Some(known.to_string())
        } else if let Some(spec) = lookup_known_zone_spec(leaf) {
            Some(spec.map_stem.to_string())
        } else {
            lookup_known_station_map(leaf).map(str::to_string)
        };
        if let Some(dest) = resolved
            && !dest.eq_ignore_ascii_case(canonical_source)
        {
            return Some(dest);
        }
    }

    None
}

/// Maps BL2 internal `LevelTravelStationDefinition` destination codenames (object names allowed
/// per `AGENTS.md` rule 1) to their canonical persistent map package stems (`UNVERIFIED`).
fn lookup_portal_destination_alias(token: &str) -> Option<&'static str> {
    let base = strip_ascii_suffix_ignore_case(token.trim(), "_P").unwrap_or(token.trim());
    let base = trim_trailing_digits_underscore(base);
    if base.eq_ignore_ascii_case("Waterfront") {
        Some("SouthernShelf_P")
    } else {
        None
    }
}

fn extract_destination_after_to(token: &str) -> Option<&str> {
    // Handle underscore form (`glacial_to_southernshelf`) first.
    let lower = token.to_ascii_lowercase();
    if let Some(pos) = lower.find("_to_") {
        let rest = token.get(pos + 4..)?;
        let cleaned = trim_trailing_digits_underscore(rest);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    // Handle PascalCase form (`SanctuaryToIce`, `GlacialToWaterfront`, `IceToFrost2`).
    let bytes = token.as_bytes();
    for i in 1..bytes.len().saturating_sub(2) {
        if bytes[i] == b'T'
            && bytes[i + 1] == b'o'
            && bytes[i + 2].is_ascii_uppercase()
        {
            let rest = token.get(i + 2..)?;
            let cleaned = trim_trailing_digits_underscore(rest);
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

fn trim_trailing_digits_underscore(s: &str) -> &str {
    let mut trimmed = s.trim_end_matches(|c: char| c.is_ascii_digit());
    if let Some(stripped) = trimmed.strip_suffix('_') {
        trimmed = stripped;
    }
    if trimmed.is_empty() { s } else { trimmed }
}

fn merge_builtin_story_locks(
    mut extracted: Vec<LevelTravelPortal>,
    map_stem: &str,
) -> Vec<LevelTravelPortal> {
    let builtins = early_game_level_portals_for_map(map_stem);
    for portal in &mut extracted {
        if portal.locked_by_story_flag.is_none()
            && let Some(matched) = builtins.iter().find(|b| {
                b.source_map.eq_ignore_ascii_case(&portal.source_map)
                    && b.destination_map
                        .eq_ignore_ascii_case(&portal.destination_map)
            })
        {
            portal.locked_by_story_flag = matched.locked_by_story_flag.clone();
            if portal.locked_hint.is_none() {
                portal.locked_hint = matched.locked_hint.clone();
            }
        }
    }
    extracted
}

fn humanize_story_flag(flag: &str) -> String {
    let trimmed = flag.trim();
    let stripped = trimmed
        .strip_prefix("story_")
        .or_else(|| trimmed.strip_prefix("STORY_"))
        .unwrap_or(trimmed);
    let mut out = String::new();
    for part in stripped.split(['_', '-', ' ']).filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            for up in first.to_uppercase() {
                out.push(up);
            }
            for ch in chars {
                for lo in ch.to_lowercase() {
                    out.push(lo);
                }
            }
        }
    }
    out
}

fn sanitize_nonneg_secs(val: f32, default_val: f32) -> f32 {
    if val.is_finite() && val >= 0.0 {
        val.min(60.0)
    } else {
        default_val
    }
}

// ------------------------------------------------------------------------------------------------ persistent cross-map campaign carryover (lane STORY-B3; UNVERIFIED host stand-in)

/// Header version line for [`CampaignTravelCarryover::encode_kv_text`] / `decode_kv_text`.
const CARRYOVER_KV_HEADER: &str = "ow_carryover_v1";
/// Strict byte cap accepted by [`CampaignTravelCarryover::decode_kv_text`] (128 KiB).
const MAX_CARRYOVER_TEXT_BYTES: usize = 128 * 1024;
/// Strict line cap accepted by [`CampaignTravelCarryover::decode_kv_text`] (covers a maximally
/// populated sanitized bundle: 5 * 512 list items + 64 ammo pools + 4 weapons + 17 scalar/header lines).
const MAX_CARRYOVER_TEXT_LINES: usize = 4096;
/// Maximum byte length for any single sanitized string token in [`CampaignTravelCarryover`].
const MAX_CARRYOVER_TOKEN_BYTES: usize = 256;
/// Maximum entries in repeated list fields (`allocated_skill_ranks`, `backpack_item_ids`,
/// `completed_missions`, `story_flags`, `discovered_zones`).
const MAX_CARRYOVER_LIST_ITEMS: usize = 512;
/// Maximum distinct ammo reserve pools preserved in [`CampaignTravelCarryover`].
const MAX_CARRYOVER_AMMO_TYPES: usize = 64;
/// Maximum equipped weapon slots in Borderlands 2 (`UNVERIFIED` host cap).
const MAX_CARRYOVER_EQUIPPED_WEAPONS: usize = 4;
/// Maximum player level accepted by [`CampaignTravelCarryover::sanitize`] (`UNVERIFIED`).
const MAX_CARRYOVER_LEVEL: u32 = 80;
/// Maximum grenades capacity accepted by [`CampaignTravelCarryover::sanitize`] (`UNVERIFIED`).
const MAX_CARRYOVER_GRENADES: u32 = 255;
/// Upper bound on finite health/shield capacities accepted by [`CampaignTravelCarryover::sanitize`].
const MAX_CARRYOVER_VITAL_CAP: f32 = 10_000_000.0;
/// Fallback `max_health` used when an input carryover has NaN, infinity, or non-positive capacity.
const DEFAULT_CARRYOVER_MAX_HEALTH: f32 = 100.0;

/// Persistent cross-map campaign carryover bundle capturing player stats, skills, resources,
/// inventory IDs, mission state, story flags, discovered zones, and destination spawn tag across
/// both Fast Travel and physical [`LevelTravelPortal`] map transitions.
///
/// **Status: UNVERIFIED** in the running game (clean-room deterministic host representation using
/// plain Rust fields and zero third-party serialization crates; lane STORY-B3, AI-assisted
/// (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignTravelCarryover {
    pub vault_hunter_class: String,
    pub player_name: String,
    pub level: u32,
    pub xp: u32,
    pub skill_points: u32,
    pub allocated_skill_ranks: Vec<(String, u8)>,
    pub health: f32,
    pub max_health: f32,
    pub shield: f32,
    pub max_shield: f32,
    pub money: u32,
    pub eridium: u32,
    pub grenades: u32,
    pub max_grenades: u32,
    pub ammo_reserves: DetMap<String, u32>,
    pub equipped_weapon_slot: usize,
    pub equipped_weapon_ids: Vec<String>,
    pub backpack_item_ids: Vec<String>,
    pub active_mission_id: Option<String>,
    pub completed_missions: Vec<String>,
    pub story_flags: Vec<String>,
    pub discovered_zones: Vec<String>,
    pub target_spawn_tag: Option<String>,
}

impl Default for CampaignTravelCarryover {
    fn default() -> Self {
        Self {
            vault_hunter_class: "Siren".to_string(),
            player_name: "Maya".to_string(),
            level: 1,
            xp: 0,
            skill_points: 0,
            allocated_skill_ranks: Vec::new(),
            health: DEFAULT_CARRYOVER_MAX_HEALTH,
            max_health: DEFAULT_CARRYOVER_MAX_HEALTH,
            shield: 0.0,
            max_shield: 0.0,
            money: 0,
            eridium: 0,
            grenades: 3,
            max_grenades: 3,
            ammo_reserves: DetMap::new(),
            equipped_weapon_slot: 0,
            equipped_weapon_ids: Vec::new(),
            backpack_item_ids: Vec::new(),
            active_mission_id: None,
            completed_missions: Vec::new(),
            story_flags: Vec::new(),
            discovered_zones: Vec::new(),
            target_spawn_tag: None,
        }
    }
}

impl CampaignTravelCarryover {
    /// Creates a baseline carryover bundle for the given Vault Hunter class and player name.
    pub fn new(vault_hunter_class: impl Into<String>, player_name: impl Into<String>) -> Self {
        let mut out = Self {
            vault_hunter_class: vault_hunter_class.into(),
            player_name: player_name.into(),
            ..Self::default()
        };
        out.sanitize();
        out
    }

    /// Returns true if `story_flags` contains `flag` (case-insensitive, trimmed).
    pub fn has_story_flag(&self, flag: &str) -> bool {
        let target = flag.trim();
        !target.is_empty()
            && self
                .story_flags
                .iter()
                .any(|f| f.trim().eq_ignore_ascii_case(target))
    }

    /// Records a story progression flag (sanitized and deduplicated deterministically).
    pub fn add_story_flag(&mut self, flag: impl Into<String>) {
        self.story_flags.push(flag.into());
        self.story_flags = dedup_sorted_tokens(&self.story_flags, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Records a completed mission ID (sanitized and deduplicated deterministically).
    pub fn mark_mission_completed(&mut self, mission_id: impl Into<String>) {
        self.completed_missions.push(mission_id.into());
        self.completed_missions =
            dedup_sorted_tokens(&self.completed_missions, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Records a discovered zone stem (sanitized and deduplicated deterministically).
    pub fn mark_zone_discovered(&mut self, zone_stem: impl Into<String>) {
        self.discovered_zones.push(zone_stem.into());
        self.discovered_zones =
            dedup_sorted_tokens(&self.discovered_zones, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Clamped `[0.0, 1.0]` health ratio (NaN-safe).
    pub fn health_ratio(&self) -> f32 {
        safe_vital_ratio(self.health, self.max_health)
    }

    /// Clamped `[0.0, 1.0]` shield ratio (NaN-safe).
    pub fn shield_ratio(&self) -> f32 {
        safe_vital_ratio(self.shield, self.max_shield)
    }

    /// Deterministically sanitizes every field in place:
    /// - strips ASCII control characters and trims/caps all strings;
    /// - clamps NaN, infinity, and negative health/shield values into valid finite ranges;
    /// - clamps level, grenade count, and equipped weapon slot index;
    /// - deduplicates and sorts `allocated_skill_ranks`, `completed_missions`, `story_flags`, and
    ///   `discovered_zones` deterministically.
    pub fn sanitize(&mut self) {
        self.vault_hunter_class =
            sanitize_carryover_token(&self.vault_hunter_class, MAX_CARRYOVER_TOKEN_BYTES);
        if self.vault_hunter_class.is_empty() {
            self.vault_hunter_class = "Siren".to_string();
        }
        self.player_name = sanitize_carryover_token(&self.player_name, MAX_CARRYOVER_TOKEN_BYTES);
        if self.player_name.is_empty() {
            self.player_name = "VaultHunter".to_string();
        }

        self.level = self.level.clamp(1, MAX_CARRYOVER_LEVEL);
        self.max_grenades = self.max_grenades.min(MAX_CARRYOVER_GRENADES);
        self.grenades = self.grenades.min(self.max_grenades);

        let canon_nonneg = |v: f32, hi: f32| -> f32 {
            if v.is_finite() && v >= 0.0 {
                let c = v.clamp(0.0, hi);
                if c == 0.0 { 0.0 } else { c }
            } else {
                0.0
            }
        };
        self.max_health = if self.max_health.is_finite() && self.max_health > 0.0 {
            self.max_health.clamp(1.0, MAX_CARRYOVER_VITAL_CAP)
        } else {
            DEFAULT_CARRYOVER_MAX_HEALTH
        };
        self.health = canon_nonneg(self.health, self.max_health);
        self.max_shield = canon_nonneg(self.max_shield, MAX_CARRYOVER_VITAL_CAP);
        self.shield = canon_nonneg(self.shield, self.max_shield);

        // Deduplicate and deterministically sort allocated skills (dropping rank 0 / empty names).
        let mut skill_map: DetMap<String, u8> = DetMap::new();
        for (skill_name, rank) in &self.allocated_skill_ranks {
            if *rank == 0 {
                continue;
            }
            let clean = sanitize_carryover_token(skill_name, MAX_CARRYOVER_TOKEN_BYTES);
            if clean.is_empty() {
                continue;
            }
            let entry = skill_map.entry(clean).or_insert(0);
            if *rank > *entry {
                *entry = *rank;
            }
        }
        self.allocated_skill_ranks = skill_map
            .into_iter()
            .take(MAX_CARRYOVER_LIST_ITEMS)
            .collect();

        // Sanitize ammo reserve pool names deterministically.
        let mut clean_ammo: DetMap<String, u32> = DetMap::new();
        for (ammo_type, count) in &self.ammo_reserves {
            let clean = sanitize_carryover_token(ammo_type, MAX_CARRYOVER_TOKEN_BYTES);
            if clean.is_empty() {
                continue;
            }
            if clean_ammo.len() >= MAX_CARRYOVER_AMMO_TYPES && !clean_ammo.contains_key(&clean) {
                continue;
            }
            let entry = clean_ammo.entry(clean).or_insert(0);
            *entry = (*entry).max(*count);
        }
        self.ammo_reserves = clean_ammo;

        // Preserve order and duplicates for equipped weapons and backpack items, while sanitizing
        // each ID and capping sizes.
        self.equipped_weapon_ids = self
            .equipped_weapon_ids
            .iter()
            .map(|id| sanitize_carryover_token(id, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|id| !id.is_empty())
            .take(MAX_CARRYOVER_EQUIPPED_WEAPONS)
            .collect();
        self.equipped_weapon_slot = if self.equipped_weapon_ids.is_empty() {
            0
        } else {
            self.equipped_weapon_slot
                .min(self.equipped_weapon_ids.len() - 1)
        };

        self.backpack_item_ids = self
            .backpack_item_ids
            .iter()
            .map(|id| sanitize_carryover_token(id, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|id| !id.is_empty())
            .take(MAX_CARRYOVER_LIST_ITEMS)
            .collect();

        self.active_mission_id = self
            .active_mission_id
            .as_deref()
            .map(|s| sanitize_carryover_token(s, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|s| !s.is_empty());

        self.target_spawn_tag = self
            .target_spawn_tag
            .as_deref()
            .map(|s| sanitize_carryover_token(s, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|s| !s.is_empty());

        self.completed_missions =
            dedup_sorted_tokens(&self.completed_missions, MAX_CARRYOVER_LIST_ITEMS);
        self.story_flags = dedup_sorted_tokens(&self.story_flags, MAX_CARRYOVER_LIST_ITEMS);
        self.discovered_zones =
            dedup_sorted_tokens(&self.discovered_zones, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Encodes a sanitized copy of this carryover bundle into a deterministic clean-room
    /// line-oriented `key=value` text format (zero third-party serialization crates).
    pub fn encode_kv_text(&self) -> String {
        let mut clean = self.clone();
        clean.sanitize();

        let mut out = String::with_capacity(512);
        out.push_str(CARRYOVER_KV_HEADER);
        out.push('\n');
        push_kv_escaped(&mut out, "vault_hunter_class", &clean.vault_hunter_class);
        push_kv_escaped(&mut out, "player_name", &clean.player_name);
        push_kv_plain(&mut out, "level", clean.level);
        push_kv_plain(&mut out, "xp", clean.xp);
        push_kv_plain(&mut out, "skill_points", clean.skill_points);
        push_kv_escaped(&mut out, "health", &ow_core::fmt::fmt_g(f64::from(clean.health), 9));
        push_kv_escaped(&mut out, "max_health", &ow_core::fmt::fmt_g(f64::from(clean.max_health), 9));
        push_kv_escaped(&mut out, "shield", &ow_core::fmt::fmt_g(f64::from(clean.shield), 9));
        push_kv_escaped(&mut out, "max_shield", &ow_core::fmt::fmt_g(f64::from(clean.max_shield), 9));
        push_kv_plain(&mut out, "money", clean.money);
        push_kv_plain(&mut out, "eridium", clean.eridium);
        push_kv_plain(&mut out, "grenades", clean.grenades);
        push_kv_plain(&mut out, "max_grenades", clean.max_grenades);
        push_kv_plain(&mut out, "equipped_weapon_slot", clean.equipped_weapon_slot);

        if let Some(mission_id) = &clean.active_mission_id {
            push_kv_escaped(&mut out, "active_mission_id", mission_id);
        }
        if let Some(spawn_tag) = &clean.target_spawn_tag {
            push_kv_escaped(&mut out, "target_spawn_tag", spawn_tag);
        }
        for (skill_name, rank) in &clean.allocated_skill_ranks {
            out.push_str("skill=");
            out.push_str(&escape_carryover_value(skill_name));
            out.push('|');
            out.push_str(&rank.to_string());
            out.push('\n');
        }
        for (ammo_type, count) in &clean.ammo_reserves {
            out.push_str("ammo=");
            out.push_str(&escape_carryover_value(ammo_type));
            out.push('|');
            out.push_str(&count.to_string());
            out.push('\n');
        }
        for weapon_id in &clean.equipped_weapon_ids {
            push_kv_escaped(&mut out, "equipped_weapon", weapon_id);
        }
        for item_id in &clean.backpack_item_ids {
            push_kv_escaped(&mut out, "backpack_item", item_id);
        }
        for mission_id in &clean.completed_missions {
            push_kv_escaped(&mut out, "completed_mission", mission_id);
        }
        for flag in &clean.story_flags {
            push_kv_escaped(&mut out, "story_flag", flag);
        }
        for zone in &clean.discovered_zones {
            push_kv_escaped(&mut out, "discovered_zone", zone);
        }
        out
    }

    /// Decodes a carryover bundle produced by [`Self::encode_kv_text`], enforcing strict byte/line
    /// caps, rejecting NUL bytes, non-finite floats, unknown keys, and malformed escapes, and
    /// applying [`Self::sanitize`] before returning.
    pub fn decode_kv_text(s: &str) -> Option<Self> {
        if s.is_empty() || s.len() > MAX_CARRYOVER_TEXT_BYTES || s.contains('\0') {
            return None;
        }

        let mut lines_seen = 0usize;
        let mut saw_header = false;
        let mut saw_class = false;
        let mut saw_level = false;
        let mut out = Self::default();

        for raw_line in s.lines() {
            lines_seen += 1;
            if lines_seen > MAX_CARRYOVER_TEXT_LINES {
                return None;
            }
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if !saw_header {
                if line != CARRYOVER_KV_HEADER {
                    return None;
                }
                saw_header = true;
                continue;
            }

            let (key, val) = line.split_once('=')?;
            match key {
                "vault_hunter_class" => {
                    out.vault_hunter_class = unescape_carryover_value(val)?;
                    saw_class = true;
                }
                "player_name" => {
                    out.player_name = unescape_carryover_value(val)?;
                }
                "level" => {
                    out.level = val.parse::<u32>().ok()?;
                    saw_level = true;
                }
                "xp" => out.xp = val.parse::<u32>().ok()?,
                "skill_points" => out.skill_points = val.parse::<u32>().ok()?,
                "health" => out.health = parse_finite_f32(val)?,
                "max_health" => out.max_health = parse_finite_f32(val)?,
                "shield" => out.shield = parse_finite_f32(val)?,
                "max_shield" => out.max_shield = parse_finite_f32(val)?,
                "money" => out.money = val.parse::<u32>().ok()?,
                "eridium" => out.eridium = val.parse::<u32>().ok()?,
                "grenades" => out.grenades = val.parse::<u32>().ok()?,
                "max_grenades" => out.max_grenades = val.parse::<u32>().ok()?,
                "equipped_weapon_slot" => out.equipped_weapon_slot = val.parse::<usize>().ok()?,
                "active_mission_id" => {
                    out.active_mission_id = Some(unescape_carryover_value(val)?);
                }
                "target_spawn_tag" => {
                    out.target_spawn_tag = Some(unescape_carryover_value(val)?);
                }
                "skill" => {
                    if out.allocated_skill_ranks.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    let (raw_name, raw_rank) = split_unescaped_pipe(val)?;
                    let name = unescape_carryover_value(raw_name)?;
                    let rank = raw_rank.parse::<u8>().ok()?;
                    out.allocated_skill_ranks.push((name, rank));
                }
                "ammo" => {
                    if out.ammo_reserves.len() >= MAX_CARRYOVER_AMMO_TYPES {
                        return None;
                    }
                    let (raw_type, raw_count) = split_unescaped_pipe(val)?;
                    let ammo_type = unescape_carryover_value(raw_type)?;
                    let count = raw_count.parse::<u32>().ok()?;
                    out.ammo_reserves.insert(ammo_type, count);
                }
                "equipped_weapon" => {
                    if out.equipped_weapon_ids.len() >= MAX_CARRYOVER_EQUIPPED_WEAPONS {
                        return None;
                    }
                    out.equipped_weapon_ids.push(unescape_carryover_value(val)?);
                }
                "backpack_item" => {
                    if out.backpack_item_ids.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.backpack_item_ids.push(unescape_carryover_value(val)?);
                }
                "completed_mission" => {
                    if out.completed_missions.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.completed_missions.push(unescape_carryover_value(val)?);
                }
                "story_flag" => {
                    if out.story_flags.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.story_flags.push(unescape_carryover_value(val)?);
                }
                "discovered_zone" => {
                    if out.discovered_zones.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.discovered_zones.push(unescape_carryover_value(val)?);
                }
                _ => return None,
            }
        }

        if !saw_header || !saw_class || !saw_level {
            return None;
        }
        out.sanitize();
        Some(out)
    }
}

fn safe_vital_ratio(current: f32, max_val: f32) -> f32 {
    if !current.is_finite() || !max_val.is_finite() || max_val <= 0.0 || current <= 0.0 {
        return 0.0;
    }
    let ratio = current / max_val;
    if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn sanitize_carryover_token(raw: &str, max_bytes: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim_end().to_string()
}

fn dedup_sorted_tokens(items: &[String], cap: usize) -> Vec<String> {
    let mut set: DetSet<String> = DetSet::new();
    for item in items {
        let clean = sanitize_carryover_token(item, MAX_CARRYOVER_TOKEN_BYTES);
        if !clean.is_empty() {
            set.insert(clean);
        }
    }
    set.into_iter().take(cap).collect()
}

fn escape_carryover_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\p"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn unescape_carryover_value(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                '\\' => out.push('\\'),
                'p' => out.push('|'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                _ => return None,
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

fn split_unescaped_pipe(raw: &str) -> Option<(&str, &str)> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'|' {
            return Some((raw.get(..i)?, raw.get(i + 1..)?));
        }
        i += 1;
    }
    None
}

fn parse_finite_f32(raw: &str) -> Option<f32> {
    let v = raw.parse::<f32>().ok()?;
    v.is_finite().then_some(v)
}

fn push_kv_escaped(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push('=');
    out.push_str(&escape_carryover_value(value));
    out.push('\n');
}

fn push_kv_plain<T: fmt::Display>(out: &mut String, key: &str, value: T) {
    out.push_str(key);
    out.push('=');
    out.push_str(&value.to_string());
    out.push('\n');
}

// ------------------------------------------------------------------------------------------------ Fast Travel network discovery, sorting, arrival spawn matching & activation timing (lane W1-SANCTUARY-SLICE-FT; UNVERIFIED host stand-in)

/// Canonical vertical-slice Fast Travel spine `(station_id, display_name, map_package_name)`
/// supporting seamless bidirectional travel across Windshear Waste, Liar's Berg, and Sanctuary
/// (`UNVERIFIED` host stand-in; object names and map stems are allowed per `AGENTS.md` rule 1).
pub const VERTICAL_SLICE_TRAVEL_NODES: &[(&str, &str, &str)] = &[
    ("GlacialIgloo", "Windshear Waste", "Glacial_P"),
    ("SouthernShelfTown", "Liar's Berg", "SouthernShelf_P"),
    ("Sanctuary", "Sanctuary", "Sanctuary_P"),
];

/// Full opening-campaign Fast Travel spine `(station_id, display_name, map_package_name)` covering
/// all four Chapter 1-3 + hub maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P` / Three Horns -
/// Divide, and `Sanctuary_P`; `UNVERIFIED` host stand-in; lane WD-9).
pub const EARLY_CAMPAIGN_TRAVEL_NODES: &[(&str, &str, &str)] = &[
    ("GlacialIgloo", "Windshear Waste", "Glacial_P"),
    ("SouthernShelfTown", "Liar's Berg", "SouthernShelf_P"),
    ("IceEast", "Three Horns - Divide", "Ice_P"),
    ("Sanctuary", "Sanctuary", "Sanctuary_P"),
];

/// Default pedestal deploy / wing-opening duration (seconds) when activating a Fast Travel station
/// (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_STATION_DEPLOY_SECS: f32 = 0.45;

/// Default cancellable pre-warp beam countdown duration (seconds) before entering the blue
/// Fast Travel warp tunnel (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_STATION_WARP_COUNTDOWN_SECS: f32 = 0.35;

/// Upper bound (seconds) clamped on station deploy / countdown / warp timing durations
/// (`UNVERIFIED` host guard).
pub const MAX_STATION_TIMING_SECS: f32 = 30.0;

/// How [`FastTravelStationsState::resolve_arrival_spawn`] matched a destination spawn point
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrivalSpawnMatchKind {
    /// Matched both the target station identifier and the requested spawn exit tag.
    ExactStationExit,
    /// Matched the target station identifier and selected its primary finite exit point.
    MatchedStationPrimaryExit,
    /// Matched an exit point path/leaf on a station against `target_spawn_tag`.
    MatchedExitTag,
    /// Fell back to the map's primary interactive `FastTravelStation` exit `0`.
    PrimaryFastTravelFallback,
    /// Fell back to a station's finite pedestal location + yaw when no exit points exist.
    StationPedestalFallback,
    /// Fell back to a resurrect-capable checkpoint station's first finite exit point.
    ResurrectCheckpointFallback,
}

/// Validated finite spawn pose returned by [`FastTravelStationsState::resolve_arrival_spawn`]
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalSpawnMatch {
    pub station_path: String,
    pub exit_point_path: Option<String>,
    pub location: [f32; 3],
    pub yaw_deg: f32,
    pub matched_by: ArrivalSpawnMatchKind,
}

/// Origin category for an [`ArrivalSpawnRequest`] (`UNVERIFIED` host arrival routing; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrivalTravelKind {
    /// Infers portal vs Fast Travel station preference from `arrival_tag` and `source_map`.
    #[default]
    Auto,
    /// Physical zone-to-zone portal transition (barge, Claptrap's ship, Sanctuary outer gate, etc.).
    LevelPortal,
    /// Fast Travel network warp to a discovered Fast Travel station.
    FastTravelStation,
}

/// How [`resolve_arrival_spawn`] / [`FastTravelStationsState::resolve_arrival_pose`] chose the
/// returned [`ArrivalSpawnPose`] (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrivalSpawnSource {
    /// Matched a cooked `LevelTravelStation` / `LevelTravelStationObject` gateway for this route.
    MatchedLevelTravelStation,
    /// Matched a cooked interactive `FastTravelStation` / `FastTravelStationObject` for this tag.
    MatchedFastTravelStation,
    /// Matched a cooked `PlayerStart` / `WillowPlayerStart` actor by tag or path.
    MatchedPlayerStart,
    /// Matched an individual `StationTeleporterExitPoint` by exit tag.
    MatchedExitTag,
    /// Fell back to the map's primary interactive `FastTravelStation` exit `0` / pedestal.
    PrimaryFastTravelFallback,
    /// Fell back to a resurrect-capable checkpoint station's first finite exit point.
    ResurrectCheckpointFallback,
    /// Fell back to the caller-supplied (and finite-sanitized) `fallback_spawn`.
    CallerFallback,
}

/// Input parameters for deterministic cross-map arrival spawn resolution (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalSpawnRequest {
    /// Target persistent map name or alias (e.g. `"SouthernShelf_P"`, `"Ice_P"`, `"Sanctuary_P"`).
    pub target_map: String,
    /// Optional arrival portal tag or Fast Travel station identifier
    /// (e.g. `"SouthernShelfFromGlacial"`, `"IceFromSouthernShelf"`, `"SanctuaryFromIce"`,
    /// `"GlacialFromSouthernShelf"`, `"SouthernShelfTown"`, `"Sanctuary"`).
    pub arrival_tag: Option<String>,
    /// Optional source map stem for bidirectional portal transitions (used to derive a canonical
    /// arrival tag when `arrival_tag` is absent).
    pub source_map: Option<String>,
    /// Distinguishes physical level-portal arrivals from Fast Travel station warps.
    pub travel_kind: ArrivalTravelKind,
    /// Caller fallback `(location_uu, yaw_deg)` used only when no cooked station or `PlayerStart`
    /// spawn exists on the target map.
    pub fallback_spawn: ([f32; 3], f32),
}

impl ArrivalSpawnRequest {
    /// Creates an [`ArrivalSpawnRequest`] with automatic portal vs Fast Travel tag detection.
    pub fn new(
        target_map: impl Into<String>,
        arrival_tag: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> Self {
        Self {
            target_map: target_map.into(),
            arrival_tag: arrival_tag
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            source_map: None,
            travel_kind: ArrivalTravelKind::Auto,
            fallback_spawn,
        }
    }

    /// Creates a physical zone-portal [`ArrivalSpawnRequest`] from `source_map` into `target_map`.
    /// When `arrival_tag` is `None`, automatically derives the canonical bidirectional portal tag
    /// via [`canonical_portal_arrival_tag`].
    pub fn for_portal(
        source_map: impl Into<String>,
        target_map: impl Into<String>,
        arrival_tag: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> Self {
        let src = source_map.into();
        let dst = target_map.into();
        let tag = arrival_tag
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                (!src.trim().is_empty() && !dst.trim().is_empty())
                    .then(|| canonical_portal_arrival_tag(&src, &dst))
            });
        Self {
            target_map: dst,
            arrival_tag: tag,
            source_map: (!src.trim().is_empty()).then_some(src),
            travel_kind: ArrivalTravelKind::LevelPortal,
            fallback_spawn,
        }
    }

    /// Creates a Fast Travel station [`ArrivalSpawnRequest`] targeting `station_id` on `target_map`.
    pub fn for_fast_travel(
        target_map: impl Into<String>,
        station_id: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> Self {
        Self {
            target_map: target_map.into(),
            arrival_tag: station_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            source_map: None,
            travel_kind: ArrivalTravelKind::FastTravelStation,
            fallback_spawn,
        }
    }
}

/// Deterministic, finite-validated arrival spawn pose produced by [`resolve_arrival_spawn`] and
/// [`FastTravelStationsState::resolve_arrival_pose`] (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalSpawnPose {
    /// Canonical target map stem without `.upk` (e.g. `"SouthernShelf_P"`).
    pub target_map: String,
    /// World-space arrival coordinates `[x, y, z]` in Unreal units (guaranteed finite).
    pub location: [f32; 3],
    /// Facing yaw in degrees `[0.0, 360.0)` (guaranteed finite).
    pub yaw_deg: f32,
    /// UE3 rotator corresponding to `yaw_deg`.
    pub rotation: Rotator,
    /// Matched cooked station or `PlayerStart` actor path, if resolved from loaded map data.
    pub matched_actor_path: Option<String>,
    /// Matched `StationTeleporterExitPoint` path, if resolved from a station exit point.
    pub matched_exit_path: Option<String>,
    /// Effective arrival tag used during resolution, if any.
    pub resolved_tag: Option<String>,
    /// Resolution strategy that selected this pose.
    pub source: ArrivalSpawnSource,
}

/// Clean, deterministic arrival-spawn resolution across `Glacial_P`, `SouthernShelf_P`, `Ice_P`
/// (`Three Horns - Divide`), `Sanctuary_P`, and any synthetic map (`UNVERIFIED` host stand-in;
/// lane WD-9).
///
/// Resolves exact matching cooked destination `PlayerStart` / `FastTravelStation` /
/// `LevelTravelStation` spawn poses + facing yaw using normalized station/portal tag matching,
/// falling back safely to the map's primary station / `PlayerStart` / sanitized `fallback_spawn`
/// when `arrival_tag` is absent or unmatched.
pub fn resolve_arrival_spawn(
    stations: &FastTravelStationsState,
    target_map: &str,
    arrival_tag: Option<&str>,
    fallback_spawn: ([f32; 3], f32),
) -> ArrivalSpawnPose {
    let request = ArrivalSpawnRequest::new(target_map, arrival_tag, fallback_spawn);
    stations.resolve_arrival_pose(&request)
}

/// Normalizes an arrival/station/portal tag into lowercase ASCII alphanumeric form for
/// punctuation- and case-insensitive matching (`"Three Horns - Divide"` -> `"threehornsdivide"`;
/// `UNVERIFIED`; lane WD-9).
pub fn normalize_arrival_tag(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Derives the canonical portal arrival tag on `destination_map` when arriving from `source_map`
/// (e.g. `("Glacial_P", "SouthernShelf_P") -> "SouthernShelfFromGlacial"`,
/// `("SouthernShelf_P", "Glacial_P") -> "GlacialFromSouthernShelf"`; `UNVERIFIED`; lane WD-9).
pub fn canonical_portal_arrival_tag(source_map: &str, destination_map: &str) -> String {
    let src_canon = canonicalize_portal_map_stem(source_map);
    let dst_canon = canonicalize_portal_map_stem(destination_map);
    let src_base = strip_ascii_suffix_ignore_case(&src_canon, "_P").unwrap_or(&src_canon);
    let dst_base = strip_ascii_suffix_ignore_case(&dst_canon, "_P").unwrap_or(&dst_canon);
    format!("{dst_base}From{src_base}")
}

/// Derives the reciprocal return portal arrival tag for walking back from `destination_map` to
/// `source_map` (`UNVERIFIED`; lane WD-9).
pub fn return_portal_arrival_tag(source_map: &str, destination_map: &str) -> String {
    canonical_portal_arrival_tag(destination_map, source_map)
}

/// Derives the reciprocal return arrival tag for `arrival_tag` when standing on `current_map`
/// (e.g. arriving on `SouthernShelf_P` via `"SouthernShelfFromGlacial"` or
/// `"WaterfrontToGlacial"` yields `Some("GlacialFromSouthernShelf")`; `UNVERIFIED`; lane WD-9).
pub fn inverse_arrival_tag(arrival_tag: &str, current_map: &str) -> Option<String> {
    let trimmed = arrival_tag.trim();
    if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
        return None;
    }
    let clean = strip_station_tag_prefix(trimmed);
    let leaf = clean.rsplit('.').next().unwrap_or(clean);
    if let Some((dst_tok, src_tok)) = split_dest_from_src(leaf) {
        return Some(canonical_portal_arrival_tag(dst_tok, src_tok));
    }
    if let Some((a_tok, b_tok)) = split_a_to_b(leaf) {
        let cur = canonicalize_portal_map_stem(current_map);
        let a_map = resolve_route_endpoint_map(a_tok);
        let b_map = resolve_route_endpoint_map(b_tok);
        if let (Some(am), Some(bm)) = (a_map, b_map) {
            if am.eq_ignore_ascii_case(&cur) {
                return Some(canonical_portal_arrival_tag(&am, &bm));
            }
            if bm.eq_ignore_ascii_case(&cur) {
                return Some(canonical_portal_arrival_tag(&bm, &am));
            }
            return Some(canonical_portal_arrival_tag(&bm, &am));
        }
    }
    None
}

struct BidirectionalPortalRoute {
    target_map: &'static str,
    source_map: &'static str,
    canonical_tag: &'static str,
    aliases: &'static [&'static str],
}

/// Canonical bidirectional portal routes across the opening BL2 campaign spine (`Glacial_P` <->
/// `SouthernShelf_P` <-> `Ice_P` <-> `Sanctuary_P`, plus `Frost_P` links; `UNVERIFIED` host
/// stand-in; map/station object names permitted per `AGENTS.md` rule 1).
const BIDIRECTIONAL_PORTAL_ROUTES: &[BidirectionalPortalRoute] = &[
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Glacial_P",
        canonical_tag: "SouthernShelfFromGlacial",
        aliases: &[
            "SouthernShelfFromGlacial",
            "WaterfrontToGlacial",
            "SouthernShelfToGlacial",
            "GlacialToWaterfront",
            "GlacialToSouthernShelf",
            "WaterfrontFromGlacial",
            "BargeArrival",
            "WaterfrontDock",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Glacial_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "GlacialFromSouthernShelf",
        aliases: &[
            "GlacialFromSouthernShelf",
            "GlacialToWaterfront",
            "GlacialToSouthernShelf",
            "GlacialFromWaterfront",
            "WaterfrontToGlacial",
            "SouthernShelfToGlacial",
            "BargeExit",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "IceFromSouthernShelf",
        aliases: &[
            "IceFromSouthernShelf",
            "IceEastToWaterfront",
            "IceToWaterfront",
            "IceEastToSouthernShelf",
            "IceToSouthernShelf",
            "IceFromWaterfront",
            "SouthernShelfToIce",
            "SouthernShelfShipToIce",
            "WaterfrontToIce",
            "WaterfrontToIceEast",
            "ClaptrapShipArrival",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Ice_P",
        canonical_tag: "SouthernShelfFromIce",
        aliases: &[
            "SouthernShelfFromIce",
            "WaterfrontToIce",
            "WaterfrontToIceEast",
            "SouthernShelfToIce",
            "SouthernShelfToIceEast",
            "SouthernShelfShipToIce",
            "IceToWaterfront",
            "IceEastToWaterfront",
            "IceToSouthernShelf",
            "ClaptrapShipDock",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Sanctuary_P",
        source_map: "Ice_P",
        canonical_tag: "SanctuaryFromIce",
        aliases: &[
            "SanctuaryFromIce",
            "SanctuaryToIce",
            "SanctuaryToIceEast",
            "IceToSanctuary",
            "IceEastToSanctuary",
            "SanctuaryOuterGate",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "Sanctuary_P",
        canonical_tag: "IceFromSanctuary",
        aliases: &[
            "IceFromSanctuary",
            "IceToSanctuary",
            "IceEastToSanctuary",
            "SanctuaryToIce",
            "SanctuaryToIceEast",
            "SanctuaryGateExit",
            "SanctuaryOuterGate",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Frost_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "FrostFromSouthernShelf",
        aliases: &[
            "FrostFromSouthernShelf",
            "FrostToWaterfront",
            "IceWestToWaterfront",
            "FrostToSouthernShelf",
            "SouthernShelfToFrost",
            "WaterfrontToFrost",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Frost_P",
        canonical_tag: "SouthernShelfFromFrost",
        aliases: &[
            "SouthernShelfFromFrost",
            "WaterfrontToFrost",
            "WaterfrontToIceWest",
            "SouthernShelfToFrost",
            "FrostToWaterfront",
            "FrostToSouthernShelf",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Frost_P",
        source_map: "Ice_P",
        canonical_tag: "FrostFromIce",
        aliases: &[
            "FrostFromIce",
            "FrostToIce",
            "FrostToIce2",
            "FrostToIceEast",
            "IceWestToIceEast",
            "IceWestToIce",
            "IceToFrost",
            "IceToFrost2",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "Frost_P",
        canonical_tag: "IceFromFrost",
        aliases: &[
            "IceFromFrost",
            "IceToFrost",
            "IceToFrost2",
            "IceEastToFrost",
            "IceEastToIceWest",
            "IceToIceWest",
            "FrostToIce",
            "FrostToIce2",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Cove_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "CoveFromSouthernShelf",
        aliases: &[
            "CoveFromSouthernShelf",
            "CoveToWaterfront",
            "WaterfrontToCove",
            "SouthernShelfToCove",
            "CoveFromWaterfront",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Cove_P",
        canonical_tag: "SouthernShelfFromCove",
        aliases: &[
            "SouthernShelfFromCove",
            "WaterfrontToCove",
            "CoveToWaterfront",
            "SouthernShelfToCove",
            "WaterfrontFromCove",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "IceCanyon_P",
        source_map: "Ice_P",
        canonical_tag: "IceCanyonFromIce",
        aliases: &[
            "IceCanyonFromIce",
            "IceCanyonToIce",
            "IceToIceCanyon",
            "IceEastToIceCanyon",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "IceCanyon_P",
        canonical_tag: "IceFromIceCanyon",
        aliases: &[
            "IceFromIceCanyon",
            "IceToIceCanyon",
            "IceCanyonToIce",
            "IceEastToIceCanyon",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "TundraExpress_P",
        source_map: "Ice_P",
        canonical_tag: "TundraExpressFromIce",
        aliases: &[
            "TundraExpressFromIce",
            "TundraExpressToIce",
            "IceToTundraExpress",
            "IceEastToTundraExpress",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "TundraExpress_P",
        canonical_tag: "IceFromTundraExpress",
        aliases: &[
            "IceFromTundraExpress",
            "IceToTundraExpress",
            "TundraExpressToIce",
            "IceEastToTundraExpress",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Sanctuary_Hole_P",
        source_map: "Ice_P",
        canonical_tag: "SanctuaryHoleFromIce",
        aliases: &[
            "SanctuaryHoleFromIce",
            "SanctuaryHoleToIce",
            "IceToSanctuaryHole",
            "IceEastToSanctuaryHole",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "Sanctuary_Hole_P",
        canonical_tag: "IceFromSanctuaryHole",
        aliases: &[
            "IceFromSanctuaryHole",
            "IceToSanctuaryHole",
            "SanctuaryHoleToIce",
            "IceEastToSanctuaryHole",
        ],
    },
];

fn strip_station_tag_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    for prefix in [
        "fast_travel:",
        "fasttravel:",
        "ft:",
        "portal:",
        "spawn:",
        "station_",
        "station:",
    ] {
        if trimmed.len() > prefix.len()
            && trimmed.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        {
            return trimmed[prefix.len()..].trim();
        }
    }
    trimmed
}

fn split_dest_from_src(token: &str) -> Option<(&str, &str)> {
    let lower = token.to_ascii_lowercase();
    if let Some(pos) = lower.find("_from_") {
        let dst = trim_trailing_digits_underscore(&token[..pos]);
        let src = trim_trailing_digits_underscore(&token[pos + 6..]);
        if !dst.is_empty() && !src.is_empty() {
            return Some((dst, src));
        }
    }
    let bytes = token.as_bytes();
    for i in 1..bytes.len().saturating_sub(4) {
        if bytes[i] == b'F'
            && bytes[i + 1] == b'r'
            && bytes[i + 2] == b'o'
            && bytes[i + 3] == b'm'
            && bytes[i + 4].is_ascii_uppercase()
        {
            let dst = trim_trailing_digits_underscore(token.get(..i)?);
            let src = trim_trailing_digits_underscore(token.get(i + 4..)?);
            if !dst.is_empty() && !src.is_empty() {
                return Some((dst, src));
            }
        }
    }
    None
}

fn split_a_to_b(token: &str) -> Option<(&str, &str)> {
    let lower = token.to_ascii_lowercase();
    if let Some(pos) = lower.find("_to_") {
        let a = trim_trailing_digits_underscore(&token[..pos]);
        let b = trim_trailing_digits_underscore(&token[pos + 4..]);
        if !a.is_empty() && !b.is_empty() {
            return Some((a, b));
        }
    }
    let bytes = token.as_bytes();
    for i in 1..bytes.len().saturating_sub(2) {
        if bytes[i] == b'T'
            && bytes[i + 1] == b'o'
            && bytes[i + 2].is_ascii_uppercase()
        {
            let a = trim_trailing_digits_underscore(token.get(..i)?);
            let b = trim_trailing_digits_underscore(token.get(i + 2..)?);
            if !a.is_empty() && !b.is_empty() {
                return Some((a, b));
            }
        }
    }
    None
}

fn resolve_route_endpoint_map(token: &str) -> Option<String> {
    let cleaned = trim_trailing_digits_underscore(token.trim());
    if cleaned.is_empty() {
        return None;
    }
    if let Some(alias) = lookup_portal_destination_alias(cleaned) {
        return Some(alias.to_string());
    }
    if let Some(spec) = lookup_known_zone_spec(cleaned) {
        return Some(spec.map_stem.to_string());
    }
    if let Some(known) = lookup_known_station_map(cleaned) {
        return Some(known.to_string());
    }
    if is_safe_package_stem(cleaned) {
        if strip_ascii_suffix_ignore_case(cleaned, "_P").is_some() {
            Some(normalize_map_stem_casing(cleaned))
        } else {
            Some(format!("{cleaned}_P"))
        }
    } else {
        None
    }
}

fn infer_arrival_travel_kind(arrival_tag: &str, has_source_map: bool) -> ArrivalTravelKind {
    let trimmed = arrival_tag.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("fast_travel:")
        || lower.starts_with("fasttravel:")
        || lower.starts_with("ft:")
        || lower.starts_with("station_")
        || lower.starts_with("station:")
        || lower.contains("fasttravelstation")
    {
        return ArrivalTravelKind::FastTravelStation;
    }
    if lower.starts_with("portal:")
        || lower.contains("leveltravelstation")
        || split_dest_from_src(trimmed.rsplit('.').next().unwrap_or(trimmed)).is_some()
        || split_a_to_b(trimmed.rsplit('.').next().unwrap_or(trimmed)).is_some()
    {
        return ArrivalTravelKind::LevelPortal;
    }
    let stripped = strip_station_tag_prefix(trimmed);
    if EARLY_CAMPAIGN_TRAVEL_NODES.iter().any(|&(sid, disp, _)| {
        sid.eq_ignore_ascii_case(stripped) || disp.eq_ignore_ascii_case(stripped)
    }) || KNOWN_STATION_TO_MAP
        .iter()
        .any(|&(sid, _)| sid.eq_ignore_ascii_case(stripped))
    {
        return ArrivalTravelKind::FastTravelStation;
    }
    if has_source_map {
        ArrivalTravelKind::LevelPortal
    } else {
        ArrivalTravelKind::Auto
    }
}

fn expand_arrival_candidate_tokens(
    target_map: &str,
    arrival_tag: Option<&str>,
    source_map: Option<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |tok: &str| {
        let trimmed = tok.trim();
        if trimmed.is_empty() {
            return;
        }
        let norm = normalize_arrival_tag(trimmed);
        if norm.is_empty() {
            return;
        }
        if !out
            .iter()
            .any(|existing| normalize_arrival_tag(existing) == norm)
        {
            out.push(trimmed.to_string());
        }
    };

    let canonical_target = canonicalize_portal_map_stem(target_map);
    let canonical_source = source_map
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(canonicalize_portal_map_stem);

    if let Some(raw) = arrival_tag.map(str::trim).filter(|s| !s.is_empty()) {
        push_unique(raw);
        let stripped = strip_station_tag_prefix(raw);
        push_unique(stripped);
        let leaf = stripped.rsplit('.').next().unwrap_or(stripped);
        push_unique(leaf);

        // Match against canonical bidirectional portal route aliases first.
        let leaf_norm = normalize_arrival_tag(leaf);
        for route in BIDIRECTIONAL_PORTAL_ROUTES {
            if !route.target_map.eq_ignore_ascii_case(&canonical_target) {
                continue;
            }
            if route
                .aliases
                .iter()
                .any(|a| normalize_arrival_tag(a) == leaf_norm)
            {
                push_unique(route.canonical_tag);
                for &alias in route.aliases {
                    push_unique(alias);
                }
            }
        }

        // Generic `<Dest>From<Src>` expansion for arbitrary/synthetic maps.
        if let Some((dst_tok, src_tok)) = split_dest_from_src(leaf) {
            push_unique(&format!("{dst_tok}From{src_tok}"));
            push_unique(&format!("{dst_tok}To{src_tok}"));
            push_unique(&format!("{src_tok}To{dst_tok}"));
            if let (Some(dm), Some(sm)) = (
                resolve_route_endpoint_map(dst_tok),
                resolve_route_endpoint_map(src_tok),
            ) {
                let d_base = strip_ascii_suffix_ignore_case(&dm, "_P").unwrap_or(&dm);
                let s_base = strip_ascii_suffix_ignore_case(&sm, "_P").unwrap_or(&sm);
                push_unique(&format!("{d_base}From{s_base}"));
                push_unique(&format!("{d_base}To{s_base}"));
                push_unique(&format!("{s_base}To{d_base}"));
            }
        } else if let Some((a_tok, b_tok)) = split_a_to_b(leaf) {
            // Generic `<A>To<B>` expansion (handles cooked `WaterfrontToGlacial` / `GlacialToWaterfront`).
            push_unique(&format!("{a_tok}To{b_tok}"));
            push_unique(&format!("{b_tok}To{a_tok}"));
            if let (Some(am), Some(bm)) = (
                resolve_route_endpoint_map(a_tok),
                resolve_route_endpoint_map(b_tok),
            ) {
                let a_base = strip_ascii_suffix_ignore_case(&am, "_P").unwrap_or(&am);
                let b_base = strip_ascii_suffix_ignore_case(&bm, "_P").unwrap_or(&bm);
                if am.eq_ignore_ascii_case(&canonical_target) {
                    push_unique(&format!("{a_base}From{b_base}"));
                } else if bm.eq_ignore_ascii_case(&canonical_target) {
                    push_unique(&format!("{b_base}From{a_base}"));
                }
                push_unique(&format!("{a_base}To{b_base}"));
                push_unique(&format!("{b_base}To{a_base}"));
            }
        }

        // Fast Travel station alias expansion across all 4 opening maps (`Glacial_P` ->
        // `GlacialIgloo`, `SouthernShelf_P` -> `SouthernShelfTown`, `Ice_P` -> `IceEast`,
        // `Sanctuary_P` -> `Sanctuary`), covering cooked `TravelDefinition` leaves, display names
        // (`"Claptrap's Place"`, `"Southern Shelf"`, `"Three Horns Divide"`), and map stems.
        for &(sid, display, map_stem) in EARLY_CAMPAIGN_TRAVEL_NODES {
            let map_base = strip_ascii_suffix_ignore_case(map_stem, "_P").unwrap_or(map_stem);
            let spec_matches = lookup_known_zone_spec(leaf)
                .is_some_and(|spec| spec.map_stem.eq_ignore_ascii_case(map_stem));
            let matches_node = normalize_arrival_tag(sid) == leaf_norm
                || normalize_arrival_tag(display) == leaf_norm
                || normalize_arrival_tag(map_stem) == leaf_norm
                || normalize_arrival_tag(map_base) == leaf_norm
                || spec_matches;
            if matches_node && map_stem.eq_ignore_ascii_case(&canonical_target) {
                push_unique(sid);
                push_unique(display);
                push_unique(map_base);
                if let Some(spec) = lookup_known_zone_spec(map_stem) {
                    push_unique(spec.display_name);
                }
            }
        }
    }

    // If source_map is known, also include the canonical route aliases for `(source_map -> target_map)`.
    if let Some(ref src) = canonical_source
        && !src.eq_ignore_ascii_case(&canonical_target)
    {
        let canon = canonical_portal_arrival_tag(src, &canonical_target);
        push_unique(&canon);
        for route in BIDIRECTIONAL_PORTAL_ROUTES {
            if route.target_map.eq_ignore_ascii_case(&canonical_target)
                && route.source_map.eq_ignore_ascii_case(src)
            {
                for &alias in route.aliases {
                    push_unique(alias);
                }
            }
        }
    }

    out
}

fn normalize_yaw_deg_0_360(yaw_deg: f32) -> f32 {
    if !yaw_deg.is_finite() {
        return 0.0;
    }
    let mut out = (((f64::from(yaw_deg) % 360.0) + 360.0) % 360.0) as f32;
    if !out.is_finite() || out >= 360.0 || out == 0.0 {
        out = 0.0;
    }
    out
}

fn rotator_from_yaw_deg(yaw_deg: f32) -> Rotator {
    let norm = normalize_yaw_deg_0_360(yaw_deg);
    let yaw_ru = (f64::from(norm) * (65536.0 / 360.0)).round() as i32;
    Rotator::new(0, yaw_ru.rem_euclid(65536), 0)
}

fn sanitize_fallback_spawn(target_map: &str, fallback: ([f32; 3], f32)) -> ([f32; 3], f32) {
    let loc = if fallback.0.iter().all(|c| c.is_finite()) {
        fallback.0
    } else if let Some(zone) = campaign_zone_for_map(target_map) {
        [
            zone.fallback_spawn_uu[0] as f32,
            zone.fallback_spawn_uu[1] as f32,
            zone.fallback_spawn_uu[2] as f32,
        ]
    } else {
        [0.0, 0.0, 128.0]
    };
    let yaw = normalize_yaw_deg_0_360(fallback.1);
    (loc, yaw)
}

fn player_start_matches_token(ps: &PlacedPlayerStart, token: &str, allow_substring: bool) -> bool {
    let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
    if target_norm.is_empty() {
        return false;
    }
    let check = |raw: &str| -> bool {
        let leaf = raw.rsplit('.').next().unwrap_or(raw);
        let full_norm = normalize_arrival_tag(raw);
        let leaf_norm = normalize_arrival_tag(leaf);
        if full_norm == target_norm || leaf_norm == target_norm {
            return true;
        }
        allow_substring && target_norm.len() >= 6 && leaf_norm.contains(&target_norm)
    };
    ps.tag.as_deref().is_some_and(check) || check(&ps.path)
}

fn exit_matches_normalized_token(
    exit: &StationExitPoint,
    token: &str,
    allow_substring: bool,
) -> bool {
    if exit_matches_tag(exit, token) {
        return true;
    }
    let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
    if target_norm.is_empty() {
        return false;
    }
    let leaf = exit.path.rsplit('.').next().unwrap_or(&exit.path);
    let leaf_norm = normalize_arrival_tag(leaf);
    leaf_norm == target_norm
        || (allow_substring && target_norm.len() >= 6 && leaf_norm.contains(&target_norm))
}

fn station_matches_token_exact_or_sub(
    state: &FastTravelStationsState,
    station: &PlacedTravelStation,
    token: &str,
    allow_substring: bool,
) -> bool {
    if station_matches_identifier(station, token) {
        return true;
    }
    let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
    if target_norm.is_empty() {
        return false;
    }
    let check = |raw: &str| -> bool {
        let leaf = raw.rsplit('.').next().unwrap_or(raw);
        let full_norm = normalize_arrival_tag(raw);
        let leaf_norm = normalize_arrival_tag(leaf);
        let leaf_no_p = strip_ascii_suffix_ignore_case(leaf, "_P")
            .map(normalize_arrival_tag)
            .unwrap_or_default();
        if full_norm == target_norm
            || leaf_norm == target_norm
            || (!leaf_no_p.is_empty() && leaf_no_p == target_norm)
        {
            return true;
        }
        allow_substring && target_norm.len() >= 6 && leaf_norm.contains(&target_norm)
    };
    if check(&station.path)
        || station.travel_definition.as_deref().is_some_and(check)
        || station.teleport_dest_path.as_deref().is_some_and(check)
    {
        return true;
    }
    if let Some(tags) = state.station_tags.get(&station.path)
        && tags.iter().any(|t| check(t))
    {
        return true;
    }
    if let Some(display) = state.station_display_names.get(&station.path)
        && check(display)
    {
        return true;
    }
    false
}

fn pose_from_station(
    canonical_target: &str,
    station: &PlacedTravelStation,
    source: ArrivalSpawnSource,
    resolved_tag: Option<String>,
) -> Option<ArrivalSpawnPose> {
    if let Some(exit) = station.exit_points.iter().find(|e| is_finite_exit_point(e)) {
        let yaw_deg = normalize_yaw_deg_0_360(exit.yaw_deg);
        return Some(ArrivalSpawnPose {
            target_map: canonical_target.to_string(),
            location: exit.location,
            yaw_deg,
            rotation: exit.rotation,
            matched_actor_path: Some(station.path.clone()),
            matched_exit_path: Some(exit.path.clone()),
            resolved_tag,
            source,
        });
    }
    if station.location.iter().all(|c| c.is_finite()) {
        let yaw = station.yaw_deg();
        if yaw.is_finite() {
            let yaw_deg = normalize_yaw_deg_0_360(yaw);
            return Some(ArrivalSpawnPose {
                target_map: canonical_target.to_string(),
                location: station.location,
                yaw_deg,
                rotation: station.rotation,
                matched_actor_path: Some(station.path.clone()),
                matched_exit_path: None,
                resolved_tag,
                source,
            });
        }
    }
    None
}

fn pose_from_exit(
    canonical_target: &str,
    station: &PlacedTravelStation,
    exit: &StationExitPoint,
    source: ArrivalSpawnSource,
    resolved_tag: Option<String>,
) -> ArrivalSpawnPose {
    let yaw_deg = normalize_yaw_deg_0_360(exit.yaw_deg);
    ArrivalSpawnPose {
        target_map: canonical_target.to_string(),
        location: exit.location,
        yaw_deg,
        rotation: exit.rotation,
        matched_actor_path: Some(station.path.clone()),
        matched_exit_path: Some(exit.path.clone()),
        resolved_tag,
        source,
    }
}

fn pose_from_player_start(
    canonical_target: &str,
    ps: &PlacedPlayerStart,
    resolved_tag: Option<String>,
) -> ArrivalSpawnPose {
    let yaw_deg = normalize_yaw_deg_0_360(ps.yaw_deg);
    ArrivalSpawnPose {
        target_map: canonical_target.to_string(),
        location: ps.location,
        yaw_deg,
        rotation: ps.rotation,
        matched_actor_path: Some(ps.path.clone()),
        matched_exit_path: None,
        resolved_tag,
        source: ArrivalSpawnSource::MatchedPlayerStart,
    }
}

fn resolve_arrival_pose_inner(
    state: &FastTravelStationsState,
    request: &ArrivalSpawnRequest,
) -> ArrivalSpawnPose {
    let canonical_target = canonicalize_portal_map_stem(&request.target_map);
    let clean_tag = request
        .arrival_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !has_unsafe_path_chars(s));
    let clean_source = request
        .source_map
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !has_unsafe_path_chars(s));

    let effective_kind = match request.travel_kind {
        ArrivalTravelKind::Auto => match clean_tag {
            Some(tag) => infer_arrival_travel_kind(tag, clean_source.is_some()),
            None if clean_source.is_some() => ArrivalTravelKind::LevelPortal,
            None => ArrivalTravelKind::Auto,
        },
        other => other,
    };

    let candidate_tokens =
        expand_arrival_candidate_tokens(&canonical_target, clean_tag, clean_source);
    let resolved_tag = clean_tag
        .map(str::to_string)
        .or_else(|| candidate_tokens.first().cloned());

    // Helper: search a station slice for matching exit tags or station identifiers (exact pass
    // first, then substring pass so exact route/station names always win).
    let search_stations = |list: &[PlacedTravelStation],
                           only_fast_travel: bool,
                           match_source: ArrivalSpawnSource|
     -> Option<ArrivalSpawnPose> {
        for allow_sub in [false, true] {
            for tok in &candidate_tokens {
                // 1. Check explicit exit-point tags on matching stations.
                for st in list {
                    if only_fast_travel && !st.kind.is_fast_travel() {
                        continue;
                    }
                    if let Some(exit) = st
                        .exit_points
                        .iter()
                        .find(|e| is_finite_exit_point(e) && exit_matches_normalized_token(e, tok, allow_sub))
                    {
                        return Some(pose_from_exit(
                            &canonical_target,
                            st,
                            exit,
                            ArrivalSpawnSource::MatchedExitTag,
                            resolved_tag.clone(),
                        ));
                    }
                }
                // 2. Check station path / TravelDefinition / TeleportDest / Tag.
                for st in list {
                    if only_fast_travel && !st.kind.is_fast_travel() {
                        continue;
                    }
                    if station_matches_token_exact_or_sub(state, st, tok, allow_sub)
                        && let Some(pose) =
                            pose_from_station(&canonical_target, st, match_source, resolved_tag.clone())
                    {
                        return Some(pose);
                    }
                }
            }
        }
        None
    };

    let search_player_starts = || -> Option<ArrivalSpawnPose> {
        for allow_sub in [false, true] {
            for tok in &candidate_tokens {
                if let Some(ps) = state
                    .player_starts
                    .iter()
                    .find(|p| p.is_finite() && player_start_matches_token(p, tok, allow_sub))
                {
                    return Some(pose_from_player_start(
                        &canonical_target,
                        ps,
                        resolved_tag.clone(),
                    ));
                }
            }
        }
        None
    };

    if !candidate_tokens.is_empty() {
        match effective_kind {
            ArrivalTravelKind::LevelPortal => {
                // 1. Prefer cooked `LevelTravelStation` arrival gateways first.
                if let Some(pose) = search_stations(
                    &state.level_travel_arrivals,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
                // 2. Next check tagged cooked `PlayerStart`s (e.g. `PlayerStartTag = SouthernShelfFromGlacial`).
                if let Some(pose) = search_player_starts() {
                    return pose;
                }
                // 3. Next check placed `stations` (in case a level travel entry or tagged exit
                //    was passed in `from_stations`).
                if let Some(pose) = search_stations(
                    &state.stations,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
                // 4. For Windshear Waste -> Southern Shelf specifically, allow `LevelTravelStation_0`
                //    dock fallback if `WaterfrontToGlacial` tag wasn't set on the actor.
                let is_shelf_from_glacial = is_southern_shelf_map_name(&canonical_target)
                    && candidate_tokens.iter().any(|t| {
                        let n = normalize_arrival_tag(t);
                        n == "southernshelffromglacial" || n == "waterfronttoglacial"
                    });
                if is_shelf_from_glacial
                    && let Some(m) = state.southern_shelf_preferred_arrival_match()
                {
                    let yaw_deg = normalize_yaw_deg_0_360(m.yaw_deg);
                    return ArrivalSpawnPose {
                        target_map: canonical_target,
                        location: m.location,
                        yaw_deg,
                        rotation: rotator_from_yaw_deg(yaw_deg),
                        matched_actor_path: Some(m.station_path),
                        matched_exit_path: m.exit_point_path,
                        resolved_tag,
                        source: ArrivalSpawnSource::MatchedLevelTravelStation,
                    };
                }
            }
            ArrivalTravelKind::FastTravelStation => {
                // On `Glacial_P`, Fast Travel warps must land at Claptrap's Place (`GlacialIgloo` /
                // `FastTravelStation_0`), NOT the send-only intro cliff (`Glacial` / `FastTravelStation_2`).
                if canonical_target.eq_ignore_ascii_case("Glacial_P")
                    && let Some(igloo) = state.stations.iter().find(|st| {
                        st.kind.is_fast_travel() && station_mentions_token(st, "GlacialIgloo")
                    })
                    && let Some(pose) = pose_from_station(
                        &canonical_target,
                        igloo,
                        ArrivalSpawnSource::MatchedFastTravelStation,
                        resolved_tag.clone(),
                    )
                {
                    return pose;
                }
                // 1. Prefer interactive `TravelStationKind::FastTravel` stations first so Fast
                //    Travel warps never land at a zone-border `LevelTravelStation` dock!
                if let Some(pose) = search_stations(
                    &state.stations,
                    true,
                    ArrivalSpawnSource::MatchedFastTravelStation,
                ) {
                    return pose;
                }
                // 2. Next check tagged `PlayerStart`s.
                if let Some(pose) = search_player_starts() {
                    return pose;
                }
                // 3. Next check remaining stations / level-travel arrivals.
                if let Some(pose) = search_stations(
                    &state.stations,
                    false,
                    ArrivalSpawnSource::MatchedFastTravelStation,
                ) {
                    return pose;
                }
                if let Some(pose) = search_stations(
                    &state.level_travel_arrivals,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
            }
            ArrivalTravelKind::Auto => {
                if let Some(pose) = search_stations(
                    &state.level_travel_arrivals,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
                if let Some(pose) = search_stations(
                    &state.stations,
                    true,
                    ArrivalSpawnSource::MatchedFastTravelStation,
                ) {
                    return pose;
                }
                if let Some(pose) = search_player_starts() {
                    return pose;
                }
                if let Some(pose) = search_stations(
                    &state.stations,
                    false,
                    ArrivalSpawnSource::ResurrectCheckpointFallback,
                ) {
                    return pose;
                }
            }
        }
    }

    // Untagged fallback chain (never drops back to origin if a cooked spawn exists on this map).
    if clean_tag.is_none()
        && effective_kind != ArrivalTravelKind::FastTravelStation
        && is_southern_shelf_map_name(&canonical_target)
        && let Some(m) = state.southern_shelf_preferred_arrival_match()
    {
        let yaw_deg = normalize_yaw_deg_0_360(m.yaw_deg);
        return ArrivalSpawnPose {
            target_map: canonical_target,
            location: m.location,
            yaw_deg,
            rotation: rotator_from_yaw_deg(yaw_deg),
            matched_actor_path: Some(m.station_path),
            matched_exit_path: m.exit_point_path,
            resolved_tag,
            source: ArrivalSpawnSource::MatchedLevelTravelStation,
        };
    }

    if let Some(primary) = state.primary_fast_travel()
        && let Some(pose) = pose_from_station(
            &canonical_target,
            primary,
            ArrivalSpawnSource::PrimaryFastTravelFallback,
            resolved_tag.clone(),
        )
    {
        return pose;
    }

    for station in &state.stations {
        if !station.can_resurrect {
            continue;
        }
        if let Some(pose) = pose_from_station(
            &canonical_target,
            station,
            ArrivalSpawnSource::ResurrectCheckpointFallback,
            resolved_tag.clone(),
        ) {
            return pose;
        }
    }

    if let Some(ps) = state.player_starts.iter().find(|p| p.is_finite()) {
        return pose_from_player_start(&canonical_target, ps, resolved_tag);
    }

    let (fallback_loc, fallback_yaw) = sanitize_fallback_spawn(&canonical_target, request.fallback_spawn);
    ArrivalSpawnPose {
        target_map: canonical_target,
        location: fallback_loc,
        yaw_deg: fallback_yaw,
        rotation: rotator_from_yaw_deg(fallback_yaw),
        matched_actor_path: None,
        matched_exit_path: None,
        resolved_tag,
        source: ArrivalSpawnSource::CallerFallback,
    }
}

fn is_finite_exit_point(exit: &StationExitPoint) -> bool {
    exit.location.iter().all(|c| c.is_finite()) && exit.yaw_deg.is_finite()
}

fn token_leaf_matches(haystack: &str, needle: &str) -> bool {
    let h = haystack.trim();
    let n = needle.trim();
    if h.is_empty() || n.is_empty() {
        return false;
    }
    if h.eq_ignore_ascii_case(n) {
        return true;
    }
    let h_leaf = h.rsplit('.').next().unwrap_or(h);
    let n_leaf = n.rsplit('.').next().unwrap_or(n);
    h_leaf.eq_ignore_ascii_case(n_leaf)
}

fn station_matches_identifier(station: &PlacedTravelStation, target_id: &str) -> bool {
    let norm_target = strip_ascii_suffix_ignore_case(target_id.trim(), "_P")
        .unwrap_or(target_id.trim());
    if token_leaf_matches(&station.path, target_id)
        || token_leaf_matches(&station.path, norm_target)
    {
        return true;
    }
    if let Some(def) = station.travel_definition.as_deref() {
        if token_leaf_matches(def, target_id) || token_leaf_matches(def, norm_target) {
            return true;
        }
    }
    if let Some(dest) = station.teleport_dest_path.as_deref() {
        if token_leaf_matches(dest, target_id) || token_leaf_matches(dest, norm_target) {
            return true;
        }
    }
    false
}

fn exit_matches_tag(exit: &StationExitPoint, tag: &str) -> bool {
    token_leaf_matches(&exit.path, tag)
}

fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn is_southern_shelf_map_name(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "southernshelf_p" | "southernshelf" | "southern_shelf" | "southern_shelf_p"
    )
}

fn is_southern_shelf_level_name(level_name: &str) -> bool {
    let trimmed = level_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    lower == "southernshelf_p"
        || lower == "southernshelf"
        || lower == "southern_shelf"
        || lower == "southern_shelf_p"
        || lower.starts_with("southernshelf_")
        || lower.starts_with("southern_shelf_")
}

fn is_glacial_map_name(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "glacial_p" | "glacial" | "windshear_waste" | "windshearwaste"
    )
}

fn is_glacial_level_name(level_name: &str) -> bool {
    let trimmed = level_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    is_glacial_map_name(&lower) || lower.starts_with("glacial_")
}

fn station_mentions_token(station: &PlacedTravelStation, token: &str) -> bool {
    contains_ascii_ignore_case(&station.path, token)
        || station
            .travel_definition
            .as_deref()
            .is_some_and(|def| contains_ascii_ignore_case(def, token))
        || station
            .teleport_dest_path
            .as_deref()
            .is_some_and(|dest| contains_ascii_ignore_case(dest, token))
}

fn station_primary_arrival_match(
    station: &PlacedTravelStation,
    exit_match_kind: ArrivalSpawnMatchKind,
) -> Option<ArrivalSpawnMatch> {
    if let Some(exit) = station.exit_points.iter().find(|e| is_finite_exit_point(e)) {
        return Some(ArrivalSpawnMatch {
            station_path: station.path.clone(),
            exit_point_path: Some(exit.path.clone()),
            location: exit.location,
            yaw_deg: exit.yaw_deg,
            matched_by: exit_match_kind,
        });
    }
    if station.location.iter().all(|c| c.is_finite()) {
        let yaw = station.yaw_deg();
        if yaw.is_finite() {
            return Some(ArrivalSpawnMatch {
                station_path: station.path.clone(),
                exit_point_path: None,
                location: station.location,
                yaw_deg: yaw,
                matched_by: ArrivalSpawnMatchKind::StationPedestalFallback,
            });
        }
    }
    None
}

/// Deterministic sorting modes for [`FastTravelNetworkState`] destination listings (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FastTravelDestinationSort {
    /// Campaign progression order (`Glacial_P -> SouthernShelf_P -> Ice_P -> Sanctuary_P -> ...`),
    /// tie-breaking alphabetically by display name and station ID.
    #[default]
    StoryOrder,
    /// Sanctuary first, then alphabetical by display name (matches
    /// [`discover_installed_travel_destinations_sorted`]).
    SanctuaryFirst,
    /// Case-insensitive alphabetical by display name, then station ID and map package name.
    Alphabetical,
    /// Discovered & travelable destinations first (ordered by story rank), then locked entries.
    DiscoveredFirst,
}

/// Errors returned by [`FastTravelNetworkState::select_destination`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastTravelSelectionError {
    UnsafeOrEmptyInput(String),
    UnknownDestination(String),
    UndiscoveredDestination {
        station_id: String,
        map_package_name: String,
    },
    AlreadyAtDestination {
        station_id: String,
        map_package_name: String,
    },
    NotInstalled {
        map_package_name: String,
    },
    SendOnlyStation {
        station_id: String,
    },
}

impl fmt::Display for FastTravelSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeOrEmptyInput(msg) => write!(f, "invalid fast travel input: {msg}"),
            Self::UnknownDestination(id) => write!(f, "unknown fast travel destination '{id}'"),
            Self::UndiscoveredDestination {
                station_id,
                map_package_name,
            } => write!(
                f,
                "fast travel destination '{station_id}' ({map_package_name}) has not been discovered yet"
            ),
            Self::AlreadyAtDestination {
                station_id,
                map_package_name,
            } => write!(
                f,
                "player is already at fast travel destination '{station_id}' ({map_package_name})"
            ),
            Self::NotInstalled { map_package_name } => {
                write!(f, "map package '{map_package_name}.upk' is not installed")
            }
            Self::SendOnlyStation { station_id } => {
                write!(f, "station '{station_id}' is send-only and cannot be selected as a destination")
            }
        }
    }
}

impl std::error::Error for FastTravelSelectionError {}

/// One station entry inside [`FastTravelNetworkState`] combining vertical-slice defaults,
/// runtime-discovered cooked `FastTravelStationDefinition` metadata, installation status, and
/// player discovery state (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelNetworkNode {
    pub station_id: String,
    pub display_name: String,
    pub map_package_name: String,
    pub upk_path: Option<PathBuf>,
    pub story_order_rank: u16,
    pub recommended_level: u8,
    pub is_safe_hub: bool,
    pub installed: bool,
    pub discovered: bool,
    pub initially_active: bool,
    pub send_only: bool,
    pub is_current_map: bool,
}

impl FastTravelNetworkNode {
    /// Returns `true` when this node is currently selectable as a Fast Travel warp destination.
    pub const fn can_travel_to(&self, discovery_gating: bool, allow_same_map: bool) -> bool {
        self.can_travel_to_with_policy(discovery_gating, false, allow_same_map)
    }

    /// Returns `true` when this node is selectable under `strict_discovery` policy: in real BL2
    /// (`02_real_fast_travel_menu.png` + `Startup.upk`), `bInitiallyActive` only enables a station
    /// as a respawn checkpoint on entering its map and does NOT bypass Fast Travel discovery.
    pub const fn can_travel_to_with_policy(
        &self,
        discovery_gating: bool,
        strict_discovery: bool,
        allow_same_map: bool,
    ) -> bool {
        if self.send_only {
            return false;
        }
        if !allow_same_map && self.is_current_map {
            return false;
        }
        let effective_discovered = if strict_discovery {
            self.discovered || self.is_current_map
        } else {
            self.discovered || self.initially_active || self.is_current_map
        };
        if discovery_gating && !effective_discovered {
            return false;
        }
        true
    }
}

/// Stateful Fast Travel network & discovery controller supporting seamless bidirectional travel
/// across the vertical-slice spine (`Glacial_P` / Windshear Waste <-> `SouthernShelf_P` / Liar's
/// Berg <-> `Sanctuary_P` / Sanctuary) plus any cooked `FastTravelStationDefinition` stations
/// discovered at runtime (`UNVERIFIED` host stand-in; lane W1-SANCTUARY-SLICE-FT, AI-assisted
/// (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelNetworkState {
    nodes: DetMap<String, FastTravelNetworkNode>,
    discovered_maps: DetSet<String>,
    discovered_stations: DetSet<String>,
    current_map: String,
    discovery_gating_enabled: bool,
    /// When true (matching real BL2 `02_real_fast_travel_menu.png` + `Startup.upk`),
    /// `bInitiallyActive` is treated strictly as a respawn-checkpoint flag and never auto-unlocks
    /// an unvisited map for Fast Travel.
    strict_discovery_gating: bool,
    allow_same_map_warp: bool,
    sort_mode: FastTravelDestinationSort,
    revision: u64,
}

impl Default for FastTravelNetworkState {
    fn default() -> Self {
        Self::new_vertical_slice()
    }
}

impl FastTravelNetworkState {
    /// Creates a network state pre-seeded with the playable vertical-slice spine
    /// (`Glacial_P` / Windshear Waste, `SouthernShelf_P` / Liar's Berg, `Sanctuary_P` / Sanctuary).
    /// Discovery gating starts enabled with no maps discovered until [`Self::set_current_map`],
    /// [`Self::discover_map`], [`Self::discover_station`], or [`Self::unlock_vertical_slice_network`]
    /// is called.
    pub fn new_vertical_slice() -> Self {
        let mut state = Self {
            nodes: DetMap::new(),
            discovered_maps: DetSet::new(),
            discovered_stations: DetSet::new(),
            current_map: String::new(),
            discovery_gating_enabled: true,
            strict_discovery_gating: false,
            allow_same_map_warp: true,
            sort_mode: FastTravelDestinationSort::StoryOrder,
            revision: 1,
        };
        for &(station_id, display_name, map_stem) in VERTICAL_SLICE_TRAVEL_NODES {
            state.upsert_node(
                station_id,
                display_name,
                map_stem,
                None,
                false,
                false,
                false,
            );
        }
        state
    }

    /// Creates a network state pre-seeded with the full four-map opening campaign spine
    /// (`Glacial_P` / Windshear Waste, `SouthernShelf_P` / Liar's Berg, `Ice_P` / Three Horns -
    /// Divide, and `Sanctuary_P` / Sanctuary; `UNVERIFIED` host stand-in; lane WD-9).
    pub fn new_early_campaign() -> Self {
        let mut state = Self::new_vertical_slice();
        for &(station_id, display_name, map_stem) in EARLY_CAMPAIGN_TRAVEL_NODES {
            state.upsert_node(
                station_id,
                display_name,
                map_stem,
                None,
                false,
                false,
                false,
            );
        }
        state
    }

    /// Creates a four-map opening campaign network with real-BL2 strict discovery gating enabled
    /// (`02_real_fast_travel_menu.png`: cooked `bInitiallyActive` definitions stay locked for Fast
    /// Travel until explicitly discovered by proximity, save sync, or visiting their map).
    pub fn new_strict_early_campaign() -> Self {
        let mut state = Self::new_early_campaign();
        state.strict_discovery_gating = true;
        state
    }

    /// Creates a network state seeded with the vertical-slice spine, ingests cooked
    /// `FastTravelStationDefinition` exports and installed `*_P.upk` maps from `cooked_dir`
    /// (filtering non-playable menu maps) with real-BL2 strict discovery gating enabled, and marks
    /// `current_map` active & discovered.
    pub fn from_cooked_dir(cooked_dir: &Path, current_map: &str) -> Self {
        let mut state = Self::new_strict_early_campaign();
        let upk_index = scan_cooked_upk_index(cooked_dir);

        // Update installation status of pre-seeded vertical-slice nodes against `cooked_dir`.
        for node in state.nodes.values_mut() {
            if let Some((disk_stem, disk_path)) =
                lookup_upk_in_index(&node.map_package_name, &upk_index)
            {
                node.map_package_name = disk_stem;
                node.upk_path = Some(disk_path);
                node.installed = true;
            }
        }

        // Ingest raw cooked `FastTravelStationDefinition` exports from Startup / FastTravel packages.
        for def_pkg_key in ["startup", "gd_fasttravelstations_sf"] {
            if let Some((_, pkg_path)) = upk_index.get(def_pkg_key)
                && let Ok(pkg) = Package::load(pkg_path)
            {
                let defs = extract_travel_definitions_from_package(&pkg);
                state.ingest_cooked_definitions(&defs, Some(cooked_dir));
            }
        }

        // Ingest any remaining playable installed `*_P.upk` destinations.
        let installed = discover_installed_travel_destinations(cooked_dir, current_map);
        state.ingest_installed_destinations(&installed);

        if !current_map.trim().is_empty() {
            state.set_current_map(current_map);
        }
        state
    }

    fn node_key(map_package_name: &str, station_id: &str) -> String {
        format!(
            "{}::{}",
            map_package_name.to_ascii_lowercase(),
            station_id.to_ascii_lowercase()
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_node(
        &mut self,
        station_id: &str,
        display_name: &str,
        map_package_name: &str,
        upk_path: Option<PathBuf>,
        installed: bool,
        initially_active: bool,
        send_only: bool,
    ) -> bool {
        let sid = station_id.trim();
        let map_stem = normalize_map_stem_casing(map_package_name.trim());
        if sid.is_empty()
            || map_stem.is_empty()
            || !is_safe_package_stem(&map_stem)
            || has_unsafe_path_chars(sid)
            || is_non_playable_menu_map(&map_stem)
            || is_non_playable_menu_map(sid)
        {
            return false;
        }

        let profile = map_zone_profile_for(&map_stem);
        let clean_display = if !display_name.trim().is_empty() {
            display_name.trim().to_string()
        } else {
            profile.display_name.clone()
        };

        // If an entry for the exact same `(map, station)` exists, update it in place; if a generic
        // base-stem placeholder exists for the same map and a cooked station arrives, upgrade it.
        let key = Self::node_key(&map_stem, sid);
        let map_lower = map_stem.to_ascii_lowercase();
        let sid_lower = sid.to_ascii_lowercase();
        let is_current = !self.current_map.is_empty()
            && self.current_map.eq_ignore_ascii_case(&map_stem);
        let auto_unlock_initial = initially_active && !self.strict_discovery_gating;
        if auto_unlock_initial {
            self.discovered_maps.insert(map_lower.clone());
            self.discovered_stations.insert(sid_lower.clone());
            for sibling in self.nodes.values_mut() {
                if sibling.map_package_name.to_ascii_lowercase() == map_lower {
                    sibling.discovered = true;
                }
            }
        }
        let discovered = self.discovered_maps.contains(&map_lower)
            || self.discovered_stations.contains(&sid_lower)
            || auto_unlock_initial
            || is_current;

        if let Some(existing) = self.nodes.get_mut(&key) {
            if !clean_display.is_empty() {
                existing.display_name = clean_display;
            }
            if upk_path.is_some() {
                existing.upk_path = upk_path;
            }
            existing.installed |= installed;
            existing.initially_active |= initially_active;
            existing.send_only = send_only;
            existing.discovered |= discovered;
            existing.is_current_map = is_current;
        } else {
            self.nodes.insert(
                key,
                FastTravelNetworkNode {
                    station_id: sid.to_string(),
                    display_name: clean_display,
                    map_package_name: map_stem.clone(),
                    upk_path,
                    story_order_rank: map_story_order_rank(&map_stem),
                    recommended_level: profile.recommended_level,
                    is_safe_hub: profile.is_safe_hub,
                    installed,
                    discovered,
                    initially_active,
                    send_only,
                    is_current_map: is_current,
                },
            );
        }
        self.bump_revision();
        true
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Monotonic revision bumped on any network/discovery mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Current canonical map package stem (empty if unset).
    pub fn current_map(&self) -> &str {
        &self.current_map
    }

    /// Whether discovery gating is enforced when selecting destinations (default `true`).
    pub const fn discovery_gating_enabled(&self) -> bool {
        self.discovery_gating_enabled
    }

    /// Enables or disables discovery gating for destination selection (`UNVERIFIED`).
    pub fn set_discovery_gating(&mut self, enabled: bool) {
        if self.discovery_gating_enabled != enabled {
            self.discovery_gating_enabled = enabled;
            self.bump_revision();
        }
    }

    /// Whether real-BL2 strict discovery gating is active (`bInitiallyActive` does NOT bypass
    /// Fast Travel discovery; `02_real_fast_travel_menu.png`).
    pub const fn strict_discovery_gating(&self) -> bool {
        self.strict_discovery_gating
    }

    /// Enables or disables real-BL2 strict discovery gating (`bInitiallyActive` treated strictly as
    /// a respawn-checkpoint flag rather than auto-unlocking Fast Travel).
    pub fn set_strict_discovery_gating(&mut self, strict: bool) {
        if self.strict_discovery_gating != strict {
            self.strict_discovery_gating = strict;
            self.bump_revision();
        }
    }

    /// Enables or disables same-map Fast Travel warps (default `true`).
    pub fn set_allow_same_map_warp(&mut self, allow: bool) {
        if self.allow_same_map_warp != allow {
            self.allow_same_map_warp = allow;
            self.bump_revision();
        }
    }

    /// Configures the default destination sort mode returned by [`Self::all_destinations`].
    pub fn set_sort_mode(&mut self, mode: FastTravelDestinationSort) {
        if self.sort_mode != mode {
            self.sort_mode = mode;
            self.bump_revision();
        }
    }

    /// Ingests runtime-extracted cooked [`ExtractedTravelDef`] definitions (`Startup.upk`,
    /// `GD_FastTravelStations_SF.upk`, or synthetic packages), resolving `.upk` availability when
    /// `cooked_dir` is provided and auto-discovering any `bInitiallyActive` stations.
    pub fn ingest_cooked_definitions(
        &mut self,
        defs: &[ExtractedTravelDef],
        cooked_dir: Option<&Path>,
    ) -> usize {
        let upk_index = cooked_dir.map(scan_cooked_upk_index);
        let mut added = 0usize;
        for def in defs {
            if is_non_playable_menu_map(&def.level_name) || is_non_playable_menu_map(&def.station_id)
            {
                continue;
            }
            let (map_stem, upk_path, installed) = match upk_index.as_ref() {
                Some(idx) => match lookup_upk_in_index(&def.level_name, idx) {
                    Some((disk_stem, disk_path)) => (disk_stem, Some(disk_path), true),
                    None => (normalize_map_stem_casing(&def.level_name), None, false),
                },
                None => (normalize_map_stem_casing(&def.level_name), None, true),
            };
            if self.upsert_node(
                &def.station_id,
                &def.display_name,
                &map_stem,
                upk_path,
                installed,
                def.initially_active,
                def.send_only,
            ) {
                added += 1;
            }
        }
        added
    }

    /// Ingests [`InstalledTravelDestination`]s discovered on disk, avoiding duplicate generic
    /// entries when a map already has a registered station node.
    pub fn ingest_installed_destinations(
        &mut self,
        destinations: &[InstalledTravelDestination],
    ) -> usize {
        let mut added = 0usize;
        for dest in destinations {
            if is_non_playable_menu_map(&dest.map_package_name)
                || is_non_playable_menu_map(&dest.station_id)
            {
                continue;
            }
            let map_lower = dest.map_package_name.to_ascii_lowercase();
            let already_has_map = self
                .nodes
                .values()
                .any(|n| n.map_package_name.to_ascii_lowercase() == map_lower);
            if already_has_map {
                // Update `upk_path` & `installed` on existing nodes for this map.
                for node in self.nodes.values_mut() {
                    if node.map_package_name.to_ascii_lowercase() == map_lower {
                        if node.upk_path.is_none() && dest.upk_path.is_some() {
                            node.upk_path = dest.upk_path.clone();
                        }
                        node.installed |= dest.installed;
                    }
                }
                continue;
            }
            if self.upsert_node(
                &dest.station_id,
                &dest.display_name,
                &dest.map_package_name,
                dest.upk_path.clone(),
                dest.installed,
                false,
                false,
            ) {
                added += 1;
            }
        }
        added
    }

    fn resolve_canonical_map(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return None;
        }
        // Check display names & registered node aliases first.
        if let Some(node) = self.nodes.values().find(|n| {
            n.station_id.eq_ignore_ascii_case(trimmed)
                || n.map_package_name.eq_ignore_ascii_case(trimmed)
                || n.display_name.eq_ignore_ascii_case(trimmed)
        }) {
            return Some(node.map_package_name.clone());
        }
        if let Some(spec) = lookup_known_zone_spec(trimmed) {
            return Some(spec.map_stem.to_string());
        }
        let tok = extract_safe_leaf_token(trimmed)?;
        if let Some(known) = lookup_known_station_map(tok) {
            return Some(known.to_string());
        }
        if strip_ascii_suffix_ignore_case(tok, "_P").is_some() {
            Some(normalize_map_stem_casing(tok))
        } else {
            Some(format!("{tok}_P"))
        }
    }

    /// Sets the currently loaded map and automatically marks it discovered (`UNVERIFIED`).
    pub fn set_current_map(&mut self, map_name: &str) -> bool {
        let Some(canonical) = self.resolve_canonical_map(map_name) else {
            return false;
        };
        if is_non_playable_menu_map(&canonical) {
            return false;
        }
        self.current_map = canonical.clone();
        self.discovered_maps.insert(canonical.to_ascii_lowercase());
        for node in self.nodes.values_mut() {
            let is_cur = node.map_package_name.eq_ignore_ascii_case(&canonical);
            node.is_current_map = is_cur;
            if is_cur {
                node.discovered = true;
                self.discovered_stations
                    .insert(node.station_id.to_ascii_lowercase());
            }
        }
        self.bump_revision();
        true
    }

    /// Marks a map (by canonical stem, station alias, or display name) as discovered.
    pub fn discover_map(&mut self, map_name: &str) -> bool {
        let Some(canonical) = self.resolve_canonical_map(map_name) else {
            return false;
        };
        if is_non_playable_menu_map(&canonical) {
            return false;
        }
        let map_lower = canonical.to_ascii_lowercase();
        let inserted = self.discovered_maps.insert(map_lower.clone());
        let mut touched = inserted;
        for node in self.nodes.values_mut() {
            if node.map_package_name.to_ascii_lowercase() == map_lower {
                if !node.discovered {
                    node.discovered = true;
                    touched = true;
                }
                self.discovered_stations
                    .insert(node.station_id.to_ascii_lowercase());
            }
        }
        if touched {
            self.bump_revision();
        }
        true
    }

    /// Marks a specific station identifier (or map alias) as discovered.
    pub fn discover_station(&mut self, station_id_or_map: &str) -> bool {
        let trimmed = station_id_or_map.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        let mut matched_any = false;
        for node in self.nodes.values_mut() {
            if node.station_id.eq_ignore_ascii_case(trimmed)
                || node.display_name.eq_ignore_ascii_case(trimmed)
                || node.map_package_name.eq_ignore_ascii_case(trimmed)
            {
                node.discovered = true;
                self.discovered_stations
                    .insert(node.station_id.to_ascii_lowercase());
                self.discovered_maps
                    .insert(node.map_package_name.to_ascii_lowercase());
                matched_any = true;
            }
        }
        if matched_any {
            self.bump_revision();
            return true;
        }
        self.discover_map(trimmed)
    }

    /// Discovers every interactive `FastTravelStation` present in a loaded map's
    /// [`FastTravelStationsState`], returning how many stations matched (`UNVERIFIED`).
    pub fn discover_from_placed_stations(&mut self, placed: &FastTravelStationsState) -> usize {
        let mut count = 0usize;
        for station in placed.stations() {
            if !station.kind.is_fast_travel() || placed.is_station_hidden(station) {
                continue;
            }
            if let Some(def) = station.travel_definition.as_deref()
                && let Some(leaf) = def.rsplit('.').next()
                && self.discover_station(leaf)
            {
                count += 1;
                continue;
            }
            if !station.level.trim().is_empty() && self.discover_map(&station.level) {
                count += 1;
            }
        }
        count
    }

    /// Proximity auto-discovery helper: checks `placed` for interactive `FastTravelStation`
    /// actors within `radius_uu` of `player_pos`, marks newly approached stations discovered once
    /// (idempotent), unlocks them as travelable destinations in this network, and returns newly
    /// discovered station display names for HUD notifications + save persistence (`UNVERIFIED`;
    /// lane WD-9).
    pub fn discover_nearby_stations(
        &mut self,
        placed: &mut FastTravelStationsState,
        player_pos: [f32; 3],
        radius_uu: f32,
    ) -> Vec<String> {
        placed.discover_nearby_stations_into_network(player_pos, radius_uu, self)
    }

    /// Hydrates discovered stations/maps from persisted save identifiers (e.g.
    /// `PlayerSaveGame::visited_teleporters` or `CampaignSaveState::unlocked_fast_travel`,
    /// accepting `"Station_Sanctuary"` prefix as well as raw station IDs or map stems;
    /// `UNVERIFIED`; lane WD-9).
    pub fn sync_from_station_ids<I, S>(&mut self, station_ids: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for raw in station_ids {
            let trimmed = raw.as_ref().trim();
            if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
                continue;
            }
            let stripped = strip_station_tag_prefix(trimmed);
            if !self.discover_station(stripped) {
                let _ = self.discover_map(stripped);
            }
        }
    }

    /// Exports all discovered station identifiers in deterministic sorted order for save
    /// persistence (`UNVERIFIED`; lane WD-9).
    pub fn export_discovered_station_ids(&self) -> Vec<String> {
        let mut out: DetSet<String> = DetSet::new();
        for node in self.nodes.values() {
            let unlocked = if self.strict_discovery_gating {
                node.discovered || node.is_current_map
            } else {
                node.discovered || node.initially_active || node.is_current_map
            };
            if unlocked {
                out.insert(node.station_id.clone());
            }
        }
        out.into_iter().collect()
    }

    /// Encodes all discovered station identifiers into a deterministic line-oriented text list
    /// (`ow_ft_discovered_v1`) for lightweight save persistence (zero third-party crates).
    pub fn encode_discovered_stations_text(&self) -> String {
        let mut out = String::from("ow_ft_discovered_v1\n");
        for id in self.export_discovered_station_ids() {
            out.push_str(&id);
            out.push('\n');
        }
        out
    }

    /// Decodes a line-oriented discovered-station list produced by
    /// [`Self::encode_discovered_stations_text`], skipping blank/unsafe lines and returning how
    /// many stations were hydrated cleanly.
    pub fn decode_discovered_stations_text(&mut self, text: &str) -> usize {
        if text.len() > MAX_CARRYOVER_TEXT_BYTES {
            return 0;
        }
        let mut count = 0usize;
        for (idx, line) in text.lines().take(MAX_CARRYOVER_LIST_ITEMS + 4).enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || (idx == 0 && trimmed == "ow_ft_discovered_v1")
                || has_unsafe_path_chars(trimmed)
            {
                continue;
            }
            let stripped = strip_station_tag_prefix(trimmed);
            if self.discover_station(stripped) || self.discover_map(stripped) {
                count += 1;
            }
        }
        count
    }

    /// Explicitly locks a destination station/map (clearing its discovered flag unless it is the
    /// current map), returning `true` if any node changed state.
    pub fn lock_destination(&mut self, station_id_or_map: &str) -> bool {
        let trimmed = station_id_or_map.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        let canonical = self.resolve_canonical_map(trimmed);
        let mut changed = false;
        for node in self.nodes.values_mut() {
            let matches = node.station_id.eq_ignore_ascii_case(trimmed)
                || node.display_name.eq_ignore_ascii_case(trimmed)
                || node.map_package_name.eq_ignore_ascii_case(trimmed)
                || canonical
                    .as_deref()
                    .is_some_and(|c| node.map_package_name.eq_ignore_ascii_case(c));
            if matches && !node.is_current_map {
                if node.discovered || node.initially_active {
                    node.discovered = false;
                    if self.strict_discovery_gating {
                        // In strict mode `initially_active` already doesn't bypass discovery.
                    } else {
                        node.initially_active = false;
                    }
                    changed = true;
                }
                self.discovered_stations
                    .remove(&node.station_id.to_ascii_lowercase());
                self.discovered_maps
                    .remove(&node.map_package_name.to_ascii_lowercase());
            }
        }
        if changed {
            self.bump_revision();
        }
        changed
    }

    fn unlock_discovered_station_entry(
        &mut self,
        canonical_id: &str,
        display_name: &str,
        map_hint: &str,
    ) {
        let map_stem = self
            .resolve_canonical_map(canonical_id)
            .or_else(|| self.resolve_canonical_map(map_hint))
            .unwrap_or_else(|| canonicalize_portal_map_stem(map_hint));
        let already_present = self.nodes.values().any(|n| {
            n.station_id.eq_ignore_ascii_case(canonical_id)
                || n.map_package_name.eq_ignore_ascii_case(&map_stem)
        });
        if !already_present && is_safe_package_stem(&map_stem) {
            let _ = self.upsert_node(
                canonical_id,
                display_name,
                &map_stem,
                None,
                true,
                false,
                false,
            );
        }
        let _ = self.discover_station(canonical_id);
        let _ = self.discover_map(&map_stem);
    }

    /// Returns `true` when `station_id_or_map` has been discovered (respecting
    /// [`Self::strict_discovery_gating`] so `bInitiallyActive` does not bypass Fast Travel
    /// discovery in strict BL2 mode).
    pub fn is_discovered(&self, station_id_or_map: &str) -> bool {
        let trimmed = station_id_or_map.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        if let Some(node) = self.find_node(trimmed) {
            return if self.strict_discovery_gating {
                node.discovered || node.is_current_map
            } else {
                node.discovered || node.initially_active || node.is_current_map
            };
        }
        if let Some(canonical) = self.resolve_canonical_map(trimmed) {
            return self.discovered_maps.contains(&canonical.to_ascii_lowercase());
        }
        false
    }

    /// Unlocks all three playable vertical-slice hubs (`Glacial_P`, `SouthernShelf_P`,
    /// `Sanctuary_P`) for seamless bidirectional round-trip travel (`UNVERIFIED`).
    pub fn unlock_vertical_slice_network(&mut self) {
        for &(_, _, map_stem) in VERTICAL_SLICE_TRAVEL_NODES {
            self.discover_map(map_stem);
        }
    }

    /// Hydrates discovered maps from a [`CampaignTravelCarryover`] bundle.
    pub fn sync_from_carryover(&mut self, carryover: &CampaignTravelCarryover) {
        for zone in &carryover.discovered_zones {
            let _ = self.discover_map(zone);
        }
    }

    /// Exports all discovered canonical map stems into a [`CampaignTravelCarryover`] bundle.
    pub fn export_to_carryover(&self, carryover: &mut CampaignTravelCarryover) {
        for node in self.nodes.values() {
            let unlocked = if self.strict_discovery_gating {
                node.discovered || node.is_current_map
            } else {
                node.discovered || node.initially_active || node.is_current_map
            };
            if unlocked {
                carryover.mark_zone_discovered(node.map_package_name.clone());
            }
        }
    }

    fn find_node(&self, query: &str) -> Option<&FastTravelNetworkNode> {
        let q = query.trim();
        if q.is_empty() || has_unsafe_path_chars(q) {
            return None;
        }
        // 1. Exact station_id or display_name match.
        if let Some(node) = self
            .nodes
            .values()
            .find(|n| n.station_id.eq_ignore_ascii_case(q) || n.display_name.eq_ignore_ascii_case(q))
        {
            return Some(node);
        }
        // 2. Canonical map match (handles aliases like "Windshear Waste", "LiarsBerg", "Sanctuary").
        let canonical = self.resolve_canonical_map(q)?;
        self.nodes
            .values()
            .find(|n| !n.send_only && n.map_package_name.eq_ignore_ascii_case(&canonical))
            .or_else(|| {
                self.nodes
                    .values()
                    .find(|n| n.map_package_name.eq_ignore_ascii_case(&canonical))
            })
    }

    /// Returns all non-send-only destinations sorted deterministically according to `mode`.
    pub fn destinations_sorted(&self, mode: FastTravelDestinationSort) -> Vec<FastTravelNetworkNode> {
        let mut out: Vec<FastTravelNetworkNode> = self
            .nodes
            .values()
            .filter(|n| !n.send_only)
            .cloned()
            .collect();
        sort_network_nodes(
            &mut out,
            mode,
            self.discovery_gating_enabled,
            self.strict_discovery_gating,
            self.allow_same_map_warp,
        );
        out
    }

    /// Returns only destinations currently unlocked & travelable under active gating rules.
    pub fn unlocked_destinations_sorted(
        &self,
        mode: FastTravelDestinationSort,
    ) -> Vec<FastTravelNetworkNode> {
        let mut out: Vec<FastTravelNetworkNode> = self
            .nodes
            .values()
            .filter(|n| {
                n.can_travel_to_with_policy(
                    self.discovery_gating_enabled,
                    self.strict_discovery_gating,
                    self.allow_same_map_warp,
                )
            })
            .cloned()
            .collect();
        sort_network_nodes(
            &mut out,
            mode,
            self.discovery_gating_enabled,
            self.strict_discovery_gating,
            self.allow_same_map_warp,
        );
        out
    }

    /// Returns all non-send-only destinations using [`Self::sort_mode`].
    pub fn all_destinations(&self) -> Vec<FastTravelNetworkNode> {
        self.destinations_sorted(self.sort_mode)
    }

    /// Validates discovery gating, send-only rules, same-map policy, and installation status,
    /// returning a ready [`MapTransitionRequest`] for seamless bidirectional map travel
    /// (`UNVERIFIED` host stand-in).
    pub fn select_destination(
        &self,
        target_station_or_map: &str,
        cooked_dir: Option<&Path>,
    ) -> Result<MapTransitionRequest, FastTravelSelectionError> {
        let trimmed = target_station_or_map.trim();
        if trimmed.is_empty() {
            return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
                "destination is empty".to_string(),
            ));
        }
        if has_unsafe_path_chars(trimmed) {
            return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
                "destination contains forbidden traversal or path separator characters".to_string(),
            ));
        }

        let node = self
            .find_node(trimmed)
            .ok_or_else(|| FastTravelSelectionError::UnknownDestination(trimmed.to_string()))?;

        if node.send_only {
            return Err(FastTravelSelectionError::SendOnlyStation {
                station_id: node.station_id.clone(),
            });
        }

        let is_same_map = !self.current_map.is_empty()
            && self
                .current_map
                .eq_ignore_ascii_case(&node.map_package_name);
        if is_same_map && !self.allow_same_map_warp {
            return Err(FastTravelSelectionError::AlreadyAtDestination {
                station_id: node.station_id.clone(),
                map_package_name: node.map_package_name.clone(),
            });
        }

        let effectively_discovered = if self.strict_discovery_gating {
            node.discovered || is_same_map
        } else {
            node.discovered || node.initially_active || is_same_map
        };
        if self.discovery_gating_enabled && !effectively_discovered {
            return Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: node.station_id.clone(),
                map_package_name: node.map_package_name.clone(),
            });
        }

        let target_upk_path = if let Some(dir) = cooked_dir {
            if is_same_map {
                find_installed_upk_in_dir(dir, &node.map_package_name)
                    .map(|(_, p)| p)
                    .unwrap_or_else(|| dir.join(format!("{}.upk", node.map_package_name)))
            } else {
                let Some((_, disk_path)) = find_installed_upk_in_dir(dir, &node.map_package_name)
                    .filter(|(_, p)| p.is_file() && p.parent() == Some(dir))
                else {
                    return Err(FastTravelSelectionError::NotInstalled {
                        map_package_name: node.map_package_name.clone(),
                    });
                };
                disk_path
            }
        } else {
            node.upk_path
                .clone()
                .unwrap_or_else(|| PathBuf::from(format!("{}.upk", node.map_package_name)))
        };

        Ok(MapTransitionRequest {
            target_map_name: node.map_package_name.clone(),
            target_station_id: node.station_id.clone(),
            target_display_name: node.display_name.clone(),
            target_upk_path,
            is_same_map,
        })
    }
}

/// Discovery-gated companion to [`plan_fast_travel_transition`]: prevents traveling to any locked,
/// undiscovered, or send-only destination unless discovered inside `network`, while validating
/// path safety and on-disk `.upk` installation under `cooked_dir` (`UNVERIFIED` host guard).
pub fn plan_fast_travel_transition_checked(
    network: &FastTravelNetworkState,
    current_map: &str,
    location_id: &str,
    outpost_name: &str,
    cooked_dir: &Path,
) -> Result<MapTransitionRequest, FastTravelSelectionError> {
    if current_map.trim().is_empty()
        || (location_id.trim().is_empty() && outpost_name.trim().is_empty())
    {
        return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
            "current map or destination is empty".to_string(),
        ));
    }
    if has_unsafe_path_chars(current_map)
        || has_unsafe_path_chars(location_id)
        || has_unsafe_path_chars(outpost_name)
    {
        return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
            "fast travel path contains forbidden traversal or separator characters".to_string(),
        ));
    }

    let query = extract_safe_leaf_token(location_id)
        .or_else(|| extract_safe_leaf_token(outpost_name))
        .unwrap_or_else(|| {
            if !location_id.trim().is_empty() {
                location_id.trim()
            } else {
                outpost_name.trim()
            }
        });
    let mut req = network.select_destination(query, Some(cooked_dir))?;
    // Re-evaluate `is_same_map` against the explicit `current_map` argument in case `network`
    // hasn't called `set_current_map` yet.
    if let Some(cur_tok) = extract_safe_leaf_token(current_map)
        && let Some((cur_canon, _)) = resolve_tokens_to_map_package(cur_tok, None, Some(cooked_dir))
    {
        req.is_same_map = req.target_map_name.eq_ignore_ascii_case(&cur_canon);
    }
    Ok(req)
}

fn sort_network_nodes(
    nodes: &mut [FastTravelNetworkNode],
    mode: FastTravelDestinationSort,
    discovery_gating: bool,
    strict_discovery: bool,
    allow_same_map: bool,
) {
    let alpha_cmp = |a: &FastTravelNetworkNode, b: &FastTravelNetworkNode| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
            .then_with(|| {
                a.station_id
                    .to_ascii_lowercase()
                    .cmp(&b.station_id.to_ascii_lowercase())
            })
            .then_with(|| {
                a.map_package_name
                    .to_ascii_lowercase()
                    .cmp(&b.map_package_name.to_ascii_lowercase())
            })
    };

    match mode {
        FastTravelDestinationSort::StoryOrder => {
            nodes.sort_by(|a, b| {
                a.story_order_rank
                    .cmp(&b.story_order_rank)
                    .then_with(|| alpha_cmp(a, b))
            });
        }
        FastTravelDestinationSort::SanctuaryFirst => {
            nodes.sort_by(|a, b| {
                let a_sanc = a.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
                let b_sanc = b.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
                b_sanc.cmp(&a_sanc).then_with(|| alpha_cmp(a, b))
            });
        }
        FastTravelDestinationSort::Alphabetical => {
            nodes.sort_by(alpha_cmp);
        }
        FastTravelDestinationSort::DiscoveredFirst => {
            nodes.sort_by(|a, b| {
                let a_ok =
                    a.can_travel_to_with_policy(discovery_gating, strict_discovery, allow_same_map);
                let b_ok =
                    b.can_travel_to_with_policy(discovery_gating, strict_discovery, allow_same_map);
                b_ok.cmp(&a_ok)
                    .then_with(|| a.story_order_rank.cmp(&b.story_order_rank))
                    .then_with(|| alpha_cmp(a, b))
            });
        }
    }
}

/// High-level phase of a Fast Travel station activation and warp sequence (`UNVERIFIED` host
/// stand-in; lane W1-SANCTUARY-SLICE-FT).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelStationPhase {
    Dormant,
    Deploying,
    MenuOpen,
    Countdown,
    Warping,
    ReadyToLoad,
    Arriving,
}

#[derive(Debug, Clone, PartialEq)]
enum StationActivationInner {
    Dormant,
    Deploying {
        station_path: String,
        elapsed_s: f32,
        duration_s: f32,
    },
    MenuOpen {
        station_path: String,
    },
    Countdown {
        station_path: String,
        elapsed_s: f32,
        duration_s: f32,
        warp_duration_s: f32,
        request: MapTransitionRequest,
    },
    WarpActive {
        station_path: Option<String>,
    },
}

/// Stateful Fast Travel station activation & warp timing controller coordinating pedestal wing
/// deploy, interactive menu open, cancellable pre-warp countdown, Hyperion blue warp tunnel
/// ([`FastTravelWarpState::WarpTunnelIn`]), ready-to-load handoff, and post-arrival materialization
/// flash (`UNVERIFIED` host stand-in; lane W1-SANCTUARY-SLICE-FT, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq)]
pub struct FastTravelActivationState {
    inner: StationActivationInner,
    warp: FastTravelWarpState,
}

impl Default for FastTravelActivationState {
    fn default() -> Self {
        Self::new()
    }
}

fn sanitize_station_duration(duration_s: f32, fallback: f32) -> f32 {
    if duration_s.is_finite() && duration_s > 0.0 {
        duration_s.min(MAX_STATION_TIMING_SECS)
    } else {
        fallback
    }
}

impl FastTravelActivationState {
    /// Creates a dormant station activation state.
    pub fn new() -> Self {
        Self {
            inner: StationActivationInner::Dormant,
            warp: FastTravelWarpState::Idle,
        }
    }

    /// Current high-level station activation / warp phase.
    pub fn phase(&self) -> FastTravelStationPhase {
        match &self.inner {
            StationActivationInner::Dormant => FastTravelStationPhase::Dormant,
            StationActivationInner::Deploying { .. } => FastTravelStationPhase::Deploying,
            StationActivationInner::MenuOpen { .. } => FastTravelStationPhase::MenuOpen,
            StationActivationInner::Countdown { .. } => FastTravelStationPhase::Countdown,
            StationActivationInner::WarpActive { .. } => match self.warp {
                FastTravelWarpState::WarpTunnelIn { .. } => FastTravelStationPhase::Warping,
                FastTravelWarpState::ReadyToLoad { .. } => FastTravelStationPhase::ReadyToLoad,
                FastTravelWarpState::ArrivalFlash { .. } => FastTravelStationPhase::Arriving,
                FastTravelWarpState::Idle => FastTravelStationPhase::Dormant,
            },
        }
    }

    /// Station path currently deploying, open, counting down, or warping, if any.
    pub fn active_station_path(&self) -> Option<&str> {
        match &self.inner {
            StationActivationInner::Dormant => None,
            StationActivationInner::Deploying { station_path, .. }
            | StationActivationInner::MenuOpen { station_path }
            | StationActivationInner::Countdown { station_path, .. } => Some(station_path.as_str()),
            StationActivationInner::WarpActive { station_path } => station_path.as_deref(),
        }
    }

    /// Underlying [`FastTravelWarpState`] for overlay/renderer handoff.
    pub const fn warp_state(&self) -> &FastTravelWarpState {
        &self.warp
    }

    /// True while player input should be locked during tunnel warp or map reload handoff.
    pub fn is_input_locked(&self) -> bool {
        matches!(
            self.phase(),
            FastTravelStationPhase::Warping | FastTravelStationPhase::ReadyToLoad
        )
    }

    /// Begins deploying a Fast Travel station pedestal (`Dormant -> Deploying -> MenuOpen`).
    /// Ignored while a warp tunnel or reload is already locked in.
    pub fn begin_deploy(&mut self, station_path: impl Into<String>, duration_s: f32) -> bool {
        if self.is_input_locked() {
            return false;
        }
        let path = station_path.into();
        if path.trim().is_empty() {
            return false;
        }
        let safe_dur = sanitize_station_duration(duration_s, DEFAULT_STATION_DEPLOY_SECS);
        self.warp.cancel();
        self.inner = StationActivationInner::Deploying {
            station_path: path,
            elapsed_s: 0.0,
            duration_s: safe_dur,
        };
        true
    }

    /// Immediately opens the Fast Travel station menu (`MenuOpen`), bypassing deploy animation.
    pub fn open_menu(&mut self, station_path: impl Into<String>) -> bool {
        if self.is_input_locked() {
            return false;
        }
        let path = station_path.into();
        if path.trim().is_empty() {
            return false;
        }
        self.warp.cancel();
        self.inner = StationActivationInner::MenuOpen { station_path: path };
        true
    }

    /// Confirms a destination from `MenuOpen` (or `Deploying`), starting a cancellable pre-warp
    /// countdown before entering [`FastTravelWarpState::WarpTunnelIn`].
    ///
    /// If `countdown_s == 0.0`, enters [`FastTravelWarpState::WarpTunnelIn`] immediately.
    pub fn confirm_destination(
        &mut self,
        request: MapTransitionRequest,
        countdown_s: f32,
        warp_duration_s: f32,
    ) -> bool {
        let station_path = match &self.inner {
            StationActivationInner::MenuOpen { station_path }
            | StationActivationInner::Deploying { station_path, .. } => station_path.clone(),
            _ => return false,
        };
        let safe_warp = sanitize_station_duration(warp_duration_s, DEFAULT_WARP_TUNNEL_IN_SECS);
        if countdown_s.is_finite() && countdown_s == 0.0 {
            self.warp.start_warp(request, safe_warp);
            self.inner = StationActivationInner::WarpActive {
                station_path: Some(station_path),
            };
            return true;
        }
        let safe_cd =
            sanitize_station_duration(countdown_s, DEFAULT_STATION_WARP_COUNTDOWN_SECS);
        self.inner = StationActivationInner::Countdown {
            station_path,
            elapsed_s: 0.0,
            duration_s: safe_cd,
            warp_duration_s: safe_warp,
            request,
        };
        true
    }

    /// Validates `target_station_or_map` against `network` (refusing locked/undiscovered,
    /// send-only, or un-installed targets) and only begins the pre-warp countdown/warp tunnel if
    /// discovery gating permits travel (`UNVERIFIED` host guard).
    pub fn confirm_destination_checked(
        &mut self,
        network: &FastTravelNetworkState,
        target_station_or_map: &str,
        cooked_dir: Option<&Path>,
        countdown_s: f32,
        warp_duration_s: f32,
    ) -> Result<MapTransitionRequest, FastTravelSelectionError> {
        let req = network.select_destination(target_station_or_map, cooked_dir)?;
        if !self.confirm_destination(req.clone(), countdown_s, warp_duration_s) {
            return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
                "fast travel station menu is not open".to_string(),
            ));
        }
        Ok(req)
    }

    /// Cancels an active pre-warp countdown and returns cleanly to [`FastTravelStationPhase::MenuOpen`].
    /// Returns `false` if not in `Countdown` (once `Warping` begins, cancellation is disallowed).
    pub fn cancel_countdown(&mut self) -> bool {
        let station_path = match &self.inner {
            StationActivationInner::Countdown { station_path, .. } => station_path.clone(),
            _ => return false,
        };
        self.inner = StationActivationInner::MenuOpen { station_path };
        true
    }

    /// Closes the station menu or deploy animation back to [`FastTravelStationPhase::Dormant`].
    /// Returns `false` if a warp tunnel is already locked in.
    pub fn close_menu(&mut self) -> bool {
        if self.is_input_locked() {
            return false;
        }
        self.warp.cancel();
        self.inner = StationActivationInner::Dormant;
        true
    }

    /// Hard-resets any phase (including active warp) back to [`FastTravelStationPhase::Dormant`].
    pub fn cancel_all(&mut self) {
        self.warp.cancel();
        self.inner = StationActivationInner::Dormant;
    }

    /// Starts the post-arrival materialization flash fade-out in the destination map.
    pub fn begin_arrival_flash(&mut self, duration_s: f32) {
        let safe_dur = sanitize_station_duration(duration_s, DEFAULT_WARP_ARRIVAL_FLASH_SECS);
        self.warp.begin_arrival_flash(safe_dur);
        self.inner = StationActivationInner::WarpActive { station_path: None };
    }

    /// Advances active deploy, countdown, warp tunnel, or arrival flash timers by `dt_s` seconds
    /// (NaN/Inf/non-positive `dt_s` safely ignored).
    pub fn advance(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let step_dt = dt_s.min(MAX_STATION_TIMING_SECS);
        let prev = std::mem::replace(&mut self.inner, StationActivationInner::Dormant);
        match prev {
            StationActivationInner::Dormant => {
                self.inner = StationActivationInner::Dormant;
            }
            StationActivationInner::Deploying {
                station_path,
                elapsed_s,
                duration_s,
            } => {
                let safe_dur = sanitize_station_duration(duration_s, DEFAULT_STATION_DEPLOY_SECS);
                let safe_el = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_el + step_dt;
                if !next.is_finite() || next >= safe_dur {
                    self.inner = StationActivationInner::MenuOpen { station_path };
                } else {
                    self.inner = StationActivationInner::Deploying {
                        station_path,
                        elapsed_s: next,
                        duration_s: safe_dur,
                    };
                }
            }
            StationActivationInner::MenuOpen { station_path } => {
                self.inner = StationActivationInner::MenuOpen { station_path };
            }
            StationActivationInner::Countdown {
                station_path,
                elapsed_s,
                duration_s,
                warp_duration_s,
                request,
            } => {
                let safe_dur =
                    sanitize_station_duration(duration_s, DEFAULT_STATION_WARP_COUNTDOWN_SECS);
                let safe_el = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_el + step_dt;
                if !next.is_finite() || next >= safe_dur {
                    let overflow = (next - safe_dur).max(0.0);
                    let safe_warp =
                        sanitize_station_duration(warp_duration_s, DEFAULT_WARP_TUNNEL_IN_SECS);
                    self.warp.start_warp(request, safe_warp);
                    if overflow > 0.0 {
                        self.warp.advance(overflow);
                    }
                    self.inner = StationActivationInner::WarpActive {
                        station_path: Some(station_path),
                    };
                } else {
                    self.inner = StationActivationInner::Countdown {
                        station_path,
                        elapsed_s: next,
                        duration_s: safe_dur,
                        warp_duration_s,
                        request,
                    };
                }
            }
            StationActivationInner::WarpActive { station_path } => {
                self.warp.advance(step_dt);
                if self.warp.is_idle() {
                    self.inner = StationActivationInner::Dormant;
                } else {
                    self.inner = StationActivationInner::WarpActive { station_path };
                }
            }
        }
    }

    /// Consumes the ready [`MapTransitionRequest`] once the warp tunnel completes, resetting to
    /// [`FastTravelStationPhase::Dormant`].
    pub fn take_ready_request(&mut self) -> Option<MapTransitionRequest> {
        let req = self.warp.take_ready_request()?;
        self.inner = StationActivationInner::Dormant;
        Some(req)
    }

    /// Clamped `[0.0, 1.0]` wing/hologram deploy progress (`1.0` when `MenuOpen`/`Countdown`/`Warping`).
    pub fn deploy_progress(&self) -> f32 {
        match &self.inner {
            StationActivationInner::Dormant => 0.0,
            StationActivationInner::Deploying {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*elapsed_s / *duration_s).clamp(0.0, 1.0)
            }
            StationActivationInner::MenuOpen { .. }
            | StationActivationInner::Countdown { .. }
            | StationActivationInner::WarpActive { .. } => 1.0,
        }
    }

    /// Clamped `[0.0, 1.0]` countdown progress during [`FastTravelStationPhase::Countdown`].
    pub fn countdown_progress(&self) -> f32 {
        match &self.inner {
            StationActivationInner::Countdown {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*elapsed_s / *duration_s).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// Remaining seconds in [`FastTravelStationPhase::Countdown`] (`0.0` outside countdown).
    pub fn countdown_remaining_secs(&self) -> f32 {
        match &self.inner {
            StationActivationInner::Countdown {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*duration_s - *elapsed_s).max(0.0)
            }
            _ => 0.0,
        }
    }

    /// Blue Fast Travel warp tunnel opacity `[0.0, 1.0]` (NaN-safe).
    pub fn tunnel_alpha(&self) -> f32 {
        self.warp.tunnel_alpha()
    }

    /// Post-arrival materialization flash opacity `[0.0, 1.0]` (NaN-safe).
    pub fn arrival_flash_alpha(&self) -> f32 {
        self.warp.arrival_flash_alpha()
    }
}

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::PlanStats;
    use ow_assets::animation::BoundClip;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
    use ow_assets::skeletal_lods::SkeletalSocket;

    fn sample_exits() -> Vec<StationExitPoint> {
        vec![
            StationExitPoint::new("Exit_0", [100.0, 200.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_1", [270.0, 200.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_2", [20.0, 280.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_3", [360.0, 280.0, 50.0], Rotator::new(0, 16384, 0)),
        ]
    }

    /// Builds a clean-room synthetic 3-bone skeletal mesh (`Root`, `R_TopArm02`, `Antenna3`) with
    /// real socket definitions and matching open/closed [`BoundClip`] poses.
    fn synthetic_rigged_station() -> (NativeSkeletalMesh, Skeleton, Pose, Pose) {
        let root = Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]));
        let arm = Bone::new(
            "R_TopArm02",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [10.0, 5.0, 80.0]),
        );
        let antenna = Bone::new(
            "Antenna3",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, 0.0, 130.0]),
        );

        let v0 = SkinVertex::new([10.0, 5.0, 80.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]);
        let v1 = SkinVertex::new([20.0, 5.0, 80.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]);
        let v2 = SkinVertex::new([10.0, 5.0, 90.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]);

        let skel_mesh = SkeletalMesh::new(
            vec![root, arm, antenna],
            vec![v0, v1, v2],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec![FAST_TRAVEL_MATERIAL_PATH.to_string()],
        );
        // Bind normals point along +X (will rotate to +Y under +90 deg Z rotation).
        let normals = vec![[1.0, 0.0, 0.0]; 3];
        let sockets = vec![
            SkeletalSocket::new(
                "FX_Player1Projector",
                "R_TopArm02",
                [0.0, 20.0, -8.0],
                Rotator::default(),
                [1.0, 1.0, 1.0],
            ),
            SkeletalSocket::new(
                "FX_DataOrb",
                "Antenna3",
                [0.0, 0.0, 14.0],
                Rotator::default(),
                [1.0, 1.0, 1.0],
            ),
        ];
        let native = NativeSkeletalMesh::new(
            skel_mesh,
            normals,
            vec![FAST_TRAVEL_MATERIAL_PATH.to_string()],
            sockets,
            [10.0, 5.0, 80.0],
            [20.0, 20.0, 80.0],
        );
        let skel = Skeleton::new(&native.mesh).expect("synthetic skeleton");

        // +90 deg Z rotation in BoneTransform space: q = [0, 0, sin(45), cos(45)].
        let s45 = sqrt_f64(0.5) as f32;
        let open_clip = BoundClip::new(
            FAST_TRAVEL_OPEN_SEQUENCE,
            30.0,
            1,
            vec![
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3])]),
                Some(vec![BoneTransform::new([0.0, 0.0, s45, s45], [15.0, 35.0, 150.0])]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, 0.0, 240.0])]),
            ],
        );
        let closed_clip = BoundClip::new(
            FAST_TRAVEL_CLOSED_SEQUENCE,
            30.0,
            1,
            vec![
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3])]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [10.0, 5.0, 80.0])]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, 0.0, 130.0])]),
            ],
        );
        let open_pose = skel.sample(&open_clip, 0.0, Wrap::Loop).expect("open pose");
        let closed_pose = skel.sample(&closed_clip, 0.0, Wrap::Loop).expect("closed pose");
        (native, skel, open_pose, closed_pose)
    }

    #[test]
    fn deployed_open_pose_skinning_rotates_normals_and_extracts_posed_sockets() {
        let (native, skel, open_pose, closed_pose) = synthetic_rigged_station();
        let (open_mesh, open_positions, _) =
            build_posed_mesh("Synth:Open", &native, Some(&skel), Some(&open_pose)).expect("open");
        let (closed_mesh, _, _) =
            build_posed_mesh("Synth:Closed", &native, Some(&skel), Some(&closed_pose)).expect("closed");
        let anchors = extract_station_anchors(&native, &skel, &open_pose, &open_positions);

        // Open pose translated R_TopArm02 from [10,5,80] to [15,35,150] and rotated +90 deg around Z.
        // Vertex 1 had bind offset [+10, 0, 0] from R_TopArm02 -> rotated to [0, +10, 0] -> [15, 45, 150].
        let v1_open = open_mesh.vertices[1].position;
        assert!((v1_open[0] - 15.0).abs() < 1e-3, "open v1.x={}", v1_open[0]);
        assert!((v1_open[1] - 45.0).abs() < 1e-3, "open v1.y={}", v1_open[1]);
        assert!((v1_open[2] - 150.0).abs() < 1e-3, "open v1.z={}", v1_open[2]);

        // Bind normal [+1, 0, 0] rotated +90 deg around Z -> [0, +1, 0].
        let n1_open = open_mesh.vertices[1].normal;
        assert!(n1_open[0].abs() < 1e-3, "open n1.x={}", n1_open[0]);
        assert!((n1_open[1] - 1.0).abs() < 1e-3, "open n1.y={}", n1_open[1]);
        assert!(n1_open[2].abs() < 1e-3, "open n1.z={}", n1_open[2]);

        // Closed pose keeps the folded position [20, 5, 80] and bind normal [+1, 0, 0].
        let v1_closed = closed_mesh.vertices[1].position;
        assert!((v1_closed[0] - 20.0).abs() < 1e-3);
        assert!((v1_closed[1] - 5.0).abs() < 1e-3);
        assert!((v1_closed[2] - 80.0).abs() < 1e-3);
        assert!((closed_mesh.vertices[1].normal[0] - 1.0).abs() < 1e-3);

        // Posed socket `FX_Player1Projector`: invented rel [0, 20, -8] rotated +90 deg Z -> [-20, 0, -8]
        // plus bone [15, 35, 150] + 0.6 X proud offset -> [-4.4, 35.0, 142.0].
        let p0 = anchors.projectors[0];
        assert!((p0[0] - (-4.4)).abs() < 1e-2, "p0={p0:?}");
        assert!((p0[1] - 35.0).abs() < 1e-2, "p0={p0:?}");
        assert!((p0[2] - 142.0).abs() < 1e-2, "p0={p0:?}");

        // Posed socket `FX_DataOrb`: Antenna3 [12, 0, 240] + [0, 0, 14] -> [12, 0, 254.0].
        let orb = anchors.data_orb;
        assert!((orb[0] - 12.0).abs() < 1e-2);
        assert!((orb[2] - 254.0).abs() < 1e-2);

        // Without EyeLid bone, floating banner falls back to Antenna3 + [0, 0, 28] -> Z = 268.
        assert!((anchors.holo_banner[2] - 268.0).abs() < 1e-2);
    }

    #[test]
    fn mati_three_stop_paint_and_comp_mask_composite_distinct_zones() {
        let make_vec_entry = |name: &str, rgb: [f32; 3]| PropValue::Struct {
            ty: "VectorParameterValue".to_string(),
            start: 0,
            fields: vec![
                PropEntry::new("ParameterName", 0, PropValue::Name(name.to_string()), None),
                PropEntry::new(
                    "ParameterValue",
                    0,
                    PropValue::Struct {
                        ty: "LinearColor".to_string(),
                        start: 0,
                        fields: vec![
                            PropEntry::new("R", 0, PropValue::Float(rgb[0]), None),
                            PropEntry::new("G", 0, PropValue::Float(rgb[1]), None),
                            PropEntry::new("B", 0, PropValue::Float(rgb[2]), None),
                            PropEntry::new("A", 0, PropValue::Float(1.0), None),
                        ],
                    },
                    None,
                ),
            ],
        };

        let entries = vec![PropEntry::new(
            "VectorParameterValues",
            0,
            PropValue::Array(vec![
                make_vec_entry("p_AColorShadow", [0.10, 0.15, 0.30]),
                make_vec_entry("p_AColorMidtone", [1.20, 0.90, 0.10]),
                make_vec_entry("p_AColorHilight", [2.20, 1.50, 0.20]),
                make_vec_entry("p_BColorShadow", [0.30, 0.30, 0.35]),
                make_vec_entry("p_BColorMidtone", [0.80, 0.85, 0.95]),
                make_vec_entry("p_BColorHilight", [1.40, 1.45, 1.55]),
            ]),
            None,
        )];
        let params = parse_station_paint_params(&entries).expect("must parse 6 vector params");
        assert!((params.zone_a.hilight[0] - 2.20).abs() < 1e-4, "must preserve HDR > 1.0 paint");

        // 4x1 synthetic diffuse (mid-grey [140, 140, 140]) + 4x1 two-half comp:
        // Left half (x=0,1): light map -> pixel 0 has high=255, pixel 1 has low=0.
        // Right half (x=2,3): zone masks -> x=0,1 map to zone pixel 2 (Zone A=255), x=2,3 map to zone pixel 3 (Zone B=255 or unmasked).
        let mut diff = rgba_texture_asset(
            "synth_diff",
            4,
            1,
            vec![
                140, 140, 140, 255, // x=0 -> light x=0 (high=255), zone x=2 (Zone A)
                140, 140, 140, 255, // x=1 -> light x=0 (high=255), zone x=2 (Zone A)
                140, 140, 140, 255, // x=2 -> light x=1 (neutral), zone x=3 (unmasked)
                140, 140, 140, 255, // x=3 -> light x=1 (neutral), zone x=3 (unmasked)
            ],
        );
        let comp = rgba_texture_asset(
            "synth_comp",
            4,
            1,
            vec![
                255, 0, 0, 255, // light x=0: full highlight, zero shadow
                0, 0, 0, 255,   // light x=1: midtone
                255, 0, 0, 255, // zone x=2: Zone A = 1.0 (yellow)
                0, 0, 0, 255,   // zone x=3: unmasked (stays raw grey 140)
            ],
        );

        composite_station_paint(&mut diff, &comp, &params);
        let px = &diff.mips[0].rgba;
        // Pixel 0 (Zone A yellow highlight): R > G >> B!
        assert!(px[0] > px[1] && px[1] > px[2] + 60, "Zone A must turn Hyperion yellow: {:?}", &px[0..4]);
        // Pixel 2 (unmasked): untouched grey [140, 140, 140].
        assert_eq!(&px[8..11], &[140, 140, 140], "unmasked steel pixel must stay untouched");

        // Mismatched/empty dimension-matched comp mip must fall back cleanly to valid best_mip(comp),
        // and 0x0 diffuse mips must not panic.
        let mut diff_fb = rgba_texture_asset("synth_diff_fb", 4, 1, vec![140, 140, 140, 255].repeat(4));
        let mut zero_mip = diff_fb.mips[0].clone();
        zero_mip.width = 0;
        zero_mip.height = 0;
        zero_mip.rgba.clear();
        diff_fb.mips.push(zero_mip);

        let mut comp_fb = rgba_texture_asset("synth_comp_fb", 4, 1, Vec::new());
        let valid_small = rgba_texture_asset(
            "synth_comp_small",
            2,
            1,
            vec![255, 0, 0, 255, 255, 0, 0, 255],
        );
        comp_fb.mips.push(valid_small.mips[0].clone());
        composite_station_paint(&mut diff_fb, &comp_fb, &params);
        let fb_px = &diff_fb.mips[0].rgba;
        assert!(fb_px[0] > fb_px[1] && fb_px[1] > fb_px[2] + 60, "empty matching mip must fall back to best_mip: {:?}", &fb_px[0..4]);
    }

    #[test]
    fn procedural_hologram_sign_and_lens_textures_have_clean_alpha() {
        assert_eq!(map_display_name("AlphaOutpost_P"), "Alpha Outpost");
        assert_eq!(map_display_name("BetaRidge_Dynamic"), "Beta Ridge");
        assert_eq!(map_display_name("TestTown_P"), "Test Town");
        assert_eq!(map_display_name("Synthetic"), "Synthetic");
        // Multi-byte UTF-8, empty, underscore-only, and long (>24 chars) names must never panic.
        assert!(!map_display_name("日本語").is_empty());
        assert_eq!(map_display_name(""), "Fast Travel");
        assert_eq!(map_display_name("___  ---"), "Fast Travel");
        let long_label = map_display_name("VeryLongSyntheticOutpostRegionName_P");
        assert!(!long_label.is_empty());
        let long_sign = rasterize_holo_banner_texture("test_long_sign", &long_label);
        assert_eq!(best_mip(&long_sign).map(|m| (m.width, m.height)), Some((512, 128)));
        // NaN banner width must produce finite geometry.
        let nan_banner = build_holo_banner_mesh(&StationVisualAnchors::default(), f32::NAN);
        assert!(nan_banner.vertices.iter().all(|v| v.position.iter().all(|c| c.is_finite())));

        let sign = rasterize_holo_banner_texture("test_sign", "TestTown");
        let mip = best_mip(&sign).expect("sign mip");
        assert_eq!((mip.width, mip.height), (512, 128));
        let alphas: Vec<u8> = mip.rgba.chunks_exact(4).map(|c| c[3]).collect();
        let transparent_px = alphas.iter().filter(|&&a| a == 0).count();
        let lit_px = alphas.iter().filter(|&&a| a > 180).count();
        assert!(transparent_px > alphas.len() / 2, "sign background must be transparent (no opaque box)");
        assert!(lit_px > 500, "sign lettering must rasterize crisp glowing pixels, got {lit_px}");
        // Corner pixel must be fully transparent so renderer's opaque-translucent skip never triggers.
        assert_eq!(mip.rgba[3], 0);

        let lens = build_projector_lens_texture("test_lens");
        let lmip = best_mip(&lens).unwrap();
        assert_eq!(lmip.rgba[3], 0, "lens corner must be transparent");
        let center_off = ((32 * 64 + 32) * 4) as usize;
        assert!(lmip.rgba[center_off + 3] > 200, "lens center must glow brightly");

        let beam = build_data_beam_texture("test_beam");
        let bmip = best_mip(&beam).unwrap();
        assert!(bmip.rgba[3] < 10, "beam top must fade cleanly to transparent");

        let pad = build_console_pad_texture("test_pad");
        let pmip = best_mip(&pad).unwrap();
        assert_eq!(pmip.rgba[3], 0, "console pad corner must be transparent");
        let pcenter = ((64 * 128 + 64) * 4) as usize;
        assert!(pmip.rgba[pcenter + 1] > pmip.rgba[pcenter], "console pad must glow green");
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

        assert_eq!(
            state.primary_fast_travel().map(|s| s.path.as_str()),
            Some("FastTravel_0")
        );

        let aimed = state
            .aimed_station([300.0, 0.0, 100.0], [1.0, 0.0, 0.0])
            .expect("should aim at FastTravel_0");
        assert_eq!(aimed.path, "FastTravel_0");
        assert_eq!(aimed.prompt_text(), FAST_TRAVEL_PROMPT);

        assert!(state.aimed_station([300.0, 0.0, 100.0], [-1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([-100.0, 0.0, 100.0], [1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([300.0, 0.0, 100.0], [f32::INFINITY, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([300.0, 0.0, 100.0], [0.0, 0.0, 0.0]).is_none());
    }

    #[test]
    fn append_to_draw_plan_distinct_poses_materials_translucent_holos_and_brushes() {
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

        let (native, skel, open_pose, closed_pose) = synthetic_rigged_station();
        let (open_mesh, open_positions, section_slots) =
            build_posed_mesh("Synth:Open", &native, Some(&skel), Some(&open_pose)).expect("open");
        let (closed_mesh, _, _) =
            build_posed_mesh("Synth:Closed", &native, Some(&skel), Some(&closed_pose)).expect("closed");
        let anchors = extract_station_anchors(&native, &skel, &open_pose, &open_positions);

        let mut texs = DetMap::new();
        texs.insert(
            FastTravelStationsState::fast_travel_diffuse_key(),
            rgba_texture_asset("ft", 2, 2, [220u8, 180, 40, 255].repeat(4)),
        );
        texs.insert(
            FastTravelStationsState::checkpoint_diffuse_key(),
            rgba_texture_asset("cp", 2, 2, [200u8, 100, 30, 255].repeat(4)),
        );
        let stations = vec![ft, cp];
        populate_procedural_hologram_textures(&stations, &mut texs);

        let mut state = FastTravelStationsState::from_stations(stations)
            .with_mesh_and_textures(open_mesh, section_slots, texs);
        state.checkpoint_mesh = Some(closed_mesh);
        state.anchors = anchors;
        state.has_distinct_checkpoint_material = true;

        // 2 stations, 3 verts, 1 tri, 6 textures (ft_diff, cp_diff, lens, beam, pad, holo_sign_synthetic).
        assert_eq!(state.counts(), (2, 3, 1, 6));
        assert_eq!(state.rgba_textures().len(), 6);

        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        state.append_to_draw_plan(&mut plan);

        // 4 meshes: open pedestal, closed checkpoint pedestal, 3-section holo mesh, banner mesh.
        assert_eq!(plan.meshes.len(), 4);
        // 6 slots: FastTravel, Checkpoint, lens, beam, console pad, banner.
        assert_eq!(plan.slots.len(), 6);
        // 6 batches: 2 opaque pedestals + 3 holo sections + 1 banner quad (all translucent).
        assert_eq!(plan.batches.len(), 6);
        assert_eq!(plan.stats.blend_count(Blend::Opaque), 2);
        assert_eq!(plan.stats.blend_count(Blend::Translucent), 4);
        assert_eq!(plan.stats.blend_count(Blend::Additive), 0);

        // FastTravel and Checkpoint must use distinct mesh indices AND distinct material slots/textures.
        assert_ne!(plan.batches[0].key.mesh, plan.batches[1].key.mesh);
        assert_ne!(plan.batches[0].key.material, plan.batches[1].key.material);
        assert_eq!(
            plan.slots[0].diffuse[0].path,
            FastTravelStationsState::fast_travel_diffuse_key()
        );
        assert_eq!(
            plan.slots[1].diffuse[0].path,
            FastTravelStationsState::checkpoint_diffuse_key()
        );

        // Hologram markers: 4 projectors + 1 eye + 1 data orb + 1 data beam + 1 console pad + 1 banner = 9.
        let m0 = state.hologram_markers(0.0);
        let m1 = state.hologram_markers(1.0);
        let m_nan = state.hologram_markers(f32::NAN);
        assert_eq!(m0.len(), 9);
        assert_eq!(m1.len(), 9);
        assert_eq!(m_nan.len(), 9);
        assert!(m_nan.iter().all(|m| m.position.iter().all(|c| c.is_finite())));
        assert!(m0.iter().all(|m| !matches!(
            m.kind,
            HologramPartKind::PlanetOrb | HologramPartKind::OrbitingMoon | HologramPartKind::HoloRing
        )));
        assert_ne!(
            m0.last().unwrap().position,
            m1.last().unwrap().position,
            "floating banner must gently bob over time"
        );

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

        let ft = state
            .primary_fast_travel()
            .expect("Sanctuary_P must contain FastTravelStation_0");
        assert_eq!(ft.path, "TheWorld.PersistentLevel.FastTravelStation_0");
        assert_eq!(ft.rotation.yaw, 16384);
        assert_eq!(ft.exit_points.len(), 4, "FastTravelStation_0 must have 4 exit points");
        assert_eq!(ft.prompt_text(), FAST_TRAVEL_PROMPT);
        let ft_loc = ft.location;

        assert!(
            state
                .stations()
                .iter()
                .any(|s| s.path == "TheWorld.PersistentLevel.ResurrectTravelStation_0"),
            "Sanctuary_P must contain ResurrectTravelStation_0"
        );

        // Open FastTravel mesh must be deployed much wider and taller than the closed checkpoint mesh.
        let open_mesh = state.mesh().expect("open Skel_FastTravel mesh must decode");
        let closed_mesh = state
            .checkpoint_mesh()
            .expect("closed Skel_FastTravel mesh must decode");
        let open_aabb = Aabb::from_points(
            &open_mesh.vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
        )
        .unwrap();
        let closed_aabb = Aabb::from_points(
            &closed_mesh.vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(
            (open_aabb.max[1] - open_aabb.min[1]) > (closed_aabb.max[1] - closed_aabb.min[1]) * 2.0,
            "open pose wings must splay >2x wider than closed pose: open={open_aabb:?} closed={closed_aabb:?}"
        );
        assert!(
            open_aabb.max[2] > closed_aabb.max[2] + 100.0,
            "open pose must extend taller than closed pose"
        );

        // Distinct painted textures + procedural hologram textures must be loaded.
        let ft_key = FastTravelStationsState::fast_travel_diffuse_key();
        let cp_key = FastTravelStationsState::checkpoint_diffuse_key();
        let sign_key = FastTravelStationsState::holo_sign_texture_key("Sanctuary");
        let ft_tex = state.textures().get(&ft_key).expect("Mati_FastTravel texture");
        let cp_tex = state.textures().get(&cp_key).expect("Mati_Checkpoint texture");
        assert_ne!(
            ft_tex.mips[0].rgba, cp_tex.mips[0].rgba,
            "FastTravel yellow/steel paint and Checkpoint orange/bronze paint must differ"
        );
        assert!(state.textures().contains_key(&sign_key), "Sanctuary holo banner must exist");

        // Verify round-robin exit points and aim targeting.
        let (init_loc, init_yaw) = state.initial_spawn_exit_point().unwrap();
        let (r1_loc, r1_yaw) = state.next_respawn_exit_point().unwrap();
        assert!((init_yaw - 90.0).abs() < 0.5);
        assert!((r1_yaw - 90.0).abs() < 0.5);
        assert!((r1_loc[0] - init_loc[0]).abs() > 100.0);

        let eye = [ft_loc[0], ft_loc[1] + 157.0, ft_loc[2] + 82.0];
        let aimed = state
            .aimed_station(eye, [0.0, -1.0, 0.0])
            .expect("aiming at FastTravelStation_0 from front must hit");
        assert_eq!(aimed.path, "TheWorld.PersistentLevel.FastTravelStation_0");

        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        state.append_to_draw_plan(&mut plan);
        assert_eq!(plan.meshes.len(), 4);
        assert!(!plan.batches.is_empty());
        assert!(!state.collision_brushes(0).is_empty());
    }

    fn make_synthetic_travel_defs_package() -> Vec<u8> {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let ft_def_cls = b.add_import("Core", "Class", core_pkg, "FastTravelStationDefinition");
        let pkg_cls = b.add_import("Core", "Class", 0, "Package");
        let root_group = b.add_export(pkg_cls, "SynthFastTravel", vec![0u8; 4]);

        // Export 1: real-style StationLevelName (NameProperty) + StationDisplayName + bInitiallyActive=true.
        let mut p1 = vec![0u8; 4];
        p1.extend_from_slice(&b.name_tag("StationLevelName", "alphaoutpost_p"));
        p1.extend_from_slice(&b.str_tag("StationDisplayName", "Alpha Outpost"));
        p1.extend_from_slice(&b.bool_tag("bInitiallyActive", true));
        p1.extend_from_slice(&b.none());
        let mut e1 = Export::new(ft_def_cls, "AlphaStation", p1);
        e1.outer = root_group;
        b.add_export_with(e1);

        // Export 2: LevelName (StrProperty) + OutpostDisplayName + bInitiallyActive=false.
        let mut p2 = vec![0u8; 4];
        p2.extend_from_slice(&b.str_tag("LevelName", "BetaRidge_P.upk"));
        p2.extend_from_slice(&b.str_tag("OutpostDisplayName", "Beta Ridge"));
        p2.extend_from_slice(&b.bool_tag("bInitiallyActive", false));
        p2.extend_from_slice(&b.none());
        let mut e2 = Export::new(ft_def_cls, "BetaStation", p2);
        e2.outer = root_group;
        b.add_export_with(e2);

        // Export 3: send-only station (extracted with send_only=true, excluded from normal destination discovery).
        let mut p3 = vec![0u8; 4];
        p3.extend_from_slice(&b.name_tag("StationLevelName", "GammaExit_P"));
        p3.extend_from_slice(&b.str_tag("StationDisplayName", "Gamma Exit"));
        p3.extend_from_slice(&b.bool_tag("bSendOnly", true));
        p3.extend_from_slice(&b.none());
        let mut e3 = Export::new(ft_def_cls, "GammaOneWay", p3);
        e3.outer = root_group;
        b.add_export_with(e3);

        // Export 4: unsafe traversal LevelName must be skipped cleanly.
        let mut p4 = vec![0u8; 4];
        p4.extend_from_slice(&b.str_tag("LevelName", "../EvilMap_P"));
        p4.extend_from_slice(&b.str_tag("StationDisplayName", "Evil"));
        p4.extend_from_slice(&b.none());
        let mut e4 = Export::new(ft_def_cls, "BadStation", p4);
        e4.outer = root_group;
        b.add_export_with(e4);

        b.build()
    }

    #[test]
    fn extract_travel_definitions_from_synthetic_package_reads_props_and_filters_unsafe() {
        let bytes = make_synthetic_travel_defs_package();
        let pkg = Package::from_decoded(PathBuf::new(), "SynthStartup".to_string(), bytes)
            .expect("synthetic travel-def package must parse");

        let defs = extract_travel_definitions_from_package(&pkg);
        assert_eq!(defs.len(), 3, "unsafe traversal export must be skipped");

        assert_eq!(defs[0].station_id, "AlphaStation");
        assert_eq!(defs[0].export_path, "SynthFastTravel.AlphaStation");
        assert_eq!(defs[0].level_name, "alphaoutpost_P");
        assert_eq!(defs[0].display_name, "Alpha Outpost");
        assert!(defs[0].initially_active);
        assert!(!defs[0].send_only);

        assert_eq!(defs[1].station_id, "BetaStation");
        assert_eq!(defs[1].level_name, "BetaRidge_P");
        assert_eq!(defs[1].display_name, "Beta Ridge");
        assert!(!defs[1].initially_active);
        assert!(!defs[1].send_only);

        assert_eq!(defs[2].station_id, "GammaOneWay");
        assert_eq!(defs[2].level_name, "GammaExit_P");
        assert_eq!(defs[2].display_name, "Gamma Exit");
        assert!(defs[2].send_only);
    }

    #[test]
    fn resolve_and_plan_fast_travel_handles_same_map_cross_map_missing_traversal_and_utf8() {
        let uniq = format!(
            "ow_fast_travel_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).expect("create synthetic cooked_dir");

        // Write synthetic Startup.upk + synthetic installed map .upk files.
        std::fs::write(dir.join("Startup.upk"), make_synthetic_travel_defs_package())
            .expect("write Startup.upk");
        for map_file in [
            "Sanctuary_P.upk",
            "SouthernShelf_P.upk",
            "Ice_P.upk",
            "Glacial_P.upk",
            "AlphaOutpost_P.upk",
            "GammaExit_P.upk",
            "DeltaExtra_P.upk",
        ] {
            std::fs::write(dir.join(map_file), b"SYNTH_UPK").expect("write synth map");
        }

        // 1. Normalization & case-insensitive _P / .upk handling (with and without cooked_dir).
        let norm_sanc = resolve_travel_map_package("sanctuary_p.UPK", "", Some(&dir))
            .expect("sanctuary_p.UPK must resolve");
        assert_eq!(norm_sanc.map_package_name, "Sanctuary_P");
        assert_eq!(norm_sanc.station_id, "sanctuary");
        assert!(norm_sanc.installed);
        assert_eq!(norm_sanc.upk_path, Some(dir.join("Sanctuary_P.upk")));

        let norm_none = resolve_travel_map_package("GD_FastTravelStations.ThreeHornsDivide", "ThreeHornsDivide", None)
            .expect("ThreeHornsDivide alias must resolve without cooked_dir");
        assert_eq!(norm_none.map_package_name, "Ice_P");
        assert_eq!(norm_none.station_id, "ThreeHornsDivide");
        assert!(!norm_none.installed);
        assert!(norm_none.upk_path.is_none());

        let norm_ws = resolve_travel_map_package("WindshearWaste", "WindshearWaste", Some(&dir))
            .expect("WindshearWaste must resolve to Glacial_P");
        assert_eq!(norm_ws.map_package_name, "Glacial_P");
        assert!(norm_ws.installed);

        // Explicit `_P` stem not in the alias map keeps its explicit stem without rewriting.
        let explicit = resolve_travel_map_package("IceEast_P", "", None).expect("IceEast_P");
        assert_eq!(explicit.map_package_name, "IceEast_P");

        // Multi-byte UTF-8 and empty inputs must never panic and must reject cleanly.
        assert!(resolve_travel_map_package("日本語", "日本語", Some(&dir)).is_none());
        assert!(resolve_travel_map_package("日本語_P.upk", "", None).is_none());
        assert!(resolve_travel_map_package("", "", Some(&dir)).is_none());

        // 2. Same-map warp plan (preserves in-Sanctuary fast travel).
        let same = plan_fast_travel_transition(
            "Sanctuary_P",
            "GD_FastTravelStations.Sanctuary",
            "Sanctuary",
            &dir,
        )
        .expect("same-map Sanctuary transition must succeed");
        assert!(same.is_same_map);
        assert_eq!(same.target_map_name, "Sanctuary_P");
        assert_eq!(same.target_station_id, "Sanctuary");

        // 3. Valid installed cross-map plan.
        let cross = plan_fast_travel_transition(
            "Sanctuary",
            "GD_FastTravelStations.SouthernShelf",
            "SouthernShelf",
            &dir,
        )
        .expect("installed SouthernShelf_P transition must succeed");
        assert!(!cross.is_same_map);
        assert_eq!(cross.target_map_name, "SouthernShelf_P");
        assert_eq!(cross.target_station_id, "SouthernShelf");
        assert_eq!(cross.target_display_name, "Southern Shelf");
        assert_eq!(cross.target_upk_path, dir.join("SouthernShelf_P.upk"));

        // 4. Missing .upk refusal.
        let missing = plan_fast_travel_transition(
            "Sanctuary_P",
            "GD_FastTravelStations.TundraExpress",
            "TundraExpress",
            &dir,
        );
        assert!(
            missing.is_err(),
            "missing TundraExpress_P.upk must be refused: {missing:?}"
        );

        // 5. Strict path-traversal & unsafe character rejection.
        for bad in [
            "../evil",
            "..\\evil",
            "sub/Sanctuary_P",
            "sub\\Sanctuary_P",
            "Sanctuary\0_P",
            "C:Sanctuary_P",
            "..",
            "",
        ] {
            assert!(
                resolve_travel_map_package(bad, "", Some(&dir)).is_none(),
                "resolve must reject unsafe location_id={bad:?}"
            );
            assert!(
                plan_fast_travel_transition("Sanctuary_P", bad, "", &dir).is_err(),
                "plan must reject unsafe location_id={bad:?}"
            );
            assert!(
                plan_fast_travel_transition("Sanctuary_P", "Sanctuary", bad, &dir).is_err()
                    || bad.is_empty(),
                "plan must reject unsafe outpost_name={bad:?}"
            );
            assert!(
                plan_fast_travel_transition(bad, "Sanctuary", "Sanctuary", &dir).is_err(),
                "plan must reject unsafe current_map={bad:?}"
            );
        }

        // 6. Deterministic discovery combines Startup.upk definitions + remaining *_P.upk files,
        //    excludes send_only stations (`GammaOneWay`) and missing maps (`BetaRidge_P`), and
        //    marks `current_map` accurately.
        let discovered_a = discover_installed_travel_destinations(&dir, "Sanctuary_P");
        let discovered_b = discover_installed_travel_destinations(&dir, "sanctuary");
        assert_eq!(discovered_a, discovered_b, "discovery must be 100% deterministic");

        // AlphaStation from Startup.upk resolved case-insensitively to AlphaOutpost_P.upk.
        let alpha = discovered_a
            .iter()
            .find(|d| d.station_id == "AlphaStation")
            .expect("AlphaStation from Startup.upk must be discovered");
        assert_eq!(alpha.display_name, "Alpha Outpost");
        assert_eq!(alpha.map_package_name, "AlphaOutpost_P");
        assert!(alpha.installed);
        assert!(!alpha.is_current_map);

        // BetaStation has no BetaRidge_P.upk on disk -> excluded.
        assert!(
            discovered_a.iter().all(|d| d.station_id != "BetaStation"),
            "uninstalled map must not be reported as installed"
        );
        // GammaOneWay is bSendOnly=true -> excluded as a Startup def, though GammaExit_P.upk exists as raw *_P.
        assert!(
            discovered_a.iter().all(|d| d.station_id != "GammaOneWay"),
            "send_only Startup definition must be excluded"
        );
        // Sanctuary_P is marked is_current_map=true; DeltaExtra_P is discovered from disk scan.
        let sanc = discovered_a
            .iter()
            .find(|d| d.map_package_name == "Sanctuary_P")
            .expect("Sanctuary_P must be discovered");
        assert!(sanc.is_current_map);
        assert!(
            discovered_a
                .iter()
                .any(|d| d.map_package_name == "DeltaExtra_P" && d.display_name == "Delta Extra")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn map_zone_profiles_cover_major_bl2_maps_case_insensitively_with_safe_fallback() {
        let cases: &[(&str, &str, &str, MapBiomeKind, bool, bool)] = &[
            ("Glacial_P", "Glacial_P", "Windshear Waste", MapBiomeKind::GlacialSnow, false, true),
            ("glacial_p.upk", "Glacial_P", "Windshear Waste", MapBiomeKind::GlacialSnow, false, true),
            ("SouthernShelf_P", "SouthernShelf_P", "Southern Shelf", MapBiomeKind::GlacialSnow, false, true),
            ("Cove_P", "Cove_P", "Southern Shelf Bay", MapBiomeKind::GlacialSnow, false, true),
            ("IceEast_P", "Ice_P", "Three Horns Divide", MapBiomeKind::GlacialSnow, false, true),
            ("Ice_P", "Ice_P", "Three Horns Divide", MapBiomeKind::GlacialSnow, false, true),
            ("IceWest_P", "Frost_P", "Three Horns Valley", MapBiomeKind::GlacialSnow, false, true),
            ("Frost_P", "Frost_P", "Three Horns Valley", MapBiomeKind::GlacialSnow, false, true),
            ("IceCanyon_P", "IceCanyon_P", "Frostburn Canyon", MapBiomeKind::CaveFacility, false, true),
            ("Dam_P", "Dam_P", "Bloodshot Stronghold", MapBiomeKind::Industrial, false, true),
            ("TundraExpress_P", "TundraExpress_P", "Tundra Express", MapBiomeKind::Tundra, false, true),
            ("Interlude_P", "Interlude_P", "The Dust", MapBiomeKind::AridBadlands, false, true),
            ("Sanctuary_P", "Sanctuary_P", "Sanctuary", MapBiomeKind::SanctuaryHub, true, false),
            ("GD_FastTravelStations.sanctuary", "Sanctuary_P", "Sanctuary", MapBiomeKind::SanctuaryHub, true, false),
            ("Menumap", "Menumap", "Main Menu", MapBiomeKind::FrontEnd, true, false),
            ("MENUMAP.UPK", "Menumap", "Main Menu", MapBiomeKind::FrontEnd, true, false),
            ("FakeEntry", "Menumap", "Main Menu", MapBiomeKind::FrontEnd, true, false),
        ];

        for &(input, exp_stem, exp_display, exp_biome, exp_safe, exp_has_enemy) in cases {
            let profile = map_zone_profile_for(input);
            assert_eq!(profile.map_stem, exp_stem, "input={input}");
            assert_eq!(profile.display_name, exp_display, "input={input}");
            assert_eq!(profile.biome, exp_biome, "input={input}");
            assert_eq!(profile.is_safe_hub, exp_safe, "input={input}");
            assert_eq!(
                profile.default_enemy_archetype_hint.is_some(),
                exp_has_enemy,
                "input={input}"
            );
            assert!(!profile.default_music_track_hint.is_empty(), "input={input}");
            assert!(profile.recommended_level >= 1, "input={input}");
            assert!(is_known_map_zone(input), "expected known map zone for {input}");
        }

        // Subtitles format cleanly for safe hub, menu, and combat maps.
        assert!(map_zone_profile_for("Sanctuary_P").subtitle().contains("Safe Hub"));
        assert!(map_zone_profile_for("Menumap").subtitle().contains("Menu"));
        assert!(map_zone_profile_for("SouthernShelf_P").subtitle().contains("Lv."));

        // Story order ranks earlier campaign maps before later ones.
        assert!(map_story_order_rank("Glacial_P") < map_story_order_rank("SouthernShelf_P"));
        assert!(map_story_order_rank("SouthernShelf_P") < map_story_order_rank("Sanctuary_P"));
        assert!(map_story_order_rank("Sanctuary_P") < map_story_order_rank("Dam_P"));
        assert!(map_story_order_rank("Dam_P") < map_story_order_rank("Interlude_P"));
        assert_eq!(map_story_order_rank("SynthUnknown_P"), u16::MAX);

        // Safe generic fallback on unknown, empty, whitespace, and UTF-8 inputs.
        let custom = map_zone_profile_for("SynthValley_P");
        assert!(!is_known_map_zone("SynthValley_P"));
        assert_eq!(custom.map_stem, "SynthValley_P");
        assert_eq!(custom.display_name, "Synth Valley");
        assert!(!custom.is_safe_hub);
        assert!(custom.default_enemy_archetype_hint.is_some());

        let empty = map_zone_profile_for("   ");
        assert_eq!(empty.map_stem, "Unknown");
        assert_eq!(empty.display_name, "Unknown Zone");

        let utf8 = map_zone_profile_for("日本語マップ");
        assert_eq!(utf8.map_stem, "Unknown");
        assert!(!utf8.display_name.is_empty());

        // Non-playable menu map detection.
        assert!(is_non_playable_menu_map("Menumap"));
        assert!(is_non_playable_menu_map("menumap_p.upk"));
        assert!(is_non_playable_menu_map("FakeEntry"));
        assert!(is_non_playable_menu_map("FAKEENTRY_P"));
        assert!(!is_non_playable_menu_map("Sanctuary_P"));
        assert!(!is_non_playable_menu_map(""));
    }

    #[test]
    fn fast_travel_warp_state_transitions_alphas_and_nan_guards() {
        let req = MapTransitionRequest {
            target_map_name: "SouthernShelf_P".to_string(),
            target_station_id: "SouthernShelf".to_string(),
            target_display_name: "Southern Shelf".to_string(),
            target_upk_path: PathBuf::from("SouthernShelf_P.upk"),
            is_same_map: false,
        };

        let mut warp = FastTravelWarpState::default();
        assert!(warp.is_idle());
        assert!(!warp.is_active());
        assert!(!warp.is_ready_to_load());
        assert_eq!(warp.tunnel_alpha(), 0.0);
        assert_eq!(warp.arrival_flash_alpha(), 0.0);
        assert!(warp.pending_request().is_none());
        assert!(warp.take_ready_request().is_none());

        // Start warp with 1.0 s duration -> ramps monotonically 0.0 -> 0.5 -> ReadyToLoad (1.0).
        warp.start_warp(req.clone(), 1.0);
        assert!(!warp.is_idle());
        assert!(warp.is_active());
        assert_eq!(warp.tunnel_alpha(), 0.0);
        assert_eq!(warp.arrival_flash_alpha(), 0.0);
        assert_eq!(warp.pending_request(), Some(&req));

        // Non-finite / non-positive dt_s must be ignored cleanly.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
            warp.advance(bad_dt);
            assert_eq!(warp.tunnel_alpha(), 0.0, "bad dt={bad_dt:?} must not alter warp");
        }

        warp.advance(0.5);
        assert!((warp.tunnel_alpha() - 0.5).abs() < 1e-5);
        assert!(!warp.is_ready_to_load());
        assert!(warp.take_ready_request().is_none());

        // Advance past completion -> ReadyToLoad with clamped alpha 1.0.
        warp.advance(0.6);
        assert!(warp.is_ready_to_load());
        assert_eq!(warp.tunnel_alpha(), 1.0);
        assert_eq!(warp.arrival_flash_alpha(), 0.0);
        assert_eq!(warp.ready_request(), Some(&req));

        // Further advance while ReadyToLoad preserves ReadyToLoad until consumed.
        warp.advance(1.0);
        assert!(warp.is_ready_to_load());
        assert_eq!(warp.take_ready_request(), Some(req.clone()));
        assert!(warp.is_idle());

        // Arrival flash fades smoothly from 1.0 -> 0.5 -> Idle (0.0).
        warp.begin_arrival_flash(0.5);
        assert!(warp.is_active());
        assert_eq!(warp.tunnel_alpha(), 0.0);
        assert!((warp.arrival_flash_alpha() - 1.0).abs() < 1e-5);

        warp.advance(0.25);
        assert!((warp.arrival_flash_alpha() - 0.5).abs() < 1e-5);

        warp.advance(0.25);
        assert!(warp.is_idle());
        assert_eq!(warp.arrival_flash_alpha(), 0.0);

        // Non-finite or non-positive durations fall back to finite defaults cleanly.
        warp.start_warp(req.clone(), f32::NAN);
        assert_eq!(warp.tunnel_alpha(), 0.0);
        warp.advance(DEFAULT_WARP_TUNNEL_IN_SECS * 0.5);
        assert!((warp.tunnel_alpha() - 0.5).abs() < 1e-4);
        warp.cancel();
        assert!(warp.is_idle());

        warp.begin_arrival_flash(-2.0);
        assert!((warp.arrival_flash_alpha() - 1.0).abs() < 1e-5);
        warp.advance(DEFAULT_WARP_ARRIVAL_FLASH_SECS);
        assert!(warp.is_idle());

        // Manually constructed NaN / zero-duration states never return NaN or out-of-range alphas.
        let corrupt_tunnel = FastTravelWarpState::WarpTunnelIn {
            elapsed_s: f32::NAN,
            duration_s: 0.0,
            request: req.clone(),
        };
        assert_eq!(corrupt_tunnel.tunnel_alpha(), 0.0);
        assert!(corrupt_tunnel.tunnel_alpha().is_finite());

        let corrupt_flash = FastTravelWarpState::ArrivalFlash {
            elapsed_s: f32::INFINITY,
            duration_s: f32::NAN,
        };
        assert_eq!(corrupt_flash.arrival_flash_alpha(), 0.0);
        assert!(corrupt_flash.arrival_flash_alpha().is_finite());
    }

    #[test]
    fn discover_installed_travel_destinations_sorted_places_sanctuary_first_and_filters_menus() {
        let uniq = format!(
            "ow_fast_travel_sorted_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).expect("create synthetic cooked_dir");

        for map_file in [
            "ZebraRidge_P.upk",
            "AlphaBasin_P.upk",
            "Sanctuary_P.upk",
            "Menumap.upk",
            "Menumap_P.upk",
            "FakeEntry.upk",
            "FakeEntry_P.upk",
            "SouthernShelf_P.upk",
            "Glacial_P.upk",
        ] {
            std::fs::write(dir.join(map_file), b"SYNTH_UPK").expect("write synth map");
        }

        let sorted_a = discover_installed_travel_destinations_sorted(&dir);
        let sorted_b = discover_installed_travel_destinations_sorted(&dir);
        assert_eq!(sorted_a, sorted_b, "sorted discovery must be deterministic");

        // Menumap / FakeEntry must be filtered out completely.
        for d in &sorted_a {
            assert!(
                !is_non_playable_menu_map(&d.map_package_name),
                "menu map should have been filtered: {d:?}"
            );
            assert!(
                !is_non_playable_menu_map(&d.station_id),
                "menu station should have been filtered: {d:?}"
            );
        }

        let names: Vec<&str> = sorted_a.iter().map(|d| d.display_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Sanctuary",
                "Alpha Basin",
                "Glacial",
                "Southern Shelf",
                "Zebra Ridge",
            ],
            "Sanctuary must sort strictly first, followed alphabetically by display name"
        );

        // Missing directory returns empty without panicking.
        let missing = dir.join("does_not_exist");
        assert!(discover_installed_travel_destinations_sorted(&missing).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_discovers_installed_fast_travel_destinations() {
        let cooked = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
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

        let destinations = discover_installed_travel_destinations(&cooked, "Sanctuary_P");
        let destinations_repeat = discover_installed_travel_destinations(&cooked, "sanctuary_p.upk");
        assert_eq!(
            destinations, destinations_repeat,
            "real-install discovery must be deterministic"
        );

        println!(
            "real_install_discovers_installed_fast_travel_destinations: resolved {} destinations from {}",
            destinations.len(),
            cooked.display()
        );
        for d in &destinations {
            assert!(d.installed, "discovered destination must be installed: {d:?}");
            let upk = d.upk_path.as_ref().expect("upk_path must be Some");
            assert!(upk.is_file(), "upk_path must exist on disk: {}", upk.display());
            println!(
                "  station_id={:<22} display={:<36} map={:<22} current={}",
                d.station_id, d.display_name, d.map_package_name, d.is_current_map
            );
        }

        // Must discover multiple installed base-game maps (Startup.upk + *_P.upk).
        assert!(
            destinations.len() >= 20,
            "expected at least 20 installed destinations, got {}",
            destinations.len()
        );

        // Verify Sanctuary, Southern Shelf, Three Horns Divide, and Windshear Waste (Glacial_P).
        let sanctuary = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case("Sanctuary_P"))
            .expect("Sanctuary_P must be discovered");
        assert!(sanctuary.is_current_map, "Sanctuary_P must be marked is_current_map");

        let southern_shelf = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case("SouthernShelf_P"))
            .expect("SouthernShelf_P must be discovered");
        assert!(!southern_shelf.is_current_map);

        let three_horns_divide = destinations
            .iter()
            .find(|d| {
                d.map_package_name.eq_ignore_ascii_case("Ice_P")
                    || d.display_name.eq_ignore_ascii_case("Three Horns Divide")
            })
            .expect("Three Horns Divide (Ice_P) must be discovered");
        assert_eq!(three_horns_divide.map_package_name, "Ice_P");

        let windshear_waste = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case("Glacial_P"))
            .expect("Windshear Waste / Claptrap's Place (Glacial_P) must be discovered");
        assert_eq!(windshear_waste.map_package_name, "Glacial_P");

        // Verify resolve_travel_map_package & plan_fast_travel_transition on all 4 core destinations.
        let plan_same = plan_fast_travel_transition(
            "Sanctuary_P",
            "GD_FastTravelStations.Sanctuary",
            "Sanctuary",
            &cooked,
        )
        .expect("Sanctuary same-map plan");
        assert!(plan_same.is_same_map);
        assert_eq!(plan_same.target_map_name, "Sanctuary_P");

        for (loc_id, outpost, expected_map) in [
            ("GD_FastTravelStations.SouthernShelf", "SouthernShelf", "SouthernShelf_P"),
            ("GD_FastTravelStations.ThreeHornsDivide", "ThreeHornsDivide", "Ice_P"),
            ("GD_FastTravelStations.WindshearWaste", "WindshearWaste", "Glacial_P"),
        ] {
            let plan = plan_fast_travel_transition("Sanctuary_P", loc_id, outpost, &cooked)
                .unwrap_or_else(|e| panic!("plan for {loc_id} failed: {e}"));
            assert!(!plan.is_same_map);
            assert_eq!(plan.target_map_name, expected_map);
            assert!(plan.target_upk_path.is_file());
        }
    }

    #[test]
    fn opening_campaign_zones_progression_chain_and_invariants() {
        assert_eq!(OPENING_CAMPAIGN_ZONES.len(), 4);

        let winds = &OPENING_CAMPAIGN_ZONES[0];
        let shelf = &OPENING_CAMPAIGN_ZONES[1];
        let divide = &OPENING_CAMPAIGN_ZONES[2];
        let sanctuary = &OPENING_CAMPAIGN_ZONES[3];

        assert_eq!(winds.map_name, "Glacial_P");
        assert_eq!(winds.display_name, "Windshear Waste");
        assert_eq!(winds.recommended_level, 1);
        assert!(winds.is_combat_zone);
        assert!(!winds.supports_vehicles);
        assert!(!winds.has_catch_a_ride());
        assert_eq!(winds.prev_campaign_map, None);
        assert_eq!(winds.next_campaign_map, Some("SouthernShelf_P"));
        assert_eq!(winds.next_zone(), Some(shelf));
        assert_eq!(winds.prev_zone(), None);
        assert!(winds.linked_travel_maps.contains(&"SouthernShelf_P"));

        assert_eq!(shelf.map_name, "SouthernShelf_P");
        assert_eq!(shelf.display_name, "Southern Shelf");
        assert_eq!(shelf.recommended_level, 4);
        assert!(shelf.is_combat_zone);
        assert!(!shelf.supports_vehicles);
        assert_eq!(shelf.prev_campaign_map, Some("Glacial_P"));
        assert_eq!(shelf.next_campaign_map, Some("Ice_P"));
        assert_eq!(shelf.prev_zone(), Some(winds));
        assert_eq!(shelf.next_zone(), Some(divide));
        assert!(shelf.linked_travel_maps.contains(&"Glacial_P"));
        assert!(shelf.linked_travel_maps.contains(&"Ice_P"));
        assert!(shelf.linked_travel_maps.contains(&"Sanctuary_P"));

        assert_eq!(divide.map_name, "Ice_P");
        assert_eq!(divide.display_name, "Three Horns - Divide");
        assert_eq!(divide.recommended_level, 7);
        assert!(divide.is_combat_zone);
        assert!(divide.supports_vehicles);
        assert!(divide.has_catch_a_ride());
        assert_eq!(divide.prev_campaign_map, Some("SouthernShelf_P"));
        assert_eq!(divide.next_campaign_map, Some("Sanctuary_P"));
        assert_eq!(divide.prev_zone(), Some(shelf));
        assert_eq!(divide.next_zone(), Some(sanctuary));
        assert!(divide.linked_travel_maps.contains(&"SouthernShelf_P"));
        assert!(divide.linked_travel_maps.contains(&"Sanctuary_P"));

        assert_eq!(sanctuary.map_name, "Sanctuary_P");
        assert_eq!(sanctuary.display_name, "Sanctuary");
        assert!(!sanctuary.is_combat_zone);
        assert!(!sanctuary.supports_vehicles);
        assert_eq!(sanctuary.prev_campaign_map, Some("Ice_P"));
        assert_eq!(sanctuary.next_campaign_map, None);
        assert_eq!(sanctuary.prev_zone(), Some(divide));
        assert_eq!(sanctuary.next_zone(), None);
        assert!(sanctuary.linked_travel_maps.contains(&"Ice_P"));
        assert!(sanctuary.linked_travel_maps.contains(&"SouthernShelf_P"));
        assert!(sanctuary.linked_travel_maps.contains(&"Glacial_P"));

        // Walk the full chain starting from Windshear Waste to Sanctuary.
        let mut walked = Vec::new();
        let mut cur = campaign_zone_for_map("GlacialIntro_P");
        while let Some(node) = cur {
            walked.push(node.map_name);
            cur = node.next_zone();
        }
        assert_eq!(
            walked,
            vec!["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"]
        );

        // Verify structural invariants on every node.
        let mut seen = DetMap::new();
        for node in OPENING_CAMPAIGN_ZONES {
            assert!(!node.map_name.is_empty());
            assert!(!node.display_name.is_empty());
            assert!(node.recommended_level >= 1);
            assert!(
                node.fallback_spawn_uu.iter().all(|v| v.is_finite()),
                "fallback_spawn_uu must be finite for {}",
                node.map_name
            );
            assert!(
                seen.insert(node.map_name, ()).is_none(),
                "duplicate campaign map_name: {}",
                node.map_name
            );
            for &linked in node.linked_travel_maps {
                assert!(
                    campaign_zone_for_map(linked).is_some(),
                    "linked map '{linked}' on {} must resolve to an opening campaign node",
                    node.map_name
                );
                assert!(is_known_map_zone(linked));
            }
            let atm = node.atmosphere_hint();
            for c in atm
                .ambient_tint
                .into_iter()
                .chain(atm.sun_tint)
                .chain(atm.fog_tint)
                .chain([atm.fog_density, atm.snowfall_intensity])
            {
                assert!(c.is_finite() && (0.0..=1.0).contains(&c));
            }
        }
    }

    #[test]
    fn campaign_zone_for_map_normalizes_case_suffix_and_aliases() {
        let cases: &[(&str, &str)] = &[
            ("Glacial_P", "Glacial_P"),
            ("glacial_p", "Glacial_P"),
            ("GLACIAL_P.UPK", "Glacial_P"),
            ("glacial", "Glacial_P"),
            ("GlacialIntro_P", "Glacial_P"),
            ("glacialintro_p.upk", "Glacial_P"),
            ("GlacialIntro", "Glacial_P"),
            ("WindshearWaste", "Glacial_P"),
            ("WindshearWaste_P", "Glacial_P"),
            ("Windshear Waste", "Glacial_P"),
            ("SouthernShelf_P", "SouthernShelf_P"),
            ("southernshelf", "SouthernShelf_P"),
            ("southernshelf_p.upk", "SouthernShelf_P"),
            ("GD_FastTravelStations.SouthernShelf", "SouthernShelf_P"),
            ("LiarsBerg", "SouthernShelf_P"),
            ("Liar's Berg", "SouthernShelf_P"),
            ("ThreeHornsDivide_P", "Ice_P"),
            ("threehornsdivide", "Ice_P"),
            ("ThreeHornsDivide_p.UPK", "Ice_P"),
            ("Three Horns - Divide", "Ice_P"),
            ("Ice_P", "Ice_P"),
            ("ice", "Ice_P"),
            ("IceEast_P", "Ice_P"),
            ("Sanctuary_P", "Sanctuary_P"),
            ("sanctuary", "Sanctuary_P"),
            ("SANCTUARY_P.UPK", "Sanctuary_P"),
            ("Sanctuary_P.UMAP", "Sanctuary_P"),
            ("Glacial_P.umap", "Glacial_P"),
            ("SouthernShelf_P.umap", "SouthernShelf_P"),
            ("SanctuaryAir", "Sanctuary_P"),
        ];

        for &(input, expected_map) in cases {
            let node = campaign_zone_for_map(input)
                .unwrap_or_else(|| panic!("expected campaign zone for '{input}'"));
            assert_eq!(node.map_name, expected_map, "input={input}");
        }

        // Unknown, empty, suffix-only, and non-ASCII inputs return None cleanly.
        for unknown in ["", "   ", "_P", ".upk", ".umap", "Dam_P", "Menumap", "SynthMap_P", "日本語_P"] {
            assert!(
                campaign_zone_for_map(unknown).is_none(),
                "expected None for '{unknown}'"
            );
        }
    }

    #[test]
    fn resolve_opening_combat_map_probes_temp_dir_case_insensitively() {
        let uniq = format!(
            "ow_opening_combat_map_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(uniq);
        let _ = std::fs::remove_dir_all(&root);

        // Missing directory returns None safely.
        assert_eq!(resolve_opening_combat_map(&root.join("missing")), None);
        assert_eq!(resolve_opening_intro_map(&root.join("missing")), None);

        // Empty directory returns None.
        let dir_empty = root.join("empty");
        std::fs::create_dir_all(&dir_empty).expect("create empty dir");
        assert_eq!(resolve_opening_combat_map(&dir_empty), None);
        assert_eq!(resolve_opening_intro_map(&dir_empty), None);

        // Lowercase glacial_p.upk resolves case-insensitively to "Glacial_P".
        let dir_glacial = root.join("glacial_only");
        std::fs::create_dir_all(&dir_glacial).expect("create glacial dir");
        std::fs::write(dir_glacial.join("glacial_p.upk"), b"SYNTH").expect("write glacial_p.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_glacial).as_deref(),
            Some("Glacial_P")
        );
        assert_eq!(
            resolve_opening_intro_map(&dir_glacial).as_deref(),
            Some("Glacial_P")
        );

        // GlacialIntro_P.upk takes priority over Glacial_P.upk when SouthernShelf_P.upk is absent.
        let dir_intro = root.join("intro_and_glacial");
        std::fs::create_dir_all(&dir_intro).expect("create intro dir");
        std::fs::write(dir_intro.join("Glacial_P.upk"), b"SYNTH").expect("write Glacial_P.upk");
        std::fs::write(dir_intro.join("glacialintro_p.upk"), b"SYNTH")
            .expect("write glacialintro_p.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_intro).as_deref(),
            Some("GlacialIntro_P")
        );
        assert_eq!(
            resolve_opening_intro_map(&dir_intro).as_deref(),
            Some("GlacialIntro_P")
        );

        // When SouthernShelf_P.upk and Glacial_P.upk both exist:
        // - resolve_opening_combat_map picks "SouthernShelf_P"
        // - resolve_opening_intro_map picks "Glacial_P"
        let dir_both = root.join("both");
        std::fs::create_dir_all(&dir_both).expect("create both dir");
        std::fs::write(dir_both.join("southernshelf_p.upk"), b"SYNTH")
            .expect("write southernshelf_p.upk");
        std::fs::write(dir_both.join("Glacial_P.upk"), b"SYNTH").expect("write Glacial_P.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_both).as_deref(),
            Some("SouthernShelf_P")
        );
        assert_eq!(
            resolve_opening_intro_map(&dir_both).as_deref(),
            Some("Glacial_P")
        );

        // A subdirectory mistakenly named SouthernShelf_P.upk is ignored in favor of real file Glacial_P.upk.
        let dir_subdir = root.join("subdir_guard");
        std::fs::create_dir_all(dir_subdir.join("SouthernShelf_P.upk")).expect("create fake dir");
        std::fs::write(dir_subdir.join("Glacial_P.upk"), b"SYNTH").expect("write Glacial_P.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_subdir).as_deref(),
            Some("Glacial_P")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn map_zone_profile_invariants_across_opening_zones_and_all_biomes() {
        // Opening zone alias parity on MapZoneProfile.
        let glacial_intro = map_zone_profile_for("GlacialIntro_P");
        assert_eq!(glacial_intro.map_stem, "Glacial_P");
        assert_eq!(glacial_intro.display_name, "Windshear Waste");
        assert_eq!(glacial_intro.biome, MapBiomeKind::GlacialSnow);
        assert!(!glacial_intro.is_safe_hub);
        assert!(!glacial_intro.supports_vehicles);
        assert!(glacial_intro
            .linked_travel_maps
            .iter()
            .any(|m| m == "SouthernShelf_P"));

        let shelf = map_zone_profile_for("SouthernShelf_P");
        assert_eq!(shelf.biome, MapBiomeKind::GlacialSnow);
        assert!(!shelf.supports_vehicles);
        assert!(shelf.linked_travel_maps.iter().any(|m| m == "Glacial_P"));
        assert!(shelf.linked_travel_maps.iter().any(|m| m == "Ice_P"));
        assert!(shelf.linked_travel_maps.iter().any(|m| m == "Sanctuary_P"));

        let divide = map_zone_profile_for("ThreeHornsDivide_P");
        assert_eq!(divide.map_stem, "Ice_P");
        assert!(divide.supports_vehicles);
        assert!(divide.linked_travel_maps.iter().any(|m| m == "SouthernShelf_P"));
        assert!(divide.linked_travel_maps.iter().any(|m| m == "Sanctuary_P"));

        let sanctuary = map_zone_profile_for("Sanctuary_P");
        assert!(sanctuary.is_safe_hub);
        assert!(!sanctuary.supports_vehicles);
        assert!(sanctuary.linked_travel_maps.iter().any(|m| m == "Ice_P"));
        assert!(sanctuary
            .linked_travel_maps
            .iter()
            .any(|m| m == "SouthernShelf_P"));
        assert!(sanctuary.linked_travel_maps.iter().any(|m| m == "Glacial_P"));

        // Every MapBiomeKind has valid labels and bounded linear atmosphere hints.
        for biome in [
            MapBiomeKind::SanctuaryHub,
            MapBiomeKind::GlacialSnow,
            MapBiomeKind::Tundra,
            MapBiomeKind::AridBadlands,
            MapBiomeKind::Industrial,
            MapBiomeKind::CaveFacility,
            MapBiomeKind::FrontEnd,
        ] {
            assert!(!biome.label().is_empty());
            let atm = biome.atmosphere_hint();
            for c in atm
                .ambient_tint
                .into_iter()
                .chain(atm.sun_tint)
                .chain(atm.fog_tint)
                .chain([atm.fog_density, atm.snowfall_intensity])
            {
                assert!(
                    c.is_finite() && (0.0..=1.0).contains(&c),
                    "biome {biome:?} atmosphere value out of [0,1]: {c}"
                );
            }
        }
        assert!(MapBiomeKind::GlacialSnow.atmosphere_hint().snowfall_intensity > 0.0);
        assert_eq!(
            MapBiomeKind::SanctuaryHub.atmosphere_hint().snowfall_intensity,
            0.0
        );

        // Every spec in KNOWN_MAP_ZONE_SPECS satisfies profile invariants.
        for spec in KNOWN_MAP_ZONE_SPECS {
            let profile = map_zone_profile_for(spec.map_stem);
            assert_eq!(profile.map_stem, spec.map_stem);
            assert!(!profile.display_name.is_empty());
            assert!(profile.recommended_level >= 1);
            assert!(!profile.default_music_track_hint.is_empty());
            assert_eq!(
                profile.is_safe_hub,
                profile.default_enemy_archetype_hint.is_none(),
                "safe hubs must have no enemy hint and combat maps must have one: {}",
                profile.map_stem
            );
            for linked in &profile.linked_travel_maps {
                assert!(
                    is_known_map_zone(linked),
                    "linked map '{linked}' in {} must be a known zone",
                    profile.map_stem
                );
            }
        }
    }

    #[test]
    #[ignore = "needs installed Borderlands 2 CookedPCConsole"]
    fn opening_combat_maps_load_cleanly_on_installed_bl2() {
        use crate::lighting::SceneLights;
        use crate::material::MaterialLibrary;
        use crate::movement::mover::{MoveInput, Physics};
        use crate::movement::sanctuary;
        use ow_assets::scene::{Scene as AssetsScene, SceneAssets};
        use ow_core::{PackageName, ParityMode};
        use ow_defs::identity::IdentityPolicy;

        let Some(cooked) = ["BL2_DIR", "OW_BL2_ROOT", "OPENWILLOW_BL2"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find_map(|r| ow_core::install::cooked_folder(Path::new(&r)).ok().flatten())
            .or_else(|| {
                [
                    r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                    r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                    r"C:\SteamLibrary\steamapps\common\Borderlands 2",
                ]
                .into_iter()
                .find_map(|root| ow_core::install::cooked_folder(Path::new(root)).ok().flatten())
            })
        else {
            eprintln!("skipping opening_combat_maps_load_cleanly_on_installed_bl2: no BL2 CookedPCConsole found");
            return;
        };

        let resolved_combat = resolve_opening_combat_map(&cooked)
            .expect("resolve_opening_combat_map must find an installed opening combat map");
        let resolved_intro = resolve_opening_intro_map(&cooked)
            .expect("resolve_opening_intro_map must find an installed opening intro map");
        println!(
            "# PHASE-B1-OPENING-MAPS real-install audit (cooked: {})",
            cooked.display()
        );
        println!(
            "  resolve_opening_combat_map='{}', resolve_opening_intro_map='{}'",
            resolved_combat, resolved_intro
        );

        let glacial_map = ["GlacialIntro_P", "Glacial_P"]
            .into_iter()
            .find_map(|stem| {
                ow_core::install::resolve(&cooked, &format!("{stem}.upk"))
                    .ok()
                    .flatten()
                    .filter(|p| p.is_file())
                    .map(|p| (stem.to_string(), p))
            })
            .expect("neither GlacialIntro_P.upk nor Glacial_P.upk found in CookedPCConsole");

        let shelf_path = ow_core::install::resolve(&cooked, "SouthernShelf_P.upk")
            .ok()
            .flatten()
            .filter(|p| p.is_file())
            .expect("SouthernShelf_P.upk not found in CookedPCConsole");
        let shelf_map = ("SouthernShelf_P".to_string(), shelf_path);

        for (map_name, upk_path) in [glacial_map, shelf_map] {
            let zone = campaign_zone_for_map(&map_name)
                .unwrap_or_else(|| panic!("{map_name}: missing CampaignZoneNode"));
            assert!(zone.is_combat_zone, "{map_name}: expected combat zone");
            let profile = map_zone_profile_for(&map_name);
            assert!(!profile.is_safe_hub, "{map_name}: expected non-safe-hub");
            assert_eq!(profile.biome, MapBiomeKind::GlacialSnow);

            // 1. Direct load through ow_assets::scene::Scene::load.
            let direct_placements = {
                let mut defs = DefStore::open(
                    cooked.clone(),
                    IdentityPolicy::FirstInScanOrder,
                    ParityMode::Off,
                )
                .unwrap_or_else(|e| panic!("{map_name}: DefStore::open failed: {e}"));
                let mut space = ObjectSpace::new();
                let assets = SceneAssets::new(cooked.clone());
                let pkg_name = PackageName::parse(&map_name)
                    .unwrap_or_else(|e| panic!("{map_name}: PackageName::parse failed: {e:?}"));
                let direct_scene = AssetsScene::load(&mut defs, &mut space, &assets, &pkg_name)
                    .unwrap_or_else(|e| panic!("{map_name}: Scene::load failed: {e}"));
                assert!(
                    !direct_scene.placements.is_empty(),
                    "{map_name}: Scene::load produced 0 placements"
                );
                direct_scene.placements.len()
            };

            // 2. Full play load (scene + collision) through movement::sanctuary::load_for_play_at.
            let loaded = sanctuary::load_for_play_at(&cooked, &map_name, Some(&upk_path))
                .unwrap_or_else(|e| panic!("{map_name}: load_for_play_at failed: {e}"));
            let sanctuary::Loaded {
                scene,
                mut defs,
                mut space,
                collision,
                ..
            } = loaded;

            let summary = scene.summary();
            assert!(
                summary.placements > 0,
                "{map_name}: expected > 0 placements, got 0"
            );
            let non_synthesized_placements = scene
                .placements
                .keys()
                .filter(|k| k.export > 0)
                .count();
            assert_eq!(
                non_synthesized_placements,
                direct_placements,
                "{map_name}: Scene::load and load_for_play_at non-synthesized placement counts must match"
            );
            assert!(
                scene.placements.len() >= direct_placements,
                "{map_name}: load_for_play_at must not drop Scene::load placements"
            );

            // 3. Collision brushes & walkable spawn via sanctuary::spawn (plus Fast Travel exit check).
            let brushes = collision.world.brushes();
            let brush_count = brushes.len();
            assert!(
                brush_count > 0,
                "{map_name}: expected > 0 collision brushes, got 0"
            );
            let mut col_min_z = f64::INFINITY;
            let mut col_max_z = f64::NEG_INFINITY;
            for b in brushes {
                col_min_z = col_min_z.min(b.lo[2]);
                col_max_z = col_max_z.max(b.hi[2]);
            }
            let mut spawn_log = String::new();
            let mut mover = sanctuary::spawn(&scene, &collision.world, &mut spawn_log)
                .unwrap_or_else(|e| panic!("{map_name}: sanctuary::spawn failed: {e}"));
            assert!(
                mover.location.iter().all(|v| v.is_finite()),
                "{map_name}: non-finite spawn location {:?}",
                mover.location
            );
            let initial_spawn = mover.location;
            assert!(
                initial_spawn[2] >= col_min_z - 2048.0 && initial_spawn[2] <= col_max_z + 2048.0,
                "{map_name}: spawn Z {} outside collision Z [{}, {}]",
                initial_spawn[2],
                col_min_z,
                col_max_z
            );
            let dt = sanctuary::walk_dt();
            let idle = MoveInput::default();
            let mut settled_tick: Option<u32> = None;
            for tick in 1..=180u32 {
                let _ = mover.tick(&collision.world, &idle, dt);
                assert!(
                    mover.location.iter().all(|v| v.is_finite()),
                    "{map_name}: mover became non-finite on tick {tick}"
                );
                if mover.physics == Physics::Walking && settled_tick.is_none() {
                    settled_tick = Some(tick);
                    break;
                }
            }

            // 4. Materials & SceneLights.
            let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
            assert!(
                !library.materials.is_empty(),
                "{map_name}: expected > 0 materials, got 0"
            );
            let lights = SceneLights::read(&mut defs, &mut space, &scene);
            let total_lights = usize::from(lights.sun.is_some())
                + usize::from(lights.sky.is_some())
                + lights.dynamic_lights.len();
            assert!(
                total_lights > 0,
                "{map_name}: expected > 0 lights (sun/sky/dynamic), got 0"
            );

            // 5. Fast Travel & New-U checkpoint stations + Fast Travel exit walkable settle check.
            let ft_state = FastTravelStationsState::load_from_scene(&scene, &mut defs, &mut space)
                .unwrap_or_else(|e| panic!("{map_name}: FastTravelStationsState failed: {e}"));
            let ft_interactive = ft_state
                .stations()
                .iter()
                .filter(|s| s.kind == TravelStationKind::FastTravel)
                .count();
            let ft_checkpoints = ft_state
                .stations()
                .iter()
                .filter(|s| s.kind == TravelStationKind::ResurrectCheckpoint)
                .count();
            let ft_exits: usize = ft_state
                .stations()
                .iter()
                .map(|s| s.exit_points.len())
                .sum();

            let mut ft_exit_settled_tick: Option<u32> = None;
            if let Some((exit_loc, exit_yaw_deg)) = ft_state.initial_spawn_exit_point() {
                use crate::movement::mover::{MovementParams, Mover};
                let yaw_units = trunc_i32_f64((f64::from(exit_yaw_deg) / 360.0) * 65536.0);
                let mut ft_mover = Mover::spawn(
                    MovementParams::maya(),
                    [
                        f64::from(exit_loc[0]),
                        f64::from(exit_loc[1]),
                        f64::from(exit_loc[2]),
                    ],
                    Rotator {
                        pitch: 0,
                        yaw: yaw_units,
                        roll: 0,
                    },
                );
                let _ = ft_mover.lift_out_of_solid(&collision.world);
                for tick in 1..=180u32 {
                    let _ = ft_mover.tick(&collision.world, &idle, dt);
                    assert!(
                        ft_mover.location.iter().all(|v| v.is_finite()),
                        "{map_name}: Fast Travel exit mover became non-finite on tick {tick}"
                    );
                    if ft_mover.physics == Physics::Walking && ft_exit_settled_tick.is_none() {
                        ft_exit_settled_tick = Some(tick);
                        break;
                    }
                }
            }
            assert!(
                settled_tick.is_some() || ft_exit_settled_tick.is_some(),
                "{map_name}: neither PlayerStart nor FastTravelStation exit settled onto a walkable surface within 180 ticks"
            );

            println!(
                "  map={map_name} ({}) | levels={} | placements={} (drawn={}, hidden={}) | meshes={} (decoded={}) | player_starts={} | collision_brushes={} (hulls={}, per_poly={}, bsp={}, terrain={}) | spawn=[{}, {}, {}] settled_tick={:?} final_z={} ft_exit_settled_tick={:?} | materials={} | lights={} (sun={}, sky={}, dynamic={}) | fast_travel={} (interactive={}, checkpoints={}, exits={})",
                zone.display_name,
                scene.levels.len(),
                summary.placements,
                summary.placements - summary.hidden,
                summary.hidden,
                summary.meshes,
                summary.meshes_decoded,
                scene.player_starts.len(),
                brush_count,
                collision.census.body_hulls,
                collision.census.per_poly_brushes,
                collision.census.bsp_brushes,
                collision.census.terrain_brushes,
                ow_core::fmt::fmt_f(initial_spawn[0], 1),
                ow_core::fmt::fmt_f(initial_spawn[1], 1),
                ow_core::fmt::fmt_f(initial_spawn[2], 1),
                settled_tick,
                ow_core::fmt::fmt_f(mover.location[2], 1),
                ft_exit_settled_tick,
                library.materials.len(),
                total_lights,
                lights.sun.is_some(),
                lights.sky.is_some(),
                lights.dynamic_lights.len(),
                ft_state.stations().len(),
                ft_interactive,
                ft_checkpoints,
                ft_exits,
            );
        }

        // Verify opening campaign Fast Travel transition chain on installed CookedPCConsole.
        for (from_map, to_loc, to_outpost, expected_target) in [
            ("Glacial_P", "GD_FastTravelStations.SouthernShelf", "SouthernShelf", "SouthernShelf_P"),
            ("SouthernShelf_P", "GD_FastTravelStations.ThreeHornsDivide", "ThreeHornsDivide", "Ice_P"),
            ("Ice_P", "GD_FastTravelStations.Sanctuary", "Sanctuary", "Sanctuary_P"),
        ] {
            let plan = plan_fast_travel_transition(from_map, to_loc, to_outpost, &cooked)
                .unwrap_or_else(|e| panic!("transition {from_map} -> {expected_target} failed: {e}"));
            assert!(!plan.is_same_map);
            assert_eq!(plan.target_map_name, expected_target);
            assert!(plan.target_upk_path.is_file());
        }
    }

    #[test]
    #[ignore = "heavy: sweeps all installed Borderlands 2 maps"]
    fn audit_all_installed_bl2_maps_breadth() {
        use std::collections::BTreeMap;
        use std::panic::{AssertUnwindSafe, catch_unwind};
        use std::time::Instant;

        use crate::lighting::SceneLights;
        use crate::material::MaterialLibrary;
        use crate::movement::level::{self, CollisionOptions};
        use crate::movement::mover::{MoveInput, MovementParams, Mover, Physics};
        use crate::movement::sanctuary;
        use ow_assets::scene::{Scene as AssetsScene, SceneAssets};
        use ow_core::{PackageName, ParityMode};
        use ow_defs::identity::IdentityPolicy;
        use ow_package::store::PackageStore;

        #[derive(Debug, Clone)]
        struct DiscoveredMap {
            category: String,
            is_dlc: bool,
            is_special_menu_entry: bool,
            stem: String,
            upk_path: PathBuf,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        enum WalkableSpawn {
            PlayerStart,
            FastTravelExit,
            Falling,
            NoSpawn,
        }

        impl WalkableSpawn {
            const fn label(self) -> &'static str {
                match self {
                    WalkableSpawn::PlayerStart => "PlayerStart",
                    WalkableSpawn::FastTravelExit => "FastTravelExit",
                    WalkableSpawn::Falling => "Falling",
                    WalkableSpawn::NoSpawn => "NoSpawn",
                }
            }
        }

        #[derive(Debug, Clone)]
        enum LoadOutcome {
            Ok(Box<MapMetrics>),
            Err(String),
            Panic(String),
        }

        #[derive(Debug, Clone)]
        struct MapMetrics {
            levels: usize,
            placements: usize,
            hidden: usize,
            meshes_total: usize,
            meshes_decoded: usize,
            meshes_not_yet: usize,
            meshes_refused: usize,
            player_starts: usize,
            brushes: usize,
            body_hulls: usize,
            per_poly_brushes: usize,
            bsp_brushes: usize,
            terrain_brushes: usize,
            walkable_spawn: WalkableSpawn,
            ps_settled_tick: Option<u32>,
            ft_settled_tick: Option<u32>,
            materials: usize,
            material_errors: usize,
            textures_total: usize,
            textures_missing_holder: usize,
            has_sun: bool,
            has_sky: bool,
            dynamic_lights: usize,
            ft_interactive: usize,
            ft_checkpoints: usize,
            ft_exits: usize,
            ft_error: Option<String>,
            is_known_zone: bool,
            biome_label: &'static str,
            gaps: BTreeMap<(String, String), usize>,
        }

        #[derive(Debug, Clone)]
        struct AuditRow {
            entry: DiscoveredMap,
            elapsed_ms: u128,
            outcome: LoadOutcome,
        }

        fn is_upk_or_umap(path: &Path) -> bool {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("upk") || ext.eq_ignore_ascii_case("umap"))
        }

        fn is_special_menu_entry_name(file_name: &str) -> bool {
            file_name.eq_ignore_ascii_case("Menumap.upk")
                || file_name.eq_ignore_ascii_case("FakeEntry.upk")
                || file_name.eq_ignore_ascii_case("ExampleEntry.upk")
        }

        fn is_persistent_map_name(file_name: &str) -> bool {
            let lower = file_name.to_ascii_lowercase();
            lower.ends_with("_p.upk") || lower.ends_with("_p.umap")
        }

        fn collect_dlc_files(
            dir: &Path,
            category: &str,
            total_packages: &mut usize,
            maps: &mut Vec<DiscoveredMap>,
        ) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort_by(|a, b| {
                a.to_string_lossy()
                    .to_ascii_lowercase()
                    .cmp(&b.to_string_lossy().to_ascii_lowercase())
            });
            for path in paths {
                if path.is_dir() {
                    collect_dlc_files(&path, category, total_packages, maps);
                } else if path.is_file() && is_upk_or_umap(&path) {
                    *total_packages += 1;
                    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if is_persistent_map_name(file_name) {
                        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                            continue;
                        };
                        maps.push(DiscoveredMap {
                            category: category.to_string(),
                            is_dlc: true,
                            is_special_menu_entry: false,
                            stem: stem.to_string(),
                            upk_path: path,
                        });
                    }
                }
            }
        }

        fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
            if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            }
        }

        let Some(cooked) = ["BL2_DIR", "OW_BL2_ROOT", "OPENWILLOW_BL2"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find_map(|r| ow_core::install::cooked_folder(Path::new(&r)).ok().flatten())
            .or_else(|| {
                [
                    r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                    r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                    r"C:\SteamLibrary\steamapps\common\Borderlands 2",
                ]
                .into_iter()
                .find_map(|root| ow_core::install::cooked_folder(Path::new(root)).ok().flatten())
            })
        else {
            eprintln!("skipping audit_all_installed_bl2_maps_breadth: no BL2 CookedPCConsole found");
            return;
        };

        let bl2_root = cooked.parent().and_then(Path::parent).map(Path::to_path_buf);

        // 1. Discover base CookedPCConsole persistent + menu/entry maps and count skipped non-map packages.
        let mut base_total_packages = 0usize;
        let mut base_maps: Vec<DiscoveredMap> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&cooked) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort_by(|a, b| {
                a.to_string_lossy()
                    .to_ascii_lowercase()
                    .cmp(&b.to_string_lossy().to_ascii_lowercase())
            });
            for path in paths {
                if !path.is_file() || !is_upk_or_umap(&path) {
                    continue;
                }
                base_total_packages += 1;
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let special = is_special_menu_entry_name(file_name);
                if is_persistent_map_name(file_name) || special {
                    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    base_maps.push(DiscoveredMap {
                        category: "Base".to_string(),
                        is_dlc: false,
                        is_special_menu_entry: special,
                        stem: stem.to_string(),
                        upk_path: path,
                    });
                }
            }
        }
        base_maps.sort_by(|a, b| {
            a.stem
                .to_ascii_lowercase()
                .cmp(&b.stem.to_ascii_lowercase())
                .then_with(|| a.stem.cmp(&b.stem))
        });
        let base_skipped_non_map = base_total_packages.saturating_sub(base_maps.len());

        // 2. Discover DLC persistent maps under `<BL2_ROOT>/DLC/<DlcName>/**` if present.
        let mut dlc_total_packages = 0usize;
        let mut dlc_maps: Vec<DiscoveredMap> = Vec::new();
        let mut dlc_packs_with_maps: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(root) = bl2_root.as_ref() {
            let dlc_dir = root.join("DLC");
            if dlc_dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dlc_dir)
            {
                let mut pack_dirs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                pack_dirs.sort_by(|a, b| {
                    a.file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                        .cmp(&b.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
                });
                for pack_dir in pack_dirs {
                    let Some(pack_name) = pack_dir.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let category = format!("DLC/{pack_name}");
                    let before = dlc_maps.len();
                    collect_dlc_files(&pack_dir, &category, &mut dlc_total_packages, &mut dlc_maps);
                    let found = dlc_maps.len().saturating_sub(before);
                    if found > 0 {
                        dlc_packs_with_maps.insert(category, found);
                    }
                }
            }
        }
        dlc_maps.sort_by(|a, b| {
            a.category
                .to_ascii_lowercase()
                .cmp(&b.category.to_ascii_lowercase())
                .then_with(|| a.stem.to_ascii_lowercase().cmp(&b.stem.to_ascii_lowercase()))
                .then_with(|| a.stem.cmp(&b.stem))
        });
        let dlc_skipped_non_map = dlc_total_packages.saturating_sub(dlc_maps.len());

        let mut all_maps = Vec::with_capacity(base_maps.len() + dlc_maps.len());
        all_maps.extend(base_maps);
        all_maps.extend(dlc_maps);

        let sweep_start = Instant::now();

        // 3. Build warm PackageStore templates (zero loaded Arc<Package> buffers; global index warmed once).
        let base_warm_start = Instant::now();
        let mut base_store_template =
            PackageStore::open(cooked.clone()).expect("open base CookedPCConsole PackageStore");
        let _ = base_store_template.global_candidates("Engine.Object");
        let base_warm_ms = base_warm_start.elapsed().as_millis();
        assert_eq!(
            base_store_template.loaded_count(),
            0,
            "base PackageStore template must retain 0 loaded packages after global index warmup"
        );

        let (dlc_store_template, dlc_warm_ms) = if all_maps.iter().any(|m| m.is_dlc) {
            if let Some(root) = bl2_root.as_ref() {
                let start = Instant::now();
                let mut store =
                    PackageStore::open(root.clone()).expect("open BL2 root PackageStore for DLC maps");
                let _ = store.global_candidates("Engine.Object");
                let ms = start.elapsed().as_millis();
                assert_eq!(
                    store.loaded_count(),
                    0,
                    "DLC PackageStore template must retain 0 loaded packages after global index warmup"
                );
                (Some(store), ms)
            } else {
                (None, 0)
            }
        } else {
            (None, 0)
        };

        println!("# PHASE-5-80-MAP-AUDIT: Automated Breadth Audit Across Installed Borderlands 2 Maps");
        println!(
            "  packages_scanned: base={} (maps={}, skipped_non_map={}) | dlc={} (maps={}, skipped_non_map={}) | total_maps={}",
            base_total_packages,
            all_maps.iter().filter(|m| !m.is_dlc).count(),
            base_skipped_non_map,
            dlc_total_packages,
            all_maps.iter().filter(|m| m.is_dlc).count(),
            dlc_skipped_non_map,
            all_maps.len()
        );
        println!(
            "  store_warmup_ms: base_cooked={} (indexed={}), dlc_root={} (indexed={})",
            base_warm_ms,
            base_store_template.indexed_package_count(),
            dlc_warm_ms,
            dlc_store_template
                .as_ref()
                .map_or(0, PackageStore::indexed_package_count)
        );
        println!(
            "{:<14} | {:<26} | {:<5} | {:>6} | {:>3} | {:>6} | {:>7} | {:>2} | {:>6} | {:<14} | {:>4} | {:>4} | {:<10} | {:<7} | {:<5}",
            "Category",
            "Map",
            "Load",
            "ms",
            "Lvl",
            "Places",
            "MeshDec",
            "PS",
            "Brush",
            "WalkableSpawn",
            "Mats",
            "TexM",
            "Lights",
            "FT(I/C)",
            "Known"
        );

        let mut rows: Vec<AuditRow> = Vec::with_capacity(all_maps.len());
        let dt = sanctuary::walk_dt();
        let idle = MoveInput::default();

        for entry in all_maps {
            let map_start = Instant::now();
            let store = if entry.is_dlc {
                dlc_store_template
                    .as_ref()
                    .unwrap_or(&base_store_template)
                    .preview_clone()
            } else {
                base_store_template.preview_clone()
            };
            let cooked_for_assets = cooked.clone();
            let stem_for_run = entry.stem.clone();
            let upk_for_run = entry.upk_path.clone();

            let caught = catch_unwind(AssertUnwindSafe(move || -> Result<MapMetrics, String> {
                let mut defs = DefStore::new(store, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
                let mut space = ObjectSpace::new();
                let assets = SceneAssets::new(cooked_for_assets);
                let pkg_name = PackageName::parse(&stem_for_run)
                    .map_err(|e| format!("PackageName::parse: {e:?}"))?;

                let scene = AssetsScene::load_at(
                    &mut defs,
                    &mut space,
                    &assets,
                    &pkg_name,
                    Some(&upk_for_run),
                )
                .map_err(|e| e.to_string())?;

                let summary = scene.summary();
                let col_opts = CollisionOptions::full_play(sanctuary::landed_excluded_levels(&stem_for_run));
                let collision = level::build_with_options(&scene, &mut defs, &mut space, &col_opts);
                let brushes = collision.world.brushes().len();

                let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
                let materials = library.materials.len();
                let material_errors = library.materials.values().filter(|m| m.error.is_some()).count();
                let mut tex_holders: BTreeMap<String, bool> = BTreeMap::new();
                for (path, tex) in scene.textures.iter() {
                    tex_holders.insert(path.clone(), tex.holder.is_some());
                }
                for (path, tex) in library.textures.iter() {
                    tex_holders
                        .entry(path.clone())
                        .and_modify(|has| *has |= tex.holder.is_some())
                        .or_insert(tex.holder.is_some());
                }
                let textures_total = tex_holders.len();
                let textures_missing_holder = tex_holders.values().filter(|&&has| !has).count();

                let lights = SceneLights::read(&mut defs, &mut space, &scene);
                let has_sun = lights.sun.is_some();
                let has_sky = lights.sky.is_some();
                let dynamic_lights = lights.dynamic_lights.len();

                let (ft_interactive, ft_checkpoints, ft_exits, ft_exit_point, ft_error) =
                    match FastTravelStationsState::load_from_scene(&scene, &mut defs, &mut space) {
                        Ok(ft) => {
                            let interactive = ft
                                .stations()
                                .iter()
                                .filter(|s| s.kind == TravelStationKind::FastTravel)
                                .count();
                            let checkpoints = ft
                                .stations()
                                .iter()
                                .filter(|s| s.kind == TravelStationKind::ResurrectCheckpoint)
                                .count();
                            let exits: usize = ft.stations().iter().map(|s| s.exit_points.len()).sum();
                            let exit_pt = ft.initial_spawn_exit_point();
                            (interactive, checkpoints, exits, exit_pt, None)
                        }
                        Err(e) => (0, 0, 0, None, Some(e.to_string())),
                    };

                // Test PlayerStart spawn settlement within 180 ticks.
                let mut spawn_log = String::new();
                let mut ps_settled_tick: Option<u32> = None;
                if let Ok(mut mover) = sanctuary::spawn(&scene, &collision.world, &mut spawn_log)
                    && mover.location.iter().all(|v| v.is_finite())
                {
                    for tick in 1..=180u32 {
                        let _ = mover.tick(&collision.world, &idle, dt);
                        if !mover.location.iter().all(|v| v.is_finite()) {
                            break;
                        }
                        if mover.physics == Physics::Walking {
                            ps_settled_tick = Some(tick);
                            break;
                        }
                    }
                }

                // Test Fast Travel exit spawn settlement within 180 ticks.
                let mut ft_settled_tick: Option<u32> = None;
                if let Some((exit_loc, exit_yaw_deg)) = ft_exit_point
                    && exit_loc.iter().all(|v| v.is_finite())
                {
                    let yaw_units = trunc_i32_f64((f64::from(exit_yaw_deg) / 360.0) * 65536.0);
                    let mut ft_mover = Mover::spawn(
                        MovementParams::maya(),
                        [
                            f64::from(exit_loc[0]),
                            f64::from(exit_loc[1]),
                            f64::from(exit_loc[2]),
                        ],
                        Rotator {
                            pitch: 0,
                            yaw: yaw_units,
                            roll: 0,
                        },
                    );
                    let _ = ft_mover.lift_out_of_solid(&collision.world);
                    for tick in 1..=180u32 {
                        let _ = ft_mover.tick(&collision.world, &idle, dt);
                        if !ft_mover.location.iter().all(|v| v.is_finite()) {
                            break;
                        }
                        if ft_mover.physics == Physics::Walking {
                            ft_settled_tick = Some(tick);
                            break;
                        }
                    }
                }

                let walkable_spawn = if ps_settled_tick.is_some() {
                    WalkableSpawn::PlayerStart
                } else if ft_settled_tick.is_some() {
                    WalkableSpawn::FastTravelExit
                } else if !scene.player_starts.is_empty() || ft_exit_point.is_some() {
                    WalkableSpawn::Falling
                } else {
                    WalkableSpawn::NoSpawn
                };

                let is_known_zone = is_known_map_zone(&stem_for_run);
                let profile = map_zone_profile_for(&stem_for_run);

                let mut gaps = BTreeMap::new();
                for ((part, reason), count) in summary.gaps.iter() {
                    gaps.insert((format!("{part:?}"), reason.clone()), *count);
                }

                Ok(MapMetrics {
                    levels: scene.levels.len(),
                    placements: summary.placements,
                    hidden: summary.hidden,
                    meshes_total: summary.meshes,
                    meshes_decoded: summary.meshes_decoded,
                    meshes_not_yet: summary.meshes_not_yet,
                    meshes_refused: summary.meshes_refused,
                    player_starts: scene.player_starts.len(),
                    brushes,
                    body_hulls: collision.census.body_hulls,
                    per_poly_brushes: collision.census.per_poly_brushes,
                    bsp_brushes: collision.census.bsp_brushes,
                    terrain_brushes: collision.census.terrain_brushes,
                    walkable_spawn,
                    ps_settled_tick,
                    ft_settled_tick,
                    materials,
                    material_errors,
                    textures_total,
                    textures_missing_holder,
                    has_sun,
                    has_sky,
                    dynamic_lights,
                    ft_interactive,
                    ft_checkpoints,
                    ft_exits,
                    ft_error,
                    is_known_zone,
                    biome_label: profile.biome.label(),
                    gaps,
                })
            }));

            let elapsed_ms = map_start.elapsed().as_millis();
            let outcome = match caught {
                Ok(Ok(m)) => LoadOutcome::Ok(Box::new(m)),
                Ok(Err(e)) => LoadOutcome::Err(e),
                Err(payload) => LoadOutcome::Panic(panic_message(payload)),
            };

            match &outcome {
                LoadOutcome::Ok(m) => {
                    let mesh_col = format!("{}/{}", m.meshes_decoded, m.meshes_total);
                    let lights_col = format!(
                        "{}/{}/{}",
                        usize::from(m.has_sun),
                        usize::from(m.has_sky),
                        m.dynamic_lights
                    );
                    let ft_col = format!("{}/{}", m.ft_interactive, m.ft_checkpoints);
                    println!(
                        "{:<14} | {:<26} | {:<5} | {:>6} | {:>3} | {:>6} | {:>7} | {:>2} | {:>6} | {:<14} | {:>4} | {:>4} | {:<10} | {:<7} | {:<5}",
                        entry.category,
                        entry.stem,
                        "Ok",
                        elapsed_ms,
                        m.levels,
                        m.placements,
                        mesh_col,
                        m.player_starts,
                        m.brushes,
                        m.walkable_spawn.label(),
                        m.materials,
                        m.textures_missing_holder,
                        lights_col,
                        ft_col,
                        if m.is_known_zone { "yes" } else { "no" },
                    );
                }
                LoadOutcome::Err(err) => {
                    println!(
                        "{:<14} | {:<26} | {:<5} | {:>6} | ERR: {}",
                        entry.category, entry.stem, "Err", elapsed_ms, err
                    );
                }
                LoadOutcome::Panic(msg) => {
                    println!(
                        "{:<14} | {:<26} | {:<5} | {:>6} | PANIC: {}",
                        entry.category, entry.stem, "Panic", elapsed_ms, msg
                    );
                }
            }

            rows.push(AuditRow {
                entry,
                elapsed_ms,
                outcome,
            });
        }

        let total_elapsed_ms = sweep_start.elapsed().as_millis();

        // 4. Compute deterministic aggregate summaries.
        let mut ok_base_playable = 0usize;
        let mut ok_base_special = 0usize;
        let mut ok_dlc = 0usize;
        let mut err_count = 0usize;
        let mut panic_count = 0usize;

        let mut spawn_counts_all: BTreeMap<WalkableSpawn, usize> = BTreeMap::new();
        let mut spawn_counts_base_playable: BTreeMap<WalkableSpawn, usize> = BTreeMap::new();
        let mut spawn_counts_dlc: BTreeMap<WalkableSpawn, usize> = BTreeMap::new();

        let mut total_levels = 0usize;
        let mut total_placements = 0usize;
        let mut total_hidden = 0usize;
        let mut total_meshes = 0usize;
        let mut total_meshes_decoded = 0usize;
        let mut total_meshes_not_yet = 0usize;
        let mut total_meshes_refused = 0usize;
        let mut total_brushes = 0usize;
        let mut total_body_hulls = 0usize;
        let mut total_per_poly = 0usize;
        let mut total_bsp = 0usize;
        let mut total_terrain = 0usize;
        let mut total_materials = 0usize;
        let mut total_material_errors = 0usize;
        let mut total_textures = 0usize;
        let mut total_textures_missing_holder = 0usize;
        let mut maps_with_sun = 0usize;
        let mut maps_with_sky = 0usize;
        let mut total_dynamic_lights = 0usize;
        let mut total_ft_interactive = 0usize;
        let mut total_ft_checkpoints = 0usize;
        let mut total_ft_exits = 0usize;
        let mut maps_with_ft = 0usize;
        let mut maps_known_zone = 0usize;
        let mut zero_mesh_maps: Vec<String> = Vec::new();
        let mut falling_maps: Vec<String> = Vec::new();
        let mut no_spawn_maps: Vec<String> = Vec::new();
        let mut ft_errors: Vec<(String, String)> = Vec::new();
        let mut load_failures: Vec<(String, String, String)> = Vec::new();
        let mut aggregate_gaps: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut biome_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut sanctuary_ok = false;

        for row in &rows {
            match &row.outcome {
                LoadOutcome::Ok(m) => {
                    if row.entry.is_dlc {
                        ok_dlc += 1;
                    } else if row.entry.is_special_menu_entry {
                        ok_base_special += 1;
                    } else {
                        ok_base_playable += 1;
                    }
                    *spawn_counts_all.entry(m.walkable_spawn).or_insert(0) += 1;
                    if row.entry.is_dlc {
                        *spawn_counts_dlc.entry(m.walkable_spawn).or_insert(0) += 1;
                    } else if !row.entry.is_special_menu_entry {
                        *spawn_counts_base_playable.entry(m.walkable_spawn).or_insert(0) += 1;
                    }
                    total_levels += m.levels;
                    total_placements += m.placements;
                    total_hidden += m.hidden;
                    total_meshes += m.meshes_total;
                    total_meshes_decoded += m.meshes_decoded;
                    total_meshes_not_yet += m.meshes_not_yet;
                    total_meshes_refused += m.meshes_refused;
                    total_brushes += m.brushes;
                    total_body_hulls += m.body_hulls;
                    total_per_poly += m.per_poly_brushes;
                    total_bsp += m.bsp_brushes;
                    total_terrain += m.terrain_brushes;
                    total_materials += m.materials;
                    total_material_errors += m.material_errors;
                    total_textures += m.textures_total;
                    total_textures_missing_holder += m.textures_missing_holder;
                    if m.has_sun {
                        maps_with_sun += 1;
                    }
                    if m.has_sky {
                        maps_with_sky += 1;
                    }
                    total_dynamic_lights += m.dynamic_lights;
                    total_ft_interactive += m.ft_interactive;
                    total_ft_checkpoints += m.ft_checkpoints;
                    total_ft_exits += m.ft_exits;
                    if m.ft_interactive > 0 {
                        maps_with_ft += 1;
                    }
                    if m.is_known_zone {
                        maps_known_zone += 1;
                    }
                    *biome_counts.entry(m.biome_label).or_insert(0) += 1;
                    if m.meshes_decoded == 0 {
                        zero_mesh_maps.push(format!("{} ({})", row.entry.stem, row.entry.category));
                    }
                    if m.walkable_spawn == WalkableSpawn::Falling {
                        falling_maps.push(format!(
                            "{} ({}, ps={}, ft_i={}, brushes={}, ps_tick={:?}, ft_tick={:?})",
                            row.entry.stem,
                            row.entry.category,
                            m.player_starts,
                            m.ft_interactive,
                            m.brushes,
                            m.ps_settled_tick,
                            m.ft_settled_tick,
                        ));
                    }
                    if m.walkable_spawn == WalkableSpawn::NoSpawn {
                        no_spawn_maps.push(format!("{} ({})", row.entry.stem, row.entry.category));
                    }
                    if let Some(err) = &m.ft_error {
                        ft_errors.push((row.entry.stem.clone(), err.clone()));
                    }
                    for ((part, reason), count) in &m.gaps {
                        *aggregate_gaps
                            .entry((part.clone(), reason.clone()))
                            .or_insert(0) += count;
                    }
                    if row.entry.stem.eq_ignore_ascii_case("Sanctuary_P")
                        && matches!(
                            m.walkable_spawn,
                            WalkableSpawn::PlayerStart | WalkableSpawn::FastTravelExit
                        )
                    {
                        sanctuary_ok = true;
                    }
                }
                LoadOutcome::Err(err) => {
                    err_count += 1;
                    load_failures.push((row.entry.category.clone(), row.entry.stem.clone(), format!("Err: {err}")));
                }
                LoadOutcome::Panic(msg) => {
                    panic_count += 1;
                    load_failures.push((row.entry.category.clone(), row.entry.stem.clone(), format!("Panic: {msg}")));
                }
            }
        }

        let ok_total = ok_base_playable + ok_base_special + ok_dlc;
        let walkable_total = spawn_counts_all.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0)
            + spawn_counts_all.get(&WalkableSpawn::FastTravelExit).copied().unwrap_or(0);
        let walkable_base_playable = spawn_counts_base_playable
            .get(&WalkableSpawn::PlayerStart)
            .copied()
            .unwrap_or(0)
            + spawn_counts_base_playable
                .get(&WalkableSpawn::FastTravelExit)
                .copied()
                .unwrap_or(0);
        let walkable_dlc = spawn_counts_dlc.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0)
            + spawn_counts_dlc
                .get(&WalkableSpawn::FastTravelExit)
                .copied()
                .unwrap_or(0);

        println!("\n=== SUMMARY TOTALS ===");
        println!("total_elapsed_ms: {total_elapsed_ms}");
        println!(
            "discovered: total={} (base_playable_P={}, base_menu_entry={}, dlc_P={})",
            rows.len(),
            rows.iter().filter(|r| !r.entry.is_dlc && !r.entry.is_special_menu_entry).count(),
            rows.iter().filter(|r| !r.entry.is_dlc && r.entry.is_special_menu_entry).count(),
            rows.iter().filter(|r| r.entry.is_dlc).count(),
        );
        println!(
            "skipped_non_map_packages: total={} (base={}, dlc={})",
            base_skipped_non_map + dlc_skipped_non_map,
            base_skipped_non_map,
            dlc_skipped_non_map
        );
        println!(
            "dlc_packs_with_maps ({}): {:?}",
            dlc_packs_with_maps.len(),
            dlc_packs_with_maps
        );
        println!(
            "scene_load: ok={} (base_playable={}, base_menu_entry={}, dlc={}), err={}, panic={}",
            ok_total, ok_base_playable, ok_base_special, ok_dlc, err_count, panic_count
        );
        println!(
            "walkable_spawn_all: walkable={}/{} (PlayerStart={}, FastTravelExit={}, Falling={}, NoSpawn={})",
            walkable_total,
            ok_total,
            spawn_counts_all.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0),
            spawn_counts_all.get(&WalkableSpawn::FastTravelExit).copied().unwrap_or(0),
            spawn_counts_all.get(&WalkableSpawn::Falling).copied().unwrap_or(0),
            spawn_counts_all.get(&WalkableSpawn::NoSpawn).copied().unwrap_or(0),
        );
        println!(
            "walkable_spawn_base_playable: walkable={}/{} (PlayerStart={}, FastTravelExit={}, Falling={}, NoSpawn={})",
            walkable_base_playable,
            ok_base_playable,
            spawn_counts_base_playable
                .get(&WalkableSpawn::PlayerStart)
                .copied()
                .unwrap_or(0),
            spawn_counts_base_playable
                .get(&WalkableSpawn::FastTravelExit)
                .copied()
                .unwrap_or(0),
            spawn_counts_base_playable
                .get(&WalkableSpawn::Falling)
                .copied()
                .unwrap_or(0),
            spawn_counts_base_playable
                .get(&WalkableSpawn::NoSpawn)
                .copied()
                .unwrap_or(0),
        );
        println!(
            "walkable_spawn_dlc: walkable={}/{} (PlayerStart={}, FastTravelExit={}, Falling={}, NoSpawn={})",
            walkable_dlc,
            ok_dlc,
            spawn_counts_dlc.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0),
            spawn_counts_dlc.get(&WalkableSpawn::FastTravelExit).copied().unwrap_or(0),
            spawn_counts_dlc.get(&WalkableSpawn::Falling).copied().unwrap_or(0),
            spawn_counts_dlc.get(&WalkableSpawn::NoSpawn).copied().unwrap_or(0),
        );
        println!(
            "geometry: levels={}, placements={} (hidden={}), meshes={} (decoded={}, not_yet={}, refused={})",
            total_levels,
            total_placements,
            total_hidden,
            total_meshes,
            total_meshes_decoded,
            total_meshes_not_yet,
            total_meshes_refused
        );
        println!(
            "collision: brushes={} (body_hulls={}, per_poly={}, bsp={}, terrain={})",
            total_brushes, total_body_hulls, total_per_poly, total_bsp, total_terrain
        );
        println!(
            "materials_and_textures: materials={} (read_errors={}), textures_referenced={} (missing_holder={})",
            total_materials, total_material_errors, total_textures, total_textures_missing_holder
        );
        println!(
            "lights: maps_with_sun={}, maps_with_sky={}, total_dynamic_lights={}",
            maps_with_sun, maps_with_sky, total_dynamic_lights
        );
        println!(
            "fast_travel: maps_with_interactive={}, total_interactive={}, total_checkpoints={}, total_exits={}, ft_errors={}",
            maps_with_ft, total_ft_interactive, total_ft_checkpoints, total_ft_exits, ft_errors.len()
        );
        println!(
            "zone_profiles: is_known_map_zone={}/{}, biomes={:?}",
            maps_known_zone, ok_total, biome_counts
        );
        println!("zero_mesh_maps ({}): {:?}", zero_mesh_maps.len(), zero_mesh_maps);
        println!("falling_maps ({}): {:?}", falling_maps.len(), falling_maps);
        println!("no_spawn_maps ({}): {:?}", no_spawn_maps.len(), no_spawn_maps);
        if !ft_errors.is_empty() {
            println!("fast_travel_errors ({}): {:?}", ft_errors.len(), ft_errors);
        }
        if !load_failures.is_empty() {
            println!("load_failures ({}):", load_failures.len());
            for (cat, stem, msg) in &load_failures {
                println!("  {cat} / {stem}: {msg}");
            }
        }
        if !aggregate_gaps.is_empty() {
            println!("scene_gaps_by_category ({}):", aggregate_gaps.len());
            for ((part, reason), count) in &aggregate_gaps {
                println!("  {part} | {reason}: {count}");
            }
        }

        // Elapsed time stats.
        let mut sorted_ms: Vec<u128> = rows.iter().map(|r| r.elapsed_ms).collect();
        sorted_ms.sort();
        if !sorted_ms.is_empty() {
            let median_ms = sorted_ms[sorted_ms.len() / 2];
            let max_ms = *sorted_ms.last().unwrap_or(&0);
            let min_ms = *sorted_ms.first().unwrap_or(&0);
            let sum_ms: u128 = sorted_ms.iter().sum();
            println!(
                "timing_ms: min={}, median={}, max={}, sum={}",
                min_ms, median_ms, max_ms, sum_ms
            );
        }

        assert!(
            rows.len() >= 35,
            "expected at least 35 installed maps, found {}",
            rows.len()
        );
        assert_eq!(panic_count, 0, "no map load may panic");
        assert!(
            sanctuary_ok,
            "Sanctuary_P must load and settle onto a walkable surface"
        );
    }

    // -------------------------------------------------------------------------------------------- lane STORY-B3: physical level travel portals & campaign carryover unit tests

    fn make_synthetic_level_travel_package() -> Vec<u8> {
        use ow_package::testkit::{Export, PackageBuilder};

        fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
            let mut buf = [0u8; 12];
            buf[0..4].copy_from_slice(&x.to_le_bytes());
            buf[4..8].copy_from_slice(&y.to_le_bytes());
            buf[8..12].copy_from_slice(&z.to_le_bytes());
            buf
        }

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_lt_defs = b.add_import("Core", "Package", 0, "SynthLevelTravel");
        let _cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_lt_station = b.add_import("Core", "Class", pkg_willow, "LevelTravelStation");
        let cls_lt_trigger = b.add_import("Core", "Class", pkg_willow, "LevelTravelTrigger");
        let cls_lt_def = b.add_import("Core", "Class", pkg_willow, "LevelTravelStationDefinition");

        let def_glacial_to_shelf = b.add_import(
            "WillowGame",
            "LevelTravelStationDefinition",
            pkg_lt_defs,
            "GlacialToSouthernShelf",
        );

        let world_exp = b.add_export(cls_world, "TheWorld", vec![0u8; 4]);
        let mut level_e = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
        level_e.outer = world_exp;
        let level_exp = b.add_export_with(level_e);

        // 1. Valid placed LevelTravelStation with TravelDefinition (`GlacialToSouthernShelf`).
        let mut p1 = vec![0u8; 4];
        p1.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(1250.0, -400.0, 96.0)));
        p1.extend_from_slice(&b.object_tag("TravelDefinition", def_glacial_to_shelf));
        p1.extend_from_slice(&b.float_tag("StationTouchRadius", 310.0));
        p1.extend_from_slice(&b.bool_tag("bInteractRequired", true));
        p1.extend_from_slice(&b.none());
        let mut e1 = Export::new(cls_lt_station, "LevelTravelStation_0", p1);
        e1.outer = level_exp;
        b.add_export_with(e1);

        // 2. Valid placed LevelTravelTrigger (walk-in, explicit DestinationMap + DestinationSpawnTag).
        let mut p2 = vec![0u8; 4];
        p2.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(-900.0, 320.0, 64.0)));
        p2.extend_from_slice(&b.str_tag("DestinationMap", "Ice_P"));
        p2.extend_from_slice(&b.str_tag("DestinationSpawnTag", "IceFromSynthDock"));
        p2.extend_from_slice(&b.str_tag("PortalLabel", "Board Ship to Three Horns Divide"));
        p2.extend_from_slice(&b.float_tag("TriggerRadius", 260.0));
        p2.extend_from_slice(&b.bool_tag("bInteractRequired", false));
        p2.extend_from_slice(&b.none());
        let mut e2 = Export::new(cls_lt_trigger, "LevelTravelTrigger_0", p2);
        e2.outer = level_exp;
        b.add_export_with(e2);

        // 3. Default__ template export must be skipped cleanly.
        let mut p3 = vec![0u8; 4];
        p3.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(0.0, 0.0, 0.0)));
        p3.extend_from_slice(&b.str_tag("DestinationMap", "Sanctuary_P"));
        p3.extend_from_slice(&b.none());
        let mut e3 = Export::new(cls_lt_station, "Default__LevelTravelStation", p3);
        e3.outer = level_exp;
        b.add_export_with(e3);

        // 4. Unsafe path-traversal DestinationMap must be rejected cleanly.
        let mut p4 = vec![0u8; 4];
        p4.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(400.0, 400.0, 50.0)));
        p4.extend_from_slice(&b.str_tag("DestinationMap", "../EvilMap_P"));
        p4.extend_from_slice(&b.none());
        let mut e4 = Export::new(cls_lt_station, "LevelTravelStation_Bad", p4);
        e4.outer = level_exp;
        b.add_export_with(e4);

        // Unused import reference kept for clarity of synthetic schema.
        let _ = cls_lt_def;

        b.build()
    }

    #[test]
    fn level_travel_portals_early_game_routes_and_story_locks_unlock_cleanly() {
        // Alias normalization: GlacialIntro_P and Glacial_P produce the same Windshear Waste portal.
        let glacial_intro = early_game_level_portals_for_map("GlacialIntro_P");
        let glacial = early_game_level_portals_for_map("glacial_p.upk");
        assert_eq!(glacial_intro, glacial);
        assert_eq!(glacial.len(), 1);
        assert_eq!(glacial[0].destination_map, "SouthernShelf_P");
        assert_eq!(
            glacial[0].locked_by_story_flag.as_deref(),
            Some(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED)
        );

        let shelf = early_game_level_portals_for_map("SouthernShelf_P");
        assert!(shelf.iter().any(|p| p.destination_map == "Glacial_P" && p.locked_by_story_flag.is_none()));
        assert!(shelf.iter().any(|p| {
            p.destination_map == "Ice_P"
                && p.locked_by_story_flag.as_deref() == Some(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED)
        }));
        assert!(shelf.iter().any(|p| p.destination_map == "Frost_P"));

        let ice = early_game_level_portals_for_map("Ice_P");
        assert!(ice.iter().any(|p| {
            p.destination_map == "Sanctuary_P"
                && p.locked_by_story_flag.as_deref()
                    == Some(STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED)
        }));
        assert!(ice.iter().any(|p| p.destination_map == "SouthernShelf_P"));

        let sanctuary = early_game_level_portals_for_map("Sanctuary_P");
        assert!(sanctuary.iter().any(|p| p.destination_map == "Ice_P" && p.locked_by_story_flag.is_none()));

        assert!(early_game_level_portals_for_map("UnknownSynthMap_P").is_empty());

        // Interactive lock -> unlock -> trigger flow on Windshear Waste exit gate.
        let mut set = LevelTravelPortalSet::for_map_builtin("Glacial_P");
        let gate_pos = set.portals()[0].position;
        let far_pos = [gate_pos[0] - 2000.0, gate_pos[1], gate_pos[2]];

        // Far away: no prompt, no request.
        let empty_flags: &[&str] = &[];
        let far = set.update(far_pos, true, empty_flags);
        assert_eq!(far, LevelTravelTrigger::empty());

        // Inside range but missing Knuckle Dragger story flag -> LOCKED prompt & refusal even with [E].
        let locked = set.update(gate_pos, true, empty_flags);
        assert!(locked.locked);
        assert!(!locked.debounced);
        assert_eq!(locked.prompt.as_deref(), Some("LOCKED: Defeat Knuckle Dragger"));
        assert!(locked.request.is_none());

        // Once Knuckle Dragger flag is present, prompt switches to `[E] Travel to Southern Shelf`.
        let flags = vec![STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string()];
        let ready = set.update(gate_pos, false, &flags);
        assert!(!ready.locked);
        assert!(!ready.debounced);
        assert_eq!(ready.prompt.as_deref(), Some("[E] Travel to Southern Shelf"));
        assert!(ready.request.is_none());

        // Pressing [E] emits the exact LevelTravelRequest.
        let triggered = set.update(gate_pos, true, &flags);
        assert!(!triggered.locked);
        assert!(!triggered.debounced);
        assert_eq!(triggered.prompt.as_deref(), Some("[E] Travel to Southern Shelf"));
        let req = triggered
            .request
            .expect("unlocked portal must emit LevelTravelRequest on [E]");
        assert_eq!(req.destination_map, "SouthernShelf_P");
        assert_eq!(req.destination_spawn_tag, "SouthernShelfFromGlacial");
        assert_eq!(req.portal_id, "glacial_to_southern_shelf");
        assert_eq!(req.portal_label, "Travel to Southern Shelf");

        // Immediate repeat [E] press on the next frame is debounced so it never double-triggers.
        let repeat = set.update(gate_pos, true, &flags);
        assert!(repeat.debounced);
        assert!(repeat.request.is_none());
    }

    #[test]
    fn level_travel_portal_arrival_debounce_and_walkin_latch_prevent_bounce_back() {
        let interact_portal = LevelTravelPortal::new(
            "gate_interact",
            "Travel to Windshear Waste",
            "SouthernShelf_P",
            "Glacial_P",
            "GlacialFromSouthernShelf",
            [100.0, 0.0, 0.0],
            200.0,
            true,
            None,
        );
        let walkin_portal = LevelTravelPortal::new(
            "gate_walkin",
            "Enter Three Horns Divide",
            "SouthernShelf_P",
            "Ice_P",
            "IceFromSouthernShelf",
            [2000.0, 0.0, 0.0],
            200.0,
            false,
            None,
        );

        let mut set = LevelTravelPortalSet::new(vec![interact_portal, walkin_portal]);
        let no_flags: &[&str] = &[];

        // 1. Arrive inside the walk-in portal with 2.0s arrival debounce.
        set.mark_arrived_at([2000.0, 0.0, 0.0], 2.0);
        assert_eq!(set.cooldown_remaining_s(), 2.0);

        // Non-finite and negative dt_s ticks must be ignored cleanly.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
            set.tick(bad_dt);
            assert_eq!(set.cooldown_remaining_s(), 2.0);
        }

        // During cooldown while standing inside the walk-in arrival portal, it may not fire.
        let blocked_walkin = set.update([2000.0, 0.0, 0.0], false, no_flags);
        assert!(blocked_walkin.debounced);
        assert!(blocked_walkin.request.is_none());

        // Advance past cooldown while still standing inside the walk-in spawn zone:
        // spatial arrival latch STILL prevents automatic bounce-back until the player exits.
        set.tick(2.5);
        assert_eq!(set.cooldown_remaining_s(), 0.0);
        let still_latched = set.update([2000.0, 0.0, 0.0], false, no_flags);
        assert!(still_latched.debounced);
        assert!(still_latched.request.is_none());

        // Step well outside walk-in radius (beyond 200 * 1.15 = 230 uu) -> latch releases.
        let outside = set.update([2400.0, 0.0, 0.0], false, no_flags);
        assert_eq!(outside, LevelTravelTrigger::empty());

        // Walk back into walk-in portal -> triggers cleanly without needing [E].
        let entered = set.update([2050.0, 0.0, 0.0], false, no_flags);
        assert!(!entered.debounced);
        let req = entered
            .request
            .expect("walk-in portal must trigger once player exits and re-enters after debounce");
        assert_eq!(req.destination_map, "Ice_P");
        assert_eq!(req.portal_id, "gate_walkin");

        // While post-trigger cooldown is active, interact portal at [100, 0, 0] is debounced too.
        let blocked_interact = set.update([100.0, 0.0, 0.0], true, no_flags);
        assert!(blocked_interact.debounced);
        assert!(blocked_interact.request.is_none());

        // After trigger cooldown expires, interact portal at [100, 0, 0] triggers on [E].
        set.tick(2.0);
        let fired_interact = set.update([100.0, 0.0, 0.0], true, no_flags);
        let req2 = fired_interact
            .request
            .expect("interact portal must fire on [E] after cooldown expires");
        assert_eq!(req2.destination_map, "Glacial_P");
        assert_eq!(req2.portal_id, "gate_interact");
    }

    #[test]
    fn level_travel_portal_nan_inf_player_position_and_invalid_portals_handled_safely() {
        let valid = LevelTravelPortal::new(
            "valid_gate",
            "Travel to Sanctuary",
            "Ice_P",
            "Sanctuary_P",
            "SanctuaryFromIce",
            [500.0, 500.0, 0.0],
            250.0,
            false,
            None,
        );
        let nan_pos = LevelTravelPortal::new(
            "bad_nan",
            "Bad NaN",
            "Ice_P",
            "Sanctuary_P",
            "Bad",
            [f32::NAN, 0.0, 0.0],
            250.0,
            false,
            None,
        );
        let zero_rad = LevelTravelPortal::new(
            "bad_radius",
            "Bad Radius",
            "Ice_P",
            "Sanctuary_P",
            "Bad",
            [0.0, 0.0, 0.0],
            0.0,
            false,
            None,
        );
        let traversal = LevelTravelPortal::new(
            "bad_dest",
            "Bad Dest",
            "Ice_P",
            "../Evil_P",
            "Bad",
            [0.0, 0.0, 0.0],
            250.0,
            false,
            None,
        );

        let mut set = LevelTravelPortalSet::new(vec![valid, nan_pos, zero_rad, traversal]);
        assert_eq!(set.portals().len(), 1, "only valid portal may be retained");
        assert_eq!(set.portals()[0].id, "valid_gate");

        let no_flags: &[&str] = &[];
        for bad_pos in [
            [f32::NAN, 500.0, 0.0],
            [500.0, f32::INFINITY, 0.0],
            [500.0, 500.0, f32::NEG_INFINITY],
            [f32::NAN, f32::NAN, f32::NAN],
        ] {
            let res = set.update(bad_pos, true, no_flags);
            assert_eq!(res, LevelTravelTrigger::empty(), "bad pos {bad_pos:?} must be ignored");
            assert!(set.portals()[0].distance_to(bad_pos).is_none());
        }
    }

    #[test]
    fn extract_level_travel_portals_from_synthetic_package_and_builtin_fallback() {
        let bytes = make_synthetic_level_travel_package();
        let pkg = Package::from_decoded(PathBuf::new(), "Glacial_P".to_string(), bytes)
            .expect("synthetic level-travel package must parse");

        let portals = extract_level_travel_portals_from_package(&pkg, "Glacial_P");
        assert_eq!(
            portals.len(),
            2,
            "Default__ template and ../EvilMap_P traversal must be skipped: {portals:?}"
        );

        let station = portals
            .iter()
            .find(|p| p.destination_map == "SouthernShelf_P")
            .expect("LevelTravelStation_0 must decode to SouthernShelf_P");
        assert!(station.from_cooked_package);
        assert_eq!(station.position, [1250.0, -400.0, 96.0]);
        assert_eq!(station.trigger_radius_uu, 310.0);
        assert!(station.interact_required);
        assert_eq!(station.destination_spawn_tag, "GlacialToSouthernShelf");
        assert_eq!(
            station.source_export_path.as_deref(),
            Some("TheWorld.PersistentLevel.LevelTravelStation_0")
        );

        let trigger = portals
            .iter()
            .find(|p| p.destination_map == "Ice_P")
            .expect("LevelTravelTrigger_0 must decode to Ice_P");
        assert!(trigger.from_cooked_package);
        assert_eq!(trigger.position, [-900.0, 320.0, 64.0]);
        assert_eq!(trigger.trigger_radius_uu, 260.0);
        assert!(!trigger.interact_required);
        assert_eq!(trigger.destination_spawn_tag, "IceFromSynthDock");
        assert_eq!(trigger.label, "Board Ship to Three Horns Divide");

        // `from_package_or_builtin` inherits early-game story-lock metadata for matching cooked routes.
        let mut set = LevelTravelPortalSet::from_package_or_builtin(Some(&pkg), "Glacial_P");
        let cooked_shelf_gate = set
            .portals()
            .iter()
            .find(|p| p.destination_map == "SouthernShelf_P")
            .expect("cooked SouthernShelf_P portal must remain present");
        assert_eq!(
            cooked_shelf_gate.locked_by_story_flag.as_deref(),
            Some(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED)
        );
        let locked_res = set.update([1250.0, -400.0, 96.0], true, &[] as &[&str]);
        assert!(locked_res.locked);
        assert_eq!(locked_res.prompt.as_deref(), Some("LOCKED: Defeat Knuckle Dragger"));

        // `from_package_or_builtin(None, ...)` cleanly falls back to built-in portals.
        let fallback = LevelTravelPortalSet::from_package_or_builtin(None, "Sanctuary_P");
        assert_eq!(fallback.portals().len(), 1);
        assert!(!fallback.portals()[0].from_cooked_package);
        assert_eq!(fallback.portals()[0].destination_map, "Ice_P");

        // Destination inference handles BL2 internal `Waterfront` alias and trailing numeric suffixes.
        assert_eq!(
            infer_portal_destination_map(None, None, Some("GD_LevelTravel.GlacialToWaterfront"), "LT_0", "Glacial_P")
                .as_deref(),
            Some("SouthernShelf_P")
        );
        assert_eq!(
            infer_portal_destination_map(None, None, Some("GD_LevelTravel.IceToFrost2"), "LT_1", "Ice_P")
                .as_deref(),
            Some("Frost_P")
        );
    }

    #[test]
    fn campaign_travel_carryover_kv_round_trip_preserves_all_fields() {
        let mut ammo = DetMap::new();
        ammo.insert("Pistol".to_string(), 144);
        ammo.insert("SMG".to_string(), 320);
        ammo.insert("Shotgun".to_string(), 48);

        let mut bundle = CampaignTravelCarryover {
            vault_hunter_class: "Siren".to_string(),
            player_name: "Maya | Siren \\ One".to_string(),
            level: 9,
            xp: 18_450,
            skill_points: 2,
            allocated_skill_ranks: vec![
                ("Wreck".to_string(), 3),
                ("Accelerate".to_string(), 5),
            ],
            health: 245.5,
            max_health: 310.25,
            shield: 120.75,
            max_shield: 190.5,
            money: 4_820,
            eridium: 14,
            grenades: 4,
            max_grenades: 6,
            ammo_reserves: ammo,
            equipped_weapon_slot: 1,
            equipped_weapon_ids: vec![
                "wpn_synth_pistol_01".to_string(),
                "wpn_synth_smg_02".to_string(),
                "wpn_synth_shotgun_03".to_string(),
            ],
            backpack_item_ids: vec![
                "item_synth_mod_a".to_string(),
                "item_synth_shield_b".to_string(),
                "item_synth_mod_a".to_string(),
            ],
            active_mission_id: Some("M_BestMinionEver".to_string()),
            completed_missions: vec![
                "M_CleaningUpTheBerg".to_string(),
                "M_MyFirstGun".to_string(),
            ],
            story_flags: vec![
                STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string(),
                STORY_FLAG_CAPTAIN_FLYNT_DEFEATED.to_string(),
            ],
            discovered_zones: vec![
                "Glacial_P".to_string(),
                "SouthernShelf_P".to_string(),
                "Ice_P".to_string(),
            ],
            target_spawn_tag: Some("IceFromSouthernShelf".to_string()),
        };

        let encoded_a = bundle.encode_kv_text();
        let encoded_b = bundle.encode_kv_text();
        assert_eq!(encoded_a, encoded_b, "KV encoding must be 100% deterministic");
        assert!(encoded_a.starts_with("ow_carryover_v1\n"));

        let decoded = CampaignTravelCarryover::decode_kv_text(&encoded_a)
            .expect("encoded carryover bundle must decode cleanly");

        // `encode_kv_text` encodes a sanitized copy (sorted skills, missions, flags, zones).
        bundle.sanitize();
        assert_eq!(decoded, bundle);
        assert_eq!(decoded.player_name, "Maya | Siren \\ One");
        assert_eq!(decoded.backpack_item_ids.len(), 3, "backpack duplicates must be preserved");
        assert!(decoded.has_story_flag(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED));
        assert!(decoded.has_story_flag(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED));
        assert!(!decoded.has_story_flag(STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    }

    #[test]
    fn campaign_travel_carryover_sanitize_and_decode_reject_nan_inf_and_malformed_inputs() {
        let mut dirty = CampaignTravelCarryover {
            vault_hunter_class: "  \n\t ".to_string(),
            player_name: "\x07  Maya\r\n  ".to_string(),
            level: 0,
            xp: 500,
            skill_points: 1,
            allocated_skill_ranks: vec![
                ("Wreck".to_string(), 2),
                ("Wreck".to_string(), 4),
                ("ZeroSkill".to_string(), 0),
                ("Accelerate".to_string(), 5),
                ("   ".to_string(), 3),
            ],
            health: f32::NAN,
            max_health: f32::INFINITY,
            shield: -50.0,
            max_shield: f32::NEG_INFINITY,
            money: 100,
            eridium: 5,
            grenades: 99,
            max_grenades: 4,
            ammo_reserves: DetMap::new(),
            equipped_weapon_slot: 9,
            equipped_weapon_ids: vec![
                "wpn_1".to_string(),
                "wpn_2".to_string(),
                "wpn_3".to_string(),
                "wpn_4".to_string(),
                "wpn_5_overflow".to_string(),
            ],
            backpack_item_ids: vec!["  ".to_string(), "item_a".to_string()],
            active_mission_id: Some("   \t ".to_string()),
            completed_missions: vec![
                "M_B".to_string(),
                "M_A".to_string(),
                "M_B".to_string(),
                "".to_string(),
            ],
            story_flags: vec![
                "flag_z".to_string(),
                "flag_a".to_string(),
                "flag_z".to_string(),
            ],
            discovered_zones: vec![
                "SouthernShelf_P".to_string(),
                "Glacial_P".to_string(),
                "Glacial_P".to_string(),
            ],
            target_spawn_tag: Some("  SpawnTag_1\n".to_string()),
        };

        dirty.sanitize();

        assert_eq!(dirty.vault_hunter_class, "Siren");
        assert_eq!(dirty.player_name, "Maya");
        assert_eq!(dirty.level, 1);
        assert_eq!(dirty.max_health, DEFAULT_CARRYOVER_MAX_HEALTH);
        assert_eq!(dirty.health, 0.0);
        assert_eq!(dirty.max_shield, 0.0);
        assert_eq!(dirty.shield, 0.0);
        assert_eq!(dirty.health_ratio(), 0.0);
        assert_eq!(dirty.shield_ratio(), 0.0);
        assert_eq!(dirty.grenades, 4);
        assert_eq!(dirty.max_grenades, 4);
        assert_eq!(dirty.equipped_weapon_ids.len(), 4);
        assert_eq!(dirty.equipped_weapon_slot, 3);
        assert_eq!(dirty.backpack_item_ids, vec!["item_a".to_string()]);
        assert_eq!(dirty.active_mission_id, None);
        assert_eq!(dirty.target_spawn_tag.as_deref(), Some("SpawnTag_1"));
        assert_eq!(
            dirty.allocated_skill_ranks,
            vec![("Accelerate".to_string(), 5), ("Wreck".to_string(), 4)]
        );
        assert_eq!(dirty.completed_missions, vec!["M_A".to_string(), "M_B".to_string()]);
        assert_eq!(dirty.story_flags, vec!["flag_a".to_string(), "flag_z".to_string()]);
        assert_eq!(
            dirty.discovered_zones,
            vec!["Glacial_P".to_string(), "SouthernShelf_P".to_string()]
        );

        // Over-max health/shield & high level clamp cleanly.
        dirty.level = 999;
        dirty.max_health = 200.0;
        dirty.health = 500.0;
        dirty.max_shield = 150.0;
        dirty.shield = 999.0;
        dirty.sanitize();
        assert_eq!(dirty.level, MAX_CARRYOVER_LEVEL);
        assert_eq!(dirty.health, 200.0);
        assert_eq!(dirty.shield, 150.0);
        assert_eq!(dirty.health_ratio(), 1.0);
        assert_eq!(dirty.shield_ratio(), 1.0);

        // Malformed / adversarial KV text inputs must return None cleanly.
        let malformed_cases = [
            "",
            "not_a_carryover_header\nvault_hunter_class=Siren\nlevel=1\n",
            "ow_carryover_v1\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nunknown_key=123\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nline_without_equals\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nhealth=NaN\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nmax_health=inf\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nshield=-inf\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=not_an_int\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nplayer_name=bad\\xescape\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nplayer_name=trailing\\\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nskill=NoPipeSeparator\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\0\nlevel=1\n",
        ];
        for bad in malformed_cases {
            assert!(
                CampaignTravelCarryover::decode_kv_text(bad).is_none(),
                "decode_kv_text must reject malformed input: {bad:?}"
            );
        }

        // Canonical `-0.0` vital sanitization + `=` inside values round-trip cleanly.
        let mut neg_zero = CampaignTravelCarryover::default();
        neg_zero.player_name = "Maya = Siren".to_string();
        neg_zero.health = -0.0;
        neg_zero.shield = -0.0;
        neg_zero.max_shield = -0.0;
        let encoded_nz = neg_zero.encode_kv_text();
        assert!(!encoded_nz.contains("=-0"), "negative zero must be canonicalized: {encoded_nz}");
        let decoded_nz = CampaignTravelCarryover::decode_kv_text(&encoded_nz).expect("decode = in value");
        assert_eq!(decoded_nz.player_name, "Maya = Siren");
        assert_eq!(decoded_nz.health.to_bits(), 0.0f32.to_bits());

        // Unsafe explicit DestinationMap must be rejected (not fall through) and self-loops filtered.
        assert_eq!(
            infer_portal_destination_map(
                Some("../EvilMap_P"),
                Some("GlacialToWaterfront"),
                Some("GlacialToWaterfront"),
                "GlacialToWaterfront",
                "Glacial_P",
            ),
            None
        );
        assert_eq!(
            infer_portal_destination_map(
                None,
                Some("IceToSanctuary"),
                Some("SanctuaryToIce"),
                "SanctuaryToIce",
                "Sanctuary_P",
            ),
            Some("Ice_P".to_string())
        );

        // Duplicate walk-in portal IDs must not clear arrival suppression on distant sibling portal.
        let dup_a = LevelTravelPortal::new(
            "dup_gate",
            "A",
            "Glacial_P",
            "SouthernShelf_P",
            "spawn_a",
            [0.0, 0.0, 0.0],
            200.0,
            false,
            None,
        );
        let dup_b = LevelTravelPortal::new(
            "dup_gate",
            "B",
            "Glacial_P",
            "Ice_P",
            "spawn_b",
            [5000.0, 0.0, 0.0],
            200.0,
            false,
            None,
        );
        let mut dup_set = LevelTravelPortalSet::new(vec![dup_a, dup_b]);
        dup_set.mark_arrived_at([0.0, 0.0, 0.0], 0.0);
        let t_dup = dup_set.update([0.0, 0.0, 0.0], false, std::iter::empty::<&str>());
        assert!(t_dup.request.is_none() && t_dup.debounced, "duplicate portal ID must keep arrival latch");

        // Oversized input (> 128 KiB) and excessive line count (> 2048 lines) must be rejected.
        let huge_payload = format!(
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nplayer_name={}\n",
            "A".repeat(MAX_CARRYOVER_TEXT_BYTES + 16)
        );
        assert!(CampaignTravelCarryover::decode_kv_text(&huge_payload).is_none());

        let mut too_many_lines = String::from("ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\n");
        for i in 0..=MAX_CARRYOVER_TEXT_LINES {
            too_many_lines.push_str(&format!("story_flag=f_{i}\n"));
        }
        assert!(CampaignTravelCarryover::decode_kv_text(&too_many_lines).is_none());
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_inspects_early_game_level_travel_stations() {
        let Some(cooked) = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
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
        else {
            println!("skipping real_install_inspects_early_game_level_travel_stations: BL2 not installed");
            return;
        };

        for map_stem in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
            let upk_path = cooked.join(format!("{map_stem}.upk"));
            if !upk_path.is_file() {
                continue;
            }
            let pkg = Package::load(&upk_path)
                .unwrap_or_else(|e| panic!("failed to load {map_stem}.upk: {e}"));
            let extracted = extract_level_travel_portals_from_package(&pkg, map_stem);
            let set = LevelTravelPortalSet::from_package_or_builtin(Some(&pkg), map_stem);
            println!(
                "{map_stem}: extracted={} cooked level-travel portals, active_set={}",
                extracted.len(),
                set.portals().len()
            );
            for p in set.portals() {
                println!(
                    "  id={} dest={} tag={} cooked={} lock={:?}",
                    p.id, p.destination_map, p.destination_spawn_tag, p.from_cooked_package, p.locked_by_story_flag
                );
            }
            assert!(
                !set.portals().is_empty(),
                "{map_stem} must have at least one active portal (cooked or built-in)"
            );
        }
    }

    #[test]
    fn fast_travel_network_discovery_gating_sorting_and_bidirectional_round_trip() {
        let mut net = FastTravelNetworkState::new_vertical_slice();
        assert!(net.discovery_gating_enabled());

        // Start in Windshear Waste (`Glacial_P`): auto-discovers Glacial_P; SouthernShelf_P &
        // Sanctuary_P remain discovery-gated until unlocked.
        assert!(net.set_current_map("Glacial_P"));
        assert!(net.is_discovered("Glacial_P"));
        assert!(!net.is_discovered("SouthernShelf_P"));
        assert!(!net.is_discovered("Sanctuary_P"));

        // Selecting an undiscovered destination must fail with `UndiscoveredDestination`.
        assert_eq!(
            net.select_destination("Sanctuary", None),
            Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: "Sanctuary".to_string(),
                map_package_name: "Sanctuary_P".to_string(),
            })
        );
        assert_eq!(
            net.select_destination("Liar's Berg", None),
            Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: "SouthernShelfTown".to_string(),
                map_package_name: "SouthernShelf_P".to_string(),
            })
        );

        // Path traversal and empty inputs are rejected safely.
        assert!(matches!(
            net.select_destination("", None),
            Err(FastTravelSelectionError::UnsafeOrEmptyInput(_))
        ));
        assert!(matches!(
            net.select_destination("../Sanctuary_P", None),
            Err(FastTravelSelectionError::UnsafeOrEmptyInput(_))
        ));
        assert!(matches!(
            net.select_destination("Sanctuary\0", None),
            Err(FastTravelSelectionError::UnsafeOrEmptyInput(_))
        ));

        // Ingest synthetic cooked `FastTravelStationDefinition`s: `AlphaStation` (`alphaoutpost_p`,
        // `bInitiallyActive=true`), `BetaStation` (`BetaRidge_P`, `bInitiallyActive=false`), and
        // `GammaOneWay` (`bSendOnly=true`), while `BadStation` (`../EvilMap_P`) is skipped.
        let cooked_pkg_bytes = make_synthetic_travel_defs_package();
        let cooked_pkg = Package::from_decoded(
            PathBuf::new(),
            "SyntheticTravelDefs".to_string(),
            cooked_pkg_bytes,
        )
        .expect("synthetic travel defs package must load");
        let extracted = extract_travel_definitions_from_package(&cooked_pkg);
        let ingested = net.ingest_cooked_definitions(&extracted, None);
        assert_eq!(ingested, 3);
        // `bInitiallyActive` cooked definition (`AlphaStation`) is auto-discovered immediately.
        assert!(net.is_discovered("AlphaStation"));
        assert!(net.select_destination("AlphaStation", None).is_ok());
        // `BetaStation` (`bInitiallyActive=false`) stays discovery-gated until discovered.
        assert!(!net.is_discovered("BetaStation"));
        assert_eq!(
            net.select_destination("BetaStation", None),
            Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: "BetaStation".to_string(),
                map_package_name: "BetaRidge_P".to_string(),
            })
        );
        // `bSendOnly` station (`GammaOneWay`) must be rejected cleanly.
        assert_eq!(
            net.select_destination("GammaOneWay", None),
            Err(FastTravelSelectionError::SendOnlyStation {
                station_id: "GammaOneWay".to_string(),
            })
        );

        // Discover Southern Shelf (`Liar's Berg`) and Sanctuary, then verify bidirectional
        // round-trip travel across Glacial_P -> SouthernShelf_P -> Sanctuary_P -> Glacial_P.
        assert!(net.discover_map("LiarsBerg"));
        assert!(net.discover_station("Sanctuary"));
        assert!(net.is_discovered("SouthernShelf_P"));
        assert!(net.is_discovered("Sanctuary_P"));

        // Verify all 4 deterministic sorting modes.
        let by_story: Vec<String> = net
            .destinations_sorted(FastTravelDestinationSort::StoryOrder)
            .into_iter()
            .map(|n| n.map_package_name)
            .collect();
        let pos_glacial = by_story.iter().position(|m| m == "Glacial_P").unwrap();
        let pos_shelf = by_story.iter().position(|m| m == "SouthernShelf_P").unwrap();
        let pos_sanc = by_story.iter().position(|m| m == "Sanctuary_P").unwrap();
        assert!(pos_glacial < pos_shelf && pos_shelf < pos_sanc);

        let by_sanc_first = net.destinations_sorted(FastTravelDestinationSort::SanctuaryFirst);
        assert_eq!(by_sanc_first[0].map_package_name, "Sanctuary_P");

        let by_alpha = net.destinations_sorted(FastTravelDestinationSort::Alphabetical);
        for pair in by_alpha.windows(2) {
            assert!(
                pair[0].display_name.to_ascii_lowercase()
                    <= pair[1].display_name.to_ascii_lowercase()
            );
        }

        // Add an undiscovered runtime station and verify `DiscoveredFirst` puts discovered nodes first.
        let locked_def = ExtractedTravelDef {
            export_path: "GD_FastTravelStations.Frost.IceWest".to_string(),
            station_id: "IceWest".to_string(),
            display_name: "Three Horns Valley".to_string(),
            level_name: "Frost_P".to_string(),
            initially_active: false,
            send_only: false,
        };
        assert_eq!(net.ingest_cooked_definitions(&[locked_def], None), 1);
        let by_disc = net.destinations_sorted(FastTravelDestinationSort::DiscoveredFirst);
        // Undiscovered nodes (`BetaRidge_P`, `Frost_P`) must sort strictly after discovered nodes.
        let first_locked = by_disc.iter().position(|n| !n.discovered).unwrap();
        assert!(by_disc[..first_locked].iter().all(|n| n.discovered));
        assert!(by_disc[first_locked..].iter().all(|n| !n.discovered));
        assert!(by_disc[first_locked..].iter().any(|n| n.map_package_name == "Frost_P"));
        assert!(by_disc[first_locked..].iter().any(|n| n.map_package_name == "BetaRidge_P"));

        // Seamless bidirectional round-trip hops:
        // 1. Glacial_P -> SouthernShelf_P (Liar's Berg)
        let req1 = net
            .select_destination("Liar's Berg", None)
            .expect("Glacial -> SouthernShelf");
        assert_eq!(req1.target_map_name, "SouthernShelf_P");
        assert!(!req1.is_same_map);
        assert!(net.set_current_map(&req1.target_map_name));

        // 2. SouthernShelf_P -> Sanctuary_P
        let req2 = net
            .select_destination("Sanctuary_P", None)
            .expect("SouthernShelf -> Sanctuary");
        assert_eq!(req2.target_map_name, "Sanctuary_P");
        assert!(!req2.is_same_map);
        assert!(net.set_current_map(&req2.target_map_name));

        // 3. Sanctuary_P -> Glacial_P (Windshear Waste)
        let req3 = net
            .select_destination("Windshear Waste", None)
            .expect("Sanctuary -> Glacial");
        assert_eq!(req3.target_map_name, "Glacial_P");
        assert!(!req3.is_same_map);
        assert!(net.set_current_map(&req3.target_map_name));

        // Same-map warp gating: allowed by default, rejected when `allow_same_map_warp = false`.
        let same_ok = net
            .select_destination("Glacial_P", None)
            .expect("same-map warp allowed by default");
        assert!(same_ok.is_same_map);
        net.set_allow_same_map_warp(false);
        assert!(matches!(
            net.select_destination("Glacial_P", None),
            Err(FastTravelSelectionError::AlreadyAtDestination { .. })
        ));

        // Carryover sync round-trip preserves discovered zones cleanly.
        let mut carryover = CampaignTravelCarryover::default();
        net.export_to_carryover(&mut carryover);
        let mut restored = FastTravelNetworkState::new_vertical_slice();
        restored.sync_from_carryover(&carryover);
        assert!(restored.is_discovered("Glacial_P"));
        assert!(restored.is_discovered("SouthernShelf_P"));
        assert!(restored.is_discovered("Sanctuary_P"));
    }

    #[test]
    fn arrival_spawn_point_matching_prefers_exact_station_and_guards_non_finite_exits() {
        let mut st_main = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [100.0, 200.0, 50.0],
            Rotator::new(0, 16384, 0),
            vec![
                // Corrupt NaN exit must be skipped cleanly!
                StationExitPoint {
                    path: "Exit_Broken".to_string(),
                    location: [f32::NAN, 0.0, 0.0],
                    rotation: Rotator::default(),
                    yaw_deg: 0.0,
                },
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                    [120.0, 200.0, 50.0],
                    Rotator::new(0, 16384, 0),
                ),
            ],
        )
        .unwrap();
        st_main.travel_definition = Some("GD_FastTravelStations.Sanctuary.Sanctuary".to_string());

        let mut st_secondary = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_1",
            TravelStationKind::FastTravel,
            [500.0, 600.0, 50.0],
            Rotator::new(0, 32768, 0),
            vec![
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.StationTeleporterExitPoint_10",
                    [520.0, 600.0, 50.0],
                    Rotator::new(0, 32768, 0),
                ),
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.ExitTag_NorthGate",
                    [540.0, 610.0, 50.0],
                    Rotator::new(0, 8192, 0),
                ),
            ],
        )
        .unwrap();
        st_secondary.travel_definition =
            Some("GD_FastTravelStations.SouthernShelf.SouthernShelfTown".to_string());

        let state = FastTravelStationsState::from_stations(vec![st_main, st_secondary]);

        // 1. Exact station + spawn tag match.
        let exact = state
            .resolve_arrival_spawn(Some("SouthernShelfTown"), Some("ExitTag_NorthGate"))
            .expect("exact station+tag match");
        assert_eq!(exact.matched_by, ArrivalSpawnMatchKind::ExactStationExit);
        assert_eq!(exact.location, [540.0, 610.0, 50.0]);
        assert!((exact.yaw_deg - 45.0).abs() < 1.0e-3);

        // 2. Matched station primary finite exit (skips NaN exit 0 cleanly!).
        let primary_match = state
            .resolve_arrival_spawn(Some("Sanctuary"), None)
            .expect("matched station primary finite exit");
        assert_eq!(
            primary_match.matched_by,
            ArrivalSpawnMatchKind::MatchedStationPrimaryExit
        );
        assert_eq!(primary_match.location, [120.0, 200.0, 50.0]);
        assert!(primary_match.location.iter().all(|c| c.is_finite()));

        // 3. Tag-only match across stations when station ID is unknown.
        let tag_match = state
            .resolve_arrival_spawn(Some("UnknownStation"), Some("ExitTag_NorthGate"))
            .expect("tag fallback match");
        assert_eq!(tag_match.matched_by, ArrivalSpawnMatchKind::MatchedExitTag);
        assert_eq!(tag_match.location, [540.0, 610.0, 50.0]);

        // 4. Primary FastTravel fallback when neither station ID nor tag matches.
        let fallback = state
            .resolve_arrival_spawn(Some("OtherStation"), None)
            .expect("primary fallback");
        assert_eq!(
            fallback.matched_by,
            ArrivalSpawnMatchKind::PrimaryFastTravelFallback
        );
        assert_eq!(fallback.location, [120.0, 200.0, 50.0]);

        // 5. ResurrectCheckpoint fallback when no FastTravel station exists.
        let cp = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.ResurrectTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            [300.0, 300.0, 25.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.CheckpointExit_0",
                [310.0, 300.0, 25.0],
                Rotator::default(),
            )],
        )
        .unwrap();
        let cp_only = FastTravelStationsState::from_stations(vec![cp]);
        let cp_match = cp_only
            .resolve_arrival_spawn(None, None)
            .expect("checkpoint fallback");
        assert_eq!(
            cp_match.matched_by,
            ArrivalSpawnMatchKind::ResurrectCheckpointFallback
        );
        assert_eq!(cp_match.location, [310.0, 300.0, 25.0]);
    }

    #[test]
    fn station_activation_deploy_countdown_cancel_warp_arrival_and_nan_guards() {
        let mut act = FastTravelActivationState::new();
        assert_eq!(act.phase(), FastTravelStationPhase::Dormant);
        assert_eq!(act.deploy_progress(), 0.0);
        assert!(!act.is_input_locked());

        // Deploy station with NaN duration falls back cleanly to DEFAULT_STATION_DEPLOY_SECS.
        assert!(act.begin_deploy("FastTravelStation_0", f32::NAN));
        assert_eq!(act.phase(), FastTravelStationPhase::Deploying);
        act.advance(f32::NAN);
        act.advance(-1.0);
        assert_eq!(act.phase(), FastTravelStationPhase::Deploying);
        act.advance(DEFAULT_STATION_DEPLOY_SECS * 0.5);
        assert!(act.deploy_progress() > 0.45 && act.deploy_progress() < 0.55);
        act.advance(DEFAULT_STATION_DEPLOY_SECS);
        assert_eq!(act.phase(), FastTravelStationPhase::MenuOpen);
        assert_eq!(act.deploy_progress(), 1.0);

        let req = MapTransitionRequest {
            target_map_name: "Sanctuary_P".to_string(),
            target_station_id: "Sanctuary".to_string(),
            target_display_name: "Sanctuary".to_string(),
            target_upk_path: PathBuf::from("Sanctuary_P.upk"),
            is_same_map: false,
        };

        // Confirm destination -> cancellable Countdown -> cancel returns to MenuOpen!
        assert!(act.confirm_destination(req.clone(), 0.5, 1.0));
        assert_eq!(act.phase(), FastTravelStationPhase::Countdown);
        act.advance(0.2);
        assert!((act.countdown_remaining_secs() - 0.3).abs() < 1.0e-4);
        assert!(act.countdown_progress() > 0.35 && act.countdown_progress() < 0.45);
        assert!(!act.is_input_locked());
        assert!(act.cancel_countdown());
        assert_eq!(act.phase(), FastTravelStationPhase::MenuOpen);

        // Confirm again and let countdown overflow cleanly into Warping -> ReadyToLoad.
        assert!(act.confirm_destination(req.clone(), 0.3, 1.0));
        act.advance(0.5); // 0.3 finishes countdown, 0.2 advances warp tunnel!
        assert_eq!(act.phase(), FastTravelStationPhase::Warping);
        assert!(act.is_input_locked());
        assert!(!act.cancel_countdown());
        assert!(!act.close_menu());
        assert!(act.tunnel_alpha() > 0.15 && act.tunnel_alpha() < 0.25);
        assert_eq!(act.warp_state().phase_label(), "warp_tunnel_in");
        assert!((act.warp_state().remaining_secs() - 0.8).abs() < 1.0e-4);

        act.advance(0.8);
        assert_eq!(act.phase(), FastTravelStationPhase::ReadyToLoad);
        assert_eq!(act.tunnel_alpha(), 1.0);
        let ready = act
            .take_ready_request()
            .expect("ready transition request must be emitted");
        assert_eq!(ready, req);
        assert_eq!(act.phase(), FastTravelStationPhase::Dormant);

        // Arrival flash fades out cleanly to Dormant.
        act.begin_arrival_flash(0.5);
        assert_eq!(act.phase(), FastTravelStationPhase::Arriving);
        assert_eq!(act.arrival_flash_alpha(), 1.0);
        act.advance(0.25);
        assert!((act.arrival_flash_alpha() - 0.5).abs() < 1.0e-4);
        act.advance(0.25);
        assert_eq!(act.phase(), FastTravelStationPhase::Dormant);
        assert_eq!(act.arrival_flash_alpha(), 0.0);
    }

    #[test]
    fn southern_shelf_arrival_prefers_waterfront_to_glacial_over_generic_fast_travel() {
        // Synthetic SouthernShelf_P layout: generic FastTravelStation_0 in town +
        // LevelTravelStation_0 (`WaterfrontToGlacial`) at the Windshear Waste arrival dock.
        let mut generic_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [900.0, 800.0, 100.0],
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                [920.0, 800.0, 100.0],
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        generic_ft.level = "SouthernShelf_P".to_string();
        generic_ft.travel_definition =
            Some("GD_FastTravelStations.SouthernShelf.SouthernShelfTown".to_string());

        let mut dock_arrival = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            [120.0, 40.0, 20.0],
            Rotator::new(0, 8192, 0),
            vec![
                // Corrupt NaN exit must be skipped cleanly in favor of the finite dock exit.
                StationExitPoint {
                    path: "TheWorld.PersistentLevel.Exit_Bad".to_string(),
                    location: [f32::NAN, 0.0, 0.0],
                    rotation: Rotator::default(),
                    yaw_deg: 0.0,
                },
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.StationTeleporterExitPoint_Dock0",
                    [150.0, 60.0, 25.0],
                    Rotator::new(0, 8192, 0),
                ),
            ],
        )
        .unwrap();
        dock_arrival.level = "SouthernShelf_Dynamic".to_string();
        dock_arrival.travel_definition =
            Some("GD_LevelTravelStations.SouthernShelf.WaterfrontToGlacial".to_string());
        dock_arrival.can_resurrect = false;

        let state = FastTravelStationsState::from_stations(vec![generic_ft.clone()])
            .with_level_travel_arrivals(vec![dock_arrival.clone()]);

        // `SouthernShelf_P` prefers `WaterfrontToGlacial` / `LevelTravelStation_0` over generic
        // Fast Travel exits via both `initial_arrival_exit_point` and `initial_spawn_exit_point`.
        let (loc, yaw) = state
            .initial_arrival_exit_point("SouthernShelf_P")
            .expect("SouthernShelf_P must resolve dock arrival");
        assert_eq!(loc, [150.0, 60.0, 25.0]);
        assert!((yaw - 45.0).abs() < 1.0e-3);
        assert_eq!(
            state.initial_arrival_exit_point("SouthernShelf.upk"),
            Some(([150.0, 60.0, 25.0], yaw))
        );
        assert_eq!(
            state.initial_spawn_exit_point(),
            Some(([150.0, 60.0, 25.0], yaw))
        );

        // `resolve_arrival_spawn` for SouthernShelf_P without an explicit town tag also prefers
        // the Windshear Waste dock arrival, while an explicit town station ID still resolves to town.
        let resolved_dock = state
            .resolve_arrival_spawn(Some("SouthernShelf_P"), None)
            .expect("SouthernShelf_P arrival spawn");
        assert_eq!(resolved_dock.location, [150.0, 60.0, 25.0]);
        assert_eq!(
            resolved_dock.station_path,
            "TheWorld.PersistentLevel.LevelTravelStation_0"
        );
        let resolved_town = state
            .resolve_arrival_spawn(Some("SouthernShelfTown"), None)
            .expect("explicit town Fast Travel station still resolves directly");
        assert_eq!(resolved_town.location, [920.0, 800.0, 100.0]);

        // Non-SouthernShelf map names keep primary Fast Travel exit logic strictly invariant.
        let (sanc_loc, sanc_yaw) = state
            .initial_arrival_exit_point("Sanctuary_P")
            .expect("Sanctuary_P falls back to primary FastTravel exit");
        assert_eq!(sanc_loc, [920.0, 800.0, 100.0]);
        assert!((sanc_yaw - 90.0).abs() < 1.0e-3);

        // When `WaterfrontToGlacial` / `LevelTravelStation_0` is absent, `SouthernShelf_P`
        // falls back gracefully to the primary Fast Travel exit.
        let fallback_only = FastTravelStationsState::from_stations(vec![generic_ft]);
        let (fb_loc, fb_yaw) = fallback_only
            .initial_arrival_exit_point("SouthernShelf_P")
            .expect("SouthernShelf_P must fall back cleanly when dock station is absent");
        assert_eq!(fb_loc, [920.0, 800.0, 100.0]);
        assert!((fb_yaw - 90.0).abs() < 1.0e-3);
    }

    #[test]
    fn southern_shelf_arrival_prefers_waterfront_to_glacial_inside_stations_and_lt0_fallback() {
        let generic_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [800.0, 100.0, 50.0],
            Rotator::new(0, 0, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_Town0",
                [820.0, 100.0, 50.0],
                Rotator::new(0, 0, 0),
            )],
        )
        .unwrap();

        // Station named `LevelTravelStation_0` (no `WaterfrontToGlacial` string) still takes
        // priority over generic FastTravel on `SouthernShelf_P`.
        let lt0_only = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            [200.0, 50.0, 10.0],
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_LT0",
                [210.0, 55.0, 12.0],
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        let state_lt0 = FastTravelStationsState::from_stations(vec![generic_ft.clone(), lt0_only.clone()]);
        assert_eq!(
            state_lt0.initial_arrival_exit_point("SouthernShelf_P"),
            Some(([210.0, 55.0, 12.0], 90.0))
        );

        // Explicit `WaterfrontToGlacial` ranks ahead of a generic `LevelTravelStation_0`.
        let mut w2g = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_1",
            TravelStationKind::ResurrectCheckpoint,
            [40.0, 20.0, 5.0],
            Rotator::new(0, 32768, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_WaterfrontToGlacial",
                [45.0, 25.0, 8.0],
                Rotator::new(0, 32768, 0),
            )],
        )
        .unwrap();
        w2g.travel_definition = Some("GD_LevelTravel.WaterfrontToGlacial".to_string());
        let state_both = FastTravelStationsState::from_stations(vec![generic_ft, lt0_only, w2g]);
        assert_eq!(
            state_both.initial_arrival_exit_point("southern_shelf"),
            Some(([45.0, 25.0, 8.0], 180.0))
        );
    }

    #[test]
    fn wd9_arrival_spawn_resolution_portal_vs_fast_travel_vs_player_start_and_fallback() {
        let zero_fb = ([0.0f32, 0.0, 0.0], 0.0f32);
        let mk_station = |path: &str,
                          level: &str,
                          kind: TravelStationKind,
                          def: &str,
                          loc: [f32; 3],
                          yaw: i32,
                          exit_path: &str,
                          exit_loc: [f32; 3]| {
            let rot = Rotator::new(0, yaw, 0);
            let exit = StationExitPoint::new(exit_path, exit_loc, rot);
            let mut st = PlacedTravelStation::synthetic(path, kind, loc, rot, vec![exit]).unwrap();
            st.level = level.to_string();
            st.travel_definition = Some(def.to_string());
            st
        };

        // 1. SouthernShelf_P: town Fast Travel station + two distinct LevelTravelStation docks
        //    (Windshear Waste barge `WaterfrontToGlacial` and Claptrap's ship `WaterfrontToIce`).
        let shelf_ft = mk_station(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            "SouthernShelf_P",
            TravelStationKind::FastTravel,
            "GD_FastTravelStations.SouthernShelf.SouthernShelfTown",
            [900.0, 400.0, 80.0],
            16384,
            "TheWorld.PersistentLevel.Exit_TownFT",
            [920.0, 400.0, 80.0],
        );
        let shelf_barge = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "SouthernShelf_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.SouthernShelf.WaterfrontToGlacial",
            [100.0, 50.0, 20.0],
            8192,
            "TheWorld.PersistentLevel.Exit_BargeDock",
            [130.0, 60.0, 22.0],
        );
        let shelf_ship = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_1",
            "SouthernShelf_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.SouthernShelf.WaterfrontToIce",
            [2400.0, -200.0, 40.0],
            32768,
            "TheWorld.PersistentLevel.Exit_ClaptrapShipDock",
            [2430.0, -210.0, 44.0],
        );

        let shelf_state = FastTravelStationsState::from_stations(vec![shelf_ft])
            .with_map_name("SouthernShelf_P")
            .with_level_travel_arrivals(vec![shelf_barge, shelf_ship]);

        // Glacial_P -> SouthernShelf_P via barge portal resolves to barge dock, NOT town FT.
        let from_glacial = resolve_arrival_spawn(
            &shelf_state,
            "SouthernShelf_P",
            Some("SouthernShelfFromGlacial"),
            zero_fb,
        );
        assert_eq!(from_glacial.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(from_glacial.location, [130.0, 60.0, 22.0]);
        assert!((from_glacial.yaw_deg - 45.0).abs() < 1.0e-3);

        // Ice_P -> SouthernShelf_P return via Claptrap's ship resolves to ship dock (NOT barge!).
        let from_ice = resolve_arrival_spawn(
            &shelf_state,
            "SouthernShelf_P",
            Some("SouthernShelfFromIce"),
            zero_fb,
        );
        assert_eq!(from_ice.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(from_ice.location, [2430.0, -210.0, 44.0]);
        assert!((from_ice.yaw_deg - 180.0).abs() < 1.0e-3);

        // Fast Travel warp to Liar's Berg resolves to FastTravelStation_0, NEVER a zone dock!
        let ft_req =
            ArrivalSpawnRequest::for_fast_travel("SouthernShelf_P", Some("Liar's Berg"), zero_fb);
        let ft_warp = shelf_state.resolve_arrival_pose(&ft_req);
        assert_eq!(ft_warp.source, ArrivalSpawnSource::MatchedFastTravelStation);
        assert_eq!(ft_warp.location, [920.0, 400.0, 80.0]);
        assert!((ft_warp.yaw_deg - 90.0).abs() < 1.0e-3);

        // 2. Bidirectional return tag helpers + Glacial_P barge exit resolution.
        let glacial_portals = early_game_level_portals_for_map("Glacial_P");
        assert_eq!(glacial_portals[0].return_arrival_tag(), "GlacialFromSouthernShelf");
        assert_eq!(
            inverse_arrival_tag("SouthernShelfFromGlacial", "SouthernShelf_P").as_deref(),
            Some("GlacialFromSouthernShelf")
        );
        assert_eq!(
            inverse_arrival_tag("WaterfrontToGlacial", "SouthernShelf_P").as_deref(),
            Some("GlacialFromSouthernShelf")
        );

        let glacial_barge = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "Glacial_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.Glacial.GlacialToWaterfront",
            [3100.0, 120.0, 60.0],
            49152,
            "TheWorld.PersistentLevel.Exit_GlacialBarge",
            [3080.0, 125.0, 62.0],
        );
        let glacial_intro_loc = [10.0, 10.0, 10.0];
        let glacial_intro_start = PlacedPlayerStart::synthetic(
            "TheWorld.PersistentLevel.PlayerStart_0",
            Some("IntroSpawn"),
            glacial_intro_loc,
            Rotator::default(),
        )
        .unwrap();
        let glacial_state = FastTravelStationsState::empty()
            .with_map_name("Glacial_P")
            .with_level_travel_arrivals(vec![glacial_barge])
            .with_player_starts(vec![glacial_intro_start]);

        let back_req =
            ArrivalSpawnRequest::for_portal("SouthernShelf_P", "Glacial_P", None, zero_fb);
        let back_to_glacial = glacial_state.resolve_arrival_pose(&back_req);
        assert_eq!(back_to_glacial.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(back_to_glacial.location, [3080.0, 125.0, 62.0]);
        assert!((back_to_glacial.yaw_deg - 270.0).abs() < 1.0e-3);

        // 3. Ice_P <-> Sanctuary_P outer gate bidirectional matching + PlayerStart tag matching.
        let sanc_ft = mk_station(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            "Sanctuary_P",
            TravelStationKind::FastTravel,
            "GD_FastTravelStations.Sanctuary.Sanctuary",
            [500.0, 500.0, 100.0],
            16384,
            "TheWorld.PersistentLevel.Exit_SanctuaryPlaza",
            [515.0, 500.0, 100.0],
        );
        let sanc_gate = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "Sanctuary_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.Sanctuary.SanctuaryToIce",
            [-400.0, -600.0, 30.0],
            0,
            "TheWorld.PersistentLevel.Exit_SanctuaryGate",
            [-380.0, -590.0, 32.0],
        );
        let sanc_state = FastTravelStationsState::from_stations(vec![sanc_ft])
            .with_map_name("Sanctuary_P")
            .with_level_travel_arrivals(vec![sanc_gate]);

        // Outer gate portal from Three Horns Divide places player at Sanctuary gate, not FT plaza.
        let sanc_portal = resolve_arrival_spawn(
            &sanc_state,
            "Sanctuary_P",
            Some("SanctuaryFromIce"),
            zero_fb,
        );
        assert_eq!(sanc_portal.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(sanc_portal.location, [-380.0, -590.0, 32.0]);

        // Fast Travel via `Station_Sanctuary` lands at Sanctuary plaza Fast Travel station.
        let sanc_fast = resolve_arrival_spawn(
            &sanc_state,
            "Sanctuary_P",
            Some("Station_Sanctuary"),
            zero_fb,
        );
        assert_eq!(sanc_fast.source, ArrivalSpawnSource::MatchedFastTravelStation);
        assert_eq!(sanc_fast.location, [515.0, 500.0, 100.0]);

        // Walking back Sanctuary_P -> Ice_P matches tagged cooked `PlayerStart` (`IceFromSanctuary`).
        let ice_gate_loc = [1800.0, 220.0, 48.0];
        let ice_gate_start = PlacedPlayerStart::synthetic(
            "TheWorld.PersistentLevel.WillowPlayerStart_OuterGate",
            Some("IceFromSanctuary"),
            ice_gate_loc,
            Rotator::new(0, 32768, 0),
        )
        .unwrap();
        let ice_state = FastTravelStationsState::empty()
            .with_map_name("Ice_P")
            .with_player_starts(vec![ice_gate_start]);
        let ice_return = resolve_arrival_spawn(
            &ice_state,
            "Ice_P",
            Some("IceFromSanctuary"),
            zero_fb,
        );
        assert_eq!(ice_return.source, ArrivalSpawnSource::MatchedPlayerStart);
        assert_eq!(ice_return.location, [1800.0, 220.0, 48.0]);
        assert!((ice_return.yaw_deg - 180.0).abs() < 1.0e-3);

        // 4. Fallback when tag is absent: prefers primary FT on populated map, CallerFallback on empty.
        let custom_fb_a = ([1.0, 2.0, 3.0], 15.0);
        let untagged_sanc = resolve_arrival_spawn(&sanc_state, "Sanctuary_P", None, custom_fb_a);
        assert_eq!(untagged_sanc.source, ArrivalSpawnSource::PrimaryFastTravelFallback);
        assert_eq!(untagged_sanc.location, [515.0, 500.0, 100.0]);

        let empty_state = FastTravelStationsState::empty();
        let custom_fb_b = ([77.0, 88.0, 99.0], 135.0);
        let caller_fb = resolve_arrival_spawn(&empty_state, "Ice_P", None, custom_fb_b);
        assert_eq!(caller_fb.source, ArrivalSpawnSource::CallerFallback);
        assert_eq!(caller_fb.location, [77.0, 88.0, 99.0]);
        assert!((caller_fb.yaw_deg - 135.0).abs() < 1.0e-3);

        // Non-finite caller fallback sanitizes cleanly to finite zone fallback!
        let bad_fb = ([f32::NAN, f32::INFINITY, 0.0], f32::NAN);
        let nan_fb = resolve_arrival_spawn(&empty_state, "Ice_P", None, bad_fb);
        assert_eq!(nan_fb.source, ArrivalSpawnSource::CallerFallback);
        assert!(nan_fb.location.iter().all(|c| c.is_finite()));
        assert!(nan_fb.yaw_deg.is_finite());
        assert_eq!(nan_fb.location, [0.0, 0.0, 128.0]);
    }

    #[test]
    fn wd9_station_proximity_discovery_idempotent_unlock_and_persistence() {
        let ice_loc = [1200.0, 300.0, 50.0];
        let ice_exit = StationExitPoint::new(
            "TheWorld.PersistentLevel.Exit_Ice0",
            [1220.0, 300.0, 50.0],
            Rotator::default(),
        );
        let mut ice_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            ice_loc,
            Rotator::default(),
            vec![ice_exit],
        )
        .unwrap();
        ice_ft.level = "Ice_P".to_string();
        ice_ft.travel_definition = Some("GD_FastTravelStations.Ice.IceEast".to_string());

        let cp_loc = [100.0, 100.0, 50.0];
        let mut checkpoint = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.ResurrectTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            cp_loc,
            Rotator::default(),
            Vec::new(),
        )
        .unwrap();
        checkpoint.level = "Ice_P".to_string();

        let mut placed = FastTravelStationsState::from_stations(vec![ice_ft.clone(), checkpoint.clone()])
            .with_map_name("Ice_P");
        let mut net = FastTravelNetworkState::new_early_campaign();
        assert!(net.set_current_map("Glacial_P"));
        assert!(!net.is_discovered("Ice_P"));
        assert!(matches!(
            net.select_destination("IceEast", None),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));

        // Non-finite inputs and negative radius return empty without mutating state.
        assert!(placed.discover_nearby_stations([f32::NAN, 0.0, 0.0], 500.0).is_empty());
        assert!(placed.discover_nearby_stations(ice_loc, -50.0).is_empty());
        assert!(placed.discover_nearby_stations(ice_loc, f32::NAN).is_empty());

        // Standing right on top of a New-U ResurrectCheckpoint must NOT discover a Fast Travel station.
        assert!(net.discover_nearby_stations(&mut placed, cp_loc, 250.0).is_empty());
        assert!(!net.is_discovered("Ice_P"));

        // Approaching within radius discovers `Three Horns - Divide` ONCE and unlocks travel destination!
        let newly = net.discover_nearby_stations(&mut placed, [1000.0, 300.0, 50.0], 300.0);
        assert_eq!(newly, vec!["Three Horns - Divide".to_string()]);
        assert!(placed.is_station_discovered("IceEast"));
        assert!(net.is_discovered("Ice_P"));
        let req = net
            .select_destination("Three Horns - Divide", None)
            .expect("discovered station must immediately unlock travel destination");
        assert_eq!(req.target_map_name, "Ice_P");
        assert_eq!(req.target_station_id, "IceEast");

        // Re-evaluating inside range or leaving & re-entering is strictly idempotent (empty Vec).
        assert!(net.discover_nearby_stations(&mut placed, ice_loc, 300.0).is_empty());
        assert!(net.discover_nearby_stations(&mut placed, [0.0, 0.0, 0.0], 300.0).is_empty());
        assert!(net.discover_nearby_stations(&mut placed, ice_loc, 300.0).is_empty());

        // Save persistence round-trip: seeded stations do NOT re-emit duplicate HUD notifications.
        let saved_placed_ids = placed.discovered_station_ids();
        assert_eq!(saved_placed_ids, vec!["IceEast".to_string()]);
        let mut reloaded_placed =
            FastTravelStationsState::from_stations(vec![ice_ft, checkpoint]).with_map_name("Ice_P");
        reloaded_placed.seed_discovered_stations(&saved_placed_ids);
        assert!(reloaded_placed.is_station_discovered("IceEast"));
        assert!(reloaded_placed.discover_nearby_stations(ice_loc, 400.0).is_empty());

        let saved_net_ids = net.export_discovered_station_ids();
        let mut reloaded_net = FastTravelNetworkState::new_early_campaign();
        reloaded_net.sync_from_station_ids(&saved_net_ids);
        assert!(reloaded_net.is_discovered("Ice_P"));
        assert!(reloaded_net.is_discovered("Glacial_P"));
        assert!(!reloaded_net.is_discovered("Sanctuary_P"));
    }

    #[test]
    fn wd9_cooked_package_scans_player_starts_and_station_object_definitions() {
        let zero_fb = ([0.0f32, 0.0, 0.0], 0.0f32);
        let mut b = ow_package::testkit::PackageBuilder::new_empty();
        let engine = b.add_import("Core", "Package", 0, "Engine");
        let willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_world = b.add_import("Core", "Class", engine, "World");
        let cls_level = b.add_import("Core", "Class", engine, "Level");
        let cls_player_start = b.add_import("Core", "Class", willow, "WillowPlayerStart");
        let cls_ft_obj = b.add_import("Core", "Class", willow, "FastTravelStationObject");
        let cls_lt_obj = b.add_import("Core", "Class", willow, "LevelTravelStationObject");
        let cls_def = b.add_import("Core", "Class", willow, "FastTravelStationDefinition");

        let world_ref = b.add_export_with(ow_package::testkit::Export::new(cls_world, "TheWorld", vec![0; 4]));
        let mut level_exp = ow_package::testkit::Export::new(cls_level, "PersistentLevel", vec![0; 4]);
        level_exp.outer = world_ref;
        let level_ref = b.add_export_with(level_exp);

        // Station definition asset (`StationDisplayName = "Synth Outpost"`).
        let mut def_payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        def_payload.extend(b.str_tag("StationDisplayName", "Synth Outpost"));
        def_payload.extend(b.name_tag("StationLevelName", "SynthZone_P"));
        def_payload.extend(b.none());
        let def_ref = b.add_export_with(ow_package::testkit::Export::new(cls_def, "SynthOutpostDef", def_payload));

        // WillowPlayerStart with `PlayerStartTag = "SynthFromGlacial"`.
        let mut ps_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let ps_loc: Vec<u8> = [320.0f32, -110.0, 48.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let ps_rot: Vec<u8> = [0i32, 16384, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        ps_payload.extend(b.struct_tag("Location", "Vector", &ps_loc));
        ps_payload.extend(b.struct_tag("Rotation", "Rotator", &ps_rot));
        ps_payload.extend(b.name_tag("PlayerStartTag", "SynthFromGlacial"));
        ps_payload.extend(b.none());
        let mut ps_exp = ow_package::testkit::Export::new(cls_player_start, "WillowPlayerStart_0", ps_payload);
        ps_exp.outer = level_ref;
        b.add_export_with(ps_exp);

        // FastTravelStationObject using `StationDefinition` fallback property.
        let mut ft_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let ft_loc: Vec<u8> = [800.0f32, 200.0, 64.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        ft_payload.extend(b.struct_tag("Location", "Vector", &ft_loc));
        ft_payload.extend(b.object_tag("StationDefinition", def_ref));
        ft_payload.extend(b.none());
        let mut ft_exp = ow_package::testkit::Export::new(cls_ft_obj, "FastTravelStationObject_0", ft_payload);
        ft_exp.outer = level_ref;
        b.add_export_with(ft_exp);

        // LevelTravelStationObject using `Tag`.
        let mut lt_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let lt_loc: Vec<u8> = [-250.0f32, 40.0, 16.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        lt_payload.extend(b.struct_tag("Location", "Vector", &lt_loc));
        lt_payload.extend(b.name_tag("Tag", "SynthToIce"));
        lt_payload.extend(b.none());
        let mut lt_exp = ow_package::testkit::Export::new(cls_lt_obj, "LevelTravelStationObject_0", lt_payload);
        lt_exp.outer = level_ref;
        b.add_export_with(lt_exp);

        let pkg = Package::from_decoded(PathBuf::new(), "SynthZone_P".to_string(), b.build())
            .expect("decode synthetic package");
        let bounds = aabb_corners(FALLBACK_LOCAL_MIN, FALLBACK_LOCAL_MAX);
        let scanned = scan_level_stations(&pkg, "SynthZone_P", &bounds, &bounds)
            .expect("scan synthetic level stations");

        assert_eq!(scanned.stations.len(), 1);
        assert_eq!(scanned.stations[0].kind, TravelStationKind::FastTravel);
        assert_eq!(scanned.stations[0].travel_definition.as_deref(), Some("SynthOutpostDef"));
        assert_eq!(scanned.level_travel_arrivals.len(), 1);
        assert_eq!(scanned.player_starts.len(), 1);
        assert_eq!(scanned.player_starts[0].tag.as_deref(), Some("SynthFromGlacial"));
        assert_eq!(scanned.player_starts[0].location, [320.0, -110.0, 48.0]);
        assert!((scanned.player_starts[0].yaw_deg - 90.0).abs() < 1.0e-3);

        let mut state = FastTravelStationsState::from_stations(scanned.stations)
            .with_map_name("SynthZone_P")
            .with_level_travel_arrivals(scanned.level_travel_arrivals)
            .with_player_starts(scanned.player_starts);
        for (p, tags) in scanned.station_tags {
            state = state.with_station_tags(p, tags);
        }
        state.station_display_names = scanned.station_display_names;

        // PlayerStart tag matches cleanly.
        let ps_pose = resolve_arrival_spawn(&state, "SynthZone_P", Some("SynthFromGlacial"), zero_fb);
        assert_eq!(ps_pose.source, ArrivalSpawnSource::MatchedPlayerStart);
        assert_eq!(ps_pose.location, [320.0, -110.0, 48.0]);

        // LevelTravelStationObject tag matches normalized return tag `SynthFromIce` -> `SynthToIce`!
        let lt_pose = resolve_arrival_spawn(&state, "SynthZone_P", Some("SynthFromIce"), zero_fb);
        assert_eq!(lt_pose.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(lt_pose.location, [-250.0, 40.0, 16.0]);

        // Proximity discovery reads cooked `StationDisplayName` from `StationDefinition`.
        let discovered = state.discover_nearby_stations([810.0, 200.0, 64.0], 100.0);
        assert_eq!(discovered, vec!["Synth Outpost".to_string()]);
    }

    #[test]
    fn p5_05_touch_cylinder_discovery_strict_gating_persistence_beacon_hints_and_spawn_tags() {
        // 1. Per-station cooked `StationTouchRadius` + `StationTouchHeight` cylinder discovery
        //    (matching `TravelStation.InitializeFromDefinition`: `Ice_P` = 2048 radius x 512 half-height).
        let ice_loc = [1000.0, 2000.0, 100.0];
        let ice_exit_loc = [1020.0, 2040.0, 100.0];
        let mut ice_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            ice_loc,
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_IceEast",
                ice_exit_loc,
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        ice_ft.level = "Ice_P".to_string();
        ice_ft.travel_definition = Some("GD_FastTravelStations.Zone1.IceEast".to_string());
        ice_ft.touch_radius = Some(2048.0);
        ice_ft.touch_height = Some(512.0);

        let expected_radius = 2048.0_f32;
        assert_eq!(
            ice_ft.effective_discovery_radius_uu(DEFAULT_STATION_DISCOVERY_RADIUS_UU),
            expected_radius
        );
        // Inside cooked 2048 uu cylinder (horizontal 1500 uu > 900 uu fallback, |dz| = 200 <= 512).
        let in_cyl_pos = [2500.0, 2000.0, 300.0];
        assert!(ice_ft.is_within_discovery_volume(in_cyl_pos, DEFAULT_STATION_DISCOVERY_RADIUS_UU));
        // Rejected when vertical delta exceeds cooked `StationTouchHeight = 512 uu`.
        let above_cyl_pos = [1100.0, 2000.0, 700.0];
        assert!(!ice_ft.is_within_discovery_volume(above_cyl_pos, DEFAULT_STATION_DISCOVERY_RADIUS_UU));
        // Non-finite inputs safely return false.
        assert!(!ice_ft.is_within_discovery_volume([f32::NAN, 0.0, 0.0], 900.0));
        assert!(!ice_ft.is_within_discovery_volume(ice_loc, -10.0));

        // Exact BL2 solo discovery notification wording (`WillowGame.int`).
        assert_eq!(
            format_station_discovered_message("Three Horns Divide"),
            "You Have Discovered Fast Travel Station Three Horns Divide"
        );

        let mut ice_placed = FastTravelStationsState::from_stations(vec![ice_ft.clone()])
            .with_map_name("Ice_P");

        // 2. Real-BL2 strict discovery gating: `bInitiallyActive` does NOT bypass Fast Travel
        //    discovery (`02_real_fast_travel_menu.png` + `Startup.upk`), preventing travel to
        //    locked/undiscovered zones until explicitly discovered!
        let mut strict_net = FastTravelNetworkState::new_strict_early_campaign();
        assert!(strict_net.strict_discovery_gating());
        assert!(strict_net.set_current_map("Sanctuary_P"));
        strict_net.set_allow_same_map_warp(false);

        let late_zone_def = ExtractedTravelDef {
            export_path: "GD_FastTravelStations.Zone1.Caverns".to_string(),
            station_id: "Caverns".to_string(),
            display_name: "Caustic Caverns".to_string(),
            level_name: "Caverns_P".to_string(),
            initially_active: true,
            send_only: false,
        };
        assert_eq!(strict_net.ingest_cooked_definitions(&[late_zone_def], None), 1);
        assert!(
            !strict_net.is_discovered("Caverns_P"),
            "in strict BL2 mode bInitiallyActive must NOT auto-unlock undiscovered zones for Fast Travel"
        );
        assert!(matches!(
            strict_net.select_destination("Caverns", None),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));
        assert!(matches!(
            strict_net.select_destination("IceEast", None),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));

        // Activation controller refuses locked/undiscovered destinations before entering Countdown.
        let mut activation = FastTravelActivationState::new();
        assert!(activation.open_menu("TheWorld.PersistentLevel.FastTravelStation_0"));
        assert!(matches!(
            activation.confirm_destination_checked(&strict_net, "IceEast", None, 1.0, 2.0),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));
        assert_eq!(activation.phase(), FastTravelStationPhase::MenuOpen);

        // `plan_fast_travel_transition_checked` refuses undiscovered destinations even when .upk exists on disk!
        let tmp_dir = std::env::temp_dir().join("ow_p5_05_checked_ft_test");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        std::fs::write(tmp_dir.join("Sanctuary_P.upk"), b"synth").unwrap();
        std::fs::write(tmp_dir.join("Ice_P.upk"), b"synth").unwrap();
        std::fs::write(tmp_dir.join("Caverns_P.upk"), b"synth").unwrap();

        assert!(matches!(
            plan_fast_travel_transition_checked(
                &strict_net,
                "Sanctuary_P",
                "GD_FastTravelStations.Zone1.IceEast",
                "Ice_P",
                &tmp_dir,
            ),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));

        // Approaching `Ice_P` station within its cooked 2048 uu cylinder discovers & unlocks it!
        let approach_pos = [2400.0, 2000.0, 180.0];
        let newly = strict_net.discover_nearby_stations(
            &mut ice_placed,
            approach_pos,
            DEFAULT_STATION_DISCOVERY_RADIUS_UU,
        );
        assert_eq!(newly.len(), 1);
        assert!(strict_net.is_discovered("Ice_P"));

        // Now both `plan_fast_travel_transition_checked` and `confirm_destination_checked` succeed!
        let checked_req = plan_fast_travel_transition_checked(
            &strict_net,
            "Sanctuary_P",
            "GD_FastTravelStations.Zone1.IceEast",
            "Ice_P",
            &tmp_dir,
        )
        .expect("discovered Ice_P must pass checked transition plan");
        assert_eq!(checked_req.target_map_name, "Ice_P");
        assert!(!checked_req.is_same_map);

        let confirmed = activation
            .confirm_destination_checked(&strict_net, "IceEast", Some(&tmp_dir), 1.0, 2.0)
            .expect("discovered destination must start countdown");
        assert_eq!(confirmed.target_map_name, "Ice_P");
        assert_eq!(activation.phase(), FastTravelStationPhase::Countdown);

        // Discovery persistence text round-trip + explicit `lock_destination`.
        let encoded = strict_net.encode_discovered_stations_text();
        assert!(encoded.contains("ow_ft_discovered_v1"));
        assert!(encoded.contains("IceEast"));
        assert!(!encoded.contains("Caverns"));

        let mut restored_net = FastTravelNetworkState::new_strict_early_campaign();
        let hydrated = restored_net.decode_discovered_stations_text(&encoded);
        assert!(hydrated >= 2);
        assert!(restored_net.is_discovered("Ice_P"));
        assert!(restored_net.is_discovered("Sanctuary_P"));
        assert!(!restored_net.is_discovered("SouthernShelf_P"));

        assert!(restored_net.lock_destination("IceEast"));
        assert!(!restored_net.is_discovered("Ice_P"));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // 3. Glacial_P Fast Travel arrival prefers `GlacialIgloo` ("Claptrap's Place") over
        //    send-only intro cliff `Glacial`, and cooked neighbor portal tags resolve cleanly!
        let cliff_loc = [100.0, 100.0, 10.0];
        let cliff_exit_loc = [110.0, 100.0, 10.0];
        let mut glacial_cliff = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_2",
            TravelStationKind::FastTravel,
            cliff_loc,
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_IntroCliff",
                cliff_exit_loc,
                Rotator::default(),
            )],
        )
        .unwrap();
        glacial_cliff.level = "Glacial_P".to_string();
        glacial_cliff.travel_definition = Some("GD_FastTravelStations.Zone1.Glacial".to_string());

        let igloo_loc = [900.0, 500.0, 40.0];
        let igloo_exit_loc = [920.0, 520.0, 42.0];
        let mut glacial_igloo = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            igloo_loc,
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_ClaptrapPlace",
                igloo_exit_loc,
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        glacial_igloo.level = "Glacial_P".to_string();
        glacial_igloo.travel_definition = Some("GD_FastTravelStations.Zone1.GlacialIgloo".to_string());

        let glacial_state =
            FastTravelStationsState::from_stations(vec![glacial_cliff, glacial_igloo])
                .with_map_name("Glacial_P");
        let zero_fb = ([0.0_f32; 3], 0.0_f32);
        let claptrap_req = ArrivalSpawnRequest::for_fast_travel(
            "Glacial_P",
            Some("Claptrap's Place"),
            zero_fb,
        );
        let claptrap_pose = glacial_state.resolve_arrival_pose(&claptrap_req);
        assert_eq!(claptrap_pose.source, ArrivalSpawnSource::MatchedFastTravelStation);
        assert_eq!(claptrap_pose.location, igloo_exit_loc);

        // Cooked Ice_P -> IceCanyon_P portal alias round-trip.
        let gate_loc = [-500.0, 800.0, 30.0];
        let gate_exit_loc = [-480.0, 810.0, 32.0];
        let mut canyon_gate = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_4",
            TravelStationKind::ResurrectCheckpoint,
            gate_loc,
            Rotator::new(0, 8192, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_CanyonGate",
                gate_exit_loc,
                Rotator::new(0, 8192, 0),
            )],
        )
        .unwrap();
        canyon_gate.level = "Ice_P".to_string();
        canyon_gate.travel_definition =
            Some("GD_LevelTravelStations.Zone1.IceToIceCanyon".to_string());
        let ice_with_gate = FastTravelStationsState::from_stations(vec![ice_ft])
            .with_map_name("Ice_P")
            .with_level_travel_arrivals(vec![canyon_gate]);
        let from_canyon = resolve_arrival_spawn(
            &ice_with_gate,
            "Ice_P",
            Some("IceFromIceCanyon"),
            zero_fb,
        );
        assert_eq!(from_canyon.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(from_canyon.location, gate_exit_loc);

        // 4. Station hologram beacon visual hints & full lowercase banner rasterization.
        let hints_far = ice_placed.beacon_visual_hints([9999.0, 9999.0, 100.0], 0.5, false);
        let hints_open = ice_placed.beacon_visual_hints([1050.0, 2000.0, 100.0], 0.5, true);
        let hints_nan = ice_placed.beacon_visual_hints([f32::NAN, 0.0, 0.0], f32::NAN, false);
        assert_eq!(hints_far.len(), 1);
        assert_eq!(hints_open[0].banner_label, "Three Horns Divide");
        assert!(hints_open[0].discovered);
        assert!(hints_open[0].within_discovery_volume);
        assert!(hints_open[0].within_interact_distance);
        assert!(
            hints_open[0].eye_projection_beam_intensity > hints_far[0].eye_projection_beam_intensity,
            "Eye projection beam must intensify when ECHO menu is open at the station"
        );
        assert!(
            hints_open[0].console_pad_color_rgba[1] > hints_open[0].console_pad_color_rgba[0],
            "discovered Fast Travel console pad must glow green"
        );
        assert!(hints_nan[0].beacon_pulse.is_finite());
        assert!(hints_nan[0].holo_banner_position.iter().all(|c| c.is_finite()));

        // Verify full lowercase banner rasterization (e.g. "Southern Shelf", "Three Horns Divide").
        let mixed_banner = rasterize_holo_banner_texture("test_mixed", "Southern Shelf");
        let mmip = best_mip(&mixed_banner).expect("mixed-case banner mip");
        let lit_mixed = mmip.rgba.chunks_exact(4).filter(|px| px[3] > 180).count();
        assert!(lit_mixed > 600, "mixed-case lowercase banner must rasterize crisp glyphs, got {lit_mixed}");
        assert_eq!(mmip.rgba[3], 0);
    }

    fn ft_disk_cache_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct FtScratchDir(PathBuf);

    impl FtScratchDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow_ft_w64_{label}_{}_{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for FtScratchDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn assert_ft_states_bit_identical(a: &FastTravelStationsState, b: &FastTravelStationsState) {
        assert_eq!(a.map_name, b.map_name);
        assert_eq!(a.stations.len(), b.stations.len());
        for (sa, sb) in a.stations.iter().zip(b.stations.iter()) {
            assert_eq!(sa.level, sb.level);
            assert_eq!(sa.path, sb.path);
            assert_eq!(sa.kind, sb.kind);
            assert_eq!(sa.travel_definition, sb.travel_definition);
            assert_eq!(sa.teleport_dest_path, sb.teleport_dest_path);
            assert_eq!(sa.location.map(f32::to_bits), sb.location.map(f32::to_bits));
            assert_eq!(sa.rotation, sb.rotation);
            assert_eq!(sa.draw_scale.to_bits(), sb.draw_scale.to_bits());
            assert_eq!(sa.draw_scale3d.map(f32::to_bits), sb.draw_scale3d.map(f32::to_bits));
            assert_eq!(sa.world_aabb.min.map(f32::to_bits), sb.world_aabb.min.map(f32::to_bits));
            assert_eq!(sa.world_aabb.max.map(f32::to_bits), sb.world_aabb.max.map(f32::to_bits));
            assert_eq!(sa.can_resurrect, sb.can_resurrect);
            assert_eq!(sa.touch_radius.map(f32::to_bits), sb.touch_radius.map(f32::to_bits));
            assert_eq!(sa.touch_height.map(f32::to_bits), sb.touch_height.map(f32::to_bits));
            assert_eq!(sa.exit_points.len(), sb.exit_points.len());
            for (ea, eb) in sa.exit_points.iter().zip(sb.exit_points.iter()) {
                assert_eq!(ea.path, eb.path);
                assert_eq!(ea.location.map(f32::to_bits), eb.location.map(f32::to_bits));
                assert_eq!(ea.rotation, eb.rotation);
                assert_eq!(ea.yaw_deg.to_bits(), eb.yaw_deg.to_bits());
            }
        }
        assert_eq!(a.level_travel_arrivals.len(), b.level_travel_arrivals.len());
        assert_eq!(a.player_starts.len(), b.player_starts.len());
        assert_eq!(a.station_tags, b.station_tags);
        assert_eq!(a.station_display_names, b.station_display_names);
        assert_eq!(a.section_slots, b.section_slots);
        assert_eq!(a.material_paths, b.material_paths);
        assert_eq!(a.bone_count, b.bone_count);
        assert_eq!(a.fast_travel_texture_key, b.fast_travel_texture_key);
        assert_eq!(a.checkpoint_texture_key, b.checkpoint_texture_key);
        assert_eq!(a.has_distinct_checkpoint_material, b.has_distinct_checkpoint_material);
        assert_eq!(a.respawn_exit_cursor, b.respawn_exit_cursor);
        assert_eq!(a.mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)),
                   b.mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)));
        if let (Some(ma), Some(mb)) = (&a.mesh, &b.mesh) {
            for (va, vb) in ma.vertices.iter().zip(mb.vertices.iter()) {
                assert_eq!(va.position.map(f32::to_bits), vb.position.map(f32::to_bits));
                assert_eq!(va.normal.map(f32::to_bits), vb.normal.map(f32::to_bits));
                assert_eq!(va.uv.map(f32::to_bits), vb.uv.map(f32::to_bits));
                assert_eq!(va.lightmap_uv.map(f32::to_bits), vb.lightmap_uv.map(f32::to_bits));
            }
        }
        assert_eq!(a.checkpoint_mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)),
                   b.checkpoint_mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)));
        assert_eq!(a.textures, b.textures);
    }

    #[test]
    fn fast_travel_destinations_and_scene_disk_caches_roundtrip_invalidate_and_recover() {
        use ow_package::testkit::PackageBuilder;

        let _guard = ft_disk_cache_test_guard();
        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        FT_SCENE_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);

        let cooked = FtScratchDir::new("dest_cooked");
        let cache_dir = FtScratchDir::new("dest_cache");

        // Synthetic Startup.upk with one FastTravelStationDefinition + two *_P.upk map files.
        let mut sb = PackageBuilder::new_empty();
        let cls_ft = sb.add_import("WillowGame", "Class", 0, "FastTravelStationDefinition");
        let mut payload = vec![0u8; 4];
        payload.extend_from_slice(&sb.str_tag("StationLevelName", "Sanctuary_P"));
        payload.extend_from_slice(&sb.str_tag("StationDisplayName", "Sanctuary Hub"));
        payload.extend_from_slice(&sb.none());
        sb.add_export(cls_ft, "Sanctuary", payload);
        let startup_path = cooked.0.join("Startup.upk");
        fs::write(&startup_path, sb.build()).unwrap();
        fs::write(cooked.0.join("Sanctuary_P.upk"), b"SYNTH_MAP_A").unwrap();
        fs::write(cooked.0.join("Glacial_P.upk"), b"SYNTH_MAP_B").unwrap();

        // 1. Cold destination discovery writes disk cache.
        let cold = discover_installed_travel_destinations_with_cache_dir(
            &cooked.0,
            "Glacial_P",
            Some(&cache_dir.0),
        );
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(cold.len(), 2);
        assert!(cold.iter().any(|d| d.map_package_name == "Glacial_P" && d.is_current_map));
        assert!(cold.iter().any(|d| d.display_name == "Sanctuary Hub" && !d.is_current_map));

        // 2. Warm destination discovery hits disk cache and re-applies `current_map` dynamically.
        Package::clear_load_cache();
        let warm = discover_installed_travel_destinations_with_cache_dir(
            &cooked.0,
            "Sanctuary_P",
            Some(&cache_dir.0),
        );
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(warm.len(), 2);
        assert!(warm.iter().any(|d| d.map_package_name == "Sanctuary_P" && d.is_current_map));
        assert!(warm.iter().any(|d| d.map_package_name == "Glacial_P" && !d.is_current_map));

        // 3. Stale mtime on Startup.upk invalidates destination disk cache.
        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let bumped = SystemTime::now() + std::time::Duration::from_secs(10);
        fs::OpenOptions::new()
            .write(true)
            .open(&startup_path)
            .unwrap()
            .set_modified(bumped)
            .unwrap();
        let after_mtime = discover_installed_travel_destinations_with_cache_dir(
            &cooked.0,
            "Glacial_P",
            Some(&cache_dir.0),
        );
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(cold, after_mtime);

        // 4. Corruption recovery for destination disk cache (bad magic, version, checksum flip, truncation, trailing).
        let upk_index = scan_cooked_upk_index(&cooked.0);
        let manifest = build_ft_dest_disk_manifest(&cooked.0, &upk_index);
        let cache_file = ft_dest_disk_cache_path(&cache_dir.0, &manifest);
        let valid_blob = fs::read(&cache_file).expect("destination cache blob must exist");

        let mut bad_magic = valid_blob.clone();
        bad_magic[0] ^= 0xFF;
        let mut bad_ver = valid_blob.clone();
        bad_ver[8..12].copy_from_slice(&77u32.to_le_bytes());
        let mut flipped = valid_blob.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x02;
        let truncated = valid_blob[..valid_blob.len() / 2].to_vec();
        let mut trailing = valid_blob.clone();
        trailing.push(0x99);

        for (label, bad) in [
            ("bad_magic", bad_magic),
            ("bad_ver", bad_ver),
            ("checksum_flip", flipped),
            ("truncated", truncated),
            ("trailing", trailing),
        ] {
            FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
            fs::write(&cache_file, &bad).unwrap();
            let recovered = discover_installed_travel_destinations_with_cache_dir(
                &cooked.0,
                "Glacial_P",
                Some(&cache_dir.0),
            );
            assert_eq!(
                FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed),
                0,
                "corrupt destination cache {label} must miss"
            );
            assert_eq!(recovered, cold);

            let healed = discover_installed_travel_destinations_with_cache_dir(
                &cooked.0,
                "Glacial_P",
                Some(&cache_dir.0),
            );
            assert_eq!(
                FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed),
                1,
                "destination cache must self-heal after {label}"
            );
            assert_eq!(healed, cold);
        }

        // 5. Scene state binary round-trip + corruption recovery on synthetic FastTravelStationsState.
        let mut st = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [100.0, -250.5, 42.25],
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_0",
                [140.0, -250.5, 42.25],
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        st.touch_radius = Some(1200.0);
        st.touch_height = Some(256.0);
        let mesh = build_hologram_mesh();
        let mut texs = DetMap::new();
        let lens_key = FastTravelStationsState::projector_lens_texture_key();
        texs.insert(lens_key.clone(), build_projector_lens_texture(&lens_key));
        let ft_state = FastTravelStationsState::from_stations(vec![st])
            .with_map_name("Glacial_P")
            .with_station_tags("TheWorld.PersistentLevel.FastTravelStation_0", vec!["GlacialIgloo".to_string()])
            .with_mesh_and_textures(mesh, vec![0], texs);

        let scene_manifest = FtSceneDiskManifest {
            cache_key_hash: 0x1234_5678_9ABC_DEF0,
            scene_map: "Glacial_P".to_string(),
            level_order_hash: 0x1111_2222_3333_4444,
            player_starts_hash: 0x5555_6666_7777_8888,
            sources: vec![FtDiskSourceEntry {
                path: "/synth/Glacial_P.upk".to_string(),
                file_len: 1024,
                modified_nanos: 1_700_000_000_000_000_000,
            }],
        };
        let encoded = encode_ft_scene_disk_cache(&scene_manifest, &ft_state)
            .expect("encode synthetic FastTravelStationsState");
        let decoded = decode_ft_scene_disk_cache(&encoded, &scene_manifest)
            .expect("decode synthetic FastTravelStationsState");
        assert_ft_states_bit_identical(&ft_state, &decoded);

        // Stale manifest mtime rejects decoded state.
        let mut stale_manifest = scene_manifest.clone();
        stale_manifest.sources[0].modified_nanos += 1;
        assert!(decode_ft_scene_disk_cache(&encoded, &stale_manifest).is_none());

        // Checksum flip rejects decoded state.
        let mut bad_scene = encoded.clone();
        let last = bad_scene.len() - 1;
        bad_scene[last] ^= 0x10;
        assert!(decode_ft_scene_disk_cache(&bad_scene, &scene_manifest).is_none());
    }

    #[test]
    fn fast_travel_disk_cache_env_and_default_dir_resolution_rules() {
        use std::ffi::OsStr;

        assert!(ft_default_disk_cache_dir().is_none());
        let repo = FtScratchDir::new("ft_repo_root");
        fs::write(repo.0.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::create_dir_all(repo.0.join("crates").join("sub")).unwrap();
        let nested = repo.0.join("crates").join("sub");

        assert_eq!(
            ft_resolve_default_disk_cache_dir_from(None, None, Some(&nested), None),
            Some(repo.0.join("local").join("cache").join("meta_v1")),
        );
        assert_eq!(
            ft_resolve_default_disk_cache_dir_from(
                Some(OsStr::new("1")),
                Some(OsStr::new("/tmp/ignored")),
                Some(&nested),
                None,
            ),
            None,
        );
        assert_eq!(
            ft_resolve_default_disk_cache_dir_from(
                Some(OsStr::new("0")),
                Some(OsStr::new("/tmp/custom_ft_cache")),
                Some(&nested),
                None,
            ),
            Some(PathBuf::from("/tmp/custom_ft_cache")),
        );
    }

    #[test]
    #[ignore = "benchmarks cold vs warm Fast Travel destinations & Glacial_P scene disk caches on installed BL2"]
    fn real_install_glacial_fast_travel_disk_cache_benchmark() {
        let _guard = ft_disk_cache_test_guard();
        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .expect("set OPENWILLOW_BL2 or OW_BL2_ROOT");
        let install = crate::find_install(&root).expect("installed Borderlands 2");
        let cache_dir = FtScratchDir::new("real_ft_bench");

        // 1. Installed Fast Travel destinations (40+ destinations from Startup.upk + *_P.upk).
        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_d0 = std::time::Instant::now();
        let cold_dests = discover_installed_travel_destinations_sorted_with_cache_dir(
            &install.cooked,
            Some(&cache_dir.0),
        );
        let d_cold_us = t_d0.elapsed().as_micros();

        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_d1 = std::time::Instant::now();
        let warm_dests = discover_installed_travel_destinations_sorted_with_cache_dir(
            &install.cooked,
            Some(&cache_dir.0),
        );
        let d_warm_us = t_d1.elapsed().as_micros();
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(cold_dests, warm_dests, "warm destinations must match cold bit-for-bit");
        assert!(cold_dests.len() >= 35, "expected ~40 installed destinations, got {}", cold_dests.len());

        // 2. Glacial_P FastTravelStationsState::load_from_scene (stations, meshes, textures, exit points).
        let loaded = ow_assets::movement::sanctuary::load(&install.cooked, "Glacial_P")
            .expect("load Glacial_P scene");
        let mut defs = loaded.defs;
        let mut space = ObjectSpace::new();

        FT_SCENE_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let t_s0 = std::time::Instant::now();
        let cold_state = FastTravelStationsState::load_from_scene_with_cache_dir(
            &loaded.scene,
            &mut defs,
            &mut space,
            Some(&cache_dir.0),
        )
        .expect("cold Glacial_P FastTravelStationsState");
        let s_cold_us = t_s0.elapsed().as_micros();

        FT_SCENE_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let t_s1 = std::time::Instant::now();
        let warm_state = FastTravelStationsState::load_from_scene_with_cache_dir(
            &loaded.scene,
            &mut defs,
            &mut space,
            Some(&cache_dir.0),
        )
        .expect("warm Glacial_P FastTravelStationsState");
        let s_warm_us = t_s1.elapsed().as_micros();

        assert_eq!(FT_SCENE_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_ft_states_bit_identical(&cold_state, &warm_state);

        let (st_count, verts, tris, texs) = cold_state.counts();
        let exits: usize = cold_state.stations().iter().map(|s| s.exit_points.len()).sum();
        println!(
            "fast_travel_station Glacial_P benchmark: destinations={} (cold={}.{:03} ms, warm={}.{:03} ms) | scene stations={}, verts={}, tris={}, texs={}, exits={} (cold={}.{:03} ms, warm={}.{:03} ms)",
            cold_dests.len(),
            d_cold_us / 1000,
            d_cold_us % 1000,
            d_warm_us / 1000,
            d_warm_us % 1000,
            st_count,
            verts,
            tris,
            texs,
            exits,
            s_cold_us / 1000,
            s_cold_us % 1000,
            s_warm_us / 1000,
            s_warm_us % 1000,
        );
        assert!(d_warm_us < 10_000, "warm destinations load too slow: {d_warm_us} us");
    }
}
