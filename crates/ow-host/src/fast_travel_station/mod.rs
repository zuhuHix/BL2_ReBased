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
pub(super) const LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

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
pub(super) const AIM_CONE_COS_MIN: f64 = 0.91;
/// Padding (uu) around station world AABBs for forgiving aim ray intersection (`UNVERIFIED`).
pub(super) const STATION_AIM_PAD: f64 = 16.0;

/// Fallback local pedestal + hologram bounds used when a synthetic station has no loaded skeletal mesh (`UNVERIFIED`).
pub(super) const FALLBACK_LOCAL_MIN: [f32; 3] = [-40.0, -95.0, 0.0];
pub(super) const FALLBACK_LOCAL_MAX: [f32; 3] = [110.0, 95.0, 285.0];

/// Upper bound on linear RGB components accepted from cooked `VectorParameterValues` (`material.rs`).
pub(super) const MAX_LINEAR_COLOR_COMPONENT: f32 = 64.0;

/// `SkeletalMeshSocket` names and clean-room zero-offset bone fallbacks on `Skel_FastTravel`.
/// Real socket relative locations are read at runtime from `native_mesh.sockets` (`AGENTS.md` rule 1).
pub(super) const PROJECTOR_SOCKET_SPECS: [(&str, &str, [f32; 3]); 4] = [
    ("FX_Player1Projector", "R_TopArm02", [0.0, 0.0, 0.0]),
    ("FX_Player2Projector", "L_TopArm02", [0.0, 0.0, 0.0]),
    ("FX_Player3Projector", "R_BottomArm02", [0.0, 0.0, 0.0]),
    ("FX_Player4Projector", "L_BottomArm02", [0.0, 0.0, 0.0]),
];
pub(super) const DATA_ORB_SOCKET_NAME: &str = "FX_DataOrb";
pub(super) const DATA_ORB_FALLBACK_BONE: &str = "Antenna3";
/// Clean-room fallback Z offset above `Antenna3` when `FX_DataOrb` socket is absent (`UNVERIFIED`).
pub(super) const DATA_ORB_FALLBACK_OFFSET: [f32; 3] = [0.0, 0.0, 16.0];

/// Clean-room fallback local offsets used only when a synthetic mesh has no `Skel_FastTravel` sockets/bones (`UNVERIFIED`).
pub(super) const DEFAULT_PROJECTOR_OFFSETS: [[f32; 3]; 4] = [
    [40.0, 32.0, 145.0],
    [40.0, -32.0, 145.0],
    [40.0, 32.0, 108.0],
    [40.0, -32.0, 108.0],
];
pub(super) const DEFAULT_EYE_LENS_LOCAL: [f32; 3] = [82.0, 0.0, 204.0];
pub(super) const DEFAULT_CONSOLE_PAD_LOCAL: [f32; 3] = [100.0, 0.0, 147.0];
pub(super) const DEFAULT_DATA_ORB_LOCAL: [f32; 3] = [15.0, 0.0, 260.0];
pub(super) const DEFAULT_HOLO_BANNER_LOCAL: [f32; 3] = [84.0, 0.0, 256.0];

/// Visual sizing constants for authentic alpha-blended Fast Travel holographic elements (`UNVERIFIED`).
pub(super) const PROJECTOR_LENS_HALF_SIZE: f32 = 6.5;
pub(super) const EYE_LENS_HALF_SIZE: f32 = 10.5;
pub(super) const DATA_ORB_LENS_HALF_SIZE: f32 = 8.5;
pub(super) const DATA_BEAM_BASE_RADIUS: f32 = 5.5;
pub(super) const DATA_BEAM_TOP_RADIUS: f32 = 15.0;
pub(super) const DATA_BEAM_HEIGHT: f32 = 32.0;
pub(super) const CONSOLE_PAD_HALF_SIZE: f32 = 10.5;
pub(super) const HOLO_BANNER_HEIGHT: f32 = 26.0;
pub(super) const HOLO_BANNER_MIN_WIDTH: f32 = 64.0;
pub(super) const HOLO_BANNER_MAX_WIDTH: f32 = 140.0;
pub(super) const HOLO_BANNER_CHAR_WIDTH: f32 = 11.5;

/// Linear RGB tint & HDR emissive constants for translucent holographic elements (`UNVERIFIED`).
pub(super) const LENS_TINT: [f32; 3] = [1.15, 1.25, 1.30];
pub(super) const LENS_EMISSIVE: [f32; 3] = [0.35, 1.15, 1.45];
pub(super) const BEAM_TINT: [f32; 3] = [0.85, 1.05, 1.15];
pub(super) const BEAM_EMISSIVE: [f32; 3] = [0.16, 0.72, 0.96];
pub(super) const CONSOLE_TINT: [f32; 3] = [0.95, 1.15, 0.95];
pub(super) const CONSOLE_EMISSIVE: [f32; 3] = [0.22, 1.05, 0.42];
pub(super) const BANNER_TINT: [f32; 3] = [1.15, 1.30, 1.35];
pub(super) const BANNER_EMISSIVE: [f32; 3] = [0.30, 1.20, 1.45];

/// Marker linear RGB accents (`UNVERIFIED`).
pub(super) const MARKER_CYAN: [f32; 3] = [0.18, 0.94, 1.0];
pub(super) const MARKER_GREEN: [f32; 3] = [0.22, 0.96, 0.44];

/// Fallback warm-orange linear tint used for `Mati_Checkpoint` only when `FastTravel_Comp` paint
/// baking is unavailable (`UNVERIFIED`).
pub(super) const CHECKPOINT_DIFFUSE_TINT: [f32; 3] = [0.92, 0.78, 0.62];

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

/// 3D Fast Travel kiosk hologram ring & warp-charge visual state (**UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FastTravelKioskVisualState {
    #[default]
    Idle,
    PlayerProximityGlow,
    WarpCharging { progress_01: f32 },
    WarpFlash,
}

/// Finite, deterministic visual outputs for the 3D Fast Travel kiosk hologram ring and warp beam
/// (**UNVERIFIED** host calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FastTravelKioskVisualOutput {
    /// Hologram ring angular rotation in radians, wrapped into `[0.0, TAU)`.
    pub ring_rotation_rad: f32,
    /// Vertical hologram bob offset in UE units.
    pub hologram_bob_uu: f32,
    /// Non-negative HDR emissive intensity multiplier.
    pub emissive_intensity: f32,
    /// Vertical warp-beam stretch factor (`>= 1.0`).
    pub warp_beam_stretch: f32,
}

impl FastTravelKioskVisualOutput {
    /// Returns `true` when all output channels are finite and within expected physical bounds.
    pub fn is_valid(&self) -> bool {
        self.ring_rotation_rad.is_finite()
            && self.hologram_bob_uu.is_finite()
            && self.emissive_intensity.is_finite()
            && self.emissive_intensity >= 0.0
            && self.warp_beam_stretch.is_finite()
            && self.warp_beam_stretch >= 1.0
    }
}

impl FastTravelKioskVisualState {
    /// Sanitizes `WarpCharging::progress_01` into finite `[0.0, 1.0]` (`NaN`/`±Inf` -> `0.0`).
    pub fn sanitize(self) -> Self {
        match self {
            FastTravelKioskVisualState::WarpCharging { progress_01 } => {
                let p = if progress_01.is_finite() {
                    progress_01.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                FastTravelKioskVisualState::WarpCharging { progress_01: p }
            }
            other => other,
        }
    }

    /// Angular spin speed (rad/s) for this kiosk visual state (`UNVERIFIED` host tuning).
    pub fn angular_speed_rad_per_sec(self) -> f32 {
        match self.sanitize() {
            FastTravelKioskVisualState::Idle => 0.65,
            FastTravelKioskVisualState::PlayerProximityGlow => 1.60,
            FastTravelKioskVisualState::WarpCharging { progress_01 } => 1.60 + progress_01 * 8.40,
            FastTravelKioskVisualState::WarpFlash => 10.00,
        }
    }

    /// Evaluates deterministic hologram ring rotation, vertical bob, emissive intensity, and
    /// warp-beam stretch at `time_sec` (non-finite `time_sec` is treated as `0.0`; `UNVERIFIED`).
    pub fn sample(self, time_sec: f32) -> FastTravelKioskVisualOutput {
        let t = if time_sec.is_finite() {
            f64::from(time_sec)
        } else {
            0.0_f64
        };
        let state = self.sanitize();
        let tau = core::f64::consts::TAU;
        let speed = f64::from(state.angular_speed_rad_per_sec());
        let ring_rotation_rad = (t * speed).rem_euclid(tau) as f32;

        let (hologram_bob_uu, emissive_intensity, warp_beam_stretch) = match state {
            FastTravelKioskVisualState::Idle => {
                let bob = (sin_f64(t * 1.4) * 2.0) as f32;
                let emissive = (1.0 + 0.12 * sin_f64(t * 2.2)) as f32;
                (bob, emissive, 1.0)
            }
            FastTravelKioskVisualState::PlayerProximityGlow => {
                let bob = (sin_f64(t * 2.4) * 3.5) as f32;
                let emissive = (1.80 + 0.15 * sin_f64(t * 3.8)) as f32;
                (bob, emissive, 1.25)
            }
            FastTravelKioskVisualState::WarpCharging { progress_01 } => {
                let p = f64::from(progress_01);
                let bob_amp = 3.5 * (1.0 - 0.75 * p);
                let bob = (sin_f64(t * (3.0 + 7.0 * p)) * bob_amp) as f32;
                let emissive = (1.95 + 2.25 * p + 0.25 * sin_f64(t * (6.0 + 12.0 * p))) as f32;
                let stretch = (1.25 + 2.35 * p) as f32;
                (bob, emissive.max(0.0), stretch.max(1.0))
            }
            FastTravelKioskVisualState::WarpFlash => (0.0, 6.0, 5.2),
        };

        FastTravelKioskVisualOutput {
            ring_rotation_rad,
            hologram_bob_uu,
            emissive_intensity,
            warp_beam_stretch,
        }
    }
}

/// Stateful, finite-guarded accumulator driving continuous 3D kiosk hologram ring spin and
/// warp-charge pulses across variable frame steps (`UNVERIFIED` host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FastTravelKioskAnimator {
    state: FastTravelKioskVisualState,
    elapsed_sec: f32,
    ring_angle_rad: f32,
}

impl Default for FastTravelKioskAnimator {
    fn default() -> Self {
        Self::new(FastTravelKioskVisualState::Idle)
    }
}

impl FastTravelKioskAnimator {
    pub fn new(initial: FastTravelKioskVisualState) -> Self {
        Self {
            state: initial.sanitize(),
            elapsed_sec: 0.0,
            ring_angle_rad: 0.0,
        }
    }

    pub const fn state(&self) -> FastTravelKioskVisualState {
        self.state
    }

    pub const fn elapsed_sec(&self) -> f32 {
        self.elapsed_sec
    }

    pub const fn ring_angle_rad(&self) -> f32 {
        self.ring_angle_rad
    }

    pub fn set_state(&mut self, next: FastTravelKioskVisualState) {
        self.state = next.sanitize();
    }

    /// Advances the kiosk animation by `dt_sec`, ignoring `NaN`, `±Inf`, and `dt <= 0.0`.
    pub fn advance(&mut self, dt_sec: f32) -> FastTravelKioskVisualOutput {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            let dt = f64::from(dt_sec.min(10.0));
            let next_elapsed = f64::from(self.elapsed_sec) + dt;
            self.elapsed_sec = if next_elapsed.is_finite() {
                next_elapsed as f32
            } else {
                0.0
            };
            let tau = core::f64::consts::TAU;
            let next_angle = f64::from(self.ring_angle_rad)
                + f64::from(self.state.angular_speed_rad_per_sec()) * dt;
            self.ring_angle_rad = if next_angle.is_finite() {
                next_angle.rem_euclid(tau) as f32
            } else {
                0.0
            };
        }
        let mut out = self.state.sample(self.elapsed_sec);
        out.ring_rotation_rad = self.ring_angle_rad;
        out
    }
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

pub(super) struct TravelStationArrayTyper;

impl ArrayTyper for TravelStationArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "ExitPoints" | "TouchVolumes" => Some(ElementType::Object),
            _ => None,
        }
    }
}

pub(super) fn material_instance_typer() -> SchemaTyper {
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

pub(super) fn find_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

pub(super) fn parse_linear_color(val: &PropValue) -> Option<[f32; 3]> {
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

pub(super) fn is_fast_travel_station_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("FastTravelStation")
        || leaf.eq_ignore_ascii_case("WillowFastTravelStation")
        || leaf.eq_ignore_ascii_case("FastTravelStationObject")
        || leaf.eq_ignore_ascii_case("WillowFastTravelStationObject")
}

pub(super) fn is_resurrect_travel_station_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("ResurrectTravelStation")
        || leaf.eq_ignore_ascii_case("WillowResurrectTravelStation")
}

pub(super) fn is_level_travel_station_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("LevelTravelStation")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStation")
        || leaf.eq_ignore_ascii_case("LevelTravelStationObject")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStationObject")
}

pub(super) fn is_player_start_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("PlayerStart")
        || leaf.eq_ignore_ascii_case("WillowPlayerStart")
        || (leaf.len() > "PlayerStart".len()
            && leaf[leaf.len() - "PlayerStart".len()..].eq_ignore_ascii_case("PlayerStart"))
}


// ------------------------------------------------------------------------------------------------
// Wave 23 #3: Proximity station digistruct animator & New-U checkpoint pulse / toast (UNVERIFIED)
// ------------------------------------------------------------------------------------------------

/// Default player wake radius (uu) transitioning a station from `Dormant` to `PoweringUp`
/// (**UNVERIFIED** host proximity calibration).
pub const DEFAULT_STATION_WAKE_RADIUS_UU: f32 = 750.0;

/// Default duration (seconds) of [`StationVisualPhase::PoweringUp`] (**UNVERIFIED** host timing).
pub const DEFAULT_STATION_POWER_UP_SEC: f32 = 0.55;

/// Default duration (seconds) of [`StationVisualPhase::TeleportCharge`] (**UNVERIFIED** host timing).
pub const DEFAULT_STATION_TELEPORT_CHARGE_SEC: f32 = 1.10;

/// Default duration (seconds) of [`StationVisualPhase::FlashOut`] (**UNVERIFIED** host timing).
pub const DEFAULT_STATION_FLASH_OUT_SEC: f32 = 0.45;

/// Default duration (seconds) of a [`NewUCheckpointPulse`] visual ring wave (**UNVERIFIED**).
pub const DEFAULT_NEW_U_PULSE_DURATION_SEC: f32 = 1.25;

/// Default max expanding halo ring radius (uu) for [`NewUCheckpointPulse`] (**UNVERIFIED**).
pub const DEFAULT_NEW_U_RING_MAX_RADIUS_UU: f32 = 240.0;

/// Proximity & digistruct animation lifecycle for a Fast Travel station pedestal
/// (**UNVERIFIED** host curve): `Dormant -> PoweringUp -> IdleSpin -> TeleportCharge -> FlashOut`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StationVisualPhase {
    #[default]
    Dormant,
    PoweringUp,
    IdleSpin,
    TeleportCharge,
    FlashOut,
}

impl StationVisualPhase {
    /// Human-readable phase label for diagnostics and visual routing.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dormant => "dormant",
            Self::PoweringUp => "powering_up",
            Self::IdleSpin => "idle_spin",
            Self::TeleportCharge => "teleport_charge",
            Self::FlashOut => "flash_out",
        }
    }
}

/// Finite, smooth visual parameters sampled from [`StationProximityAnimator`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationVisualFrame {
    pub phase: StationVisualPhase,
    /// Normalized progress within the current phase (`0.0..=1.0`).
    pub phase_progress: f32,
    /// HDR emissive intensity multiplier (`>= 0.0`).
    pub emissive_intensity: f32,
    /// Ring angular spin velocity (rad/s, `>= 0.0`).
    pub spin_speed_rad_per_sec: f32,
    /// Wrapped ring rotation angle in `[0.0, TAU)`.
    pub ring_angle_rad: f32,
    /// Normalized hologram beam opacity/intensity (`0.0..=1.0`).
    pub beam_intensity: f32,
    /// Vertical warp-beam stretch scale (`>= 1.0`).
    pub beam_stretch: f32,
    /// Digistruct flash-out overlay alpha (`0.0..=1.0`).
    pub flash_alpha: f32,
}

impl StationVisualFrame {
    /// True when every channel is finite and within its physical range.
    pub fn is_valid(&self) -> bool {
        self.phase_progress.is_finite()
            && (0.0..=1.0).contains(&self.phase_progress)
            && self.emissive_intensity.is_finite()
            && self.emissive_intensity >= 0.0
            && self.spin_speed_rad_per_sec.is_finite()
            && self.spin_speed_rad_per_sec >= 0.0
            && self.ring_angle_rad.is_finite()
            && (0.0..=core::f32::consts::TAU).contains(&self.ring_angle_rad)
            && self.beam_intensity.is_finite()
            && (0.0..=1.0).contains(&self.beam_intensity)
            && self.beam_stretch.is_finite()
            && self.beam_stretch >= 1.0
            && self.flash_alpha.is_finite()
            && (0.0..=1.0).contains(&self.flash_alpha)
    }
}

fn smoothstep01(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Stateful proximity-driven Fast Travel station digistruct animator stepping smoothly through
/// `Dormant -> PoweringUp -> IdleSpin -> TeleportCharge -> FlashOut` (**UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StationProximityAnimator {
    phase: StationVisualPhase,
    phase_elapsed_sec: f32,
    ring_angle_rad: f32,
    wake_radius_uu: f32,
    power_up_sec: f32,
    charge_sec: f32,
    flash_out_sec: f32,
}

impl Default for StationProximityAnimator {
    fn default() -> Self {
        Self::new(DEFAULT_STATION_WAKE_RADIUS_UU)
    }
}

impl StationProximityAnimator {
    /// Creates an animator starting in [`StationVisualPhase::Dormant`], sanitizing invalid radii.
    pub fn new(wake_radius_uu: f32) -> Self {
        let safe_radius = if wake_radius_uu.is_finite() && wake_radius_uu > 0.0 {
            wake_radius_uu.min(5000.0)
        } else {
            DEFAULT_STATION_WAKE_RADIUS_UU
        };
        Self {
            phase: StationVisualPhase::Dormant,
            phase_elapsed_sec: 0.0,
            ring_angle_rad: 0.0,
            wake_radius_uu: safe_radius,
            power_up_sec: DEFAULT_STATION_POWER_UP_SEC,
            charge_sec: DEFAULT_STATION_TELEPORT_CHARGE_SEC,
            flash_out_sec: DEFAULT_STATION_FLASH_OUT_SEC,
        }
    }

    /// Overrides phase durations (seconds), falling back to defaults on non-finite or `<= 0.0` values.
    pub fn with_timings(mut self, power_up_sec: f32, charge_sec: f32, flash_out_sec: f32) -> Self {
        self.power_up_sec = if power_up_sec.is_finite() && power_up_sec > 0.0 {
            power_up_sec.clamp(0.05, 10.0)
        } else {
            DEFAULT_STATION_POWER_UP_SEC
        };
        self.charge_sec = if charge_sec.is_finite() && charge_sec > 0.0 {
            charge_sec.clamp(0.05, 10.0)
        } else {
            DEFAULT_STATION_TELEPORT_CHARGE_SEC
        };
        self.flash_out_sec = if flash_out_sec.is_finite() && flash_out_sec > 0.0 {
            flash_out_sec.clamp(0.05, 10.0)
        } else {
            DEFAULT_STATION_FLASH_OUT_SEC
        };
        self
    }

    pub const fn phase(&self) -> StationVisualPhase {
        self.phase
    }

    pub const fn phase_elapsed_sec(&self) -> f32 {
        self.phase_elapsed_sec
    }

    pub const fn ring_angle_rad(&self) -> f32 {
        self.ring_angle_rad
    }

    pub const fn wake_radius_uu(&self) -> f32 {
        self.wake_radius_uu
    }

    /// Starts the [`StationVisualPhase::TeleportCharge`] ramp. Returns `false` if a teleport
    /// charge or flash-out is already underway.
    pub fn begin_teleport_charge(&mut self) -> bool {
        if matches!(
            self.phase,
            StationVisualPhase::TeleportCharge | StationVisualPhase::FlashOut
        ) {
            return false;
        }
        self.phase = StationVisualPhase::TeleportCharge;
        self.phase_elapsed_sec = 0.0;
        true
    }

    /// Cancels an active [`StationVisualPhase::TeleportCharge`], returning to [`StationVisualPhase::IdleSpin`].
    pub fn cancel_teleport_charge(&mut self) {
        if self.phase == StationVisualPhase::TeleportCharge {
            self.phase = StationVisualPhase::IdleSpin;
            self.phase_elapsed_sec = 0.0;
        }
    }

    /// Advances the animator by `dt_sec` using `player_distance_uu`. Non-finite or `<= 0.0` `dt_sec`
    /// leaves timers and angles untouched and returns the current valid frame.
    pub fn step(&mut self, dt_sec: f32, player_distance_uu: f32) -> StationVisualFrame {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.sample();
        }
        let dt = dt_sec.min(10.0);
        let in_range = player_distance_uu.is_finite()
            && player_distance_uu >= 0.0
            && player_distance_uu <= self.wake_radius_uu;

        // Advance phase elapsed time and handle transitions.
        match self.phase {
            StationVisualPhase::Dormant => {
                if in_range {
                    self.phase = StationVisualPhase::PoweringUp;
                    self.phase_elapsed_sec = 0.0;
                } else {
                    self.phase_elapsed_sec = 0.0;
                }
            }
            StationVisualPhase::PoweringUp => {
                if !in_range {
                    self.phase = StationVisualPhase::Dormant;
                    self.phase_elapsed_sec = 0.0;
                } else {
                    let next = self.phase_elapsed_sec + dt;
                    if !next.is_finite() || next >= self.power_up_sec {
                        self.phase = StationVisualPhase::IdleSpin;
                        self.phase_elapsed_sec = 0.0;
                    } else {
                        self.phase_elapsed_sec = next;
                    }
                }
            }
            StationVisualPhase::IdleSpin => {
                if !in_range {
                    self.phase = StationVisualPhase::Dormant;
                    self.phase_elapsed_sec = 0.0;
                } else {
                    let next = self.phase_elapsed_sec + dt;
                    self.phase_elapsed_sec = if next.is_finite() { next } else { 0.0 };
                }
            }
            StationVisualPhase::TeleportCharge => {
                let next = self.phase_elapsed_sec + dt;
                if !next.is_finite() || next >= self.charge_sec {
                    self.phase = StationVisualPhase::FlashOut;
                    self.phase_elapsed_sec = 0.0;
                } else {
                    self.phase_elapsed_sec = next;
                }
            }
            StationVisualPhase::FlashOut => {
                let next = self.phase_elapsed_sec + dt;
                if !next.is_finite() || next >= self.flash_out_sec {
                    self.phase = if in_range {
                        StationVisualPhase::IdleSpin
                    } else {
                        StationVisualPhase::Dormant
                    };
                    self.phase_elapsed_sec = 0.0;
                } else {
                    self.phase_elapsed_sec = next;
                }
            }
        }

        let pre_sample = self.sample();
        let tau = core::f64::consts::TAU;
        let next_angle =
            f64::from(self.ring_angle_rad) + f64::from(pre_sample.spin_speed_rad_per_sec) * f64::from(dt);
        self.ring_angle_rad = if next_angle.is_finite() {
            next_angle.rem_euclid(tau) as f32
        } else {
            0.0
        };
        self.sample()
    }

    /// Samples current smooth visual parameters without mutating internal state.
    pub fn sample(&self) -> StationVisualFrame {
        let phase_progress = match self.phase {
            StationVisualPhase::Dormant => 0.0,
            StationVisualPhase::PoweringUp => {
                (self.phase_elapsed_sec / self.power_up_sec).clamp(0.0, 1.0)
            }
            StationVisualPhase::IdleSpin => 1.0,
            StationVisualPhase::TeleportCharge => {
                (self.phase_elapsed_sec / self.charge_sec).clamp(0.0, 1.0)
            }
            StationVisualPhase::FlashOut => {
                (self.phase_elapsed_sec / self.flash_out_sec).clamp(0.0, 1.0)
            }
        };
        let phase_progress = if phase_progress.is_finite() {
            phase_progress
        } else {
            0.0
        };
        let e = smoothstep01(phase_progress);

        let (emissive_intensity, spin_speed_rad_per_sec, beam_intensity, beam_stretch, flash_alpha) =
            match self.phase {
                StationVisualPhase::Dormant => (0.20, 0.25, 0.08, 1.0, 0.0),
                StationVisualPhase::PoweringUp => (
                    0.20 + 1.40 * e,
                    0.25 + 1.35 * e,
                    0.08 + 0.57 * e,
                    1.0 + 0.25 * e,
                    0.0,
                ),
                StationVisualPhase::IdleSpin => {
                    let t = if self.phase_elapsed_sec.is_finite() {
                        f64::from(self.phase_elapsed_sec)
                    } else {
                        0.0
                    };
                    let breathe = 0.10 * (sin_f64(t * 2.4) as f32);
                    (1.60 + breathe, 1.60, 0.65 + 0.08 * (sin_f64(t * 2.0) as f32), 1.25, 0.0)
                }
                StationVisualPhase::TeleportCharge => (
                    1.60 + 3.40 * e,
                    1.60 + 8.40 * e,
                    0.65 + 0.35 * e,
                    1.25 + 3.25 * e,
                    0.18 * e,
                ),
                StationVisualPhase::FlashOut => {
                    let decay = 1.0 - e;
                    (
                        1.60 + 4.90 * decay,
                        1.60 + 8.40 * decay,
                        0.65 + 0.35 * decay,
                        1.25 + 4.00 * decay,
                        decay,
                    )
                }
            };

        StationVisualFrame {
            phase: self.phase,
            phase_progress,
            emissive_intensity: emissive_intensity.max(0.0),
            spin_speed_rad_per_sec: spin_speed_rad_per_sec.max(0.0),
            ring_angle_rad: self.ring_angle_rad.clamp(0.0, core::f32::consts::TAU),
            beam_intensity: beam_intensity.clamp(0.0, 1.0),
            beam_stretch: beam_stretch.max(1.0),
            flash_alpha: flash_alpha.clamp(0.0, 1.0),
        }
    }
}

/// Event emitted when a New-U checkpoint is activated (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewUCheckpointActivationEvent {
    pub station_path: String,
    pub display_name: String,
    /// `true` the very first time this checkpoint is activated in the session.
    pub first_discovery: bool,
    /// Solo discovery banner toast emitted strictly on first discovery (`None` on repeats).
    pub discovery_toast: Option<String>,
}

/// Tracks New-U checkpoint activation visual pulses and first-discovery toast emissions
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct NewUCheckpointPulse {
    duration_sec: f32,
    max_ring_radius_uu: f32,
    elapsed_sec: f32,
    active: bool,
    last_first_discovery: bool,
    activated_stations: DetSet<String>,
    pending_toast: Option<String>,
}

impl Default for NewUCheckpointPulse {
    fn default() -> Self {
        Self::new()
    }
}

impl NewUCheckpointPulse {
    /// Creates a new idle checkpoint pulse tracker with default host tuning.
    pub fn new() -> Self {
        Self {
            duration_sec: DEFAULT_NEW_U_PULSE_DURATION_SEC,
            max_ring_radius_uu: DEFAULT_NEW_U_RING_MAX_RADIUS_UU,
            elapsed_sec: 0.0,
            active: false,
            last_first_discovery: false,
            activated_stations: DetSet::new(),
            pending_toast: None,
        }
    }

    /// Overrides pulse duration (seconds) and expanding ring radius (uu), sanitizing non-finite values.
    pub fn with_config(mut self, duration_sec: f32, max_ring_radius_uu: f32) -> Self {
        if duration_sec.is_finite() && duration_sec > 0.0 {
            self.duration_sec = duration_sec.clamp(0.1, 10.0);
        }
        if max_ring_radius_uu.is_finite() && max_ring_radius_uu > 0.0 {
            self.max_ring_radius_uu = max_ring_radius_uu.min(2000.0);
        }
        self
    }

    /// Triggers an activation pulse at `station_path`, emitting a discovery toast strictly on the
    /// first visit to that station.
    pub fn trigger(
        &mut self,
        station_path: &str,
        display_name: &str,
    ) -> NewUCheckpointActivationEvent {
        let key = station_path.trim().to_ascii_lowercase();
        let first_discovery = !key.is_empty() && self.activated_stations.insert(key);
        let discovery_toast = if first_discovery {
            let msg = format_station_discovered_message(display_name);
            self.pending_toast = Some(msg.clone());
            Some(msg)
        } else {
            None
        };
        self.elapsed_sec = 0.0;
        self.active = true;
        self.last_first_discovery = first_discovery;

        NewUCheckpointActivationEvent {
            station_path: station_path.trim().to_string(),
            display_name: display_name.trim().to_string(),
            first_discovery,
            discovery_toast,
        }
    }

    /// True when `station_path` has already been discovered in this tracker.
    pub fn is_discovered(&self, station_path: &str) -> bool {
        let key = station_path.trim().to_ascii_lowercase();
        !key.is_empty() && self.activated_stations.contains(&key)
    }

    /// Consumes the pending first-discovery toast message, if any.
    pub fn take_toast(&mut self) -> Option<String> {
        self.pending_toast.take()
    }

    /// Borrows the pending first-discovery toast message, if any.
    pub fn peek_toast(&self) -> Option<&str> {
        self.pending_toast.as_deref()
    }

    /// Advances the active pulse timer by `dt_sec`, ignoring non-finite or `<= 0.0` steps.
    /// Returns `true` when the pulse was active and advanced (including the settling frame).
    pub fn step(&mut self, dt_sec: f32) -> bool {
        if !self.active || !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        let next = self.elapsed_sec + dt_sec.min(10.0);
        if !next.is_finite() || next >= self.duration_sec {
            self.elapsed_sec = 0.0;
            self.active = false;
            self.last_first_discovery = false;
        } else {
            self.elapsed_sec = next;
        }
        true
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Normalized pulse lifetime progress in `0.0..=1.0` (`0.0` when inactive).
    pub fn progress_01(&self) -> f32 {
        if !self.active || !self.elapsed_sec.is_finite() || !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            return 0.0;
        }
        let p = self.elapsed_sec / self.duration_sec;
        if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// Smooth HDR emissive flash intensity (`>= 0.0`, `0.0` when inactive; boosted on first discovery).
    pub fn emissive_pulse(&self) -> f32 {
        if !self.active {
            return 0.0;
        }
        let p = self.progress_01();
        let envelope = (1.0 - p) * (1.0 - p);
        let peak = if self.last_first_discovery { 4.5 } else { 2.6 };
        let val = peak * envelope;
        if val.is_finite() { val.max(0.0) } else { 0.0 }
    }

    /// Expanding halo ring radius in uu (`0.0..=max_ring_radius_uu`, `0.0` when inactive).
    pub fn ring_radius_uu(&self) -> f32 {
        if !self.active {
            return 0.0;
        }
        let p = self.progress_01();
        let eased = 1.0 - (1.0 - p) * (1.0 - p);
        let val = self.max_ring_radius_uu * eased;
        if val.is_finite() {
            val.clamp(0.0, self.max_ring_radius_uu)
        } else {
            0.0
        }
    }

    /// Expanding halo ring opacity (`0.0..=1.0`, `0.0` when inactive).
    pub fn ring_alpha(&self) -> f32 {
        if !self.active {
            return 0.0;
        }
        let p = self.progress_01();
        let val = 1.0 - smoothstep01(p);
        if val.is_finite() { val.clamp(0.0, 1.0) } else { 0.0 }
    }
}

const _: fn() = || {
    fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<StationVisualPhase>();
    is_send_sync::<StationVisualFrame>();
    is_send_sync::<StationProximityAnimator>();
    is_send_sync::<NewUCheckpointActivationEvent>();
    is_send_sync::<NewUCheckpointPulse>();
};

mod scan;
mod cache;
mod network;

#[allow(unused_imports)]
pub use self::scan::*;
#[allow(unused_imports)]
pub use self::cache::*;
#[allow(unused_imports)]
pub use self::network::*;

#[cfg(test)]
mod tests;
