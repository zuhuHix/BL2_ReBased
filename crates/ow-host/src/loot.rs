//! Owner: lane I2 (`lane/i2-sanctuary-loot-vendors`), upgraded by lane WA4-ELEMENTAL-VFX-AND-3D-GROUND-LOOT.
//! Interactive Sanctuary loot containers (chests, lockers, safes, cardboard boxes, laundry machines, dumpsters,
//! Dahl ammo crates, and the Golden Chest), 3D ground loot pickups with native `GearVisualSpec` mesh recipes,
//! parabolic pop-out bounce-arc physics, and iconic Borderlands vertical rarity light beams (`ow-host --play`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-08-13-sanctuary-chests-loot-and-vendors.md`.
//!
//! **UNVERIFIED status (AGENTS.md rule 7):** Container classification, bounding boxes for opportunity-point
//! containers, lid-open animation, deterministic drop tables, pickup spacing, 3D ground pickup mesh recipes,
//! resting yaw/scale stand-ins, parabolic pop-out arc duration (`0.38 s`) and apex (`42 uu`), rarity beam
//! colours/heights/radii, and aim-cone tolerance are clean-room host stand-ins and remain **UNVERIFIED** in the
//! running game. Ammo pickup amounts (`Pistol 18`, `SMG 24`, `AR 18`, `Shotgun 8`) and the Sanctuary
//! `GD_Population_Treasure.*` opportunity point layout come from package data (`docs/verification/VENDORS.md` §7).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_assets::movement::collide::{CollisionWorld, SKIN, Shape};
use ow_assets::movement::geom::V3;
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{ExportKey, Placement, Scene};
use ow_core::fmt::fmt_f;
use ow_core::num::{cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet};
use ow_defs::identity::{Census, CensusEntry, Owner};
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_mission::vendors::MapView;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};

use crate::doors::{mesh_local_bounds, smoothstep, transform_aabb};
use crate::draw::world_affine;
use crate::frame::{Affine, Placement as FramePlacement, ToEngine, rotator_axes};
use crate::gear_visuals::GearVisualSpec;
use crate::inventory::{GearItem, GearSlotKind, GearStatRow};
use crate::loadout::{
    CookedGlobalsData, GestaltParts, LoadoutSlot, WeaponFamily, installed_cooked_globals,
    rarity_color_for_band,
};
use crate::play::{attach_firing_profile_to_slot, fallback_firing_profile_for_slot};
use crate::sim::WorldAudioCue;
use crate::weapon::WeaponStats;
use crate::weapon_firing_data::DamageElement;

#[cfg(test)]
mod tests;

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const LOOT_INTERACT_DISTANCE: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Default container opening animation duration in seconds (**UNVERIFIED** host stand-in).
pub const DEFAULT_CONTAINER_OPEN_SECONDS: f32 = 0.45;

/// Minimum container `open_fraction` (`0.0..=1.0`) before a socket-perched container drop reveals
/// its vertical light beam and `[E]` pickup interaction, matching Borderlands 2 where items rise
/// with the unfolding trays rather than beams piercing through the closed lid on frame 0
/// (**UNVERIFIED** host threshold).
pub const PERCHED_CONTAINER_REVEAL_FRACTION: f32 = 0.45;

/// Default pop-out parabolic bounce arc duration for newly spawned ground pickups in seconds (**UNVERIFIED**).
pub const DEFAULT_PICKUP_ARC_SECONDS: f32 = 0.38;

/// Default pop-out parabolic bounce arc vertical apex height above midpoint in uu (**UNVERIFIED**).
pub const DEFAULT_PICKUP_ARC_APEX_UU: f32 = 42.0;

/// Minimum age in seconds before a floor-ejected ground pickup is eligible for walk-over
/// auto-pickup (strictly above [`DEFAULT_PICKUP_ARC_SECONDS`] `0.38 s` so ejected consumables
/// land and remain visible before walk-over collection; **UNVERIFIED**).
pub const AUTO_PICKUP_SETTLE_SEC: f32 = 0.55;

/// Default horizontal walk-over auto-pickup collection radius in uu (**UNVERIFIED**).
pub const AUTO_PICKUP_RADIUS_UU: f32 = 100.0;

/// Maximum vertical delta in uu between the player's feet and a walk-over auto-pickup (**UNVERIFIED**).
pub const AUTO_PICKUP_VERTICAL_DELTA_UU: f32 = 110.0;

/// Maximum permitted walk-over auto-pickup radius in uu (**UNVERIFIED** host safety bound).
pub const MAX_AUTO_PICKUP_RADIUS_UU: f32 = 600.0;

/// Maximum horizontal/3D spawn scatter speed in uu/s for popped ground pickups (**UNVERIFIED** host safety bound).
pub const MAX_SCATTER_SPEED_UU_S: f32 = 900.0;

/// Minimum pop-out bounce arc duration in seconds (**UNVERIFIED** host safety bound).
pub const MIN_PICKUP_ARC_SECONDS: f32 = 0.05;

/// Maximum pop-out bounce arc duration in seconds (**UNVERIFIED** host safety bound).
pub const MAX_PICKUP_ARC_SECONDS: f32 = 4.0;

/// Maximum pop-out bounce arc vertical apex height in uu (**UNVERIFIED** host safety bound).
pub const MAX_PICKUP_ARC_APEX_UU: f32 = 320.0;

/// Maximum single-step delta time (seconds) accepted by [`LootWorldState::step`] (**UNVERIFIED** host safety bound).
pub const MAX_LOOT_STEP_DT_SEC: f32 = 60.0;

/// Maximum tracked ground-pickup age in seconds, preventing runaway float accumulation (**UNVERIFIED** host safety bound).
pub const MAX_PICKUP_AGE_SEC: f32 = 3600.0;

/// Downward gravity magnitude in uu/s^2 for collision-aware ballistic loot fountain arcs (**UNVERIFIED**).
pub const LOOT_FOUNTAIN_GRAVITY_UU_S2: f32 = 980.0;

/// Damped normal restitution when an airborne loot drop reflects off a wall or ceiling (**UNVERIFIED**).
pub const LOOT_WALL_RESTITUTION: f32 = 0.35;

/// Tangential damping retained parallel to a wall on loot wall bounce (**UNVERIFIED**).
pub const LOOT_WALL_TANGENT_DAMPING: f32 = 0.82;

/// Damped vertical restitution on the first fast floor impact before settling (**UNVERIFIED**).
pub const LOOT_FLOOR_RESTITUTION: f32 = 0.25;

/// Downward speed threshold (uu/s) below which a floor impact settles immediately instead of hopping (**UNVERIFIED**).
pub const LOOT_FLOOR_SETTLE_VZ_UU_S: f32 = 160.0;

/// Minimum surface normal Z treated as a walkable/restable floor for loot landing (**UNVERIFIED**).
pub const LOOT_FLOOR_NORMAL_Z_MIN: f64 = 0.70;

/// Resting vertical offset (uu) above traced floor geometry for ground pickups (**UNVERIFIED**).
pub const LOOT_REST_Z_OFFSET_UU: f32 = 6.0;

/// Swept collider cylinder radius (uu) for collision-aware loot flight & wall-bounce traces (**UNVERIFIED**).
pub const LOOT_COLLISION_RADIUS_UU: f64 = 8.0;

/// Swept collider cylinder half-height (uu) for collision-aware loot flight & floor landing (**UNVERIFIED**).
pub const LOOT_COLLISION_HALF_HEIGHT_UU: f64 = 6.0;

/// Minimum pairwise horizontal separation (uu) enforced among newly settled ground drops (**UNVERIFIED**).
pub const LOOT_LANDING_SEPARATION_UU: f32 = 18.0;

/// Maximum airborne ballistic flight duration (seconds) before safety floor-snap & settle (**UNVERIFIED**).
pub const LOOT_MAX_BALLISTIC_FLIGHT_SEC: f32 = 4.0;

/// Maximum bounded number of active non-perched ground pickups tracked by [`LootWorldState`]
/// (**UNVERIFIED** host safety bound preventing unbounded loot accumulation).
pub const MAX_ACTIVE_GROUND_PICKUPS: usize = 128;

/// Maximum vertical drop (uu) below `spawn_origin[2]` without hitting floor geometry before
/// recovering the pickup back to its spawn origin so drops never fall into the void (**UNVERIFIED**).
pub const LOOT_VOID_DROP_LIMIT_UU: f32 = 1200.0;

/// Fixed substep cap (seconds) used during collision-aware ballistic loot integration (**UNVERIFIED**).
const LOOT_BALLISTIC_SUBSTEP_SEC: f32 = 1.0 / 60.0;

/// Maximum substeps executed in a single [`LootWorldState::step_with_collision`] call (**UNVERIFIED**).
const LOOT_MAX_SUBSTEPS_PER_STEP: usize = 240;

/// Downward probe distance (uu) for snapping a settling loot drop onto the exact floor Z beneath it (**UNVERIFIED**).
const LOOT_FLOOR_TRACE_DEPTH_UU: f64 = 400.0;

/// Deterministic boss signature-archetype drop chance in percent (`0..=100`; **UNVERIFIED** host stand-in).
pub const BOSS_SIGNATURE_DROP_CHANCE_PCT: u64 = 25;

/// Maximum player Eridium wallet cap (**UNVERIFIED** host stand-in).
pub const MAX_PLAYER_ERIDIUM: u32 = 500;

/// Cooked `Startup.upk` `fx_shared_items.Particles.Part_ItemLocatorStick` (`ItemStick` emitter)
/// vertical beam sprite height in uu (`StartSize = [3.0, 120.0, 0.0]`, `StartLocation.Z = 60.0`;
/// read from cooked `Startup.upk`, **UNVERIFIED** live in game).
pub const LOOT_BEAM_PARTICLE_BASE_HEIGHT_UU: f32 = 120.0;

/// Cooked `Startup.upk` `fx_shared_items.Particles.Part_ItemLocatorStick` (`ItemStick` emitter)
/// beam sprite width in uu (`StartSize.X = 3.0`; read from cooked `Startup.upk`, **UNVERIFIED**
/// live in game).
pub const LOOT_BEAM_PARTICLE_BASE_WIDTH_UU: f32 = 3.0;

/// Cooked `Startup.upk` `UsableItemDefinition.PickupFlagScale` applied to ammo, currency, and
/// Eridium pickups (`0.6`; read from cooked `Startup.upk`, **UNVERIFIED** live in game).
pub const LOOT_BEAM_CONSUMABLE_FLAG_SCALE: f32 = 0.6;

/// Cooked `Startup.upk` `GD_Globals.General.Globals.RarityLevelColors` level for Ammo / Grenade
/// pickups (`GD_Ammodrops.Pickups.*` default `BaseRarity = 0`).
pub const COOKED_RARITY_LEVEL_AMMO: i32 = 0;
/// Cooked `Startup.upk` `RarityLevelColors` level for Common (`RARITY_Common`).
pub const COOKED_RARITY_LEVEL_COMMON: i32 = 1;
/// Cooked `Startup.upk` `RarityLevelColors` level for Uncommon (`RARITY_Uncommon`).
pub const COOKED_RARITY_LEVEL_UNCOMMON: i32 = 2;
/// Cooked `Startup.upk` `RarityLevelColors` level for Rare (`RARITY_Rare`).
pub const COOKED_RARITY_LEVEL_RARE: i32 = 3;
/// Cooked `Startup.upk` `RarityLevelColors` level for Very Rare / Epic (`RARITY_VeryRare`).
pub const COOKED_RARITY_LEVEL_VERY_RARE: i32 = 4;
/// Cooked `Startup.upk` `RarityLevelColors` level for Legendary (`RARITY_Legendary`, also `7..=10`).
pub const COOKED_RARITY_LEVEL_LEGENDARY: i32 = 5;
/// Cooked `Startup.upk` `RarityLevelColors` level for E-Tech Magenta (`RARITY_VeryRare` level 6).
pub const COOKED_RARITY_LEVEL_ETECH: i32 = 6;
/// Cooked `Startup.upk` `RarityLevelColors` level for Health Vials
/// (`GD_BuffDrinks.A_Item.BuffDrink_HealingInstant` & `HealingRegen` `BaseRarity = 171`, band `171..=175`).
pub const COOKED_RARITY_LEVEL_HEALTH: i32 = 171;
/// Cooked `Startup.upk` `RarityLevelColors` level for Cash / Money
/// (`GD_Currency.A_Item.Currency` / `Currency_Big` / `Currency_Crystal` `BaseRarity = 181`, band `181..=499`).
pub const COOKED_RARITY_LEVEL_CASH: i32 = 181;
/// Cooked `Startup.upk` `RarityLevelColors` level for Mission items (`500`).
pub const COOKED_RARITY_LEVEL_MISSION: i32 = 500;
/// Cooked `Startup.upk` `RarityLevelColors` level for Seraph (`RARITY_Seraph`, `501`).
pub const COOKED_RARITY_LEVEL_SERAPH: i32 = 501;
/// Cooked `Startup.upk` `RarityLevelColors` level for Eridium
/// (`GD_Currency.A_Item.EridiumBar` & `EridiumStick` `BaseRarity = 503`).
pub const COOKED_RARITY_LEVEL_ERIDIUM: i32 = 503;
/// Cooked `Startup.upk` `RarityLevelColors` level for Pearlescent / Shield Boosters (`504`).
pub const COOKED_RARITY_LEVEL_PEARLESCENT: i32 = 504;
/// Cooked `Startup.upk` `RarityLevelColors` level for Effervescent / Rainbow (`RARITY_Rainbow`, `506`).
pub const COOKED_RARITY_LEVEL_RAINBOW: i32 = 506;

/// Exact cooked `Startup.upk` `GD_Globals.General.Globals.RarityLevelColors` linear RGB for
/// Common White (level `1`, sRGB `(255, 255, 255)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_COMMON: [f32; 3] = [1.0, 1.0, 1.0];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Uncommon Green (level `2`,
/// sRGB `(61, 210, 11)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_UNCOMMON: [f32; 3] = [0.046_665, 0.644_480, 0.003_347];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Rare Blue (level `3`,
/// sRGB `(60, 142, 255)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_RARE: [f32; 3] = [0.045_186, 0.270_498, 1.0];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Very Rare / Epic Purple
/// (level `4`, sRGB `(168, 63, 229)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_VERY_RARE: [f32; 3] = [0.391_572, 0.049_707, 0.783_538];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Legendary Orange
/// (levels `5` and `7..=10`, sRGB `(255, 180, 0)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_LEGENDARY: [f32; 3] = [1.0, 0.456_411, 0.0];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for E-Tech Magenta (level `6`,
/// sRGB `(202, 0, 168)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_ETECH: [f32; 3] = [0.590_619, 0.0, 0.391_572];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Mission Cyan (level `500`,
/// sRGB `(0, 255, 255)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_MISSION: [f32; 3] = [0.0, 1.0, 1.0];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Seraph Pink (level `501`,
/// sRGB `(255, 154, 184)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_SERAPH: [f32; 3] = [1.0, 0.323_143, 0.479_320];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Pearlescent Cyan (level `504`,
/// sRGB `(0, 255, 255)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_PEARLESCENT: [f32; 3] = [0.0, 1.0, 1.0];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Effervescent / Rainbow
/// (level `506`, sRGB `(242, 255, 161)`; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_RAINBOW: [f32; 3] = [0.887_923, 1.0, 0.356_400];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Eridium (`BaseRarity = 503`,
/// sRGB `(145, 50, 200)` vivid crystal purple; **UNVERIFIED** live in running game).
pub const LOOT_BEAM_COLOR_ERIDIUM: [f32; 3] = [0.283_149, 0.031_896, 0.577_580];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Ammo / Grenade pickups
/// (default `BaseRarity = 0`, sRGB `(205, 193, 175)` warm pale amber-cream; **UNVERIFIED** live in game).
pub const LOOT_BEAM_COLOR_AMMO: [f32; 3] = [0.610_496, 0.533_276, 0.428_690];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Health Vials
/// (`BaseRarity = 171`, band `171..=175`, sRGB `(207, 71, 71)` bright crimson red; **UNVERIFIED** live in game).
pub const LOOT_BEAM_COLOR_HEALTH: [f32; 3] = [0.623_960, 0.063_010, 0.063_010];

/// Exact cooked `Startup.upk` `RarityLevelColors` linear RGB for Cash / Money
/// (`BaseRarity = 181`, band `181..=499`, sRGB `(255, 255, 13)` warm bright gold-yellow; **UNVERIFIED** live in game).
pub const LOOT_BEAM_COLOR_CASH: [f32; 3] = [1.0, 1.0, 0.004_025];

/// Starting wallet balance in Credits so the player can immediately test Sanctuary vendors (**UNVERIFIED** host choice).
pub const DEFAULT_STARTING_MONEY: u32 = 250;

/// Default deterministic seed for container loot rolls (**UNVERIFIED** host choice).
pub const DEFAULT_LOOT_SEED: u64 = 0x4C4F_4F54_2049_3201;

/// Package path prefix for Sanctuary lootable & treasure chest opportunity points (`docs/verification/VENDORS.md` §7).
pub const TREASURE_POPULATION_PREFIX: &str = "GD_Population_Treasure.";

/// Minimum cosine between camera forward and target vector for narrow-cone aim fallback (~20 deg; **UNVERIFIED**).
const AIM_CONE_COS_MIN: f64 = 0.94;

/// Padding (uu) around container world AABBs for forgiving aim ray intersection (**UNVERIFIED**).
const CONTAINER_AIM_PAD: f64 = 10.0;

/// Maximum single world-space extent (uu) for a placed `WillowInteractiveObject` loot container (**UNVERIFIED**).
const MAX_CONTAINER_EXTENT: f64 = 320.0;

/// Minimum largest world-space extent (uu) for a placed `WillowInteractiveObject` loot container (**UNVERIFIED**).
const MIN_CONTAINER_EXTENT: f64 = 12.0;

/// Rarity light beam parameters for a 3D world loot pickup rendered by [`crate::vfx::VfxRenderer`].
///
/// **UNVERIFIED** host visual stand-in.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LootBeamVisual {
    /// World-space base position of the pickup & vertical light pillar (uu, Z-up).
    pub position: [f32; 3],
    /// Linear RGB colour of the Borderlands rarity pillar (`>= 0.0`; HDR values may exceed `1.0`).
    pub color_rgb: [f32; 3],
    /// Vertical beam height in uu.
    pub height: f32,
    /// Beam half-width / pillar radius in uu.
    pub radius: f32,
    /// Human-readable rarity/category label (e.g. `"Cash"`, `"Ammo"`, `"Health"`, `"Rare"`, `"Epic"`).
    pub rarity_label: String,
}

impl LootBeamVisual {
    pub fn is_valid(&self) -> bool {
        self.position.iter().all(|c| c.is_finite())
            && self.color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0)
            && self.height.is_finite()
            && self.height > 0.0
            && self.radius.is_finite()
            && self.radius > 0.0
    }
}

/// Per-frame GPU placement transform update emitted while a dynamic placed loot container animates open.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootTransformUpdate {
    pub key: ExportKey,
    pub world_matrix: [[f32; 4]; 4],
}

/// Category of an interactive Sanctuary loot container.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContainerKind {
    Locker,
    Safe,
    AmmoCrate,
    WeaponChest,
    GoldenChest,
    CardboardBox,
    LaundryMachine,
    Dumpster,
    LootBox,
    BullymongPile,
}

impl ContainerKind {
    pub const fn display_name(self) -> &'static str {
        match self {
            ContainerKind::Locker => "Locker",
            ContainerKind::Safe => "Safe",
            ContainerKind::AmmoCrate => "Ammo Crate",
            ContainerKind::WeaponChest => "Weapon Chest",
            ContainerKind::GoldenChest => "Golden Chest",
            ContainerKind::CardboardBox => "Cardboard Box",
            ContainerKind::LaundryMachine => "Laundry Machine",
            ContainerKind::Dumpster => "Dumpster",
            ContainerKind::LootBox => "Loot Box",
            ContainerKind::BullymongPile => "Bullymong Pile",
        }
    }

    /// Approximate local bounding box `(min, max)` (uu) for opportunity-point containers without a static scene mesh
    /// (**UNVERIFIED** host stand-in).
    pub const fn approx_local_bounds(self) -> ([f32; 3], [f32; 3]) {
        match self {
            ContainerKind::Locker => ([-24.0, -24.0, 0.0], [24.0, 24.0, 110.0]),
            ContainerKind::Safe => ([-24.0, -24.0, 0.0], [24.0, 24.0, 48.0]),
            ContainerKind::AmmoCrate => ([-30.0, -22.0, 0.0], [30.0, 22.0, 34.0]),
            ContainerKind::WeaponChest => ([-52.0, -34.0, 0.0], [52.0, 34.0, 46.0]),
            ContainerKind::GoldenChest => ([-60.0, -38.0, 0.0], [60.0, 38.0, 52.0]),
            ContainerKind::CardboardBox => ([-24.0, -24.0, 0.0], [24.0, 24.0, 34.0]),
            ContainerKind::LaundryMachine => ([-32.0, -32.0, 0.0], [32.0, 32.0, 62.0]),
            ContainerKind::Dumpster => ([-64.0, -40.0, 0.0], [64.0, 40.0, 68.0]),
            ContainerKind::LootBox => ([-26.0, -26.0, 0.0], [26.0, 26.0, 38.0]),
            ContainerKind::BullymongPile => ([-36.0, -36.0, 0.0], [36.0, 36.0, 44.0]),
        }
    }
}

/// Lifecycle phase of an interactive loot container.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ContainerPhase {
    Closed,
    Opening(f32),
    Open,
}

/// One discovered Sanctuary loot container tracked by [`LootWorldState`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LootContainer {
    pub id: String,
    pub path: String,
    pub mesh: String,
    pub display_name: String,
    pub kind: ContainerKind,
    pub placement_key: Option<ExportKey>,
    pub collision_source: Option<u32>,
    pub rest_affine: Affine,
    pub local_min: [f32; 3],
    pub local_max: [f32; 3],
    pub world_min: [f32; 3],
    pub world_max: [f32; 3],
    pub forward: [f32; 3],
    pub phase: ContainerPhase,
    pub progress: f32,
}

impl LootContainer {
    /// Constructs a synthetic closed loot container at `location` for integration tests and host fixtures.
    pub fn synthetic(
        id: impl Into<String>,
        kind: ContainerKind,
        location: [f32; 3],
        placement_key: Option<ExportKey>,
    ) -> Self {
        let id = id.into();
        let (local_min, local_max) = kind.approx_local_bounds();
        let world_min = [
            location[0] + local_min[0],
            location[1] + local_min[1],
            location[2] + local_min[2],
        ];
        let world_max = [
            location[0] + local_max[0],
            location[1] + local_max[1],
            location[2] + local_max[2],
        ];
        Self {
            path: format!("TheWorld.PersistentLevel.{id}"),
            id,
            mesh: format!("Synth.{kind:?}"),
            display_name: kind.display_name().to_string(),
            kind,
            placement_key,
            collision_source: None,
            rest_affine: Affine {
                rows: Affine::IDENTITY.rows,
                translation: [
                    f64::from(location[0]),
                    f64::from(location[1]),
                    f64::from(location[2]),
                ],
            },
            local_min,
            local_max,
            world_min,
            world_max,
            forward: [1.0, 0.0, 0.0],
            phase: ContainerPhase::Closed,
            progress: 0.0,
        }
    }

    pub fn is_closed(&self) -> bool {
        matches!(self.phase, ContainerPhase::Closed)
    }

    pub fn prompt_text(&self) -> String {
        format!("[E] Open {}", self.display_name)
    }

    pub fn world_center(&self) -> [f32; 3] {
        if !self.world_min.iter().all(|c| c.is_finite())
            || !self.world_max.iter().all(|c| c.is_finite())
        {
            return [0.0; 3];
        }
        [
            0.5 * (self.world_min[0] + self.world_max[0]),
            0.5 * (self.world_min[1] + self.world_max[1]),
            0.5 * (self.world_min[2] + self.world_max[2]),
        ]
    }

    /// Evaluates a hinge-grounded opening affine transform at normalized eased progress `eased` in `0.0..=1.0`
    /// for dynamic scene placements (**UNVERIFIED** host stand-in).
    ///
    /// Lockers pivot around their vertical `+Z` hinge edge (`local_min.x`, `local_min.y`) with zero vertical
    /// dip; top-opening chests/crates/boxes pivot around their back bottom edge (`local_min.x`, `local_min.z`)
    /// so every vertex in `[local_min, local_max]` remains `>= local_min.z` and never sinks into the floor.
    pub fn open_affine_at(&self, eased: f32) -> Affine {
        let rest_finite = self
            .rest_affine
            .rows
            .iter()
            .all(|r| r.iter().all(|c| c.is_finite()))
            && self.rest_affine.translation.iter().all(|c| c.is_finite());
        if !rest_finite {
            return Affine::IDENTITY;
        }
        let t = if eased.is_finite() {
            f64::from(eased.clamp(0.0, 1.0))
        } else {
            0.0
        };
        if t <= 0.0
            || !self.local_min.iter().all(|c| c.is_finite())
            || !self.local_max.iter().all(|c| c.is_finite())
        {
            return self.rest_affine;
        }
        let min_x = f64::from(self.local_min[0].min(self.local_max[0]));
        let min_y = f64::from(self.local_min[1].min(self.local_max[1]));
        let min_z = f64::from(self.local_min[2].min(self.local_max[2]));
        let local_motion = if matches!(self.kind, ContainerKind::Locker) {
            let yaw = 0.28 * t;
            let c = cos_f64(yaw);
            let s = sin_f64(yaw);
            let tx = min_x - (min_x * c - min_y * s);
            let ty = min_y - (min_x * s + min_y * c);
            Affine {
                rows: [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]],
                translation: [tx, ty, 0.0],
            }
        } else {
            let tilt = 0.22 * t;
            let c = cos_f64(tilt);
            let s = sin_f64(tilt);
            let tx = min_x - (min_x * c - min_z * s);
            let tz = min_z - (min_x * s + min_z * c);
            Affine {
                rows: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
                translation: [tx, 0.0, tz],
            }
        };
        local_motion.then(&self.rest_affine)
    }
}

/// Payload carried by a 3D ground loot pickup.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum LootPickupKind {
    Cash { amount: u32 },
    Eridium { amount: u32 },
    Ammo { family: WeaponFamily, amount: i32 },
    Grenade { amount: u32 },
    Health { amount: f32 },
    Weapon { slot: Box<LoadoutSlot> },
    Gear { item: Box<GearItem> },
}

impl LootPickupKind {
    /// Player-facing pickup label for `[E] Pick up <label>`.
    pub fn display_label(&self) -> String {
        match self {
            LootPickupKind::Cash { amount } => format!("${amount} Cash"),
            LootPickupKind::Eridium { amount } => format!("{amount} Eridium"),
            LootPickupKind::Ammo { family, amount } => format!("{amount} {} Ammo", family.label()),
            LootPickupKind::Grenade { amount } => {
                if *amount == 1 {
                    "1 Grenade".to_string()
                } else {
                    format!("{amount} Grenades")
                }
            }
            LootPickupKind::Health { amount } => format!("Health Vial (+{} HP)", amount.round() as i32),
            LootPickupKind::Weapon { slot } => {
                format!("[{}] {}", slot.rarity_name, slot.formatted_title())
            }
            LootPickupKind::Gear { item } => {
                format!("[{}] {}", item.rarity_name, item.title)
            }
        }
    }

    /// Borderlands rarity beam visual style `(color_rgb, height_uu, radius_uu, rarity_label)` evaluated against an
    /// explicit optional [`CookedGlobalsData`] table (queries `GD_Globals.General.Globals.RarityLevelColors` for
    /// both weapon/gear rarity bands and consumable/currency levels `0`, `171`, `181`, falling back to exact cooked
    /// `Startup.upk` linear RGB constants when `None` or unmatched; **UNVERIFIED** live in game).
    pub fn beam_style_with(
        &self,
        globals: Option<&CookedGlobalsData>,
    ) -> ([f32; 3], f32, f32, String) {
        match self {
            LootPickupKind::Cash { .. } => (
                resolve_cooked_level_color(globals, COOKED_RARITY_LEVEL_CASH, LOOT_BEAM_COLOR_CASH),
                58.0,
                1.85,
                "Cash".to_string(),
            ),
            LootPickupKind::Eridium { amount } => (
                resolve_cooked_level_color(globals, COOKED_RARITY_LEVEL_ERIDIUM, LOOT_BEAM_COLOR_ERIDIUM),
                if *amount >= 4 { 108.0 } else { 96.0 },
                if *amount >= 4 { 2.75 } else { 2.55 },
                "Eridium".to_string(),
            ),
            LootPickupKind::Ammo { .. } => (
                resolve_cooked_level_color(globals, COOKED_RARITY_LEVEL_AMMO, LOOT_BEAM_COLOR_AMMO),
                46.0,
                1.65,
                "Ammo".to_string(),
            ),
            LootPickupKind::Grenade { .. } => (
                resolve_cooked_level_color(globals, COOKED_RARITY_LEVEL_AMMO, LOOT_BEAM_COLOR_AMMO),
                50.0,
                1.70,
                "Grenade".to_string(),
            ),
            LootPickupKind::Health { .. } => (
                resolve_cooked_level_color(globals, COOKED_RARITY_LEVEL_HEALTH, LOOT_BEAM_COLOR_HEALTH),
                68.0,
                2.00,
                "Health".to_string(),
            ),
            LootPickupKind::Weapon { slot } => {
                let (color, height, radius) = beam_style_for_rarity_with(globals, &slot.rarity_name);
                (color, height, radius, slot.rarity_name.clone())
            }
            LootPickupKind::Gear { item } => {
                let (color, height, radius) = beam_style_for_rarity_with(globals, &item.rarity_name);
                (color, height, radius, item.rarity_name.clone())
            }
        }
    }

    /// Borderlands rarity beam visual style `(color_rgb, height_uu, radius_uu, rarity_label)`, querying the
    /// runtime-installed [`CookedGlobalsData`] when present and falling back cleanly to the exact cooked
    /// `Startup.upk` linear RGB constants when absent.
    pub fn beam_style(&self) -> ([f32; 3], f32, f32, String) {
        let installed = installed_cooked_globals();
        self.beam_style_with(installed.as_deref())
    }

    /// One-shot audio cue played when collecting this pickup.
    pub const fn audio_cue(&self) -> WorldAudioCue {
        match self {
            LootPickupKind::Cash { .. } | LootPickupKind::Eridium { .. } => WorldAudioCue::PickupCash,
            LootPickupKind::Ammo { .. } | LootPickupKind::Grenade { .. } => WorldAudioCue::PickupAmmo,
            LootPickupKind::Health { .. } => WorldAudioCue::PickupHealth,
            LootPickupKind::Weapon { .. } | LootPickupKind::Gear { .. } => WorldAudioCue::PickupWeapon,
        }
    }
}

fn resolve_cooked_level_color(
    globals: Option<&CookedGlobalsData>,
    rarity_level: i32,
    fallback: [f32; 3],
) -> [f32; 3] {
    globals
        .and_then(|g| g.rarity_color_for_level(rarity_level))
        .unwrap_or(fallback)
}

/// Returns the exact cooked `Startup.upk` `GD_Globals.General.Globals.RarityLevelColors` linear RGB
/// fallback colour for `rarity_name` (used when `CookedGlobalsData` is absent or omits the tier;
/// IEC 61966-2-1 sRGB-to-linear, **UNVERIFIED** live in game).
pub fn cooked_fallback_rarity_linear_color(rarity_name: &str) -> [f32; 3] {
    let norm = rarity_name
        .trim()
        .strip_prefix("RARITY_")
        .unwrap_or(rarity_name.trim());
    match norm.to_ascii_lowercase().as_str() {
        "common" | "white" => LOOT_BEAM_COLOR_COMMON,
        "uncommon" | "green" => LOOT_BEAM_COLOR_UNCOMMON,
        "rare" | "blue" => LOOT_BEAM_COLOR_RARE,
        "epic" | "veryrare" | "very_rare" | "purple" => LOOT_BEAM_COLOR_VERY_RARE,
        "legendary" | "orange" | "legendaryplus" => LOOT_BEAM_COLOR_LEGENDARY,
        "e-tech" | "etech" | "e_tech" | "magenta" => LOOT_BEAM_COLOR_ETECH,
        "mission" => LOOT_BEAM_COLOR_MISSION,
        "seraph" | "pink" => LOOT_BEAM_COLOR_SERAPH,
        "pearlescent" | "pearl" | "cyan" => LOOT_BEAM_COLOR_PEARLESCENT,
        "rainbow" | "effervescent" => LOOT_BEAM_COLOR_RAINBOW,
        "cash" | "money" | "credits" => LOOT_BEAM_COLOR_CASH,
        "ammo" | "grenade" => LOOT_BEAM_COLOR_AMMO,
        "health" => LOOT_BEAM_COLOR_HEALTH,
        "eridium" => LOOT_BEAM_COLOR_ERIDIUM,
        _ => LOOT_BEAM_COLOR_COMMON,
    }
}

fn beam_style_for_rarity_with(
    globals: Option<&CookedGlobalsData>,
    rarity_name: &str,
) -> ([f32; 3], f32, f32) {
    let base = globals
        .and_then(|g| g.rarity_color_for_band(rarity_name))
        .unwrap_or_else(|| cooked_fallback_rarity_linear_color(rarity_name));
    let norm = rarity_name.trim().strip_prefix("RARITY_").unwrap_or(rarity_name.trim());
    // Centered around cooked `Part_ItemLocatorStick` (`ItemStick.StartSize = [3.0, 120.0, 0.0]`),
    // scaling height, radius, and HDR core boost monotonically from Common to Legendary.
    let (height, radius, boost) = match norm.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => (110.0, 2.25, 1.08),
        "rare" | "blue" => (124.0, 2.50, 1.10),
        "mission" => (132.0, 2.65, 1.15),
        "epic" | "veryrare" | "very_rare" | "purple" => (138.0, 2.80, 1.18),
        "e-tech" | "etech" | "e_tech" | "magenta" => (150.0, 3.05, 1.24),
        "seraph" | "pink" | "pearlescent" | "pearl" | "cyan" | "rainbow" | "effervescent" => {
            (158.0, 3.25, 1.28)
        }
        "legendary" | "orange" | "legendaryplus" => (168.0, 3.50, 1.38),
        _ => (96.0, 2.00, 1.00),
    };
    ([base[0] * boost, base[1] * boost, base[2] * boost], height, radius)
}

/// Computes the HDR linear RGB loot beam pillar colour for `rarity_name` using an explicit optional
/// [`CookedGlobalsData`] table (falls back to the exact cooked `Startup.upk` linear RGB constants
/// when `None` or unmatched; Lane PERF-2 / P5-08).
pub fn beam_color_for_rarity_with(
    globals: Option<&CookedGlobalsData>,
    rarity_name: &str,
) -> [f32; 3] {
    beam_style_for_rarity_with(globals, rarity_name).0
}

/// Computes the HDR linear RGB loot beam pillar colour for `rarity_name`, preferring the runtime-installed
/// [`CookedGlobalsData`] rarity table and falling back cleanly to cooked `Startup.upk` constants when absent.
pub fn beam_color_for_rarity(rarity_name: &str) -> [f32; 3] {
    let installed = installed_cooked_globals();
    beam_color_for_rarity_with(installed.as_deref(), rarity_name)
}

/// Optional static-mesh & beam flavor override for ground pickups (Ammo Boxes, Grenade Pickups, Health Vials,
/// Eridium Bars/Containers, and Cash stacks) (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StaticPickupFlavor {
    AmmoBox(WeaponFamily),
    GrenadePickup,
    HealthVial,
    EridiumBar,
    EridiumContainer,
    CashStack,
}

impl StaticPickupFlavor {
    /// Returns the native BL2 `Startup.upk` `StaticMesh` recipe for this pickup category (**UNVERIFIED**).
    pub fn gear_visual_spec(self) -> GearVisualSpec {
        match self {
            StaticPickupFlavor::AmmoBox(family) => GearVisualSpec::ammo_pickup(family, false),
            StaticPickupFlavor::GrenadePickup => GearVisualSpec::ammo_pickup(WeaponFamily::Pistol, true),
            StaticPickupFlavor::HealthVial => GearVisualSpec::health_vial(),
            StaticPickupFlavor::EridiumBar => GearVisualSpec::eridium_bar(),
            StaticPickupFlavor::EridiumContainer => GearVisualSpec::eridium_container(),
            // Cooked Startup.upk cash stack StaticMesh (`Prop_Pickups.Meshes.CashPickup`; UNVERIFIED).
            StaticPickupFlavor::CashStack => GearVisualSpec::cash_pickup(),
        }
    }

    /// Cooked `Startup.upk` `GD_Globals.General.Globals.RarityLevelColors` numeric rarity level for
    /// this pickup flavor (`Ammo/Grenade = 0`, `Health = 171`, `Cash = 181`, `Eridium = 503`).
    pub const fn cooked_rarity_level(self) -> i32 {
        match self {
            StaticPickupFlavor::AmmoBox(_) | StaticPickupFlavor::GrenadePickup => COOKED_RARITY_LEVEL_AMMO,
            StaticPickupFlavor::HealthVial => COOKED_RARITY_LEVEL_HEALTH,
            StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer => COOKED_RARITY_LEVEL_ERIDIUM,
            StaticPickupFlavor::CashStack => COOKED_RARITY_LEVEL_CASH,
        }
    }

    /// Returns `(color_rgb, height_uu, radius_uu, rarity_label)` using the exact cooked `Startup.upk`
    /// linear RGB constants and `Part_ItemLocatorStick` / `PickupFlagScale` proportions (**UNVERIFIED** live).
    pub const fn beam_style(self) -> ([f32; 3], f32, f32, &'static str) {
        match self {
            StaticPickupFlavor::AmmoBox(_) => (LOOT_BEAM_COLOR_AMMO, 46.0, 1.65, "Ammo"),
            StaticPickupFlavor::GrenadePickup => (LOOT_BEAM_COLOR_AMMO, 50.0, 1.70, "Grenade"),
            StaticPickupFlavor::HealthVial => (LOOT_BEAM_COLOR_HEALTH, 68.0, 2.00, "Health"),
            StaticPickupFlavor::EridiumBar => (LOOT_BEAM_COLOR_ERIDIUM, 96.0, 2.55, "Eridium"),
            StaticPickupFlavor::EridiumContainer => (LOOT_BEAM_COLOR_ERIDIUM, 108.0, 2.75, "Eridium"),
            StaticPickupFlavor::CashStack => (LOOT_BEAM_COLOR_CASH, 58.0, 1.85, "Cash"),
        }
    }

    /// Returns `(color_rgb, height_uu, radius_uu, rarity_label)` querying `globals` for this flavor's
    /// cooked `Startup.upk` rarity level first and falling back to [`Self::beam_style`] when absent.
    pub fn beam_style_with(
        self,
        globals: Option<&CookedGlobalsData>,
    ) -> ([f32; 3], f32, f32, &'static str) {
        let (fallback_rgb, height, radius, label) = self.beam_style();
        let color = resolve_cooked_level_color(globals, self.cooked_rarity_level(), fallback_rgb);
        (color, height, radius, label)
    }

    /// Upward beam base Z clearance (uu) placing the loot beam origin cleanly above this static
    /// pickup's cooked `Startup.upk` mesh silhouette (`top_after_lift + ~0.5..1.2 uu`; AR ammo
    /// mesh top `19.65 uu`, cooked `PickupFlagOffset.Z = 12.0 uu`; **UNVERIFIED** live).
    pub const fn beam_origin_z_offset_uu(self) -> f32 {
        match self {
            StaticPickupFlavor::CashStack => 4.5,
            StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol) => 9.0,
            StaticPickupFlavor::AmmoBox(WeaponFamily::Smg)
            | StaticPickupFlavor::AmmoBox(WeaponFamily::SniperRifle) => 7.5,
            StaticPickupFlavor::AmmoBox(WeaponFamily::AssaultRifle) => 20.0,
            StaticPickupFlavor::AmmoBox(WeaponFamily::Shotgun) => 17.0,
            StaticPickupFlavor::AmmoBox(WeaponFamily::Launcher) => 15.5,
            StaticPickupFlavor::GrenadePickup => 11.0,
            StaticPickupFlavor::HealthVial => 17.5,
            StaticPickupFlavor::EridiumBar => 18.0,
            StaticPickupFlavor::EridiumContainer => 9.0,
        }
    }

    /// Linear display tint for the 3D static pickup descriptor (**UNVERIFIED**).
    pub const fn rarity_color(self) -> [f32; 3] {
        self.beam_style().0
    }

    /// World-space uniform scale stand-in for this static pickup (**UNVERIFIED**).
    pub const fn pickup_scale(self) -> f32 {
        match self {
            StaticPickupFlavor::CashStack => 0.85,
            _ => 1.0,
        }
    }
}

/// 3D mesh recipe payload carried by [`LootPickup3dVisual`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum LootPickup3dKind {
    Weapon {
        slot: Box<LoadoutSlot>,
    },
    Gear {
        kind: GearSlotKind,
        spec: GearVisualSpec,
        rarity_color: [f32; 3],
    },
    StaticPickup {
        spec: GearVisualSpec,
        rarity_color: [f32; 3],
    },
}

/// Ready-to-render 3D ground pickup visual descriptor emitted by [`LootWorldState::pickup_3d_visuals`]
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LootPickup3dVisual {
    pub id: u64,
    pub position: [f32; 3],
    pub yaw_deg: f32,
    pub pitch_deg: f32,
    /// Optional full orthonormal 3D world basis `[fwd, right, up]` preserved directly from cooked
    /// `SkeletalMeshSocket` poses on tilted/rotated containers (preserving `Roll` and avoiding
    /// `Pitch = +/-90 deg` gimbal lock; **UNVERIFIED**).
    pub orientation: Option<[[f32; 3]; 3]>,
    pub scale: f32,
    pub kind: LootPickup3dKind,
    /// Active vertical rarity beam descriptor (`None` while suppressed behind a closed container
    /// lid/door), shared with [`crate::loot_meshes::WorldPickupMeshLayer`] so its additive base
    /// pool, outer aura, core, and top diamond sparkle match `loot_beams()` and clear the exact
    /// 3D mesh top silhouette.
    pub beam: Option<LootBeamVisual>,
}

/// Parabolic pop-out bounce-arc state animating a newly popped ground pickup from `spawn_pos` to `rest_pos`
/// over `duration` seconds (`0.38 s` default, `42 uu` apex), settling cleanly onto `rest_pos` with zero drift
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickupBounceArc {
    pub spawn_pos: [f32; 3],
    pub rest_pos: [f32; 3],
    pub duration: f32,
    pub apex_uu: f32,
    pub elapsed: f32,
}

impl PickupBounceArc {
    pub fn new(spawn_pos: [f32; 3], rest_pos: [f32; 3], duration: f32, apex_uu: f32) -> Option<Self> {
        if !spawn_pos.iter().all(|c| c.is_finite())
            || !rest_pos.iter().all(|c| c.is_finite())
            || !duration.is_finite()
            || duration <= 0.0
            || !apex_uu.is_finite()
            || apex_uu < 0.0
        {
            return None;
        }
        Some(Self {
            spawn_pos,
            rest_pos,
            duration,
            apex_uu,
            elapsed: 0.0,
        })
    }

    pub fn progress(&self) -> f32 {
        if !self.duration.is_finite() || self.duration <= 0.0 || !self.elapsed.is_finite() {
            return 1.0;
        }
        (self.elapsed / self.duration).clamp(0.0, 1.0)
    }

    pub fn is_settled(&self) -> bool {
        !self.duration.is_finite()
            || self.duration <= 0.0
            || !self.elapsed.is_finite()
            || self.elapsed >= self.duration
    }

    /// Evaluates the parabolic arc position: linear XY + chord Z plus `4 * apex * t * (1 - t)`.
    pub fn position_at(&self) -> [f32; 3] {
        let safe_rest = sanitize_finite_vec3(self.rest_pos, [0.0; 3]);
        let t = self.progress();
        if t >= 1.0 || !self.spawn_pos.iter().all(|c| c.is_finite()) {
            return safe_rest;
        }
        let apex = if self.apex_uu.is_finite() && self.apex_uu >= 0.0 {
            self.apex_uu.min(MAX_PICKUP_ARC_APEX_UU)
        } else { 0.0 };
        let arc_z = 4.0 * apex * t * (1.0 - t);
        let pos = [
            self.spawn_pos[0] + (safe_rest[0] - self.spawn_pos[0]) * t,
            self.spawn_pos[1] + (safe_rest[1] - self.spawn_pos[1]) * t,
            self.spawn_pos[2] + (safe_rest[2] - self.spawn_pos[2]) * t + arc_z,
        ];
        sanitize_finite_vec3(pos, safe_rest)
    }
}

/// Collision-aware ballistic flight state for an ejected loot drop with gravity, damped wall bounce
/// (`restitution ~0.35`), and floor landing (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickupBallisticFlight {
    /// Current 3D velocity in uu/s (Z-up).
    pub velocity: [f32; 3],
    /// Downward gravity acceleration magnitude in uu/s^2 (applied along `-Z`).
    pub gravity_uu_s2: f32,
    /// Damped normal restitution coefficient on wall/ceiling reflection (`0.0..=0.95`, default `0.35`).
    pub restitution: f32,
    /// Elapsed airborne flight time in seconds.
    pub elapsed: f32,
    /// Fallback landing Z (uu) used when stepping without a [`CollisionWorld`].
    pub floor_z_fallback: f32,
    /// Sanitized world-space spawn origin (uu) used for void-fall recovery when no floor is hit.
    pub spawn_origin: [f32; 3],
    /// Number of wall/ceiling bounces experienced during this flight.
    pub wall_bounces: u8,
    /// Number of floor hops experienced before settling.
    pub floor_bounces: u8,
}

impl PickupBallisticFlight {
    /// Creates a sanitized ballistic flight state with default gravity ([`LOOT_FOUNTAIN_GRAVITY_UU_S2`])
    /// and damped wall restitution ([`LOOT_WALL_RESTITUTION`] `0.35`; **UNVERIFIED**).
    pub fn new(velocity: [f32; 3], floor_z_fallback: f32) -> Self {
        let safe_floor_z = if floor_z_fallback.is_finite() {
            floor_z_fallback
        } else {
            LOOT_REST_Z_OFFSET_UU
        };
        Self {
            velocity: sanitize_scatter_velocity(velocity),
            gravity_uu_s2: LOOT_FOUNTAIN_GRAVITY_UU_S2,
            restitution: LOOT_WALL_RESTITUTION,
            elapsed: 0.0,
            floor_z_fallback: safe_floor_z,
            spawn_origin: [0.0, 0.0, safe_floor_z],
            wall_bounces: 0,
            floor_bounces: 0,
        }
    }

    /// Sets the sanitized spawn origin used to recover drops that fall into a void without hitting floor geometry.
    pub fn with_spawn_origin(mut self, origin: [f32; 3]) -> Self {
        self.spawn_origin = sanitize_finite_vec3(origin, [0.0, 0.0, self.floor_z_fallback]);
        self
    }
}

fn default_gear_visual_for_slot(slot: GearSlotKind) -> GearVisualSpec {
    match slot {
        GearSlotKind::Shield => GearVisualSpec::starter_anshin_shield(),
        GearSlotKind::GrenadeMod => GearVisualSpec::starter_maliwan_grenade(),
        GearSlotKind::ClassMod => GearVisualSpec::starter_siren_class_mod(),
        GearSlotKind::Relic => GearVisualSpec::starter_proficiency_relic(),
    }
}

fn deterministic_pickup_yaw_deg(id: u64) -> f32 {
    let mixed = mix_u64(id.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x517C_C1B7_2722_0A95);
    ((mixed % 3600) as f32) * 0.1
}

/// One live 3D ground loot pickup in the world.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LootPickup {
    pub id: u64,
    pub position: [f32; 3],
    pub kind: LootPickupKind,
    pub source_container: Option<usize>,
    /// Deterministic resting yaw angle on the ground in degrees (`0.0..360.0`; **UNVERIFIED**).
    pub yaw_deg: f32,
    /// Resting pitch angle in degrees (`0.0` for flat ground drops, socket pitch for perched items;
    /// **UNVERIFIED**).
    pub pitch_deg: f32,
    /// Optional full orthonormal 3D world basis `[fwd, right, up]` from a cooked container socket
    /// (preserves `Roll`, container 3D tilt, and gimbal-free vertical mounts; **UNVERIFIED**).
    pub orientation: Option<[[f32; 3]; 3]>,
    /// `true` for stationary socket-perched pickups (e.g. Chapter 1 starter pistol inside
    /// `Ep1_WeaponLocker`) that never bounce or scatter.
    pub perched: bool,
    /// When `true`, suppresses emitting a vertical rarity light pillar (e.g. while sealed inside
    /// a closed locker).
    pub suppress_beam: bool,
    /// When `true`, skips aim targeting and `[E]` pickup interaction (e.g. while sealed behind
    /// closed cabinet doors).
    pub non_interactive: bool,
    /// Optional `(container_id, socket_name)` binding for perched container drops so they ride
    /// their cooked `SkeletalMeshSocket` tray bones while the container animates `0.0 -> 1.0`.
    pub container_socket: Option<(u32, String)>,
    /// Optional static-mesh & beam flavor override (e.g. Grenade pickup or Eridium bar/container).
    pub flavor: Option<StaticPickupFlavor>,
    /// Optional parabolic pop-out bounce arc active until settled (`None` when resting on the ground).
    pub bounce_arc: Option<PickupBounceArc>,
    /// Optional collision-aware ballistic flight state active until landed (`None` when settled; **UNVERIFIED**).
    pub ballistic: Option<PickupBallisticFlight>,
    /// Elapsed world time in seconds since this pickup spawned (gates settled walk-over auto-pickup).
    pub age_sec: f32,
}

impl LootPickup {
    /// Returns `true` for floor-ejected consumable/currency ground pickups that BL2 auto-collects
    /// on walk-over (`Cash`, `Eridium`, `Ammo`, `Grenade`, and `Health`), and `false` for
    /// container-perched shelf items (`self.perched == true`, collected manually with `[E]`) as
    /// well as equippable gear (`Weapon`, `Shield`, `ClassMod`, `Relic`, `GrenadeMod`).
    pub const fn is_auto_pickup(&self) -> bool {
        !self.perched
            && matches!(
                self.kind,
                LootPickupKind::Cash { .. }
                    | LootPickupKind::Eridium { .. }
                    | LootPickupKind::Ammo { .. }
                    | LootPickupKind::Grenade { .. }
                    | LootPickupKind::Health { .. }
            )
    }

    /// Returns `true` when this ground pickup is an Eridium bar or Eridium container (**UNVERIFIED**).
    pub const fn is_eridium(&self) -> bool {
        matches!(self.kind, LootPickupKind::Eridium { .. })
            || matches!(
                self.flavor,
                Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
            )
    }

    /// Returns the Eridium bar quantity carried by this pickup, or `None` for non-Eridium pickups.
    pub const fn eridium_amount(&self) -> Option<u32> {
        match self.kind {
            LootPickupKind::Eridium { amount } => Some(amount),
            LootPickupKind::Cash { amount }
                if matches!(
                    self.flavor,
                    Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
                ) =>
            {
                Some(amount)
            }
            _ => None,
        }
    }

    /// Human-readable item label honoring explicit `Eridium`/`Grenade` variants and legacy `self.flavor`.
    pub fn display_label(&self) -> String {
        match (self.flavor, &self.kind) {
            (_, LootPickupKind::Eridium { amount }) => format!("{amount} Eridium"),
            (_, LootPickupKind::Grenade { .. }) => self.kind.display_label(),
            (Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer), LootPickupKind::Cash { amount }) => {
                format!("{amount} Eridium")
            }
            (Some(StaticPickupFlavor::GrenadePickup), LootPickupKind::Ammo { amount, .. }) => {
                format!("{amount} Grenades")
            }
            _ => self.kind.display_label(),
        }
    }

    pub fn prompt_text(&self) -> String {
        format!("[E] Pick up {}", self.display_label())
    }

    /// True while this pickup is still travelling along its parabolic bounce arc or ballistic flight.
    pub fn is_airborne(&self) -> bool {
        self.bounce_arc.is_some() || self.ballistic.is_some()
    }

    /// Final resting ground position (equals [`Self::position`] once settled).
    pub fn rest_position(&self) -> [f32; 3] {
        self.bounce_arc.map_or(self.position, |arc| arc.rest_pos)
    }

    /// Current live yaw in degrees (spins gently while airborne, settling cleanly onto [`Self::yaw_deg`]).
    pub fn current_yaw_deg(&self) -> f32 {
        let base = if self.yaw_deg.is_finite() { self.yaw_deg.rem_euclid(360.0) } else { 0.0 };
        if let Some(arc) = self.bounce_arc {
            let spin = (1.0 - arc.progress()) * 180.0;
            if spin.is_finite() {
                (base + spin).rem_euclid(360.0)
            } else {
                base
            }
        } else if let Some(flight) = self.ballistic {
            let spin = if flight.elapsed.is_finite() { flight.elapsed * 320.0 } else { 0.0 };
            if spin.is_finite() {
                (base + spin).rem_euclid(360.0)
            } else {
                base
            }
        } else {
            base
        }
    }

    fn step_arc(&mut self, dt: f32) {
        let Some(mut arc) = self.bounce_arc else {
            return;
        };
        arc.elapsed += dt;
        if arc.is_settled() {
            self.position = arc.rest_pos;
            self.bounce_arc = None;
        } else {
            self.position = arc.position_at();
            self.bounce_arc = Some(arc);
        }
    }

    /// Vertical Z clearance (uu) above [`Self::position`] where this pickup's loot beam starts so
    /// vertical spires rise cleanly from the pickup's top/halo center above the weapon or prop
    /// silhouette instead of piercing straight through a chest-tray receiver or mesh body
    /// (**UNVERIFIED** host calibration; static heights measured from cooked `Startup.upk` meshes).
    pub fn beam_origin_z_offset_uu(&self) -> f32 {
        if let Some(flavor) = self.flavor {
            return flavor.beam_origin_z_offset_uu();
        }
        match &self.kind {
            LootPickupKind::Weapon { slot } => {
                // Chest-tray weapons attached to cooked `Gun1`/`Gun2` sockets (`Pitch = +/-90 deg`)
                // lie flat on their side (`+X` receiver width points up); upright ground weapons
                // are lifted by `ground_lift_z_uu` so their top rail rises higher above `position.z`.
                let side_resting = self.pitch_deg.is_finite() && self.pitch_deg.abs() >= 15.0;
                match (slot.weapon_type, side_resting) {
                    (WeaponFamily::Pistol | WeaponFamily::Smg, true) => 8.5,
                    (
                        WeaponFamily::AssaultRifle | WeaponFamily::Shotgun | WeaponFamily::SniperRifle,
                        true,
                    ) => 10.5,
                    (WeaponFamily::Launcher, true) => 13.5,
                    (WeaponFamily::Pistol, false) => 13.0,
                    (WeaponFamily::Smg, false) => 15.0,
                    (
                        WeaponFamily::AssaultRifle | WeaponFamily::Shotgun | WeaponFamily::SniperRifle,
                        false,
                    ) => 18.0,
                    (WeaponFamily::Launcher, false) => 21.0,
                }
            }
            LootPickupKind::Gear { item } => match item.slot {
                GearSlotKind::Shield => 13.0,
                GearSlotKind::ClassMod => 10.0,
                GearSlotKind::GrenadeMod | GearSlotKind::Relic => 11.0,
            },
            LootPickupKind::Cash { .. } => StaticPickupFlavor::CashStack.beam_origin_z_offset_uu(),
            LootPickupKind::Eridium { amount } => {
                if *amount >= 4 {
                    StaticPickupFlavor::EridiumContainer.beam_origin_z_offset_uu()
                } else {
                    StaticPickupFlavor::EridiumBar.beam_origin_z_offset_uu()
                }
            }
            LootPickupKind::Ammo { family, .. } => {
                StaticPickupFlavor::AmmoBox(*family).beam_origin_z_offset_uu()
            }
            LootPickupKind::Grenade { .. } => {
                StaticPickupFlavor::GrenadePickup.beam_origin_z_offset_uu()
            }
            LootPickupKind::Health { .. } => {
                if self.perched {
                    StaticPickupFlavor::HealthVial.beam_origin_z_offset_uu()
                } else {
                    // Preserves legacy unflavored ground-arc Health position identity while
                    // `WorldPickupMeshLayer` clears the exact decoded mesh top in 3D space.
                    0.0
                }
            }
        }
    }

    /// Builds the vertical rarity light pillar descriptor evaluated against an explicit optional
    /// [`CookedGlobalsData`] table (uses cooked `Startup.upk` `RarityLevelColors` and falls back
    /// cleanly to the exact cooked linear RGB constants when absent; Lane PERF-2 / P5-08).
    pub fn beam_visual_with(&self, globals: Option<&CookedGlobalsData>) -> LootBeamVisual {
        let (color_rgb, height, radius, rarity_label) = if let Some(flavor) = self.flavor {
            let (c, h, r, lbl) = flavor.beam_style_with(globals);
            (c, h, r, lbl.to_string())
        } else {
            self.kind.beam_style_with(globals)
        };
        let z_offset = self.beam_origin_z_offset_uu();
        LootBeamVisual {
            position: [self.position[0], self.position[1], self.position[2] + z_offset],
            color_rgb,
            height,
            radius,
            rarity_label,
        }
    }

    pub fn beam_visual(&self) -> LootBeamVisual {
        let installed = installed_cooked_globals();
        self.beam_visual_with(installed.as_deref())
    }

    /// Builds a ready-to-render 3D ground mesh visual recipe for this pickup (**UNVERIFIED** host stand-in).
    pub fn visual_3d(&self) -> Option<LootPickup3dVisual> {
        if !self.position.iter().all(|c| c.is_finite()) {
            return None;
        }
        let (kind, scale) = if let Some(flavor) = self.flavor {
            (
                LootPickup3dKind::StaticPickup {
                    spec: flavor.gear_visual_spec(),
                    rarity_color: flavor.rarity_color(),
                },
                flavor.pickup_scale(),
            )
        } else {
            match &self.kind {
                LootPickupKind::Weapon { slot } => (LootPickup3dKind::Weapon { slot: slot.clone() }, 1.0),
                LootPickupKind::Gear { item } => {
                    let spec = if item.visual.has_3d_asset() {
                        item.visual.clone()
                    } else {
                        default_gear_visual_for_slot(item.slot)
                    };
                    let rarity_color = if item.rarity_color.iter().all(|c| c.is_finite() && *c >= 0.0) {
                        item.rarity_color
                    } else {
                        rarity_color_for_band(&item.rarity_name)
                    };
                    (
                        LootPickup3dKind::Gear {
                            kind: item.slot,
                            spec,
                            rarity_color,
                        },
                        1.0,
                    )
                }
                LootPickupKind::Ammo { family, .. } => (
                    LootPickup3dKind::StaticPickup {
                        spec: GearVisualSpec::ammo_pickup(*family, false),
                        rarity_color: LOOT_BEAM_COLOR_AMMO,
                    },
                    1.0,
                ),
                LootPickupKind::Health { .. } => (
                    LootPickup3dKind::StaticPickup {
                        spec: GearVisualSpec::health_vial(),
                        rarity_color: LOOT_BEAM_COLOR_HEALTH,
                    },
                    1.0,
                ),
                LootPickupKind::Cash { .. } => (
                    LootPickup3dKind::StaticPickup {
                        spec: StaticPickupFlavor::CashStack.gear_visual_spec(),
                        rarity_color: LOOT_BEAM_COLOR_CASH,
                    },
                    StaticPickupFlavor::CashStack.pickup_scale(),
                ),
                LootPickupKind::Eridium { amount } => {
                    let fl = if *amount >= 4 {
                        StaticPickupFlavor::EridiumContainer
                    } else {
                        StaticPickupFlavor::EridiumBar
                    };
                    (
                        LootPickup3dKind::StaticPickup {
                            spec: fl.gear_visual_spec(),
                            rarity_color: LOOT_BEAM_COLOR_ERIDIUM,
                        },
                        fl.pickup_scale(),
                    )
                }
                LootPickupKind::Grenade { .. } => (
                    LootPickup3dKind::StaticPickup {
                        spec: StaticPickupFlavor::GrenadePickup.gear_visual_spec(),
                        rarity_color: LOOT_BEAM_COLOR_AMMO,
                    },
                    StaticPickupFlavor::GrenadePickup.pickup_scale(),
                ),
            }
        };

        let beam = (!self.suppress_beam).then(|| self.beam_visual());

        Some(LootPickup3dVisual {
            id: self.id,
            position: self.position,
            yaw_deg: self.current_yaw_deg(),
            pitch_deg: self.pitch_deg,
            orientation: self.orientation,
            scale,
            kind,
            beam,
        })
    }
}

/// Alias matching [`LootWorldState`] for ergonomic 3D ground loot callers.
pub type LootState = LootWorldState;
/// Alias matching [`LootWorldState`] for perched/world loot system callers.
pub type LootSystem = LootWorldState;

/// Active aimed loot target resolved by [`LootWorldState::update_aim`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LootAimTarget {
    /// Live ground pickup (always prioritized ahead of closed containers).
    Pickup(u64),
    /// Closed loot container index into [`LootWorldState::containers`].
    Container(usize),
}

/// Result returned when opening a closed container.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct OpenedContainerReport {
    pub container_index: usize,
    pub container_name: String,
    pub spawned_pickup_ids: Vec<u64>,
    pub audio_cue: WorldAudioCue,
}

/// Result returned when collecting a ground pickup.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CollectedPickup {
    pub id: u64,
    pub label: String,
    pub kind: LootPickupKind,
    pub audio_cue: WorldAudioCue,
    /// Optional static pickup flavor preserved from the collected [`LootPickup`] (e.g.
    /// [`StaticPickupFlavor::EridiumBar`], [`StaticPickupFlavor::EridiumContainer`], or
    /// [`StaticPickupFlavor::GrenadePickup`]).
    pub flavor: Option<StaticPickupFlavor>,
}

impl CollectedPickup {
    /// Returns `true` when this receipt came from an Eridium bar or Eridium container pickup.
    pub const fn is_eridium(&self) -> bool {
        matches!(self.kind, LootPickupKind::Eridium { .. })
            || matches!(
                self.flavor,
                Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
            )
    }

    /// Returns the Eridium bar quantity credited by this receipt, or `None` for non-Eridium pickups.
    pub const fn eridium_amount(&self) -> Option<u32> {
        match self.kind {
            LootPickupKind::Eridium { amount } => Some(amount),
            LootPickupKind::Cash { amount }
                if matches!(
                    self.flavor,
                    Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
                ) =>
            {
                Some(amount)
            }
            _ => None,
        }
    }

    /// Credits any Eridium carried by this receipt into `player_eridium` (clamped cleanly to
    /// [`MAX_PLAYER_ERIDIUM`] with zero overflow) and returns the actual Eridium delta added.
    pub fn apply_eridium_to(&self, player_eridium: &mut u32) -> u32 {
        let Some(amount) = self.eridium_amount() else {
            return 0;
        };
        let before = (*player_eridium).min(MAX_PLAYER_ERIDIUM);
        let after = before.saturating_add(amount).min(MAX_PLAYER_ERIDIUM);
        *player_eridium = after;
        after.saturating_sub(before)
    }

    /// Credits any Eridium carried by this receipt directly into an [`crate::loadout::EridiumSduState`]
    /// wallet, returning the actual Eridium delta added.
    pub fn apply_eridium_to_sdu(&self, sdu: &mut crate::loadout::EridiumSduState) -> u32 {
        let Some(amount) = self.eridium_amount() else {
            return 0;
        };
        sdu.add_eridium(amount)
    }
}

/// Observed `Startup.upk` `GD_Itempools.ShieldPools.Pool_Shields_Standard_01_Common` and
/// `Pool_Shields_Standard_02_Uncommon` `MinGameStageRequirement` (`GD_Itempools.Scheduling.Gamestage_03`;
/// verified in package data, runtime host gating **UNVERIFIED** in live `Borderlands2.exe`).
pub const MIN_SHIELD_DROP_GAME_STAGE: u32 = 3;

/// Observed `Startup.upk` `GD_Itempools.GrenadeModPools.Pool_GrenadeMods_01_Common`
/// `MinGameStageRequirement` (`GD_Itempools.Scheduling.Gamestage_07`; package data).
pub const COOKED_MIN_GRENADE_MOD_GAME_STAGE: u32 = 7;

/// Observed `Startup.upk` `GD_Itempools.ArtifactPools.Pool_ArtifactsAll`
/// `MinGameStageRequirement` (`GD_Itempools.Scheduling.GameStage_14`; package data).
pub const COOKED_MIN_ARTIFACT_GAME_STAGE: u32 = 14;

/// Returns `true` when `map_name` identifies the Chapter 1 opening Windshear Waste map or any of
/// its streamed sublevels (`Glacial_P` / `Glacial` / `Glacial_Dynamic` / `GlacialIntro_P` /
/// `WindshearWaste`), where Shields, Grenade Mods, Class Mods, and Relics are not yet unlocked and
/// must not drop from containers or enemies.
pub fn is_opening_glacial_map_name(map_name: &str) -> bool {
    let lower = map_name.trim().to_ascii_lowercase();
    let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "glacial_p"
            | "glacial"
            | "glacialintro_p"
            | "glacialintro"
            | "windshearwaste"
            | "windshear_waste"
            | "windshear waste"
    ) || stem.starts_with("glacial_")
}

/// Returns `true` when `slot` (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) is allowed to drop
/// on `map_name` at `game_stage`.
///
/// - Chapter 1 `Glacial_P` (Windshear Waste) and `game_stage <= 1` forbid all four non-weapon gear
///   slots (shields unlock in Chapter 2 `SouthernShelf_P` Liar's Berg, and cooked `Startup.upk`
///   `GD_Itempools` gate Shields at `Gamestage_03`, Grenade Mods at `Gamestage_07`, Class Mods at
///   `LootSchedule_ClassMod_01_Common`, and Relics at `GameStage_14`/`GameStage_15`).
/// - Shields also require `game_stage >= MIN_SHIELD_DROP_GAME_STAGE` (`3`), keeping
///   `SouthernShelf_P` (level 3+), `Ice_P`, and `Sanctuary_P` shield & gear drops intact.
pub fn gear_slot_allowed_for_map_and_stage(
    map_name: Option<&str>,
    slot: GearSlotKind,
    game_stage: u32,
) -> bool {
    if map_name.is_some_and(is_opening_glacial_map_name) {
        return false;
    }
    if game_stage <= 1 {
        return false;
    }
    if slot == GearSlotKind::Shield && game_stage < MIN_SHIELD_DROP_GAME_STAGE {
        return false;
    }
    true
}

/// Interactive Sanctuary loot container & 3D ground pickup controller owned by [`crate::play::PlayWorld`].
#[derive(Debug, Clone)]
pub struct LootWorldState {
    map_name: Option<String>,
    containers: Vec<LootContainer>,
    pickups: Vec<LootPickup>,
    weapon_pool: Vec<LoadoutSlot>,
    next_pickup_id: u64,
    seed: u64,
    aimed: Option<LootAimTarget>,
    active_prompt: Option<String>,
}

impl Default for LootWorldState {
    fn default() -> Self {
        Self::empty()
    }
}

impl LootWorldState {
    pub fn empty() -> Self {
        Self {
            map_name: None,
            containers: Vec::new(),
            pickups: Vec::new(),
            weapon_pool: Vec::new(),
            next_pickup_id: 1,
            seed: DEFAULT_LOOT_SEED,
            aimed: None,
            active_prompt: None,
        }
    }

    /// Associates a canonical map stem with this loot state (e.g. `"Glacial_P"`, `"SouthernShelf_P"`,
    /// `"Sanctuary_P"`) so opening-map early-gear gating (`Glacial_P` no-shield/no-mod rule) applies
    /// consistently across container and enemy drops.
    pub fn with_map_name(mut self, map_name: impl Into<String>) -> Self {
        let name = map_name.into();
        let trimmed = name.trim();
        self.map_name = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self
    }

    /// Returns the map name associated with this loot state, if any.
    pub fn map_name(&self) -> Option<&str> {
        self.map_name.as_deref()
    }

    /// Returns `true` when this loot state belongs to the Chapter 1 `Glacial_P` opening zone.
    pub fn is_opening_glacial_map(&self) -> bool {
        self.map_name
            .as_deref()
            .is_some_and(is_opening_glacial_map_name)
    }

    /// Filters disallowed early-game non-weapon gear drops (`Shield`, `GrenadeMod`, `ClassMod`,
    /// `Relic`) on `Glacial_P` (Windshear Waste) and Lv 1–2 early-campaign maps prior to
    /// Hammerlock's shield quest (`MIN_SHIELD_DROP_GAME_STAGE = 3`), replacing them cleanly with
    /// deterministic early-game Pistol ammo, Cash, Health Vials, or a Lv 1 starter pistol.
    fn sanitize_world_drop(
        &self,
        kind: LootPickupKind,
        flavor: Option<StaticPickupFlavor>,
    ) -> (LootPickupKind, Option<StaticPickupFlavor>) {
        if let LootPickupKind::Gear { ref item } = kind
            && !gear_slot_allowed_for_map_and_stage(
                self.map_name.as_deref(),
                item.slot,
                item.level,
            )
        {
            let r = mix_u64(
                self.seed
                    ^ self.next_pickup_id.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                    ^ item.id,
            );
            match r % 4 {
                0 => {
                    return (
                        LootPickupKind::Ammo {
                            family: WeaponFamily::Pistol,
                            amount: 18,
                        },
                        Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                    );
                }
                1 => {
                    let cash = 8 + ((r >> 8) % 13) as u32;
                    return (
                        LootPickupKind::Cash { amount: cash },
                        Some(StaticPickupFlavor::CashStack),
                    );
                }
                2 => {
                    return (
                        LootPickupKind::Health { amount: 25.0 },
                        Some(StaticPickupFlavor::HealthVial),
                    );
                }
                _ => {
                    if item.slot == GearSlotKind::Shield {
                        let starter = self
                            .weapon_pool
                            .iter()
                            .find(|w| w.weapon_type == WeaponFamily::Pistol && w.level <= 2)
                            .cloned()
                            .unwrap_or_else(|| {
                                make_scaled_standin_weapon(
                                    "Basic Repeater", "Dahl", WeaponFamily::Pistol, "Common",
                                    1, 15.0, 0.22, 1.0, 12, 1.6, None,
                                )
                            });
                        return (LootPickupKind::Weapon { slot: Box::new(starter) }, None);
                    }
                    return (
                        LootPickupKind::Ammo {
                            family: WeaponFamily::Pistol,
                            amount: 18,
                        },
                        Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                    );
                }
            }
        }
        (kind, flavor)
    }

    /// Discovers placed `WillowGame.WillowInteractiveObject` loot containers from `scene`, strictly excluding
    /// vending machines, doors, switches, fast-travel stations, banks, Claptrap's stash, vault symbols, and
    /// customization stations (**UNVERIFIED** host heuristic).
    pub fn from_scene(scene: &Scene) -> Self {
        Self::from_scene_with_collision(scene, None)
    }

    /// Same as [`Self::from_scene`], additionally linking each placed container to its collision source when present.
    pub fn from_scene_with_collision(scene: &Scene, collision: Option<&LevelCollision>) -> Self {
        let mut state = Self::empty().with_map_name(scene.map.clone());
        for (&key, placement) in scene.placements.iter() {
            if let Some(container) = build_placed_container(scene, collision, key, placement) {
                state.containers.push(container);
            }
        }
        state
    }

    /// Discovers both placed `WillowInteractiveObject` containers from `scene` and all `GD_Population_Treasure.*`
    /// `WillowPopulationOpportunityPoint` chests/lockers/boxes from `map_view`.
    pub fn from_scene_and_map(
        scene: &Scene,
        collision: Option<&LevelCollision>,
        map_view: &MapView,
    ) -> Self {
        let mut state = Self::from_scene_with_collision(scene, collision);
        state.add_treasure_points(map_view);
        state
    }

    /// Constructs a controller directly from caller-supplied containers (useful for deterministic unit tests).
    pub fn from_containers(containers: Vec<LootContainer>) -> Self {
        let mut state = Self::empty();
        state.containers = containers;
        state
    }

    /// Attaches a deterministic pool of rolled BL2 weapons used when opening weapon chests / safes / Golden Chest.
    pub fn with_weapon_pool(mut self, weapons: Vec<LoadoutSlot>) -> Self {
        self.weapon_pool = weapons;
        self
    }

    /// Clones a real cooked BL2 weapon from the pre-rolled `weapon_pool` (cycled deterministically
    /// by `index_hint`) so WD2 chests and boss drops spawn authentic Borderlands 2 weapons with
    /// real manufacturer names, parts, and stats rather than synthetic stand-ins.
    pub fn pick_pooled_weapon(&self, index_hint: usize) -> Option<LoadoutSlot> {
        if self.weapon_pool.is_empty() {
            return None;
        }
        Some(self.weapon_pool[index_hint % self.weapon_pool.len()].clone())
    }

    /// Overrides the deterministic loot roll seed.
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Appends pre-extracted [`LootContainer`] entries (e.g. from [`extract_treasure_points`]) in deterministic order.
    pub fn extend_containers(&mut self, containers: Vec<LootContainer>) {
        self.containers.extend(containers);
    }

    /// Appends every `GD_Population_Treasure.*` `WillowPopulationOpportunityPoint` across `map_view.levels`.
    pub fn add_treasure_points(&mut self, map_view: &MapView) {
        self.containers.extend(extract_treasure_points(map_view));
    }

    pub fn container_count(&self) -> usize {
        self.containers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.containers.is_empty() && self.pickups.is_empty()
    }

    pub fn containers(&self) -> &[LootContainer] {
        &self.containers
    }

    pub fn pickups(&self) -> &[LootPickup] {
        &self.pickups
    }

    pub fn aimed(&self) -> Option<LootAimTarget> {
        self.aimed
    }

    pub fn active_prompt(&self) -> Option<&str> {
        self.active_prompt.as_deref()
    }

    /// Manually spawns a 3D world pickup at `position` (uu, immediately settled) and returns its unique pickup ID.
    pub fn spawn_pickup(
        &mut self,
        position: [f32; 3],
        kind: LootPickupKind,
        source_container: Option<usize>,
    ) -> u64 {
        self.spawn_pickup_internal(position, None, kind, None, source_container)
    }

    /// Spawns a 3D world pickup that arcs parabolically from `spawn_pos` to `rest_pos` over
    /// [`DEFAULT_PICKUP_ARC_SECONDS`] (`0.38 s`) with a [`DEFAULT_PICKUP_ARC_APEX_UU`] (`42 uu`) apex,
    /// settling cleanly onto `rest_pos` with zero drift (**UNVERIFIED** host stand-in).
    pub fn spawn_pickup_with_arc(
        &mut self,
        spawn_pos: [f32; 3],
        rest_pos: [f32; 3],
        kind: LootPickupKind,
        source_container: Option<usize>,
    ) -> u64 {
        let (kind, flavor) = self.sanitize_world_drop(kind, None);
        let arc = PickupBounceArc::new(
            spawn_pos,
            rest_pos,
            DEFAULT_PICKUP_ARC_SECONDS,
            DEFAULT_PICKUP_ARC_APEX_UU,
        );
        let init_pos = if arc.is_some() {
            spawn_pos
        } else if rest_pos.iter().all(|c| c.is_finite()) {
            rest_pos
        } else {
            [0.0; 3]
        };
        self.spawn_pickup_internal(init_pos, arc, kind, flavor, source_container)
    }

    /// Spawns a 3D Eridium bar pickup at `position` (uu, immediately settled) with a purple
    /// [`LOOT_BEAM_COLOR_ERIDIUM`] beam and walk-over auto-pickup eligibility once settled
    /// (**UNVERIFIED** host stand-in).
    pub fn spawn_eridium_bar(
        &mut self,
        position: [f32; 3],
        amount: u32,
        source_container: Option<usize>,
    ) -> u64 {
        let safe_pos = sanitize_finite_vec3(position, [0.0; 3]);
        self.spawn_pickup_internal(
            safe_pos,
            None,
            LootPickupKind::Cash { amount: amount.max(1) },
            Some(StaticPickupFlavor::EridiumBar),
            source_container,
        )
    }

    /// Spawns a 3D world pickup launched from `spawn_pos` with bounded `scatter_velocity_uu_s`,
    /// parabolic arc `duration_sec`, and vertical `apex_uu` (**UNVERIFIED** host stand-in).
    ///
    /// Non-finite (`NaN`/`Inf`) positions, velocities, durations, or apex values sanitize cleanly
    /// within [`MAX_SCATTER_SPEED_UU_S`], [`MIN_PICKUP_ARC_SECONDS`]..=[`MAX_PICKUP_ARC_SECONDS`],
    /// and `0.0..=`[`MAX_PICKUP_ARC_APEX_UU`].
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_pickup_with_scatter(
        &mut self,
        spawn_pos: [f32; 3],
        scatter_velocity_uu_s: [f32; 3],
        duration_sec: f32,
        apex_uu: f32,
        kind: LootPickupKind,
        flavor: Option<StaticPickupFlavor>,
        source_container: Option<usize>,
    ) -> u64 {
        let (kind, flavor) = self.sanitize_world_drop(kind, flavor);
        let origin = sanitize_finite_vec3(spawn_pos, [0.0; 3]);
        let vel = sanitize_scatter_velocity(scatter_velocity_uu_s);
        let dur = sanitize_arc_duration(duration_sec);
        let apex = sanitize_arc_apex(apex_uu);
        let rest_pos = [
            origin[0] + vel[0] * dur,
            origin[1] + vel[1] * dur,
            origin[2] + vel[2] * dur,
        ];
        let arc = PickupBounceArc::new(origin, rest_pos, dur, apex);
        let init_pos = if arc.is_some() { origin } else { rest_pos };
        self.spawn_pickup_internal(init_pos, arc, kind, flavor, source_container)
    }

    /// Spawns a batch of [`LootDropEntry`] drops radiating from `origin` with bounded scatter arcs.
    pub fn spawn_loot_drop_entries(
        &mut self,
        origin: [f32; 3],
        entries: Vec<LootDropEntry>,
        source_container: Option<usize>,
    ) -> Vec<u64> {
        let base = sanitize_finite_vec3(origin, [0.0; 3]);
        let pop_origin = [base[0], base[1], base[2] + 16.0];
        entries
            .into_iter()
            .map(|entry| {
                self.spawn_pickup_with_scatter(
                    pop_origin,
                    entry.scatter_velocity,
                    DEFAULT_PICKUP_ARC_SECONDS,
                    DEFAULT_PICKUP_ARC_APEX_UU,
                    entry.kind,
                    entry.flavor,
                    source_container,
                )
            })
            .collect()
    }

    /// Evicts the oldest non-perched ground pickup when active ground pickups reach
    /// [`MAX_ACTIVE_GROUND_PICKUPS`], preferring auto-pickup consumables first and never
    /// evicting perched container items (**UNVERIFIED** host safety bound).
    fn enforce_ground_pickup_cap(&mut self) {
        let mut non_perched_count = self.pickups.iter().filter(|p| !p.perched).count();
        while non_perched_count >= MAX_ACTIVE_GROUND_PICKUPS {
            let evict_idx = self
                .pickups
                .iter()
                .position(|p| !p.perched && p.is_auto_pickup())
                .or_else(|| self.pickups.iter().position(|p| !p.perched));
            let Some(idx) = evict_idx else {
                break;
            };
            let removed = self.pickups.remove(idx);
            if self.aimed == Some(LootAimTarget::Pickup(removed.id)) {
                self.aimed = None;
                self.active_prompt = None;
            }
            non_perched_count = non_perched_count.saturating_sub(1);
        }
    }

    /// Spawns a 3D world pickup launched with collision-aware ballistic flight (`velocity_uu_s`,
    /// gravity [`LOOT_FOUNTAIN_GRAVITY_UU_S2`], damped wall bounce [`LOOT_WALL_RESTITUTION`] `~0.35`,
    /// and floor landing; **UNVERIFIED** host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_pickup_ballistic(
        &mut self,
        spawn_pos: [f32; 3],
        velocity_uu_s: [f32; 3],
        floor_z_fallback: f32,
        kind: LootPickupKind,
        flavor: Option<StaticPickupFlavor>,
        source_container: Option<usize>,
    ) -> u64 {
        let (kind, flavor) = self.sanitize_world_drop(kind, flavor);
        self.enforce_ground_pickup_cap();
        let origin = sanitize_finite_vec3(spawn_pos, [0.0; 3]);
        let flight = PickupBallisticFlight::new(velocity_uu_s, floor_z_fallback)
            .with_spawn_origin(origin);
        let id = self.next_pickup_id;
        self.next_pickup_id = self.next_pickup_id.saturating_add(1);
        let yaw_deg = deterministic_pickup_yaw_deg(id);
        self.pickups.push(LootPickup {
            id,
            position: origin,
            kind,
            source_container,
            yaw_deg,
            pitch_deg: 0.0,
            orientation: None,
            perched: false,
            suppress_beam: false,
            non_interactive: false,
            container_socket: None,
            flavor,
            bounce_arc: None,
            ballistic: Some(flight),
            age_sec: 0.0,
        });
        id
    }

    /// Spawns a multi-drop Borderlands loot fountain radiating in an angular ring around `origin`
    /// (`[x, y, z]` feet/ground position, uu) and `base_yaw_rad`, launching every drop into
    /// collision-aware ballistic flight (`PickupBallisticFlight`; **UNVERIFIED** host stand-in).
    ///
    /// Step with [`Self::step_with_collision`] to bounce off walls (`restitution ~0.35`), land on
    /// the exact traced floor Z beneath each drop, and apply the [`LOOT_LANDING_SEPARATION_UU`]
    /// (`18 uu`) pairwise landing separation nudge.
    pub fn spawn_scattered_fountain_drops(
        &mut self,
        origin: [f32; 3],
        base_yaw_rad: f64,
        drops: Vec<(LootPickupKind, Option<StaticPickupFlavor>)>,
        source_container: Option<usize>,
    ) -> Vec<u64> {
        let base = sanitize_finite_vec3(origin, [0.0; 3]);
        let pop_origin = [base[0], base[1], base[2] + 24.0];
        let floor_z = base[2] + LOOT_REST_Z_OFFSET_UU;
        let count = drops.len();
        let mut ids = Vec::with_capacity(count);
        for (i, (kind, flavor)) in drops.into_iter().enumerate() {
            let vel = compute_fountain_velocity(i, count, base_yaw_rad, &mut self.seed);
            let id = self.spawn_pickup_ballistic(pop_origin, vel, floor_z, kind, flavor, source_container);
            ids.push(id);
        }
        ids
    }

    /// Rolls and spawns a level-scaled procedural loot fountain for `pool` (`KnuckleDragger`,
    /// `BoomBewm`, `CaptainFlynt`, `BadassEnemy`, `StandardEnemy`, or `WeaponChest`) radiating
    /// from `origin` around `base_yaw_rad` with collision-aware ballistic flight (**UNVERIFIED**).
    pub fn spawn_boss_pool_loot(
        &mut self,
        pool: BossLootPoolKind,
        origin: [f32; 3],
        base_yaw_rad: f64,
        enemy_level: u32,
    ) -> Vec<u64> {
        self.seed = mix_u64(self.seed ^ pool.seed_salt());
        let roll_seed = self.seed;
        let entries = roll_boss_pool_drops(pool, enemy_level, roll_seed);
        let base = sanitize_finite_vec3(origin, [0.0; 3]);
        let pop_origin = [base[0], base[1], base[2] + 24.0];
        let floor_z = base[2] + LOOT_REST_Z_OFFSET_UU;
        let count = entries.len();
        let mut ids = Vec::with_capacity(count);
        for (i, entry) in entries.into_iter().enumerate() {
            let vel = compute_fountain_velocity(i, count, base_yaw_rad, &mut self.seed);
            let id = self.spawn_pickup_ballistic(
                pop_origin,
                vel,
                floor_z,
                entry.kind,
                entry.flavor,
                None,
            );
            ids.push(id);
        }
        ids
    }

    /// Rolls and spawns a first-hour boss loot fountain with explicit `first_kill` handling:
    /// - `KnuckleDragger` (`Glacial_P`): starter pistol + ammo/cash/health fountain (no shield) +
    ///   [`FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT`] (10%, **UNVERIFIED**) legendary corrosive burst pistol chance.
    /// - `BoomBewm` (`SouthernShelf_P`): guaranteed first grenade mod + real grenade pickup + ammo/cash fountain +
    ///   [`FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT`] (10%, **UNVERIFIED**) legendary MIRV grenade mod chance.
    /// - `CaptainFlynt` (`SouthernShelf_P`): guaranteed unique (`Rare`) Bandit incendiary pistol on `first_kill`
    ///   + chest-tier weapon fountain (10% **UNVERIFIED** chance on repeat kills).
    pub fn spawn_first_hour_boss_loot(
        &mut self,
        pool: BossLootPoolKind,
        origin: [f32; 3],
        base_yaw_rad: f64,
        enemy_level: u32,
        first_kill: bool,
    ) -> Vec<u64> {
        self.seed = mix_u64(self.seed ^ pool.seed_salt() ^ u64::from(first_kill));
        let roll_seed = self.seed;
        let entries = roll_first_hour_boss_drops(pool, enemy_level, first_kill, roll_seed);
        let base = sanitize_finite_vec3(origin, [0.0; 3]);
        let pop_origin = [base[0], base[1], base[2] + 24.0];
        let floor_z = base[2] + LOOT_REST_Z_OFFSET_UU;
        let count = entries.len();
        let mut ids = Vec::with_capacity(count);
        for (i, entry) in entries.into_iter().enumerate() {
            let vel = compute_fountain_velocity(i, count, base_yaw_rad, &mut self.seed);
            let id = self.spawn_pickup_ballistic(
                pop_origin,
                vel,
                floor_z,
                entry.kind,
                entry.flavor,
                None,
            );
            ids.push(id);
        }
        ids
    }

    /// Spawns Sir Hammerlock's first-hour starter shield reward (Lv 2–3 Tediore/Anshin/Pangolin)
    /// cleanly grounded above `origin[2]` (**UNVERIFIED** host tuning).
    pub fn spawn_hammerlock_starter_shield(
        &mut self,
        origin: [f32; 3],
        level: u32,
        manufacturer_index: u64,
    ) -> u64 {
        self.seed = mix_u64(self.seed ^ 0x4841_4D4D_4552_0001 ^ manufacturer_index);
        let item = make_hammerlock_starter_shield(level, manufacturer_index, self.seed);
        let base = sanitize_finite_vec3(origin, [0.0; 3]);
        let rest_pos = [base[0], base[1], base[2] + LOOT_REST_Z_OFFSET_UU];
        let spawn_pos = [base[0], base[1], base[2] + 24.0];
        self.spawn_pickup_with_arc(
            spawn_pos,
            rest_pos,
            LootPickupKind::Gear {
                item: Box::new(item),
            },
            None,
        )
    }

    /// Rolls and spawns level-scaled drops for a Southern Shelf boss at `origin` (**UNVERIFIED**).
    pub fn spawn_southern_shelf_boss_loot(
        &mut self,
        boss: SouthernShelfBossKind,
        origin: [f32; 3],
        level: u32,
    ) -> Vec<u64> {
        self.seed = mix_u64(self.seed ^ (u64::from(level) << 16) ^ boss.seed_salt());
        let entries = roll_southern_shelf_boss_drops(boss, level, self.seed);
        self.spawn_loot_drop_entries(origin, entries, None)
    }

    /// Rolls and spawns level-scaled drops for a Sanctuary loot chest at `origin` (**UNVERIFIED**).
    pub fn spawn_sanctuary_chest_loot(
        &mut self,
        chest: SanctuaryChestKind,
        origin: [f32; 3],
        level: u32,
    ) -> Vec<u64> {
        self.seed = mix_u64(self.seed ^ (u64::from(level) << 16) ^ chest.seed_salt());
        let entries = roll_sanctuary_chest_drops(chest, level, self.seed);
        self.spawn_loot_drop_entries(origin, entries, None)
    }

    /// Spawns a 3D Eridium bar or container pickup (`GearVisualSpec::eridium_bar` / `eridium_container`) with
    /// Borderlands purple Eridium light beam and optional parabolic pop-out arc (**UNVERIFIED** host stand-in).
    pub fn spawn_eridium_pickup(
        &mut self,
        spawn_pos: [f32; 3],
        rest_pos: [f32; 3],
        amount: u32,
        container_mesh: bool,
        source_container: Option<usize>,
    ) -> u64 {
        let flavor = if container_mesh {
            StaticPickupFlavor::EridiumContainer
        } else {
            StaticPickupFlavor::EridiumBar
        };
        let arc = PickupBounceArc::new(
            spawn_pos,
            rest_pos,
            DEFAULT_PICKUP_ARC_SECONDS,
            DEFAULT_PICKUP_ARC_APEX_UU,
        );
        let init_pos = if arc.is_some() {
            spawn_pos
        } else if rest_pos.iter().all(|c| c.is_finite()) {
            rest_pos
        } else {
            [0.0; 3]
        };
        self.spawn_pickup_internal(
            init_pos,
            arc,
            LootPickupKind::Eridium { amount: amount.max(1) },
            Some(flavor),
            source_container,
        )
    }

    /// Spawns a 3D Grenade ammo pickup (`LootPickupKind::Grenade`, `GrenadePickup`) with green
    /// ammo beam and optional parabolic pop-out arc (Wave G2-1; **UNVERIFIED** host stand-in).
    pub fn spawn_grenade_pickup(
        &mut self,
        spawn_pos: [f32; 3],
        rest_pos: [f32; 3],
        amount: i32,
        source_container: Option<usize>,
    ) -> u64 {
        let arc = PickupBounceArc::new(
            spawn_pos,
            rest_pos,
            DEFAULT_PICKUP_ARC_SECONDS,
            DEFAULT_PICKUP_ARC_APEX_UU,
        );
        let init_pos = if arc.is_some() {
            spawn_pos
        } else if rest_pos.iter().all(|c| c.is_finite()) {
            rest_pos
        } else {
            [0.0; 3]
        };
        self.spawn_pickup_internal(
            init_pos,
            arc,
            LootPickupKind::Grenade {
                amount: u32::try_from(amount.max(1)).unwrap_or(1),
            },
            Some(StaticPickupFlavor::GrenadePickup),
            source_container,
        )
    }

    fn spawn_pickup_internal(
        &mut self,
        position: [f32; 3],
        bounce_arc: Option<PickupBounceArc>,
        kind: LootPickupKind,
        flavor: Option<StaticPickupFlavor>,
        source_container: Option<usize>,
    ) -> u64 {
        self.enforce_ground_pickup_cap();
        let id = self.next_pickup_id;
        self.next_pickup_id = self.next_pickup_id.saturating_add(1);
        let yaw_deg = deterministic_pickup_yaw_deg(id);
        let safe_pos = sanitize_finite_vec3(position, [0.0; 3]);
        self.pickups.push(LootPickup {
            id,
            position: safe_pos,
            kind,
            source_container,
            yaw_deg,
            pitch_deg: 0.0,
            orientation: None,
            perched: false,
            suppress_beam: false,
            non_interactive: false,
            container_socket: None,
            flavor,
            bounce_arc,
            ballistic: None,
            age_sec: 0.0,
        });
        id
    }

    /// Spawns a stationary, immediately-settled 3D pickup perched on a container shelf or socket
    /// (`perched = true`, `bounce_arc = None`, zero ejection velocity) at exact world coordinates
    /// and orientation (`position` in uu, `yaw_deg`, `pitch_deg`). Perched pickups stay visible
    /// inside opened containers until manually collected with `[E]` (never auto-vacuumed on
    /// walk-over; **UNVERIFIED** host presentation).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_perched_pickup(
        &mut self,
        position: [f32; 3],
        yaw_deg: f32,
        pitch_deg: f32,
        kind: LootPickupKind,
        flavor: Option<StaticPickupFlavor>,
        source_container: Option<usize>,
    ) -> u64 {
        let (kind, flavor) = self.sanitize_world_drop(kind, flavor);
        let id = self.next_pickup_id;
        self.next_pickup_id = self.next_pickup_id.saturating_add(1);
        let safe_pos = if position.iter().all(|c| c.is_finite()) {
            position
        } else {
            [0.0; 3]
        };
        let safe_yaw = if yaw_deg.is_finite() {
            yaw_deg.rem_euclid(360.0)
        } else {
            0.0
        };
        let safe_pitch = if pitch_deg.is_finite() {
            pitch_deg.clamp(-90.0, 90.0)
        } else {
            0.0
        };
        self.pickups.push(LootPickup {
            id,
            position: safe_pos,
            kind,
            source_container,
            yaw_deg: safe_yaw,
            pitch_deg: safe_pitch,
            orientation: None,
            perched: true,
            suppress_beam: false,
            non_interactive: false,
            container_socket: None,
            flavor,
            bounce_arc: None,
            ballistic: None,
            age_sec: 0.0,
        });
        id
    }

    /// Spawns a stationary perched pickup bound to `(container_id, socket_name)` so it can ride
    /// its container's cooked tray bone pose as `open_fraction` advances `0.0 -> 1.0`.
    ///
    /// Automatically suppresses the vertical light beam and `[E]` pickup prompt while
    /// `initial_open_fraction < PERCHED_CONTAINER_REVEAL_FRACTION` (`0.45`) so beams never pierce
    /// through a closed container lid on frame 0 (**UNVERIFIED** host presentation).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_perched_container_pickup(
        &mut self,
        position: [f32; 3],
        yaw_deg: f32,
        pitch_deg: f32,
        kind: LootPickupKind,
        flavor: Option<StaticPickupFlavor>,
        container_id: u32,
        socket_name: impl Into<String>,
        initial_open_fraction: f32,
    ) -> u64 {
        let id = self.spawn_perched_pickup(position, yaw_deg, pitch_deg, kind, flavor, None);
        let revealed = initial_open_fraction.is_finite()
            && initial_open_fraction >= PERCHED_CONTAINER_REVEAL_FRACTION;
        if let Some(p) = self.pickups.iter_mut().find(|p| p.id == id) {
            p.container_socket = Some((container_id, socket_name.into()));
            p.suppress_beam = !revealed;
            p.non_interactive = !revealed;
        }
        id
    }

    /// Updates a live pickup's world position and orientation `(position, yaw_deg, pitch_deg)`.
    ///
    /// Returns `true` if `id` was found and all inputs were finite; ignores non-finite inputs
    /// without corrupting the existing pose.
    pub fn set_pickup_pose(
        &mut self,
        id: u64,
        position: [f32; 3],
        yaw_deg: f32,
        pitch_deg: f32,
    ) -> bool {
        if !position.iter().all(|c| c.is_finite()) || !yaw_deg.is_finite() || !pitch_deg.is_finite() {
            return false;
        }
        let Some(p) = self.pickups.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        p.position = position;
        p.yaw_deg = yaw_deg.rem_euclid(360.0);
        p.pitch_deg = pitch_deg.clamp(-90.0, 90.0);
        true
    }

    /// Sets or clears the full 3D orthonormal world orientation basis `[fwd, right, up]` for live
    /// pickup `id` (used for container socket mounts so tilted lockers and rolled sockets stay
    /// rigidly aligned). Returns `true` if `id` was found.
    pub fn set_pickup_orientation(
        &mut self,
        id: u64,
        orientation: Option<[[f32; 3]; 3]>,
    ) -> bool {
        let Some(p) = self.pickups.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        if let Some(basis) = orientation
            && !basis.iter().all(|row| row.iter().all(|c| c.is_finite()))
        {
            return false;
        }
        p.orientation = orientation;
        true
    }

    /// Binds an existing pickup `id` to container socket `(container_id, socket_name)`. Returns
    /// `true` if `id` was found.
    pub fn set_pickup_container_socket(
        &mut self,
        id: u64,
        container_id: u32,
        socket_name: impl Into<String>,
    ) -> bool {
        let Some(p) = self.pickups.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        p.container_socket = Some((container_id, socket_name.into()));
        true
    }

    /// Synchronizes all container-socket-bound perched pickups with their live cooked socket poses
    /// as containers animate `0.0 -> 1.0`.
    ///
    /// `eval_socket(container_id, socket_name)` returns `Some((open_fraction, world_pos_uu,
    /// yaw_deg, pitch_deg))`. Updates each matching pickup's pose and hides its vertical rarity
    /// beam and `[E]` prompt until `open_fraction >= PERCHED_CONTAINER_REVEAL_FRACTION` (`0.45`).
    /// Returns the number of perched pickups updated.
    pub fn sync_perched_container_pickups<F>(&mut self, mut eval_socket: F) -> usize
    where
        F: FnMut(u32, &str) -> Option<(f32, [f32; 3], f32, f32)>,
    {
        self.sync_perched_container_pickups_with_basis(|cid, sock| {
            let (open_frac, pos, yaw_deg, pitch_deg) = eval_socket(cid, sock)?;
            Some((open_frac, pos, yaw_deg, pitch_deg, None))
        })
    }

    /// Like [`Self::sync_perched_container_pickups`], but also updates each perched pickup's full
    /// 3D orthonormal socket orientation basis `[fwd, right, up]` so tilted lockers and rolled
    /// sockets remain aligned without gimbal lock (**UNVERIFIED**).
    pub fn sync_perched_container_pickups_with_basis<F>(&mut self, mut eval_socket: F) -> usize
    where
        F: FnMut(u32, &str) -> Option<(f32, [f32; 3], f32, f32, Option<[[f32; 3]; 3]>)>,
    {
        let mut updated = 0usize;
        let mut clear_aimed = false;
        let aimed_id = match self.aimed {
            Some(LootAimTarget::Pickup(id)) => Some(id),
            _ => None,
        };
        for p in &mut self.pickups {
            let Some((cid, sock)) = p.container_socket.as_ref() else {
                continue;
            };
            let Some((open_frac, pos, yaw_deg, pitch_deg, orientation)) = eval_socket(*cid, sock) else {
                continue;
            };
            if !pos.iter().all(|c| c.is_finite()) || !yaw_deg.is_finite() || !pitch_deg.is_finite() {
                continue;
            }
            p.position = pos;
            p.yaw_deg = yaw_deg.rem_euclid(360.0);
            p.pitch_deg = pitch_deg.clamp(-90.0, 90.0);
            if let Some(basis) = orientation
                && basis.iter().all(|row| row.iter().all(|c| c.is_finite()))
            {
                p.orientation = Some(basis);
            }
            let revealed =
                open_frac.is_finite() && open_frac >= PERCHED_CONTAINER_REVEAL_FRACTION;
            p.suppress_beam = !revealed;
            p.non_interactive = !revealed;
            if !revealed && aimed_id == Some(p.id) {
                clear_aimed = true;
            }
            updated += 1;
        }
        if clear_aimed {
            self.aimed = None;
            self.active_prompt = None;
        }
        updated
    }

    /// Spawns a stationary, immediately-settled 3D weapon pickup perched at exact world
    /// coordinates and orientation (`position` in uu, `yaw_deg`, `pitch_deg`) with zero gravity
    /// bounce and no ground-drop scattering (e.g. Chapter 1 starter pistol resting on
    /// `AutoJunkPile` inside `Ep1_WeaponLocker` at the cooked `Item1` socket; **UNVERIFIED** host
    /// presentation).
    pub fn spawn_perched_weapon_pickup(
        &mut self,
        position: [f32; 3],
        yaw_deg: f32,
        pitch_deg: f32,
        slot: LoadoutSlot,
    ) -> u64 {
        self.spawn_perched_pickup(
            position,
            yaw_deg,
            pitch_deg,
            LootPickupKind::Weapon { slot: Box::new(slot) },
            None,
            None,
        )
    }

    /// Updates visibility/interaction gates on a live pickup (e.g. keeping a perched cabinet
    /// weapon hidden from aim/beams while the locker doors remain closed). Returns `true` if `id`
    /// was found.
    pub fn set_pickup_display_gate(
        &mut self,
        id: u64,
        suppress_beam: bool,
        non_interactive: bool,
    ) -> bool {
        let Some(p) = self.pickups.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        p.suppress_beam = suppress_beam;
        p.non_interactive = non_interactive;
        if non_interactive && self.aimed == Some(LootAimTarget::Pickup(id)) {
            self.aimed = None;
            self.active_prompt = None;
        }
        true
    }

    /// Synchronizes a perched cabinet pickup's beam visibility and `[E]` pickup readiness against
    /// the cabinet's normalized door-open progress (`0.0..=1.0`), revealing the pistol cleanly
    /// once `open_fraction > 0.05` while keeping it gated behind closed doors (`<= 0.05` or
    /// non-finite; **UNVERIFIED** host threshold).
    pub fn sync_cabinet_pickup_readiness(&mut self, id: u64, open_fraction: f32) -> bool {
        let doors_closed = !open_fraction.is_finite() || open_fraction <= 0.05;
        self.set_pickup_display_gate(id, doors_closed, doors_closed)
    }

    /// Removes a pickup by `id` without awarding it (e.g. when a scripted cabinet grant equips the
    /// perched weapon directly). Returns `true` if a pickup with `id` was removed.
    pub fn remove_pickup(&mut self, id: u64) -> bool {
        let Some(idx) = self.pickups.iter().position(|p| p.id == id) else {
            return false;
        };
        self.pickups.remove(idx);
        if self.aimed == Some(LootAimTarget::Pickup(id)) {
            self.aimed = None;
            self.active_prompt = None;
        }
        true
    }

    /// Spawns a dropped weapon on the floor roughly `95 uu` in front of Maya's eye pose, clamped against walls
    /// and projected onto floor collision geometry (`world`) so it lands with a live Borderlands rarity light beam
    /// (lane INV2; **UNVERIFIED** host stand-in).
    pub fn spawn_dropped_weapon(
        &mut self,
        slot: LoadoutSlot,
        eye: [f64; 3],
        forward: [f64; 3],
        world: &CollisionWorld,
    ) -> u64 {
        let pos = compute_drop_floor_position(eye, forward, world);
        self.spawn_pickup(pos, LootPickupKind::Weapon { slot: Box::new(slot) }, None)
    }

    /// Spawns a dropped gear item on the floor roughly `95 uu` in front of Maya's eye pose with a Borderlands
    /// rarity light beam (lane INV2; **UNVERIFIED** host stand-in).
    pub fn spawn_dropped_gear(
        &mut self,
        item: GearItem,
        eye: [f64; 3],
        forward: [f64; 3],
        world: &CollisionWorld,
    ) -> u64 {
        let pos = compute_drop_floor_position(eye, forward, world);
        self.spawn_pickup(pos, LootPickupKind::Gear { item: Box::new(item) }, None)
    }

    /// Inspects the currently aimed ground pickup without removing it (used for backpack-full prechecks).
    pub fn peek_aimed_pickup(&self) -> Option<&LootPickup> {
        let LootAimTarget::Pickup(id) = self.aimed? else {
            return None;
        };
        self.pickups.iter().find(|p| p.id == id)
    }

    /// Returns all active Borderlands vertical rarity light beams for live ground pickups.
    pub fn loot_beams(&self) -> Vec<LootBeamVisual> {
        self.pickups
            .iter()
            .filter(|p| !p.suppress_beam)
            .map(LootPickup::beam_visual)
            .collect()
    }

    /// Returns ready-to-render 3D ground pickup mesh recipes, positions, yaws, and scales for every live
    /// ground weapon, gear item, ammo box, grenade pickup, health vial, cash stack, and Eridium bar
    /// (**UNVERIFIED** host stand-in).
    pub fn pickup_3d_visuals(&self) -> Vec<LootPickup3dVisual> {
        self.pickups.iter().filter_map(LootPickup::visual_3d).collect()
    }

    /// Updates the aimed pickup or closed container within [`LOOT_INTERACT_DISTANCE`] (`350 uu`) with solid-wall
    /// occlusion checks against `world`. Live ground pickups ALWAYS take priority over closed containers.
    pub fn update_aim(
        &mut self,
        world: &CollisionWorld,
        eye: V3,
        rotation: Rotator,
    ) -> Option<(LootAimTarget, String)> {
        if !eye.iter().all(|c| c.is_finite()) || (self.pickups.is_empty() && self.containers.is_empty()) {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }
        let [fwd, _, _] = rotator_axes(rotation);

        // 1. Live ground pickups (higher priority than closed containers).
        if let Some((idx, _dist)) = self.find_aimed_pickup(world, eye, fwd) {
            let pickup = &self.pickups[idx];
            let target = LootAimTarget::Pickup(pickup.id);
            let prompt = pickup.prompt_text();
            self.aimed = Some(target);
            self.active_prompt = Some(prompt.clone());
            return Some((target, prompt));
        }

        // 2. Closed loot containers.
        if let Some((idx, _dist)) = self.find_aimed_container(world, eye, fwd) {
            let container = &self.containers[idx];
            let target = LootAimTarget::Container(idx);
            let prompt = container.prompt_text();
            self.aimed = Some(target);
            self.active_prompt = Some(prompt.clone());
            return Some((target, prompt));
        }

        self.aimed = None;
        self.active_prompt = None;
        None
    }

    /// Queries the best aimed live pickup without mutating `aimed` (used for cross-subsystem priority checks).
    pub fn aimed_pickup_prompt(&self) -> Option<(u64, String)> {
        let LootAimTarget::Pickup(id) = self.aimed? else {
            return None;
        };
        let p = self.pickups.iter().find(|p| p.id == id)?;
        Some((id, p.prompt_text()))
    }

    /// Queries the best aimed closed container prompt (only when no ground pickup is aimed).
    pub fn aimed_container_prompt(&self) -> Option<(usize, String)> {
        let LootAimTarget::Container(idx) = self.aimed? else {
            return None;
        };
        let c = self.containers.get(idx)?;
        if !c.is_closed() {
            return None;
        }
        Some((idx, c.prompt_text()))
    }

    /// Collects the currently aimed ground pickup, removing it and its rarity beam from the world.
    pub fn collect_aimed_pickup(&mut self) -> Option<CollectedPickup> {
        let LootAimTarget::Pickup(id) = self.aimed? else {
            return None;
        };
        self.collect_pickup(id)
    }

    /// Collects a live ground pickup by `id`.
    pub fn collect_pickup(&mut self, id: u64) -> Option<CollectedPickup> {
        let pos = self.pickups.iter().position(|p| p.id == id)?;
        let pickup = self.pickups.remove(pos);
        if self.aimed == Some(LootAimTarget::Pickup(id)) {
            self.aimed = None;
            self.active_prompt = None;
        }
        let label = pickup.display_label();
        let audio_cue = pickup.kind.audio_cue();
        Some(CollectedPickup {
            id: pickup.id,
            label,
            kind: pickup.kind,
            audio_cue,
            flavor: pickup.flavor,
        })
    }

    /// Collects all settled floor-ejected walk-over auto-pickups (`Cash`, `Eridium`, `Ammo`,
    /// `Grenade`, `Health`) within horizontal `radius_uu` (clamped to [`MAX_AUTO_PICKUP_RADIUS_UU`])
    /// and vertical `AUTO_PICKUP_VERTICAL_DELTA_UU` (`110.0 uu`) of `player_feet_uu` whose age is at
    /// least [`AUTO_PICKUP_SETTLE_SEC`] (`0.55 s`) and for which `can_collect(pickup)` returns `true`.
    ///
    /// Perched container-shelf pickups (`pickup.perched == true`) are ALWAYS skipped — in BL2, items
    /// resting inside opened cabinets/lockers/crates stay visible until manually picked up with `[E]`
    /// (**UNVERIFIED** host walk-over heuristic).
    pub fn collect_auto_pickups(
        &mut self,
        player_feet_uu: [f32; 3],
        radius_uu: f32,
        can_collect: impl Fn(&LootPickup) -> bool,
    ) -> Vec<CollectedPickup> {
        if !player_feet_uu.iter().all(|c| c.is_finite()) || !radius_uu.is_finite() || radius_uu < 0.0 {
            return Vec::new();
        }
        let r = f64::from(radius_uu.min(MAX_AUTO_PICKUP_RADIUS_UU));
        let r_sq = r * r;
        let max_dz = f64::from(AUTO_PICKUP_VERTICAL_DELTA_UU);
        let fx = f64::from(player_feet_uu[0]);
        let fy = f64::from(player_feet_uu[1]);
        let fz = f64::from(player_feet_uu[2]);

        let mut collected = Vec::new();
        let mut remaining = Vec::with_capacity(self.pickups.len());
        for pickup in self.pickups.drain(..) {
            let eligible = !pickup.perched
                && pickup.is_auto_pickup()
                && pickup.age_sec.is_finite()
                && pickup.age_sec >= AUTO_PICKUP_SETTLE_SEC
                && pickup.position.iter().all(|c| c.is_finite())
                && {
                    let dx = f64::from(pickup.position[0]) - fx;
                    let dy = f64::from(pickup.position[1]) - fy;
                    let dz = (f64::from(pickup.position[2]) - fz).abs();
                    dx.is_finite() && dy.is_finite() && dz.is_finite() && dx * dx + dy * dy <= r_sq && dz <= max_dz
                }
                && can_collect(&pickup);

            if eligible {
                if self.aimed == Some(LootAimTarget::Pickup(pickup.id)) {
                    self.aimed = None;
                    self.active_prompt = None;
                }
                let label = pickup.display_label();
                let audio_cue = pickup.kind.audio_cue();
                collected.push(CollectedPickup {
                    id: pickup.id,
                    label,
                    kind: pickup.kind,
                    audio_cue,
                    flavor: pickup.flavor,
                });
            } else {
                remaining.push(pickup);
            }
        }
        self.pickups = remaining;
        collected
    }

    /// Collects settled walk-over auto-pickups like [`Self::collect_auto_pickups`] and cleanly
    /// increments `player_eridium` (clamped at [`MAX_PLAYER_ERIDIUM`]) for every collected Eridium
    /// bar or container pickup (**UNVERIFIED** host helper).
    pub fn collect_auto_pickups_with_eridium(
        &mut self,
        player_feet_uu: [f32; 3],
        radius_uu: f32,
        player_eridium: &mut u32,
        can_collect: impl Fn(&LootPickup) -> bool,
    ) -> Vec<CollectedPickup> {
        let collected = self.collect_auto_pickups(player_feet_uu, radius_uu, can_collect);
        for item in &collected {
            let _ = item.apply_eridium_to(player_eridium);
        }
        collected
    }

    /// Opens the currently aimed closed container and spawns 1–3 deterministic BL2 loot drops in front of it.
    pub fn open_aimed_container(&mut self) -> Option<OpenedContainerReport> {
        let LootAimTarget::Container(idx) = self.aimed? else {
            return None;
        };
        self.open_container(idx)
    }

    /// Opens closed container `idx` and spawns deterministic BL2 loot drops perched stationary on
    /// the container's interior shelf (`perched = true`, `bounce_arc = None`, zero launch velocity)
    /// so items remain neatly visible inside the container until collected with `[E]`.
    pub fn open_container(&mut self, idx: usize) -> Option<OpenedContainerReport> {
        let container = self.containers.get_mut(idx)?;
        if !container.is_closed()
            || !container.world_min.iter().all(|c| c.is_finite())
            || !container.world_max.iter().all(|c| c.is_finite())
            || !container.forward.iter().all(|c| c.is_finite())
        {
            return None;
        }
        container.phase = ContainerPhase::Opening(0.0);
        container.progress = 0.0;
        let kind = container.kind;
        let container_name = container.display_name.clone();
        let center = container.world_center();
        let base_z = container.world_min[2].min(container.world_max[2]);
        let default_forward = [1.0, 0.0, 0.0];
        let forward = normalize_xy_or_default(
            [f64::from(container.forward[0]), f64::from(container.forward[1])],
            default_forward,
        );
        let right = [-forward[1], forward[0], 0.0];
        let extent_xy = ((container.world_max[0] - container.world_min[0])
            .abs()
            .max((container.world_max[1] - container.world_min[1]).abs())
            * 0.5)
            .clamp(16.0, 56.0);
        let container_yaw_deg = ow_core::num::atan2_f64(f64::from(forward[1]), f64::from(forward[0]))
            .to_degrees() as f32;
        let shelf_z = match kind {
            ContainerKind::Locker => 52.0_f32,
            ContainerKind::Safe => 18.0,
            ContainerKind::AmmoCrate => 24.0,
            ContainerKind::WeaponChest | ContainerKind::GoldenChest => 28.0,
            ContainerKind::CardboardBox | ContainerKind::LootBox | ContainerKind::BullymongPile => 12.0,
            ContainerKind::LaundryMachine | ContainerKind::Dumpster => 32.0,
        };

        let mut rng_state = mix_u64(
            self.seed
                ^ (idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ hash_str_fnv1a(&container.id),
        );
        let container_is_glacial = self.map_name.is_none()
            && container
                .id
                .split(':')
                .next()
                .is_some_and(is_opening_glacial_map_name);
        let allow_early_gear = !self.is_opening_glacial_map() && !container_is_glacial;
        let drops = roll_container_drops(kind, allow_early_gear, &mut rng_state, &mut self.weapon_pool);
        let drop_count = drops.len();
        let mut spawned_pickup_ids = Vec::with_capacity(drop_count);
        let lateral_span = (extent_xy * 0.85).min(36.0);
        let forward_inset = (extent_xy * 0.15).min(10.0);

        for (drop_i, (drop_kind, drop_flavor)) in drops.into_iter().enumerate() {
            let lateral = if drop_count <= 1 {
                0.0f32
            } else {
                let frac = (drop_i as f32) / ((drop_count - 1) as f32) - 0.5;
                frac * lateral_span
            };
            let shelf_pos = [
                center[0] + forward[0] * forward_inset + right[0] * lateral,
                center[1] + forward[1] * forward_inset + right[1] * lateral,
                base_z + shelf_z,
            ];
            let pid = self.spawn_perched_pickup(
                shelf_pos,
                container_yaw_deg,
                0.0,
                drop_kind,
                drop_flavor,
                Some(idx),
            );
            spawned_pickup_ids.push(pid);
        }

        if self.aimed == Some(LootAimTarget::Container(idx)) {
            self.aimed = None;
            self.active_prompt = None;
        }

        Some(OpenedContainerReport {
            container_index: idx,
            container_name,
            spawned_pickup_ids,
            audio_cue: WorldAudioCue::ChestOpen,
        })
    }

    /// Advances opening container animations and ground pickup pop-out bounce arcs by `dt` seconds, returning
    /// GPU transform updates for any dynamic scene-placed container that moved this step.
    ///
    /// Forwards to [`Self::step_with_collision`] with `collision = None`.
    pub fn step(&mut self, dt: f32) -> Vec<LootTransformUpdate> {
        self.step_with_collision(dt, None)
    }

    /// Advances opening container animations, parabolic bounce arcs, and collision-aware ballistic
    /// loot fountain arcs by `dt` seconds against optional `collision` world geometry (**UNVERIFIED**).
    ///
    /// When `collision` is `Some(world)`, airborne drops bounce off walls with damped reflection
    /// ([`LOOT_WALL_RESTITUTION`] `~0.35`), settle onto the exact traced floor Z beneath each drop,
    /// and apply a collision-safe pairwise landing separation nudge ([`LOOT_LANDING_SEPARATION_UU`]
    /// `~18 uu`) among newly settled ground drops so two items never stack at identical `(x, y)`.
    pub fn step_with_collision(
        &mut self,
        dt: f32,
        collision: Option<&CollisionWorld>,
    ) -> Vec<LootTransformUpdate> {
        if !dt.is_finite() || dt <= 0.0 {
            return Vec::new();
        }
        let dt = dt.min(MAX_LOOT_STEP_DT_SEC);
        let mut newly_settled: Vec<usize> = Vec::new();
        for (idx, pickup) in self.pickups.iter_mut().enumerate() {
            let base_age = if pickup.age_sec.is_finite() && pickup.age_sec >= 0.0 {
                pickup.age_sec
            } else {
                0.0
            };
            pickup.age_sec = (base_age + dt).min(MAX_PICKUP_AGE_SEC);
            let settled_now = if pickup.ballistic.is_some() {
                step_ballistic_flight(pickup, dt, collision)
            } else if pickup.bounce_arc.is_some() {
                step_bounce_arc_with_collision(pickup, dt, collision)
            } else {
                false
            };
            if settled_now && !pickup.perched {
                newly_settled.push(idx);
            }
        }
        if !newly_settled.is_empty() {
            separate_newly_settled_pickups(&mut self.pickups, &newly_settled, collision);
        }
        if self.containers.is_empty() {
            return Vec::new();
        }
        let delta = dt / DEFAULT_CONTAINER_OPEN_SECONDS;
        let mut updates = Vec::new();
        for container in &mut self.containers {
            if let ContainerPhase::Opening(p) = container.phase {
                let next = (p + delta).min(1.0);
                container.progress = next;
                container.phase = if next >= 1.0 {
                    ContainerPhase::Open
                } else {
                    ContainerPhase::Opening(next)
                };
                if let Some(key) = container.placement_key {
                    let eased = smoothstep(next);
                    let affine = container.open_affine_at(eased);
                    updates.push(LootTransformUpdate {
                        key,
                        world_matrix: affine.to_engine().cols,
                    });
                }
            }
        }
        updates
    }

    fn find_aimed_pickup(&self, world: &CollisionWorld, eye: V3, fwd: V3) -> Option<(usize, f64)> {
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;
        for (idx, p) in self.pickups.iter().enumerate() {
            if p.non_interactive || !p.position.iter().all(|c| c.is_finite()) {
                continue;
            }
            let px = f64::from(p.position[0]);
            let py = f64::from(p.position[1]);
            let pz = f64::from(p.position[2]);
            let (lo, hi, center) = if p.perched {
                // Perched cabinet/locker pickups sit inside a shelf enclosure: keep vertical aim
                // bounds tight to the item silhouette so wall-occlusion rays clear upper shelves.
                (
                    [px - 18.0, py - 18.0, pz - 8.0],
                    [px + 18.0, py + 18.0, pz + 44.0],
                    [px, py, pz + 10.0],
                )
            } else {
                (
                    [px - 18.0, py - 18.0, pz - 4.0],
                    [px + 18.0, py + 18.0, pz + 72.0],
                    [px, py, pz + 16.0],
                )
            };
            let ignore_source = p
                .source_container
                .and_then(|ci| self.containers.get(ci))
                .and_then(|c| c.collision_source);

            if let Some(dist) = ray_aabb_distance(eye, fwd, lo, hi, LOOT_INTERACT_DISTANCE) {
                let inside_ok = if dist <= 1e-4 {
                    facing_toward(eye, fwd, center)
                } else {
                    true
                };
                if inside_ok {
                    let target_pt = if dist > 1e-4 {
                        [eye[0] + fwd[0] * dist, eye[1] + fwd[1] * dist, eye[2] + fwd[2] * dist]
                    } else {
                        center
                    };
                    if !is_occluded_by_wall(world, eye, target_pt, ignore_source)
                        && best_ray.is_none_or(|(best_d, _)| dist < best_d)
                    {
                        best_ray = Some((dist, idx));
                    }
                    continue;
                }
            }

            let dx = center[0] - eye[0];
            let dy = center[1] - eye[1];
            let dz = center[2] - eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= LOOT_INTERACT_DISTANCE * LOOT_INTERACT_DISTANCE && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                if cos_angle >= AIM_CONE_COS_MIN
                    && !is_occluded_by_wall(world, eye, center, ignore_source)
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }
        best_ray.or(best_cone).map(|(d, idx)| (idx, d))
    }

    fn find_aimed_container(&self, world: &CollisionWorld, eye: V3, fwd: V3) -> Option<(usize, f64)> {
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;
        for (idx, c) in self.containers.iter().enumerate() {
            if !c.is_closed()
                || !c.world_min.iter().all(|v| v.is_finite())
                || !c.world_max.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let min_b = [
                f64::from(c.world_min[0].min(c.world_max[0])),
                f64::from(c.world_min[1].min(c.world_max[1])),
                f64::from(c.world_min[2].min(c.world_max[2])),
            ];
            let max_b = [
                f64::from(c.world_min[0].max(c.world_max[0])),
                f64::from(c.world_min[1].max(c.world_max[1])),
                f64::from(c.world_min[2].max(c.world_max[2])),
            ];
            let lo = [
                min_b[0] - CONTAINER_AIM_PAD,
                min_b[1] - CONTAINER_AIM_PAD,
                min_b[2] - CONTAINER_AIM_PAD,
            ];
            let hi = [
                max_b[0] + CONTAINER_AIM_PAD,
                max_b[1] + CONTAINER_AIM_PAD,
                max_b[2] + CONTAINER_AIM_PAD,
            ];
            let center = [
                0.5 * (min_b[0] + max_b[0]),
                0.5 * (min_b[1] + max_b[1]),
                0.5 * (min_b[2] + max_b[2]),
            ];

            if let Some(dist) = ray_aabb_distance(eye, fwd, lo, hi, LOOT_INTERACT_DISTANCE) {
                let inside_ok = if dist <= 1e-4 {
                    facing_toward(eye, fwd, center)
                } else {
                    true
                };
                if inside_ok {
                    let target_pt = if dist > 1e-4 {
                        [eye[0] + fwd[0] * dist, eye[1] + fwd[1] * dist, eye[2] + fwd[2] * dist]
                    } else {
                        center
                    };
                    if !is_occluded_by_wall(world, eye, target_pt, c.collision_source)
                        && best_ray.is_none_or(|(best_d, _)| dist < best_d)
                    {
                        best_ray = Some((dist, idx));
                    }
                    continue;
                }
            }

            let closest = [
                eye[0].clamp(min_b[0], max_b[0]),
                eye[1].clamp(min_b[1], max_b[1]),
                eye[2].clamp(min_b[2], max_b[2]),
            ];
            let dx = closest[0] - eye[0];
            let dy = closest[1] - eye[1];
            let dz = closest[2] - eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= LOOT_INTERACT_DISTANCE * LOOT_INTERACT_DISTANCE && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                if cos_angle >= AIM_CONE_COS_MIN
                    && !is_occluded_by_wall(world, eye, closest, c.collision_source)
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }
        best_ray.or(best_cone).map(|(d, idx)| (idx, d))
    }
}

/// Heuristic check: is `placement` a placed `WillowGame.WillowInteractiveObject` loot container?
/// Explicitly excludes vending machines, doors, switches, fast-travel stations, banks, Claptrap's stash,
/// Quick Change stations, vault symbols, pianos, and bulletin boards (**UNVERIFIED** host heuristic).
pub fn is_loot_container_placement(placement: &Placement) -> bool {
    if placement.owner_class != "WillowGame.WillowInteractiveObject" || placement.is_hidden() {
        return false;
    }
    let mesh_lower = placement.mesh.to_ascii_lowercase();
    let path_lower = placement.path.to_ascii_lowercase();
    let combined = format!("{mesh_lower} {path_lower}");

    const EXCLUDE: [&str; 22] = [
        "vending",
        "marcus",
        "zed",
        "earl",
        "blackmarket",
        "shop",
        "door",
        "gate",
        "shutter",
        "hatch",
        "transition",
        "switch",
        "button",
        "lever",
        "fasttravel",
        "travel",
        "bank",
        "clapstash",
        "claptrap",
        "customization",
        "bulletin",
        "piano",
    ];
    if EXCLUDE.iter().any(|kw| combined.contains(kw)) || mesh_lower.contains("baseplane") {
        return false;
    }

    const INCLUDE: [&str; 22] = [
        "chest",
        "locker",
        "safe",
        "strongbox",
        "cashbox",
        "cardboard",
        "trash",
        "laundry",
        "dumpster",
        "ammocrate",
        "ammo_crate",
        "dahl_ammo",
        "hyperionammo",
        "hyperionminibox",
        "hyperionsmallbox",
        "lootbox",
        "bullymongpile",
        "bonerfart",
        "skagpile",
        "icepile",
        "toilet",
        "mailbox",
    ];
    INCLUDE.iter().any(|kw| mesh_lower.contains(kw) || path_lower.contains(kw))
}

/// Returns `true` when `class_path` names a UE3/BL2 opportunity point actor class
/// (`WillowGame.WillowPopulationOpportunityPoint` or `GearboxFramework.PopulationOpportunityPoint`,
/// matching both Sanctuary and early-campaign maps `Glacial_P` / `SouthernShelf_P` / `Ice_P`).
pub(crate) fn is_opportunity_point_class(class_path: &str) -> bool {
    let leaf = class_path.rsplit('.').next().unwrap_or(class_path);
    leaf.eq_ignore_ascii_case("WillowPopulationOpportunityPoint")
        || leaf.eq_ignore_ascii_case("PopulationOpportunityPoint")
}

/// Classifies a `WillowInteractiveObject` mesh name or `GD_Population_Treasure.*` path into a [`ContainerKind`].
pub fn classify_treasure_population(name: &str) -> ContainerKind {
    let lower = name.to_ascii_lowercase();
    if lower.contains("bullymong")
        || lower.contains("bonerfart")
        || lower.contains("skagpile")
        || lower.contains("skag_pile")
        || lower.contains("scrappile")
        || lower.contains("scrap_pile")
        || lower.contains("icepile")
    {
        ContainerKind::BullymongPile
    } else if lower.contains("golden") {
        ContainerKind::GoldenChest
    } else if lower.contains("epicchest") || lower.contains("weaponchest") || lower.contains("chest") {
        ContainerKind::WeaponChest
    } else if lower.contains("ammo")
        || lower.contains("banditcooler")
        || lower.contains("bandit_cooler")
        || lower.contains("cooler")
    {
        ContainerKind::AmmoCrate
    } else if lower.contains("locker")
        || lower.contains("refrigerator")
        || lower.contains("minifridge")
        || lower.contains("fridge")
    {
        ContainerKind::Locker
    } else if lower.contains("strongbox")
        || lower.contains("cashbox")
        || lower.contains("cash_box")
        || lower.contains("pokertable")
        || lower.contains("cashonly")
        || lower.contains("cash_only")
        || lower.contains("safe")
    {
        ContainerKind::Safe
    } else if lower.contains("cardboard") || lower.contains("trash") || lower.contains("mailbox") {
        ContainerKind::CardboardBox
    } else if lower.contains("laundry")
        || lower.contains("washingmachine")
        || lower.contains("washing_machine")
    {
        ContainerKind::LaundryMachine
    } else if lower.contains("dumpster") || lower.contains("toilet") {
        ContainerKind::Dumpster
    } else {
        ContainerKind::LootBox
    }
}

fn build_placed_container(
    scene: &Scene,
    collision: Option<&LevelCollision>,
    key: ExportKey,
    placement: &Placement,
) -> Option<LootContainer> {
    if !is_loot_container_placement(placement) {
        return None;
    }
    let rest_affine = world_affine(&placement.pose)?;
    let (local_min, local_max) = mesh_local_bounds(scene, &placement.mesh)?;
    if !local_min.iter().all(|c| c.is_finite()) || !local_max.iter().all(|c| c.is_finite()) {
        return None;
    }
    let (world_min, world_max) = transform_aabb(local_min, local_max, &rest_affine);
    if !world_min.iter().all(|c| c.is_finite()) || !world_max.iter().all(|c| c.is_finite()) {
        return None;
    }
    let max_ext = f64::from(world_max[0] - world_min[0])
        .max(f64::from(world_max[1] - world_min[1]))
        .max(f64::from(world_max[2] - world_min[2]));
    if !max_ext.is_finite() || !(MIN_CONTAINER_EXTENT..=MAX_CONTAINER_EXTENT).contains(&max_ext) {
        return None;
    }
    let kind = classify_treasure_population(&placement.mesh);
    let fwd_d = rest_affine.direction([1.0, 0.0, 0.0]);
    let forward = normalize_xy_or_default([fwd_d[0], fwd_d[1]], [1.0, 0.0, 0.0]);
    let level_name = scene
        .levels
        .get(key.level as usize)
        .map(|l| l.name.as_str())
        .unwrap_or("Level");
    let id = format!("{level_name}:{}", placement.path);
    Some(LootContainer {
        id,
        path: placement.path.clone(),
        mesh: placement.mesh.clone(),
        display_name: kind.display_name().to_string(),
        kind,
        placement_key: Some(key),
        collision_source: collision.and_then(|c| c.placement_source(&key)),
        rest_affine,
        local_min,
        local_max,
        world_min,
        world_max,
        forward,
        phase: ContainerPhase::Closed,
        progress: 0.0,
    })
}

/// Extracts every `GD_Population_Treasure.*` opportunity-point container
/// (`WillowGame.WillowPopulationOpportunityPoint` and `GearboxFramework.PopulationOpportunityPoint`)
/// across `map_view.levels` into plain `Send` [`LootContainer`] values so callers can drop
/// `map_view` immediately after extraction.
///
/// Skips `Default__*` templates, explicit `bHidden = True` actors, non-finite transforms/bounds,
/// and duplicate `(level, point)` entries cleanly.
pub fn extract_treasure_points(map_view: &MapView) -> Vec<LootContainer> {
    let mut containers = Vec::new();
    let mut seen_ids: DetSet<String> = DetSet::new();
    for lvl in &map_view.levels {
        for (path, class) in &lvl.exports {
            if path.matches('.').count() != 2 || !path.starts_with("TheWorld.PersistentLevel.") {
                continue;
            }
            if path.split('.').any(|seg| seg.starts_with("Default__")) {
                continue;
            }
            if !is_opportunity_point_class(class) {
                continue;
            }
            let Ok(Some(pv)) = lvl.props(path) else {
                continue;
            };
            if pv.at("bHidden").truthy() {
                continue;
            }
            let Some(pop) = pv.at("PopulationDef").as_str() else {
                continue;
            };
            let is_treasure = pop
                .as_bytes()
                .get(..TREASURE_POPULATION_PREFIX.len())
                .is_some_and(|head| {
                    head.eq_ignore_ascii_case(TREASURE_POPULATION_PREFIX.as_bytes())
                });
            if !is_treasure {
                continue;
            }
            let Some(loc) = read_pv_location(&pv) else {
                continue;
            };
            let rot = read_pv_rotation(&pv);
            let kind = classify_treasure_population(pop);
            let (local_min, local_max) = kind.approx_local_bounds();
            let Some(rest_affine) = FramePlacement::new(loc, rot, 1.0, [1.0; 3]).affine() else {
                continue;
            };
            let (world_min, world_max) = transform_aabb(local_min, local_max, &rest_affine);
            if !world_min.iter().all(|c| c.is_finite()) || !world_max.iter().all(|c| c.is_finite()) {
                continue;
            }
            let [fwd_d, _, _] = rotator_axes(rot);
            let forward = normalize_xy_or_default([fwd_d[0], fwd_d[1]], [1.0, 0.0, 0.0]);
            let short_name = path.rsplit('.').next().unwrap_or(path);
            let id = format!("{}:{short_name}", lvl.name);
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            containers.push(LootContainer {
                id,
                path: path.clone(),
                mesh: pop.to_string(),
                display_name: kind.display_name().to_string(),
                kind,
                placement_key: None,
                collision_source: None,
                rest_affine,
                local_min,
                local_max,
                world_min,
                world_max,
                forward,
                phase: ContainerPhase::Closed,
                progress: 0.0,
            });
        }
    }
    containers
}

/// Prefix for cooked Borderlands 2 vending-machine `PopulationDef` paths (`ow_mission::vendors::POPULATION`).
const SHOPPING_POPULATION_PREFIX: &str = "GD_Population_Shopping.";

/// Versioned binary disk cache framing for [`build_scoped_interactive_map_census`] (lane W6-4,
/// bumped to v2 when `GearboxFramework.PopulationOpportunityPoint` extraction landed across
/// `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`; **UNVERIFIED** host cache format).
const LOOT_DISK_CACHE_MAGIC: &[u8; 8] = b"OWLOOT01";
const LOOT_DISK_CACHE_VERSION: u32 = 2;
const LOOT_DISK_CACHE_HEADER_LEN: usize = 8 + 4 + 8;
const LOOT_DISK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;
const LOOT_DISK_CACHE_MAX_SOURCES: usize = 512;
const LOOT_DISK_CACHE_MAX_FILES: usize = 512;
const LOOT_DISK_CACHE_MAX_CLASSES: usize = 65_536;
const LOOT_DISK_CACHE_MAX_ENTRIES: usize = 524_288;
const LOOT_DISK_CACHE_MAX_HOLDERS: usize = 256;
const LOOT_DISK_CACHE_MAX_STR_BYTES: usize = 16 * 1024;

static LOOT_DISK_CACHE_SEQ: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
static LOOT_DISK_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

fn loot_fnv1a_64(bytes: &[u8]) -> u64 {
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

fn loot_system_time_to_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => i128::try_from(dur.as_nanos()).unwrap_or(i128::MAX),
        Err(err) => {
            let neg = i128::try_from(err.duration().as_nanos()).unwrap_or(i128::MAX);
            -neg
        }
    }
}

fn loot_parse_disable_disk_cache_flag(val: Option<&std::ffi::OsStr>) -> bool {
    val.and_then(|s| s.to_str())
        .map(str::trim)
        .is_some_and(|s| matches!(s, "1" | "true" | "TRUE" | "yes" | "YES"))
}

fn loot_disk_cache_disabled_by_env() -> bool {
    loot_parse_disable_disk_cache_flag(std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE").as_deref())
}

fn loot_find_repo_root_from(start: &Path) -> Option<PathBuf> {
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

fn loot_resolve_default_disk_cache_dir_from(
    disable_env: Option<&std::ffi::OsStr>,
    cache_dir_env: Option<&std::ffi::OsStr>,
    cwd: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    if loot_parse_disable_disk_cache_flag(disable_env) {
        return None;
    }
    if let Some(dir) = cache_dir_env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let repo_root = cwd
        .and_then(loot_find_repo_root_from)
        .or_else(|| exe_dir.and_then(loot_find_repo_root_from))?;
    Some(repo_root.join("local").join("cache").join("meta_v1"))
}

fn loot_default_disk_cache_dir() -> Option<PathBuf> {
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
        loot_resolve_default_disk_cache_dir_from(
            disable.as_deref(),
            explicit_env.as_deref(),
            cwd.as_deref(),
            exe_dir.as_deref(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct LootDiskSourceEntry {
    path: String,
    file_len: u64,
    modified_nanos: i128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LootCensusDiskManifest {
    cache_key_hash: u64,
    level_order_hash: u64,
    sources: Vec<LootDiskSourceEntry>,
}

fn loot_normalize_path_string(path: &Path) -> String {
    let norm = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    norm.to_string_lossy().into_owned()
}

fn loot_stat_source(path: &Path) -> LootDiskSourceEntry {
    let norm_str = loot_normalize_path_string(path);
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => LootDiskSourceEntry {
            path: norm_str,
            file_len: meta.len(),
            modified_nanos: meta
                .modified()
                .ok()
                .map(loot_system_time_to_nanos)
                .unwrap_or(0),
        },
        _ => LootDiskSourceEntry {
            path: norm_str,
            file_len: u64::MAX,
            modified_nanos: 0,
        },
    }
}

fn build_loot_census_disk_manifest(
    cooked: &Path,
    level_files: &[PathBuf],
    startup_file: Option<&Path>,
    willow_game_file: Option<&Path>,
) -> LootCensusDiskManifest {
    let cooked_norm = loot_normalize_path_string(cooked);
    let mut key_buf = Vec::with_capacity(cooked_norm.len() + 64);
    key_buf.extend_from_slice(cooked_norm.as_bytes());
    key_buf.push(0);

    let mut order_buf = Vec::new();
    let mut sources = Vec::with_capacity(level_files.len() + 2);
    for p in level_files {
        let entry = loot_stat_source(p);
        key_buf.extend_from_slice(entry.path.as_bytes());
        key_buf.push(0);
        order_buf.extend_from_slice(entry.path.as_bytes());
        order_buf.push(0);
        sources.push(entry);
    }
    if let Some(p) = startup_file {
        sources.push(loot_stat_source(p));
    }
    if let Some(p) = willow_game_file {
        sources.push(loot_stat_source(p));
    }
    sources.sort();
    sources.dedup();

    LootCensusDiskManifest {
        cache_key_hash: loot_fnv1a_64(&key_buf),
        level_order_hash: loot_fnv1a_64(&order_buf),
        sources,
    }
}

struct LootBinWriter {
    buf: Vec<u8>,
}

impl LootBinWriter {
    fn new() -> Self {
        Self { buf: Vec::new() }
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

    fn write_str(&mut self, s: &str) -> Option<()> {
        if s.len() > LOOT_DISK_CACHE_MAX_STR_BYTES {
            return None;
        }
        self.write_u32(u32::try_from(s.len()).ok()?);
        self.buf.extend_from_slice(s.as_bytes());
        Some(())
    }
}

struct LootBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> LootBinReader<'a> {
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

    fn read_str(&mut self) -> Option<String> {
        let len = usize::try_from(self.read_u32()?).ok()?;
        if len > LOOT_DISK_CACHE_MAX_STR_BYTES {
            return None;
        }
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_string)
    }
}

fn loot_disk_cache_path(cache_dir: &Path, manifest: &LootCensusDiskManifest) -> PathBuf {
    cache_dir.join(format!("loot_census_{:016x}.bin", manifest.cache_key_hash))
}

fn encode_loot_census_disk_cache(
    manifest: &LootCensusDiskManifest,
    census: &Census,
) -> Option<Vec<u8>> {
    if manifest.sources.len() > LOOT_DISK_CACHE_MAX_SOURCES
        || census.files.len() > LOOT_DISK_CACHE_MAX_FILES
        || census.entries.len() > LOOT_DISK_CACHE_MAX_ENTRIES
        || census.class_defaults.len() > LOOT_DISK_CACHE_MAX_ENTRIES
    {
        return None;
    }

    // Build compact string tables for file paths and class names so populated censuses stay small.
    let mut file_index: DetMap<PathBuf, u32> = DetMap::new();
    let mut file_table: Vec<(String, String)> = Vec::with_capacity(census.files.len());
    for f in &census.files {
        let idx = u32::try_from(file_table.len()).ok()?;
        file_index.insert(f.clone(), idx);
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        file_table.push((f.to_string_lossy().into_owned(), stem));
    }

    let mut class_index: DetMap<String, u32> = DetMap::new();
    let mut class_table: Vec<String> = Vec::new();
    let mut intern_class = |cls: &str| -> Option<u32> {
        if let Some(&idx) = class_index.get(cls) {
            return Some(idx);
        }
        if class_table.len() >= LOOT_DISK_CACHE_MAX_CLASSES {
            return None;
        }
        let idx = u32::try_from(class_table.len()).ok()?;
        class_index.insert(cls.to_string(), idx);
        class_table.push(cls.to_string());
        Some(idx)
    };

    for entry in census.entries.iter().chain(census.class_defaults.iter()) {
        if entry.holders.len() > LOOT_DISK_CACHE_MAX_HOLDERS {
            return None;
        }
        for holder in &entry.holders {
            if !file_index.contains_key(&holder.file) {
                return None;
            }
            intern_class(&holder.class)?;
        }
    }

    let mut body = LootBinWriter::new();
    body.write_u64(manifest.level_order_hash);
    body.write_u32(u32::try_from(manifest.sources.len()).ok()?);
    for src in &manifest.sources {
        body.write_str(&src.path)?;
        body.write_u64(src.file_len);
        body.write_i128(src.modified_nanos);
    }

    body.write_u32(u32::try_from(file_table.len()).ok()?);
    for (file_str, stem) in &file_table {
        body.write_str(file_str)?;
        body.write_str(stem)?;
    }

    body.write_u32(u32::try_from(class_table.len()).ok()?);
    for cls in &class_table {
        body.write_str(cls)?;
    }

    let write_entries = |body: &mut LootBinWriter, entries: &[CensusEntry]| -> Option<()> {
        body.write_u32(u32::try_from(entries.len()).ok()?);
        for entry in entries {
            body.write_str(&entry.path)?;
            body.write_u32(u32::try_from(entry.holders.len()).ok()?);
            for holder in &entry.holders {
                let f_idx = *file_index.get(&holder.file)?;
                let c_idx = *class_index.get(&holder.class)?;
                body.write_u32(f_idx);
                body.write_i32(holder.export);
                body.write_u32(c_idx);
            }
        }
        Some(())
    };
    write_entries(&mut body, &census.entries)?;
    write_entries(&mut body, &census.class_defaults)?;

    let total_len = LOOT_DISK_CACHE_HEADER_LEN.checked_add(body.buf.len())?;
    if total_len as u64 > LOOT_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let checksum = loot_fnv1a_64(&body.buf);
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(LOOT_DISK_CACHE_MAGIC);
    out.extend_from_slice(&LOOT_DISK_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&body.buf);
    Some(out)
}

fn decode_loot_census_disk_cache(
    raw: &[u8],
    expected: &LootCensusDiskManifest,
) -> Option<Census> {
    if raw.len() < LOOT_DISK_CACHE_HEADER_LEN || raw.len() as u64 > LOOT_DISK_CACHE_MAX_BYTES {
        return None;
    }
    if &raw[0..8] != LOOT_DISK_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    if version != LOOT_DISK_CACHE_VERSION {
        return None;
    }
    let stored_checksum = u64::from_le_bytes(raw[12..20].try_into().ok()?);
    let body = &raw[LOOT_DISK_CACHE_HEADER_LEN..];
    if loot_fnv1a_64(body) != stored_checksum {
        return None;
    }

    let mut r = LootBinReader::new(body);
    if r.read_u64()? != expected.level_order_hash {
        return None;
    }
    let source_count = usize::try_from(r.read_u32()?).ok()?;
    if source_count != expected.sources.len() || source_count > LOOT_DISK_CACHE_MAX_SOURCES {
        return None;
    }
    for exp_src in &expected.sources {
        let path = r.read_str()?;
        let file_len = r.read_u64()?;
        let modified_nanos = r.read_i128()?;
        if path != exp_src.path
            || file_len != exp_src.file_len
            || modified_nanos != exp_src.modified_nanos
        {
            return None;
        }
    }

    let file_count = usize::try_from(r.read_u32()?).ok()?;
    if file_count > LOOT_DISK_CACHE_MAX_FILES || r.remaining() < file_count.saturating_mul(8) {
        return None;
    }
    let mut files = Vec::with_capacity(file_count);
    let mut stems = Vec::with_capacity(file_count);
    for _ in 0..file_count {
        let file_str = r.read_str()?;
        let stem = r.read_str()?;
        files.push(PathBuf::from(file_str));
        stems.push(stem);
    }

    let class_count = usize::try_from(r.read_u32()?).ok()?;
    if class_count > LOOT_DISK_CACHE_MAX_CLASSES || r.remaining() < class_count.saturating_mul(4) {
        return None;
    }
    let mut classes = Vec::with_capacity(class_count);
    for _ in 0..class_count {
        classes.push(r.read_str()?);
    }

    let read_entries = |r: &mut LootBinReader<'_>| -> Option<Vec<CensusEntry>> {
        let count = usize::try_from(r.read_u32()?).ok()?;
        if count > LOOT_DISK_CACHE_MAX_ENTRIES || r.remaining() < count.saturating_mul(8) {
            return None;
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let path = r.read_str()?;
            let holder_count = usize::try_from(r.read_u32()?).ok()?;
            if holder_count > LOOT_DISK_CACHE_MAX_HOLDERS
                || r.remaining() < holder_count.saturating_mul(12)
            {
                return None;
            }
            let mut holders = Vec::with_capacity(holder_count);
            for _ in 0..holder_count {
                let f_idx = usize::try_from(r.read_u32()?).ok()?;
                let export = r.read_i32()?;
                let c_idx = usize::try_from(r.read_u32()?).ok()?;
                let file = files.get(f_idx)?.clone();
                let stem = stems.get(f_idx)?.clone();
                let class = classes.get(c_idx)?.clone();
                holders.push(Owner::new(stem, file, export, class, None));
            }
            out.push(CensusEntry::new(path, holders));
        }
        Some(out)
    };

    let entries = read_entries(&mut r)?;
    let class_defaults = read_entries(&mut r)?;
    if r.remaining() != 0 {
        return None;
    }
    let mut census = Census::default();
    census.files = files;
    census.entries = entries;
    census.class_defaults = class_defaults;
    Some(census)
}

fn loot_write_atomic_cache_file(path: &Path, bytes: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("loot_census.bin");
    let seq = LOOT_DISK_CACHE_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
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

fn load_loot_census_disk_cache(
    cache_dir: &Path,
    manifest: &LootCensusDiskManifest,
) -> Option<Census> {
    let path = loot_disk_cache_path(cache_dir, manifest);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > LOOT_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    let census = decode_loot_census_disk_cache(&raw, manifest)?;
    #[cfg(test)]
    LOOT_DISK_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Some(census)
}

fn save_loot_census_disk_cache(
    cache_dir: &Path,
    manifest: &LootCensusDiskManifest,
    census: &Census,
) {
    if let Some(bytes) = encode_loot_census_disk_cache(manifest, census) {
        let path = loot_disk_cache_path(cache_dir, manifest);
        loot_write_atomic_cache_file(&path, &bytes);
    }
}

/// Checks whether `pkg` actually exports at least one placed `TheWorld.PersistentLevel.*`
/// `WillowPopulationOpportunityPoint` targeting `GD_Population_Treasure.*` or
/// `GD_Population_Shopping.*` (lane W6-4, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// 1. O(|names|) name-table prefilter requires `WillowPopulationOpportunityPoint` AND at least one
///    shopping/treasure population name (immediately rejects maps like `Glacial_P` that mention
///    `GD_Population_Treasure` in their name table but export zero opportunity points).
/// 2. Zero-allocation export class/outer scan confirms an actual placed opportunity point under
///    `TheWorld.PersistentLevel` and inspects its `PopulationDef` property; unreadable property
///    streams conservatively return `true` so nothing is silently skipped.
fn package_has_interactive_opportunity_points(pkg: &Package) -> bool {
    let mut has_point_class = false;
    let mut has_pop_token = false;
    for name in &pkg.names {
        if !has_point_class
            && (name.eq_ignore_ascii_case("WillowPopulationOpportunityPoint")
                || name.eq_ignore_ascii_case("PopulationOpportunityPoint"))
        {
            has_point_class = true;
        }
        if !has_pop_token
            && (name.eq_ignore_ascii_case("GD_Population_Shopping")
                || name.eq_ignore_ascii_case("GD_Population_Treasure")
                || name.eq_ignore_ascii_case("PopulationFactoryVendingMachine")
                || name.eq_ignore_ascii_case("PopulationFactoryBlackMarket"))
        {
            has_pop_token = true;
        }
        if has_point_class && has_pop_token {
            break;
        }
    }
    if !has_point_class || !has_pop_token {
        return false;
    }

    let prefixes: [usize; 3] = [
        PropertyPrefix::Ordinary.bytes(),
        PropertyPrefix::Component.bytes(),
        PropertyPrefix::PlacedActor.bytes(),
    ];

    for (zero_idx, obj) in pkg.exports.iter().enumerate() {
        if obj.class == 0 || (obj.object_flags & ow_package::tables::RF_TEMPLATE_MASK) != 0 {
            continue;
        }
        let Ok(cls_obj) = pkg.object(obj.class) else {
            continue;
        };
        if !cls_obj.name.eq_ignore_ascii_case("WillowPopulationOpportunityPoint")
            && !cls_obj.name.eq_ignore_ascii_case("PopulationOpportunityPoint")
        {
            continue;
        }
        let Ok(outer1) = pkg.object(obj.outer) else {
            continue;
        };
        if !outer1.name.eq_ignore_ascii_case("PersistentLevel") {
            continue;
        }
        let Ok(outer2) = pkg.object(outer1.outer) else {
            continue;
        };
        if !outer2.name.eq_ignore_ascii_case("TheWorld") || outer2.outer != 0 {
            continue;
        }
        let Ok(exp_i32) = i32::try_from(zero_idx + 1) else {
            break;
        };

        let mut decoded_any = false;
        for prefix in prefixes {
            let Ok(walked) = props::read_tagged(pkg, exp_i32, prefix, &NoArrayTypes) else {
                continue;
            };
            let exact_end = props::property_range(pkg, exp_i32, prefix).ok().is_some_and(
                |(from, to)| {
                    let size = to.saturating_sub(from).saturating_add(prefix);
                    walked.end == size
                },
            );
            if exact_end {
                decoded_any = true;
            }
            let is_hidden = walked.entries.iter().any(|prop| {
                prop.name.eq_ignore_ascii_case("bHidden")
                    && matches!(prop.value, PropValue::Bool(true))
            });
            if is_hidden {
                if exact_end {
                    break;
                }
                continue;
            }
            for prop in &walked.entries {
                if prop.name.eq_ignore_ascii_case("PopulationDef")
                    && let PropValue::Object(pop_ref) = prop.value
                    && pop_ref != 0
                    && let Ok(pop_path) = pkg.path_of(pop_ref)
                {
                    if pop_path
                        .as_bytes()
                        .get(..TREASURE_POPULATION_PREFIX.len())
                        .is_some_and(|head| {
                            head.eq_ignore_ascii_case(TREASURE_POPULATION_PREFIX.as_bytes())
                        })
                        || pop_path
                            .as_bytes()
                            .get(..SHOPPING_POPULATION_PREFIX.len())
                            .is_some_and(|head| {
                                head.eq_ignore_ascii_case(SHOPPING_POPULATION_PREFIX.as_bytes())
                            })
                    {
                        return true;
                    }
                }
            }
            if exact_end {
                break;
            }
        }
        if !decoded_any {
            // Conservatively keep the level if a placed opportunity point did not decode cleanly.
            return true;
        }
    }
    false
}

fn export_is_default_chain(pkg: &Package, export_1based: i32) -> bool {
    let mut cur = export_1based;
    for _ in 0..64 {
        if cur == 0 {
            return false;
        }
        let Ok(obj) = pkg.object(cur) else {
            return false;
        };
        if obj.name.starts_with("Default__") {
            return true;
        }
        cur = obj.outer;
    }
    false
}

fn memoized_export_path(
    pkg: &Package,
    export_1based: i32,
    memo: &mut [Option<String>],
    depth: u8,
) -> Option<String> {
    if depth > 64 {
        return None;
    }
    let idx = usize::try_from(export_1based - 1).ok()?;
    if let Some(existing) = memo.get(idx).and_then(|s| s.as_ref()) {
        return Some(existing.clone());
    }
    let obj = pkg.exports.get(idx)?;
    let full = if obj.outer == 0 {
        obj.name.clone()
    } else if obj.outer > 0 && (obj.outer as usize) <= memo.len() && obj.outer != export_1based {
        if let Some(parent) = memoized_export_path(pkg, obj.outer, memo, depth.saturating_add(1)) {
            let mut s = String::with_capacity(parent.len() + 1 + obj.name.len());
            s.push_str(&parent);
            s.push('.');
            s.push_str(&obj.name);
            s
        } else {
            pkg.path_of(export_1based).ok()?
        }
    } else {
        pkg.path_of(export_1based).ok()?
    };
    if let Some(slot) = memo.get_mut(idx) {
        *slot = Some(full.clone());
    }
    Some(full)
}

/// Extracts `(path, is_class_default, Owner)` rows from an already-loaded `Package` using a
/// per-package `class_ref -> String` cache and export-path memoization.
///
/// When `defaults_only` is true (used for `WillowGame.upk` in [`build_scoped_interactive_map_census`]),
/// skips all non-`Default__` script exports with zero heap allocations while retaining every class
/// default (`Default__GlobalsDefinition`, pool `DEFAULT_CHAIN` CDOs, etc.).
fn scan_loaded_package_exports(
    pkg: &Package,
    file: &Path,
    defaults_only: bool,
) -> Vec<(String, bool, Owner)> {
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut class_cache: DetMap<i32, String> = DetMap::new();
    let mut path_memo: Vec<Option<String>> = if defaults_only {
        Vec::new()
    } else {
        vec![None; pkg.exports.len()]
    };
    let initial_cap = if defaults_only { 64 } else { pkg.exports.len() };
    let mut rows = Vec::with_capacity(initial_cap);
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        let is_def = export_is_default_chain(pkg, export_i32);
        if defaults_only && !is_def {
            continue;
        }
        let path = if defaults_only {
            let Ok(p) = pkg.path_of(export_i32) else {
                continue;
            };
            p
        } else {
            let Some(p) = memoized_export_path(pkg, export_i32, &mut path_memo, 0) else {
                continue;
            };
            p
        };
        let class_ref = pkg.exports[idx - 1].class;
        let class = if class_ref == 0 {
            "Class".to_string()
        } else if let Some(cached) = class_cache.get(&class_ref) {
            cached.clone()
        } else {
            let resolved = pkg.path_of(class_ref).unwrap_or_default();
            class_cache.insert(class_ref, resolved.clone());
            resolved
        };
        let owner = Owner::new(stem.clone(), file.to_path_buf(), export_i32, class, None);
        rows.push((path, is_def, owner));
    }
    rows
}

fn merge_scanned_rows_into_census(scanned: Vec<(PathBuf, Vec<(String, bool, Owner)>)>) -> Census {
    let mut census = Census::default();
    let mut entry_idx: DetMap<String, usize> = DetMap::new();
    let mut default_idx: DetMap<String, usize> = DetMap::new();

    for (file, rows) in scanned {
        census.files.push(file);
        for (path, is_def, owner) in rows {
            if is_def {
                if let Some(&i) = default_idx.get(&path) {
                    census.class_defaults[i].holders.push(owner);
                } else {
                    let i = census.class_defaults.len();
                    default_idx.insert(path.clone(), i);
                    census.class_defaults.push(CensusEntry::new(path, vec![owner]));
                }
            } else if let Some(&i) = entry_idx.get(&path) {
                census.entries[i].holders.push(owner);
            } else {
                let i = census.entries.len();
                entry_idx.insert(path.clone(), i);
                census.entries.push(CensusEntry::new(path, vec![owner]));
            }
        }
    }
    census
}

fn resolve_level_files(cooked: &Path, level_names: &[&str]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::with_capacity(level_names.len());
    let mut seen: DetSet<PathBuf> = DetSet::new();
    for &name in level_names {
        let file_name = if name.ends_with(".upk") {
            name.to_string()
        } else {
            format!("{name}.upk")
        };
        if let Ok(path) = ow_core::install::resolve_or_join(cooked, &file_name)
            && path.is_file()
            && seen.insert(path.clone())
        {
            files.push(path);
        }
    }
    files
}

fn resolve_optional_core_upk(cooked: &Path, name: &str, seen: &DetSet<PathBuf>) -> Option<PathBuf> {
    let path = ow_core::install::resolve_or_join(cooked, name).ok()?;
    if path.is_file() && !seen.contains(&path) {
        Some(path)
    } else {
        None
    }
}

/// Returns `true` if any package in `level_names` under `cooked` contains at least one placed
/// `WillowPopulationOpportunityPoint` targeting `GD_Population_Treasure.*` or
/// `GD_Population_Shopping.*`, WITHOUT loading `Startup.upk` or `WillowGame.upk`.
pub fn map_has_interactive_loot_or_vendors(cooked: &Path, level_names: &[&str]) -> bool {
    let level_files = resolve_level_files(cooked, level_names);
    for file in &level_files {
        if let Ok(pkg) = Package::load(file)
            && package_has_interactive_opportunity_points(&pkg)
        {
            return true;
        }
    }
    false
}

/// Builds a fast, scoped [`Census`] over only the active map's level packages plus `Startup.upk` and `WillowGame.upk`
/// so [`MapView::open_for_mode`] opens in under a second instead of scanning all 600+ install packages.
///
/// Packages are decoded in bounded parallel chunks (at most 4 workers, dropping each `Package` buffer immediately)
/// and merged in strict deterministic `files` order.
pub fn build_scoped_map_census(cooked: &Path, level_names: &[&str]) -> Census {
    let mut files = resolve_level_files(cooked, level_names);
    let seen: DetSet<PathBuf> = files.iter().cloned().collect();
    if let Some(startup) = resolve_optional_core_upk(cooked, "Startup.upk", &seen) {
        files.push(startup);
    }
    let seen2: DetSet<PathBuf> = files.iter().cloned().collect();
    if let Some(wg) = resolve_optional_core_upk(cooked, "WillowGame.upk", &seen2) {
        files.push(wg);
    }
    if files.is_empty() {
        return Census::default();
    }

    let scan_one = |file: &Path| -> (PathBuf, Vec<(String, bool, Owner)>) {
        match Package::load(file) {
            Ok(pkg) => (file.to_path_buf(), scan_loaded_package_exports(&pkg, file, false)),
            Err(_) => (file.to_path_buf(), Vec::new()),
        }
    };

    let scanned: Vec<(PathBuf, Vec<(String, bool, Owner)>)> = if files.len() <= 2 {
        files.iter().map(|f| scan_one(f)).collect()
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4)
            .min(files.len());
        let chunk_size = files.len().div_ceil(workers);
        std::thread::scope(|s| {
            let handles: Vec<_> = files
                .chunks(chunk_size)
                .map(|chunk| s.spawn(move || chunk.iter().map(|f| scan_one(f)).collect::<Vec<_>>()))
                .collect();
            let mut merged = Vec::with_capacity(files.len());
            for handle in handles {
                if let Ok(chunk_rows) = handle.join() {
                    merged.extend(chunk_rows);
                }
            }
            merged
        })
    };
    merge_scanned_rows_into_census(scanned)
}

/// Like [`build_scoped_map_census`], but:
/// 1. Checks ONLY the active map's level packages FIRST for real placed
///    `WillowPopulationOpportunityPoint` exports targeting `GD_Population_Treasure.*` or
///    `GD_Population_Shopping.*`. When ZERO levels contain any (e.g. `Glacial_P`), short-circuits
///    immediately and returns an empty [`Census`] WITHOUT loading `Startup.upk`, `WillowGame.upk`,
///    or heavy `MapView` / `ItemPool` / `VendorPoolRollSession` tables!
/// 2. When interactive opportunity points ARE present (e.g. `Sanctuary_P`, `SouthernShelf_P`,
///    `Ice_P`), prunes non-interactive streaming sublevels (`level_names[1..]`), indexes
///    `WillowGame.upk` for `Default__*` class defaults only, and scans retained packages in bounded
///    parallel chunks.
/// 3. Outside `#[cfg(test)]` (and unless `OPENWILLOW_DISABLE_DISK_CACHE=1`), persists and reuses a
///    versioned binary disk cache under `OPENWILLOW_CACHE_DIR` or `<repo_root>/local/cache/meta_v1/`
///    validated against the sorted `(path, len, mtime)` source manifest and FNV-1a 64-bit checksum
///    (lane W6-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
pub fn build_scoped_interactive_map_census(cooked: &Path, level_names: &[&str]) -> Census {
    let disk_dir = loot_default_disk_cache_dir();
    build_scoped_interactive_map_census_with_cache_dir(cooked, level_names, disk_dir.as_deref())
}

/// Same as [`build_scoped_interactive_map_census`], using an explicit on-disk cache directory when
/// `cache_dir` is `Some` (bypassed when `OPENWILLOW_DISABLE_DISK_CACHE=1`).
pub fn build_scoped_interactive_map_census_with_cache_dir(
    cooked: &Path,
    level_names: &[&str],
    cache_dir: Option<&Path>,
) -> Census {
    let level_files = resolve_level_files(cooked, level_names);
    if level_files.is_empty() {
        return Census::default();
    }
    let seen_levels: DetSet<PathBuf> = level_files.iter().cloned().collect();
    let startup_file = resolve_optional_core_upk(cooked, "Startup.upk", &seen_levels);
    let mut seen_plus_startup = seen_levels;
    if let Some(ref s) = startup_file {
        seen_plus_startup.insert(s.clone());
    }
    let willow_game_file = resolve_optional_core_upk(cooked, "WillowGame.upk", &seen_plus_startup);

    let effective_disk_dir = if loot_disk_cache_disabled_by_env() {
        None
    } else {
        cache_dir
    };
    let manifest = effective_disk_dir.map(|_| {
        build_loot_census_disk_manifest(
            cooked,
            &level_files,
            startup_file.as_deref(),
            willow_game_file.as_deref(),
        )
    });
    if let (Some(dir), Some(m)) = (effective_disk_dir, manifest.as_ref())
        && let Some(cached) = load_loot_census_disk_cache(dir, m)
    {
        return cached;
    }

    // Phase 1: Inspect ONLY the map's level packages in bounded parallel chunks before touching
    // `Startup.upk` or `WillowGame.upk`.
    let probe_level = |file: &Path| -> (PathBuf, Option<Arc<Package>>, bool) {
        match Package::load(file) {
            Ok(pkg) => {
                let interactive = package_has_interactive_opportunity_points(&pkg);
                (file.to_path_buf(), Some(pkg), interactive)
            }
            Err(_) => (file.to_path_buf(), None, false),
        }
    };
    let probed_levels: Vec<(PathBuf, Option<Arc<Package>>, bool)> = if level_files.len() <= 2 {
        level_files.iter().map(|f| probe_level(f)).collect()
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4)
            .min(level_files.len());
        let chunk_size = level_files.len().div_ceil(workers);
        std::thread::scope(|s| {
            let handles: Vec<_> = level_files
                .chunks(chunk_size)
                .map(|chunk| s.spawn(move || chunk.iter().map(|f| probe_level(f)).collect::<Vec<_>>()))
                .collect();
            let mut merged = Vec::with_capacity(level_files.len());
            for handle in handles {
                if let Ok(chunk_rows) = handle.join() {
                    merged.extend(chunk_rows);
                }
            }
            merged
        })
    };

    // Fast path: if NO level in this map has any placed interactive treasure/vendor opportunity
    // points (e.g. `Glacial_P`), skip `Startup.upk` and `WillowGame.upk` completely and return an
    // empty Census immediately!
    if !probed_levels.iter().any(|(_, _, interactive)| *interactive) {
        let empty = Census::default();
        if let (Some(dir), Some(m)) = (effective_disk_dir, manifest.as_ref()) {
            save_loot_census_disk_cache(dir, m, &empty);
        }
        return empty;
    }

    // Phase 2 (populated maps): retain persistent level (idx 0) + interactive streaming sublevels
    // + `Startup.upk` (full) + `WillowGame.upk` (`Default__*` class defaults only).
    enum ScanJob {
        Loaded(PathBuf, Arc<Package>),
        PathOnDisk(PathBuf, bool),
    }

    let mut jobs: Vec<ScanJob> = Vec::with_capacity(probed_levels.len() + 2);
    for (idx, (path, pkg_opt, interactive)) in probed_levels.into_iter().enumerate() {
        if idx == 0 || interactive {
            if let Some(pkg) = pkg_opt {
                jobs.push(ScanJob::Loaded(path, pkg));
            } else {
                jobs.push(ScanJob::PathOnDisk(path, false));
            }
        }
    }
    if let Some(startup) = startup_file {
        jobs.push(ScanJob::PathOnDisk(startup, false));
    }
    if let Some(wg) = willow_game_file {
        jobs.push(ScanJob::PathOnDisk(wg, true));
    }

    let run_job = |job: &ScanJob| -> (PathBuf, Vec<(String, bool, Owner)>) {
        match job {
            ScanJob::Loaded(path, pkg) => {
                (path.clone(), scan_loaded_package_exports(pkg, path, false))
            }
            ScanJob::PathOnDisk(path, defaults_only) => match Package::load(path) {
                Ok(pkg) => (path.clone(), scan_loaded_package_exports(&pkg, path, *defaults_only)),
                Err(_) => (path.clone(), Vec::new()),
            },
        }
    };

    let scanned: Vec<(PathBuf, Vec<(String, bool, Owner)>)> = if jobs.len() <= 2 {
        jobs.iter().map(run_job).collect()
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4)
            .min(jobs.len());
        let chunk_size = jobs.len().div_ceil(workers);
        std::thread::scope(|s| {
            let handles: Vec<_> = jobs
                .chunks(chunk_size)
                .map(|chunk| s.spawn(move || chunk.iter().map(run_job).collect::<Vec<_>>()))
                .collect();
            let mut merged = Vec::with_capacity(jobs.len());
            for handle in handles {
                if let Ok(chunk_rows) = handle.join() {
                    merged.extend(chunk_rows);
                }
            }
            merged
        })
    };

    let census = merge_scanned_rows_into_census(scanned);
    if let (Some(dir), Some(m)) = (effective_disk_dir, manifest.as_ref()) {
        save_loot_census_disk_cache(dir, m, &census);
    }
    census
}

/// Deterministic BL2 container loot roll aligned with cooked `Startup.upk` / `Glacial_P.upk`
/// `InteractiveObjectLootListDefinition` configuration weights (`StorageLockerLoot`,
/// `StrongBox`/`Cashbox`, `Cardboard_Box`, `AmmoCrateLoot`, `Dumpster`, weapon chests) using
/// package ammo pickup amounts (`VENDORS.md` §7) and real rolled weapons from `weapon_pool`
/// (**UNVERIFIED** runtime parity).
fn roll_container_drops(
    kind: ContainerKind,
    allow_early_gear: bool,
    rng: &mut u64,
    weapon_pool: &mut Vec<LoadoutSlot>,
) -> Vec<(LootPickupKind, Option<StaticPickupFlavor>)> {
    let mut next_u64 = || -> u64 {
        *rng = mix_u64(*rng);
        *rng
    };
    let ammo_pick = |r: u64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let kind = match r % 4 {
            0 => LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
            1 => LootPickupKind::Ammo { family: WeaponFamily::Smg, amount: 24 },
            2 => LootPickupKind::Ammo { family: WeaponFamily::AssaultRifle, amount: 18 },
            _ => LootPickupKind::Ammo { family: WeaponFamily::Shotgun, amount: 8 },
        };
        (kind, None)
    };
    let cash_pick = |r: u64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let amount = 5 + (r % 41) as u32; // $5..=$45
        (LootPickupKind::Cash { amount }, Some(StaticPickupFlavor::CashStack))
    };
    let health_pick = || (LootPickupKind::Health { amount: 25.0 }, Some(StaticPickupFlavor::HealthVial));
    let eridium_pick = |bars: u32| {
        let flavor = if bars >= 4 {
            StaticPickupFlavor::EridiumContainer
        } else {
            StaticPickupFlavor::EridiumBar
        };
        (LootPickupKind::Eridium { amount: bars.max(1) }, Some(flavor))
    };
    let locker_grenade_mod = |seed: u64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let item = GearItem::new(
            (seed & 0x0FFF_FFFF) | 0x5000_0000,
            GearSlotKind::GrenadeMod,
            "Lobbed Frag Grenade",
            "Tediore",
            "Uncommon",
            4,
            75,
            Vec::new(),
            None,
        );
        (LootPickupKind::Gear { item: Box::new(item) }, None)
    };

    let mut out = Vec::new();
    match kind {
        ContainerKind::GoldenChest => {
            if let Some(slot) = take_best_weapon(weapon_pool) {
                out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
            }
            if let Some(slot) = take_best_weapon(weapon_pool) {
                out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
            }
            if out.is_empty() {
                out.push(cash_pick(next_u64()));
            }
            out.push((LootPickupKind::Cash { amount: 45 }, Some(StaticPickupFlavor::CashStack)));
        }
        ContainerKind::WeaponChest => {
            if let Some(slot) = take_next_weapon(weapon_pool) {
                out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
            } else {
                out.push(cash_pick(next_u64()));
            }
            out.push(ammo_pick(next_u64()));
            if (next_u64() % 2) == 0 {
                out.push(ammo_pick(next_u64()));
            }
        }
        ContainerKind::AmmoCrate => {
            // Cooked `AmmoCrateLoot` (`DahlAmmo`): up to 6 ammo boxes at `Ammo1..Ammo6`.
            let count = 4 + (next_u64() % 3) as usize;
            for _ in 0..count {
                out.push(ammo_pick(next_u64()));
            }
        }
        ContainerKind::Safe => {
            // Cooked `StrongBox` / `Cashbox`: 1 item at `Ammo1` (Cash, rare Eridium).
            let r = next_u64() % 100;
            if r < 6 {
                let bars = if r < 1 { 4 } else { 1 };
                out.push(eridium_pick(bars));
            } else {
                out.push(cash_pick(next_u64()));
            }
        }
        ContainerKind::Locker => {
            // Cooked `StorageLockerLoot` — rolls 1 weighted configuration:
            //   VeryCommon (~62%): 1 Cash/Ammo/Health/rare Eridium at `Ammo1`
            //   Uncommon*1.5 (~14%): 1 Pistol/SMG at `Gun1`
            //   Uncommon*1.2 (~11%): 1 Shield at `Shield`
            //   Uncommon*0.8 (~7%):  1 Grenade Mod at `Grenade`
            //   Uncommoner/Rare (~4%): 1 Eridium Stick/Bar at `Ammo1`
            //   Rare (~2%): 1 Pistol/SMG at `Gun1` + 1 Grenade Mod at `Grenade`
            let roll = next_u64() % 100;
            if roll < 62 {
                let sub = next_u64() % 100;
                if sub < 42 {
                    out.push(cash_pick(next_u64()));
                } else if sub < 82 {
                    out.push(ammo_pick(next_u64()));
                } else if sub < 95 {
                    out.push(health_pick());
                } else {
                    out.push(eridium_pick(if sub >= 99 { 4 } else { 1 }));
                }
            } else if roll < 76 {
                if let Some(slot) = take_next_weapon(weapon_pool) {
                    out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
                } else {
                    out.push(cash_pick(next_u64()));
                }
            } else if roll < 87 {
                if allow_early_gear {
                    let shield = make_scaled_standin_shield(
                        next_u64(), "Patrol Shield", "Anshin", "Uncommon", 4, 58.0, None,
                    );
                    out.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
                } else {
                    match next_u64() % 4 {
                        0 => out.push(ammo_pick(next_u64())),
                        1 => out.push(cash_pick(next_u64())),
                        2 => out.push(health_pick()),
                        _ => {
                            let starter = take_next_weapon(weapon_pool).unwrap_or_else(|| {
                                make_scaled_standin_weapon(
                                    "Basic Repeater", "Dahl", WeaponFamily::Pistol, "Common",
                                    1, 15.0, 0.22, 1.0, 12, 1.6, None,
                                )
                            });
                            out.push((LootPickupKind::Weapon { slot: Box::new(starter) }, None));
                        }
                    }
                }
            } else if roll < 94 {
                if allow_early_gear {
                    out.push(locker_grenade_mod(next_u64()));
                } else if (next_u64() & 1) == 0 {
                    out.push(cash_pick(next_u64()));
                } else {
                    out.push(health_pick());
                }
            } else if roll < 98 {
                out.push(eridium_pick(if roll == 97 { 4 } else { 1 }));
            } else {
                if let Some(slot) = take_next_weapon(weapon_pool) {
                    out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
                } else {
                    out.push(cash_pick(next_u64()));
                }
                if allow_early_gear {
                    out.push(locker_grenade_mod(next_u64()));
                } else {
                    out.push(ammo_pick(next_u64()));
                }
            }
        }
        ContainerKind::CardboardBox => {
            // Cooked `Cardboard_Box`: 1 item at `Ammo1` (Ammo/Health/rare Eridium) or Uncommon Pistol at `Gun`.
            let roll = next_u64() % 100;
            if roll < 10 {
                if let Some(slot) = take_next_weapon(weapon_pool) {
                    out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
                } else {
                    out.push(ammo_pick(next_u64()));
                }
            } else if roll < 14 {
                out.push(eridium_pick(1));
            } else if roll < 34 {
                out.push(health_pick());
            } else {
                out.push(ammo_pick(next_u64()));
            }
        }
        ContainerKind::Dumpster => {
            // Cooked `Dumpster`: 2-3 items at `Ammo1`, `Ammo2`, rare `Gun1`/`Gun2`.
            out.push(ammo_pick(next_u64()));
            if (next_u64() % 2) == 0 {
                out.push(cash_pick(next_u64()));
            } else {
                out.push(health_pick());
            }
            if (next_u64() % 10) == 0 {
                if let Some(slot) = take_next_weapon(weapon_pool) {
                    out.push((LootPickupKind::Weapon { slot: Box::new(slot) }, None));
                } else {
                    out.push(ammo_pick(next_u64()));
                }
            }
        }
        ContainerKind::LaundryMachine | ContainerKind::LootBox | ContainerKind::BullymongPile => {
            // Cooked `HyperionSmallbox` / misc box: 1-3 items at `Ammo1..3`.
            let count = 1 + (next_u64() % 3) as usize;
            for _ in 0..count {
                let r = next_u64();
                match r % 10 {
                    0..=3 => out.push(cash_pick(next_u64())),
                    4..=7 => out.push(ammo_pick(next_u64())),
                    _ => out.push(health_pick()),
                }
            }
        }
    }
    out
}

fn rarity_rank(name: &str) -> u8 {
    match name.to_ascii_lowercase().as_str() {
        "legendary" | "orange" | "pearlescent" | "seraph" => 5,
        "epic" | "veryrare" | "very_rare" | "purple" | "e-tech" | "etech" => 4,
        "rare" | "blue" => 3,
        "uncommon" | "green" => 2,
        _ => 1,
    }
}

fn take_next_weapon(pool: &mut Vec<LoadoutSlot>) -> Option<LoadoutSlot> {
    if pool.is_empty() {
        return None;
    }
    Some(pool.remove(0))
}

fn take_best_weapon(pool: &mut Vec<LoadoutSlot>) -> Option<LoadoutSlot> {
    if pool.is_empty() {
        return None;
    }
    let best_idx = pool
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| rarity_rank(&s.rarity_name))
        .map(|(i, _)| i)?;
    Some(pool.remove(best_idx))
}

pub(crate) fn read_pv_location(pv: &ow_items::registry::Pv) -> Option<[f32; 3]> {
    let loc = pv.at("Location");
    let x = loc.at("X").number()?;
    let y = loc.at("Y").number()?;
    let z = loc.at("Z").number()?;
    let out = [x as f32, y as f32, z as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

pub(crate) fn read_pv_rotation(pv: &ow_items::registry::Pv) -> Rotator {
    let rot = pv.at("Rotation");
    let pitch = rot.at("Pitch").number().unwrap_or(0.0) as i32;
    let yaw = rot.at("Yaw").number().unwrap_or(0.0) as i32;
    let roll = rot.at("Roll").number().unwrap_or(0.0) as i32;
    Rotator::new(pitch, yaw, roll)
}

fn normalize_xy_or_default(xy: [f64; 2], fallback: [f32; 3]) -> [f32; 3] {
    let len_sq = xy[0] * xy[0] + xy[1] * xy[1];
    if !len_sq.is_finite() || len_sq <= 1e-8 {
        return fallback;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    [(xy[0] * inv) as f32, (xy[1] * inv) as f32, 0.0]
}

fn mix_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn hash_str_fnv1a(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub(crate) fn facing_toward(eye: V3, fwd: V3, center: V3) -> bool {
    let to_c = [center[0] - eye[0], center[1] - eye[1], center[2] - eye[2]];
    let len_sq = to_c[0] * to_c[0] + to_c[1] * to_c[1] + to_c[2] * to_c[2];
    len_sq <= 1e-6 || (to_c[0] * fwd[0] + to_c[1] * fwd[1] + to_c[2] * fwd[2]) / sqrt_f64(len_sq) > 0.25
}

pub(crate) fn is_occluded_by_wall(
    world: &CollisionWorld,
    eye: V3,
    target: V3,
    ignore_source: Option<u32>,
) -> bool {
    const RAY_SHAPE: Shape = Shape::Cylinder {
        radius: 0.0,
        half_height: 0.0,
    };
    let hit = world.trace(&RAY_SHAPE, eye, target);
    let Some(brush_idx) = hit.brush else {
        return false;
    };
    if hit.fraction >= 0.98 {
        return false;
    }
    let Some(brush) = world.brushes().get(brush_idx as usize) else {
        return false;
    };
    ignore_source != Some(brush.source)
}

pub(crate) fn ray_aabb_distance(origin: V3, dir: V3, lo: V3, hi: V3, max_dist: f64) -> Option<f64> {
    let mut t_min = 0.0f64;
    let mut t_max = max_dist;
    for k in 0..3 {
        if dir[k].abs() <= 1e-12 {
            if origin[k] < lo[k] || origin[k] > hi[k] {
                return None;
            }
        } else {
            let inv = 1.0 / dir[k];
            let mut t1 = (lo[k] - origin[k]) * inv;
            let mut t2 = (hi[k] - origin[k]) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            t_min = t_min.max(t1);
            t_max = t_max.min(t2);
            if t_min > t_max {
                return None;
            }
        }
    }
    if t_max < 0.0 || t_min > max_dist {
        None
    } else {
        Some(t_min.max(0.0))
    }
}

/// Projects a dropped item roughly `95 uu` in front of Maya's eye onto collision floor geometry, pulling back
/// cleanly from walls so dropped items never clip behind surfaces (**UNVERIFIED** host stand-in).
fn compute_drop_floor_position(eye: V3, forward: V3, world: &CollisionWorld) -> [f32; 3] {
    const DROP_DISTANCE_UU: f64 = 95.0;
    const DROP_WALL_MARGIN_UU: f64 = 16.0;
    const FLOOR_TRACE_DEPTH_UU: f64 = 400.0;
    const RAY_SHAPE: Shape = Shape::Cylinder {
        radius: 0.0,
        half_height: 0.0,
    };

    let h_len_sq = forward[0] * forward[0] + forward[1] * forward[1];
    let (fx, fy) = if h_len_sq.is_finite() && h_len_sq > 1e-8 {
        let inv = 1.0 / sqrt_f64(h_len_sq);
        (forward[0] * inv, forward[1] * inv)
    } else {
        (1.0, 0.0)
    };
    let ex = if eye[0].is_finite() { eye[0] } else { 0.0 };
    let ey = if eye[1].is_finite() { eye[1] } else { 0.0 };
    let ez = if eye[2].is_finite() { eye[2] } else { 70.0 };

    let horiz_end = [ex + fx * DROP_DISTANCE_UU, ey + fy * DROP_DISTANCE_UU, ez];
    let wall_hit = world.trace(&RAY_SHAPE, [ex, ey, ez], horiz_end);
    let dist = if wall_hit.blocked() && wall_hit.fraction.is_finite() {
        (wall_hit.fraction * DROP_DISTANCE_UU - DROP_WALL_MARGIN_UU).max(0.0)
    } else {
        DROP_DISTANCE_UU
    };
    let drop_x = ex + fx * dist;
    let drop_y = ey + fy * dist;

    let floor_start = [drop_x, drop_y, ez];
    let floor_end = [drop_x, drop_y, ez - FLOOR_TRACE_DEPTH_UU];
    let floor_hit = world.trace(&RAY_SHAPE, floor_start, floor_end);
    let drop_z = if floor_hit.blocked() && floor_hit.fraction.is_finite() {
        ez - floor_hit.fraction * FLOOR_TRACE_DEPTH_UU + 6.0
    } else {
        ez - 64.0
    };
    [drop_x as f32, drop_y as f32, drop_z as f32]
}

// ------------------------------------------------------------------------------------------------
// Southern Shelf Boss & Sanctuary Chest Level-Scaled Drop Tables (UNVERIFIED host stand-in)
// ------------------------------------------------------------------------------------------------

/// Southern Shelf campaign boss archetypes for level-scaled clean-room drop rolls (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SouthernShelfBossKind {
    Boom,
    Bewm,
    CaptainFlynt,
}

impl SouthernShelfBossKind {
    const fn seed_salt(self) -> u64 {
        match self {
            SouthernShelfBossKind::Boom => 0x424F_4F4D_0001,
            SouthernShelfBossKind::Bewm => 0x4245_574D_0002,
            SouthernShelfBossKind::CaptainFlynt => 0x464C_594E_0003,
        }
    }
}

/// Sanctuary loot chest styles for level-scaled clean-room drop rolls (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SanctuaryChestKind {
    /// Standard Sanctuary white weapon chest (`UNVERIFIED`).
    WhiteChest,
    /// High-tier Sanctuary red weapon chest (`UNVERIFIED`).
    RedChest,
    /// Moxxi's lounge tip-jar reward style drop (`UNVERIFIED`).
    MoxxiTipJar,
    /// Crimson Raiders HQ style tactical loot chest (`UNVERIFIED`).
    CrimsonRaidersHq,
}

impl SanctuaryChestKind {
    const fn seed_salt(self) -> u64 {
        match self {
            SanctuaryChestKind::WhiteChest => 0x5748_4954_0010,
            SanctuaryChestKind::RedChest => 0x5245_4443_0020,
            SanctuaryChestKind::MoxxiTipJar => 0x4D4F_5858_0030,
            SanctuaryChestKind::CrimsonRaidersHq => 0x4352_4851_0040,
        }
    }
}

/// One rolled drop item with optional static pickup flavor and bounded scatter velocity (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LootDropEntry {
    pub kind: LootPickupKind,
    pub flavor: Option<StaticPickupFlavor>,
    pub scatter_velocity: [f32; 3],
}

fn sanitize_finite_vec3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if v.iter().all(|c| c.is_finite()) {
        v
    } else {
        fallback
    }
}

fn sanitize_scatter_velocity(vel: [f32; 3]) -> [f32; 3] {
    if !vel.iter().all(|c| c.is_finite()) {
        return [0.0; 3];
    }
    let vx = f64::from(vel[0]);
    let vy = f64::from(vel[1]);
    let vz = f64::from(vel[2]);
    let speed_sq = vx * vx + vy * vy + vz * vz;
    let max_speed = f64::from(MAX_SCATTER_SPEED_UU_S);
    if !speed_sq.is_finite() {
        return [0.0; 3];
    }
    if speed_sq > max_speed * max_speed {
        let scale = max_speed / sqrt_f64(speed_sq);
        [(vx * scale) as f32, (vy * scale) as f32, (vz * scale) as f32]
    } else {
        vel
    }
}

fn sanitize_arc_duration(duration_sec: f32) -> f32 {
    if !duration_sec.is_finite() || duration_sec <= 0.0 {
        DEFAULT_PICKUP_ARC_SECONDS
    } else {
        duration_sec.clamp(MIN_PICKUP_ARC_SECONDS, MAX_PICKUP_ARC_SECONDS)
    }
}

fn sanitize_arc_apex(apex_uu: f32) -> f32 {
    if !apex_uu.is_finite() || apex_uu < 0.0 {
        DEFAULT_PICKUP_ARC_APEX_UU
    } else {
        apex_uu.clamp(0.0, MAX_PICKUP_ARC_APEX_UU)
    }
}

fn level_scale_factor(level: u32) -> f64 {
    bl2_level_scale(level)
}

/// Borderlands 2 exponential item/enemy level scaling curve `1.13^(level - 1)` clamped to
/// `level` in `1..=80` (`1.0` at level 1; uses `ow_core::num::pow_f64`; **UNVERIFIED** for
/// procedural stand-in damage/capacity scaling).
pub fn bl2_level_scale(level: u32) -> f64 {
    let clamped = level.clamp(1, 80);
    pow_f64(1.13, f64::from(clamped - 1))
}

fn next_rng_u64(rng_state: &mut u64) -> u64 {
    *rng_state = mix_u64(*rng_state);
    *rng_state
}

fn next_unit_f64(rng_state: &mut u64) -> f64 {
    // 53-bit deterministic uniform in [0.0, 1.0).
    let bits = next_rng_u64(rng_state) >> 11;
    (bits as f64) * (1.0 / ((1u64 << 53) as f64))
}

/// Computes a deterministic Borderlands loot-fountain launch velocity `[vx, vy, vz]` (uu/s) for drop
/// `index` of a `count`-item burst distributed evenly around `base_yaw_rad` (`2*pi` angular ring)
/// with bounded deterministic angular and speed jitter from `rng_state` (**UNVERIFIED** host stand-in).
pub fn compute_fountain_velocity(
    index: usize,
    count: usize,
    base_yaw_rad: f64,
    rng_state: &mut u64,
) -> [f32; 3] {
    let n = count.max(1);
    let base_yaw = if base_yaw_rad.is_finite() { base_yaw_rad } else { 0.0 };
    let ring_step = std::f64::consts::TAU / (n as f64);
    let r_ang = next_unit_f64(rng_state);
    let r_spd = next_unit_f64(rng_state);
    let r_up = next_unit_f64(rng_state);
    let jitter_max = (ring_step * 0.35).min(0.42);
    let angle = base_yaw + (index as f64) * ring_step + (r_ang - 0.5) * jitter_max;
    // Two-tier radial speed modulation for larger boss bursts (6+ drops) so drops fan out cleanly.
    let tier_bonus = if n >= 6 && (index & 1) == 1 { 28.0 } else { 0.0 };
    let horiz_speed = 115.0 + r_spd * 85.0 + tier_bonus;
    let vz = 240.0 + r_up * 95.0;
    sanitize_scatter_velocity([
        (cos_f64(angle) * horiz_speed) as f32,
        (sin_f64(angle) * horiz_speed) as f32,
        vz as f32,
    ])
}

const LOOT_COLLISION_SHAPE: Shape = Shape::Cylinder {
    radius: LOOT_COLLISION_RADIUS_UU,
    half_height: LOOT_COLLISION_HALF_HEIGHT_UU,
};

const LOOT_RAY_SHAPE: Shape = Shape::Cylinder {
    radius: 0.0,
    half_height: 0.0,
};

/// Traces straight downward from `(x, y, ref_z + 12)` against `world` to find the exact resting
/// pickup centre Z (`floor_surface_z + LOOT_REST_Z_OFFSET_UU`) beneath a settling drop (**UNVERIFIED**).
fn trace_exact_floor_z(world: &CollisionWorld, x: f64, y: f64, ref_z: f64) -> Option<f32> {
    if !x.is_finite() || !y.is_finite() || !ref_z.is_finite() {
        return None;
    }
    let start = [x, y, ref_z + 12.0];
    let end = [x, y, ref_z - LOOT_FLOOR_TRACE_DEPTH_UU];
    let ray_hit = world.trace(&LOOT_RAY_SHAPE, start, end);
    if ray_hit.blocked()
        && !ray_hit.start_solid
        && ray_hit.fraction.is_finite()
        && ray_hit.normal[2] >= 0.5
    {
        let floor_surface_z = ray_hit.end[2] - SKIN;
        return Some(floor_surface_z as f32 + LOOT_REST_Z_OFFSET_UU);
    }
    let cyl_hit = world.trace(&LOOT_COLLISION_SHAPE, start, end);
    if cyl_hit.blocked()
        && !cyl_hit.start_solid
        && cyl_hit.fraction.is_finite()
        && cyl_hit.normal[2] >= 0.5
    {
        return Some((cyl_hit.end[2] - SKIN) as f32);
    }
    None
}

/// Reflects velocity `vel` against surface `normal` with damped normal restitution and tangential friction.
fn reflect_damped_velocity(vel: [f32; 3], normal: V3, restitution: f32) -> [f32; 3] {
    let r = f64::from(restitution.clamp(0.0, 0.95));
    let vx = f64::from(vel[0]);
    let vy = f64::from(vel[1]);
    let vz = f64::from(vel[2]);
    let nx = normal[0];
    let ny = normal[1];
    let nz = normal[2];
    let vn = vx * nx + vy * ny + vz * nz;
    if !vn.is_finite() || vn >= 0.0 {
        return sanitize_scatter_velocity(vel);
    }
    let vnx = vn * nx;
    let vny = vn * ny;
    let vnz = vn * nz;
    let vtx = vx - vnx;
    let vty = vy - vny;
    let vtz = vz - vnz;
    let damp_h = f64::from(LOOT_WALL_TANGENT_DAMPING);
    let damp_z = 0.90;
    sanitize_scatter_velocity([
        (vtx * damp_h - vnx * r) as f32,
        (vty * damp_h - vny * r) as f32,
        (vtz * damp_z - vnz * r) as f32,
    ])
}

/// Advances one collision-aware ballistic pickup by `dt` seconds. Returns `true` if the pickup
/// transitioned from airborne to settled on this step (**UNVERIFIED** host physics).
fn step_ballistic_flight(
    pickup: &mut LootPickup,
    dt: f32,
    collision: Option<&CollisionWorld>,
) -> bool {
    let Some(mut flight) = pickup.ballistic else {
        return false;
    };
    if !dt.is_finite() || dt <= 0.0 {
        return false;
    }
    let dt = dt.min(MAX_LOOT_STEP_DT_SEC);
    let safe_floor_z = if flight.floor_z_fallback.is_finite() {
        flight.floor_z_fallback
    } else if pickup.position[2].is_finite() {
        pickup.position[2]
    } else {
        LOOT_REST_Z_OFFSET_UU
    };
    flight.floor_z_fallback = safe_floor_z;
    let fallback_x = if pickup.position[0].is_finite() { pickup.position[0] } else { 0.0 };
    let fallback_y = if pickup.position[1].is_finite() { pickup.position[1] } else { 0.0 };
    let safe_origin = sanitize_finite_vec3(flight.spawn_origin, [fallback_x, fallback_y, safe_floor_z]);
    flight.spawn_origin = safe_origin;
    if !pickup.position.iter().all(|c| c.is_finite()) {
        pickup.position = [safe_origin[0], safe_origin[1], safe_floor_z];
        pickup.ballistic = None;
        return true;
    }
    let gravity = if flight.gravity_uu_s2.is_finite() && flight.gravity_uu_s2 > 0.0 {
        flight.gravity_uu_s2
    } else {
        LOOT_FOUNTAIN_GRAVITY_UU_S2
    };
    let restitution = if flight.restitution.is_finite() {
        flight.restitution.clamp(0.0, 0.95)
    } else {
        LOOT_WALL_RESTITUTION
    };

    let raw_steps = (dt / LOOT_BALLISTIC_SUBSTEP_SEC).ceil() as usize;
    let steps = raw_steps.clamp(1, LOOT_MAX_SUBSTEPS_PER_STEP);
    let sub_dt = dt / (steps as f32);

    for _ in 0..steps {
        flight.elapsed += sub_dt;
        flight.velocity[2] -= gravity * sub_dt;
        flight.velocity = sanitize_scatter_velocity(flight.velocity);

        if let Some(world) = collision {
            let mut rem_dt = sub_dt;
            let mut settled = false;
            for _ in 0..3 {
                if rem_dt <= 1e-6 {
                    break;
                }
                let start = [
                    f64::from(pickup.position[0]),
                    f64::from(pickup.position[1]),
                    f64::from(pickup.position[2]),
                ];
                let end = [
                    start[0] + f64::from(flight.velocity[0]) * f64::from(rem_dt),
                    start[1] + f64::from(flight.velocity[1]) * f64::from(rem_dt),
                    start[2] + f64::from(flight.velocity[2]) * f64::from(rem_dt),
                ];
                let hit = world.trace(&LOOT_COLLISION_SHAPE, start, end);
                if !hit.end.iter().all(|c| c.is_finite()) {
                    pickup.position = [safe_origin[0], safe_origin[1], safe_floor_z];
                    pickup.ballistic = None;
                    return true;
                }
                if !hit.blocked() {
                    pickup.position = [hit.end[0] as f32, hit.end[1] as f32, hit.end[2] as f32];
                    break;
                }
                pickup.position = [hit.end[0] as f32, hit.end[1] as f32, hit.end[2] as f32];
                let n_len_sq = hit.normal[0] * hit.normal[0]
                    + hit.normal[1] * hit.normal[1]
                    + hit.normal[2] * hit.normal[2];
                if hit.start_solid && n_len_sq <= 1e-8 {
                    // Started embedded near a wall: reflect horizontal velocity back inward on first
                    // contact, or drop vertically if still constrained so loot never clips through walls.
                    if flight.wall_bounces == 0 {
                        flight.velocity[0] = -flight.velocity[0] * restitution;
                        flight.velocity[1] = -flight.velocity[1] * restitution;
                        flight.wall_bounces = flight.wall_bounces.saturating_add(1);
                    } else {
                        flight.velocity[0] = 0.0;
                        flight.velocity[1] = 0.0;
                    }
                    break;
                }

                if hit.normal[2] >= LOOT_FLOOR_NORMAL_Z_MIN {
                    // Floor contact: perform at most one small damped hop if falling fast, then settle
                    // cleanly onto the exact traced floor Z beneath this drop.
                    if flight.floor_bounces == 0 && flight.velocity[2] < -LOOT_FLOOR_SETTLE_VZ_UU_S {
                        flight.velocity[0] *= 0.45;
                        flight.velocity[1] *= 0.45;
                        flight.velocity[2] = (-flight.velocity[2] * LOOT_FLOOR_RESTITUTION).min(140.0);
                        flight.floor_bounces = flight.floor_bounces.saturating_add(1);
                        rem_dt *= (1.0 - hit.fraction as f32).clamp(0.0, 1.0);
                    } else {
                        if let Some(exact_z) = trace_exact_floor_z(world, hit.end[0], hit.end[1], hit.end[2]) {
                            pickup.position[2] = exact_z;
                        }
                        settled = true;
                        break;
                    }
                } else {
                    // Wall / steep cliff / ceiling hit: reflect with damped restitution (`~0.35`).
                    flight.velocity = reflect_damped_velocity(flight.velocity, hit.normal, restitution);
                    flight.wall_bounces = flight.wall_bounces.saturating_add(1);
                    rem_dt *= (1.0 - hit.fraction as f32).clamp(0.0, 1.0);
                }
            }
            if settled {
                pickup.ballistic = None;
                return true;
            }
        } else {
            pickup.position[0] += flight.velocity[0] * sub_dt;
            pickup.position[1] += flight.velocity[1] * sub_dt;
            pickup.position[2] += flight.velocity[2] * sub_dt;
            if flight.velocity[2] <= 0.0 && pickup.position[2] <= flight.floor_z_fallback {
                pickup.position[2] = flight.floor_z_fallback;
                pickup.ballistic = None;
                return true;
            }
        }

        if !pickup.position.iter().all(|c| c.is_finite()) {
            pickup.position = [safe_origin[0], safe_origin[1], safe_floor_z];
            pickup.ballistic = None;
            return true;
        }

        // Void-fall recovery: if a drop falls far below its spawn origin without hitting floor
        // geometry, recover back to the spawn origin at safe floor Z so loot never vanishes.
        if pickup.position[2] < safe_origin[2] - LOOT_VOID_DROP_LIMIT_UU {
            let snapped = collision.and_then(|world| {
                trace_exact_floor_z(
                    world,
                    f64::from(pickup.position[0]),
                    f64::from(pickup.position[1]),
                    f64::from(pickup.position[2]),
                )
            });
            if let Some(exact_z) = snapped {
                pickup.position[2] = exact_z;
            } else {
                pickup.position = [safe_origin[0], safe_origin[1], safe_floor_z];
            }
            pickup.ballistic = None;
            return true;
        }

        if flight.elapsed >= LOOT_MAX_BALLISTIC_FLIGHT_SEC {
            let snapped = collision.and_then(|world| {
                trace_exact_floor_z(
                    world,
                    f64::from(pickup.position[0]),
                    f64::from(pickup.position[1]),
                    f64::from(pickup.position[2]),
                )
            });
            if let Some(exact_z) = snapped {
                pickup.position[2] = exact_z;
            } else if collision.is_some() && pickup.position[2] < safe_floor_z {
                pickup.position = [safe_origin[0], safe_origin[1], safe_floor_z];
            } else if pickup.position[2] < safe_floor_z {
                pickup.position[2] = safe_floor_z;
            }
            pickup.ballistic = None;
            return true;
        }
    }

    pickup.ballistic = Some(flight);
    false
}

/// Advances a legacy parabolic [`PickupBounceArc`], forwarding unchanged when `collision` is `None`
/// and adding wall-bounce conversion + exact floor Z snapping when `collision` is `Some(world)`.
fn step_bounce_arc_with_collision(
    pickup: &mut LootPickup,
    dt: f32,
    collision: Option<&CollisionWorld>,
) -> bool {
    let Some(world) = collision else {
        pickup.step_arc(dt);
        return pickup.bounce_arc.is_none();
    };
    let Some(mut arc) = pickup.bounce_arc else {
        return false;
    };
    if !dt.is_finite() || dt <= 0.0 {
        return false;
    }
    let dt = dt.min(MAX_LOOT_STEP_DT_SEC);
    if !pickup.position.iter().all(|c| c.is_finite()) {
        pickup.position = sanitize_finite_vec3(arc.rest_pos, [0.0; 3]);
        pickup.bounce_arc = None;
        return true;
    }
    let raw_steps = (dt / LOOT_BALLISTIC_SUBSTEP_SEC).ceil() as usize;
    let steps = raw_steps.clamp(1, LOOT_MAX_SUBSTEPS_PER_STEP);
    let sub_dt = dt / (steps as f32);

    for step_idx in 0..steps {
        let prev_pos = pickup.position;
        arc.elapsed += sub_dt;
        let next_pos = if arc.is_settled() {
            sanitize_finite_vec3(arc.rest_pos, prev_pos)
        } else {
            arc.position_at()
        };
        let start = [
            f64::from(prev_pos[0]),
            f64::from(prev_pos[1]),
            f64::from(prev_pos[2]),
        ];
        let end = [
            f64::from(next_pos[0]),
            f64::from(next_pos[1]),
            f64::from(next_pos[2]),
        ];
        let hit = world.trace(&LOOT_COLLISION_SHAPE, start, end);
        if !hit.end.iter().all(|c| c.is_finite()) {
            pickup.position = sanitize_finite_vec3(arc.rest_pos, prev_pos);
            pickup.bounce_arc = None;
            return true;
        }
        if hit.blocked() {
            pickup.position = [hit.end[0] as f32, hit.end[1] as f32, hit.end[2] as f32];
            if hit.normal[2] >= LOOT_FLOOR_NORMAL_Z_MIN {
                if let Some(exact_z) = trace_exact_floor_z(world, hit.end[0], hit.end[1], hit.end[2]) {
                    pickup.position[2] = exact_z;
                }
                pickup.bounce_arc = None;
                return true;
            }
            // Wall hit during parabolic arc -> convert cleanly into damped reflected ballistic flight!
            let inst_vel = [
                (next_pos[0] - prev_pos[0]) / sub_dt.max(1e-4),
                (next_pos[1] - prev_pos[1]) / sub_dt.max(1e-4),
                (next_pos[2] - prev_pos[2]) / sub_dt.max(1e-4),
            ];
            let bounced = if hit.start_solid
                && hit.normal[0] == 0.0
                && hit.normal[1] == 0.0
                && hit.normal[2] == 0.0
            {
                [0.0, 0.0, inst_vel[2].min(0.0)]
            } else {
                reflect_damped_velocity(inst_vel, hit.normal, LOOT_WALL_RESTITUTION)
            };
            let mut flight = PickupBallisticFlight::new(bounced, arc.rest_pos[2]);
            flight.wall_bounces = 1;
            pickup.bounce_arc = None;
            pickup.ballistic = Some(flight);
            let remaining_steps = steps.saturating_sub(step_idx + 1);
            if remaining_steps > 0 {
                return step_ballistic_flight(pickup, sub_dt * (remaining_steps as f32), Some(world));
            }
            return false;
        }
        pickup.position = next_pos;
        if arc.is_settled() {
            if let Some(exact_z) = trace_exact_floor_z(world, end[0], end[1], end[2]) {
                pickup.position[2] = exact_z;
            }
            pickup.bounce_arc = None;
            return true;
        }
    }
    pickup.bounce_arc = Some(arc);
    false
}

/// Attempts to nudge `pickup` horizontally by `(dx, dy)` while staying strictly inside `collision`
/// walls and snapped onto the floor Z beneath the destination. Returns the fraction `[0.0, 1.0]`
/// of the nudge actually applied.
fn try_nudge_pickup_xy(
    pickup: &mut LootPickup,
    dx: f64,
    dy: f64,
    collision: Option<&CollisionWorld>,
) -> f64 {
    if !dx.is_finite() || !dy.is_finite() || (dx * dx + dy * dy) <= 1e-10 {
        return 0.0;
    }
    let Some(world) = collision else {
        pickup.position[0] += dx as f32;
        pickup.position[1] += dy as f32;
        return 1.0;
    };
    let start = [
        f64::from(pickup.position[0]),
        f64::from(pickup.position[1]),
        f64::from(pickup.position[2]) + 4.0,
    ];
    // Candidate rotation angles (0, +60, -60, +120, -120, 180 deg) so wall-corner nudges slide inward.
    const ANGLES_RAD: [f64; 6] = [
        0.0,
        std::f64::consts::FRAC_PI_3,
        -std::f64::consts::FRAC_PI_3,
        2.0 * std::f64::consts::FRAC_PI_3,
        -2.0 * std::f64::consts::FRAC_PI_3,
        std::f64::consts::PI,
    ];
    let mut best_frac = 0.0f64;
    let mut best_end = start;
    for (idx, &ang) in ANGLES_RAD.iter().enumerate() {
        let (cdx, cdy) = if idx == 0 {
            (dx, dy)
        } else {
            let c = cos_f64(ang);
            let s = sin_f64(ang);
            (dx * c - dy * s, dx * s + dy * c)
        };
        let end = [start[0] + cdx, start[1] + cdy, start[2]];
        let hit = world.trace(&LOOT_COLLISION_SHAPE, start, end);
        if hit.start_solid && hit.fraction <= 0.0 {
            continue;
        }
        let frac = if hit.blocked() { hit.fraction } else { 1.0 };
        if frac > best_frac {
            best_frac = frac;
            best_end = hit.end;
            if idx == 0 && best_frac >= 0.5 {
                break;
            }
        }
    }
    if best_frac <= 0.05 {
        return 0.0;
    }
    pickup.position[0] = best_end[0] as f32;
    pickup.position[1] = best_end[1] as f32;
    if let Some(exact_z) = trace_exact_floor_z(world, best_end[0], best_end[1], best_end[2]) {
        pickup.position[2] = exact_z;
    }
    best_frac
}

/// Enforces a deterministic pairwise horizontal separation nudge ([`LOOT_LANDING_SEPARATION_UU`]
/// `~18 uu`) among newly settled non-perched ground pickups so two items never stack at identical
/// `(x, y)` coordinates (**UNVERIFIED** host stand-in).
fn separate_newly_settled_pickups(
    pickups: &mut [LootPickup],
    newly_settled: &[usize],
    collision: Option<&CollisionWorld>,
) {
    if newly_settled.is_empty() || pickups.len() < 2 {
        return;
    }
    let mut is_new = vec![false; pickups.len()];
    for &idx in newly_settled {
        if idx < is_new.len() {
            is_new[idx] = true;
        }
    }
    let min_sep = f64::from(LOOT_LANDING_SEPARATION_UU);
    let min_sep_sq = min_sep * min_sep;

    for pass in 0..6usize {
        let mut any_moved = false;
        for &i in newly_settled {
            if i >= pickups.len()
                || pickups[i].perched
                || pickups[i].is_airborne()
                || !pickups[i].position.iter().all(|c| c.is_finite())
            {
                continue;
            }
            for j in 0..pickups.len() {
                if j == i
                    || pickups[j].perched
                    || pickups[j].is_airborne()
                    || !pickups[j].position.iter().all(|c| c.is_finite())
                {
                    continue;
                }
                if (pickups[i].position[2] - pickups[j].position[2]).abs() > 48.0 {
                    continue;
                }
                let dx = f64::from(pickups[i].position[0]) - f64::from(pickups[j].position[0]);
                let dy = f64::from(pickups[i].position[1]) - f64::from(pickups[j].position[1]);
                let dist_sq = dx * dx + dy * dy;
                if dist_sq >= min_sep_sq {
                    continue;
                }
                let (dist, ux, uy) = if dist_sq > 1e-8 {
                    let d = sqrt_f64(dist_sq);
                    (d, dx / d, dy / d)
                } else {
                    let h = mix_u64(
                        pickups[i].id.wrapping_mul(0x9E37_79B9_7F4A_7C15)
                            ^ pickups[j].id
                            ^ (pass as u64),
                    );
                    let ang = ((h % 3600) as f64 / 3600.0) * std::f64::consts::TAU;
                    (0.0, cos_f64(ang), sin_f64(ang))
                };
                let needed = (min_sep - dist) + 0.5;
                if is_new[j] {
                    let half = 0.5 * needed;
                    let f_i = try_nudge_pickup_xy(&mut pickups[i], ux * half, uy * half, collision);
                    let f_j = try_nudge_pickup_xy(&mut pickups[j], -ux * half, -uy * half, collision);
                    if f_i < 0.5 && f_j >= 0.5 {
                        let rem = half * (1.0 - f_i);
                        let _ = try_nudge_pickup_xy(&mut pickups[j], -ux * rem, -uy * rem, collision);
                    } else if f_j < 0.5 && f_i >= 0.5 {
                        let rem = half * (1.0 - f_j);
                        let _ = try_nudge_pickup_xy(&mut pickups[i], ux * rem, uy * rem, collision);
                    }
                    if f_i > 0.0 || f_j > 0.0 {
                        any_moved = true;
                    }
                } else {
                    let f_i = try_nudge_pickup_xy(&mut pickups[i], ux * needed, uy * needed, collision);
                    if f_i > 0.0 {
                        any_moved = true;
                    }
                }
            }
        }
        if !any_moved {
            break;
        }
    }
}

fn default_spread_for_family(family: WeaponFamily) -> f64 {
    match family {
        WeaponFamily::SniperRifle => 0.4,
        WeaponFamily::Pistol => 1.5,
        WeaponFamily::AssaultRifle => 2.0,
        WeaponFamily::Smg => 2.4,
        WeaponFamily::Launcher => 2.2,
        WeaponFamily::Shotgun => 6.0,
    }
}

fn accuracy_card_from_spread(spread_degrees: f64) -> f32 {
    (100.0 - spread_degrees.max(0.0) * 10.0).clamp(20.0, 99.5) as f32
}

fn radial_scatter_velocity(index: usize, total: usize, speed_uu_s: f32) -> [f32; 3] {
    let denom = total.max(1) as f64;
    let angle = (index as f64 / denom) * std::f64::consts::TAU;
    let clamped_speed = f64::from(speed_uu_s.clamp(40.0, MAX_SCATTER_SPEED_UU_S));
    [
        (cos_f64(angle) * clamped_speed) as f32,
        (sin_f64(angle) * clamped_speed) as f32,
        -42.0,
    ]
}

#[allow(clippy::too_many_arguments)]
fn make_scaled_standin_weapon(
    display_name: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity_name: &str,
    level: u32,
    base_damage: f64,
    fire_interval: f64,
    pellets: f64,
    clip_size: i32,
    reload_time: f64,
    element: Option<&str>,
) -> LoadoutSlot {
    let lvl = level.clamp(1, 80);
    let scale = level_scale_factor(lvl);
    let spread = default_spread_for_family(family);
    let mag = clip_size.max(1);
    let mut stats = WeaponStats::new(
        (base_damage * scale).max(1.0).round(),
        fire_interval.clamp(0.05, 3.0),
        Some(pellets.max(1.0)),
        Some(4800.0),
    );
    stats.clip_size = Some(mag);
    stats.initial_clip = Some(mag);
    stats.reload_time = Some(reload_time.clamp(0.6, 5.0));
    stats.spread_degrees = spread;
    let mut slot = LoadoutSlot::new(
        display_name,
        manufacturer,
        family,
        rarity_name,
        lvl,
        stats,
        GestaltParts::default(),
    );
    slot.card_accuracy = Some(accuracy_card_from_spread(spread));
    if let Some(elem) = element {
        slot.card_element = Some(elem.to_string());
        if matches!(elem, "fire" | "shock" | "corrosive") {
            slot.card_status_dps = Some(((base_damage * 0.45 * scale) as f32).max(1.0).round());
            slot.card_status_chance = Some(18.0);
        } else if elem.eq_ignore_ascii_case("slag") {
            slot.card_status_chance = Some(22.0);
        }
    }
    let profile = fallback_firing_profile_for_slot(&slot);
    attach_firing_profile_to_slot(&mut slot, profile);
    slot
}

fn make_scaled_standin_shield(
    id_seed: u64,
    title: &str,
    manufacturer: &str,
    rarity_name: &str,
    level: u32,
    base_capacity: f64,
    element_resist: Option<&str>,
) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = level_scale_factor(lvl);
    let capacity = ((base_capacity * scale).max(20.0).round()) as f32;
    let recharge_rate = ((base_capacity * 0.22 * scale).max(5.0).round()) as f32;
    let delay = 2.8_f32;
    let monetary_value = ((40.0 * scale).round() as i32).max(10);
    let mut item = GearItem::new(
        (id_seed & 0x0FFF_FFFF) | 0x4000_0000,
        GearSlotKind::Shield,
        title,
        manufacturer,
        rarity_name,
        lvl,
        monetary_value,
        vec![
            GearStatRow::new("capacity", "Capacity", capacity, format!("{}", capacity as i32), 0, Some(true)),
            GearStatRow::new(
                "rechargerate",
                "Recharge Rate",
                recharge_rate,
                format!("{}", recharge_rate as i32),
                0,
                Some(true),
            ),
            GearStatRow::new("rechargedelay", "Recharge Delay", delay, fmt_f(f64::from(delay), 1), 1, Some(false)),
        ],
        None,
    );
    if let Some(elem) = element_resist {
        item = item.with_element(Some(elem.to_string()));
    }
    item
}

/// Rolls level-scaled drops for a Southern Shelf boss (`Boom`, `Bewm`, or `CaptainFlynt`) using
/// own-words generic stand-in item names and deterministic scatter velocities (**UNVERIFIED**).
///
/// Guarantees a level-appropriate explosive/incendiary Rare weapon, a level-scaled shield, ammo,
/// level-scaled cash, and an Eridium bar/container roll. Zero verbatim game item names appear here.
pub fn roll_southern_shelf_boss_drops(
    boss: SouthernShelfBossKind,
    level: u32,
    seed: u64,
) -> Vec<LootDropEntry> {
    let lvl = level.clamp(1, 80);
    let mut rng = mix_u64(seed ^ boss.seed_salt() ^ u64::from(lvl));
    let mut next_u64 = || -> u64 {
        rng = mix_u64(rng);
        rng
    };
    let scale = level_scale_factor(lvl);

    let (weapon, shield, ammo_family, ammo_amount, eridium_bars) = match boss {
        SouthernShelfBossKind::Boom => (
            make_scaled_standin_weapon(
                "Explosive Artillery Pistol",
                "Torgue",
                WeaponFamily::Pistol,
                "Rare",
                lvl,
                34.0,
                0.34,
                1.0,
                10,
                2.1,
                Some("explosive"),
            ),
            make_scaled_standin_shield(
                next_u64(),
                "Blast-Guard Patrol Shield",
                "Anshin",
                "Uncommon",
                lvl,
                62.0,
                None,
            ),
            WeaponFamily::Pistol,
            18,
            1 + (next_u64() % 2) as u32,
        ),
        SouthernShelfBossKind::Bewm => (
            make_scaled_standin_weapon(
                "Explosive Mortar Shotgun",
                "Torgue",
                WeaponFamily::Shotgun,
                "Rare",
                lvl,
                22.0,
                0.72,
                6.0,
                6,
                2.6,
                Some("explosive"),
            ),
            make_scaled_standin_shield(
                next_u64(),
                "Ironclad Bunker Shield",
                "Pangolin",
                "Rare",
                lvl,
                74.0,
                None,
            ),
            WeaponFamily::Shotgun,
            8,
            1 + (next_u64() % 2) as u32,
        ),
        SouthernShelfBossKind::CaptainFlynt => (
            make_scaled_standin_weapon(
                "Incendiary Deck Repeater",
                "Bandit",
                WeaponFamily::Pistol,
                "Rare",
                lvl,
                29.0,
                0.18,
                1.0,
                18,
                2.2,
                Some("fire"),
            ),
            make_scaled_standin_shield(
                next_u64(),
                "Heatproof Captain Shield",
                "Maliwan",
                "Rare",
                lvl,
                78.0,
                Some("fire"),
            ),
            WeaponFamily::Smg,
            24,
            2 + (next_u64() % 3) as u32,
        ),
    };

    let cash_amount = (((28.0 + (next_u64() % 32) as f64) * scale).round() as u32).max(10);
    let eridium_flavor = if eridium_bars >= 4 {
        StaticPickupFlavor::EridiumContainer
    } else {
        StaticPickupFlavor::EridiumBar
    };

    let mut raw: Vec<(LootPickupKind, Option<StaticPickupFlavor>)> = vec![
        (LootPickupKind::Weapon { slot: Box::new(weapon) }, None),
    ];
    if gear_slot_allowed_for_map_and_stage(None, GearSlotKind::Shield, lvl) {
        raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
    } else {
        raw.push((
            LootPickupKind::Ammo { family: ammo_family, amount: ammo_amount },
            Some(StaticPickupFlavor::AmmoBox(ammo_family)),
        ));
    }
    raw.push((LootPickupKind::Ammo { family: ammo_family, amount: ammo_amount }, None));
    raw.push((LootPickupKind::Cash { amount: cash_amount }, None));
    raw.push((LootPickupKind::Cash { amount: eridium_bars }, Some(eridium_flavor)));

    let total = raw.len();
    raw.into_iter()
        .enumerate()
        .map(|(i, (kind, flavor))| LootDropEntry {
            kind,
            flavor,
            scatter_velocity: radial_scatter_velocity(i, total, 145.0),
        })
        .collect()
}

/// Rolls level-scaled drops for a Sanctuary loot chest (`WhiteChest`, `RedChest`, `MoxxiTipJar`,
/// or `CrimsonRaidersHq`) using own-words generic stand-in item names (**UNVERIFIED**).
pub fn roll_sanctuary_chest_drops(
    chest: SanctuaryChestKind,
    level: u32,
    seed: u64,
) -> Vec<LootDropEntry> {
    let lvl = level.clamp(1, 80);
    let mut rng = mix_u64(seed ^ chest.seed_salt() ^ u64::from(lvl));
    let mut next_u64 = || -> u64 {
        rng = mix_u64(rng);
        rng
    };
    let scale = level_scale_factor(lvl);
    let mut raw: Vec<(LootPickupKind, Option<StaticPickupFlavor>)> = Vec::new();

    match chest {
        SanctuaryChestKind::WhiteChest => {
            let rarity = if (next_u64() % 3) == 0 { "Uncommon" } else { "Common" };
            let wep = make_scaled_standin_weapon(
                "Sanctuary Service Carbine",
                "Dahl",
                WeaponFamily::AssaultRifle,
                rarity,
                lvl,
                21.0,
                0.15,
                1.0,
                24,
                2.1,
                None,
            );
            let cash = (((20.0 + (next_u64() % 25) as f64) * scale).round() as u32).max(5);
            raw.push((LootPickupKind::Weapon { slot: Box::new(wep) }, None));
            raw.push((LootPickupKind::Ammo { family: WeaponFamily::AssaultRifle, amount: 18 }, None));
            raw.push((LootPickupKind::Cash { amount: cash }, None));
        }
        SanctuaryChestKind::RedChest => {
            let rarity_a = if (next_u64() % 3) == 0 { "Epic" } else { "Rare" };
            let wep_a = make_scaled_standin_weapon(
                "Sanctuary Red-Vault Rifle",
                "Vladof",
                WeaponFamily::AssaultRifle,
                rarity_a,
                lvl,
                27.0,
                0.12,
                1.0,
                32,
                2.0,
                None,
            );
            let wep_b = make_scaled_standin_weapon(
                "Sanctuary Red-Vault SMG",
                "Hyperion",
                WeaponFamily::Smg,
                "Rare",
                lvl,
                24.0,
                0.11,
                1.0,
                34,
                1.9,
                Some("shock"),
            );
            let shield = make_scaled_standin_shield(
                next_u64(),
                "Sanctuary Red-Vault Shield",
                "Hyperion",
                "Rare",
                lvl,
                84.0,
                Some("shock"),
            );
            let eridium = 1 + (next_u64() % 2) as u32;
            raw.push((LootPickupKind::Weapon { slot: Box::new(wep_a) }, None));
            raw.push((LootPickupKind::Weapon { slot: Box::new(wep_b) }, None));
            if gear_slot_allowed_for_map_and_stage(None, GearSlotKind::Shield, lvl) {
                raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
            } else {
                raw.push((
                    LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                    Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                ));
            }
            raw.push((LootPickupKind::Cash { amount: eridium }, Some(StaticPickupFlavor::EridiumBar)));
            raw.push((LootPickupKind::Ammo { family: WeaponFamily::Smg, amount: 24 }, None));
        }
        SanctuaryChestKind::MoxxiTipJar => {
            let element = if (next_u64() % 2) == 0 { "fire" } else { "corrosive" };
            let smg = make_scaled_standin_weapon(
                "Encore Lounge Elemental SMG",
                "Maliwan",
                WeaponFamily::Smg,
                "Rare",
                lvl,
                25.0,
                0.12,
                1.0,
                30,
                1.85,
                Some(element),
            );
            let cash = (((35.0 + (next_u64() % 35) as f64) * scale).round() as u32).max(15);
            raw.push((LootPickupKind::Weapon { slot: Box::new(smg) }, None));
            raw.push((LootPickupKind::Cash { amount: cash }, None));
            raw.push((LootPickupKind::Cash { amount: 1 }, Some(StaticPickupFlavor::EridiumBar)));
        }
        SanctuaryChestKind::CrimsonRaidersHq => {
            let rarity = if (next_u64() % 2) == 0 { "Epic" } else { "Rare" };
            let rifle = make_scaled_standin_weapon(
                "Raiders Command Rifle",
                "Dahl",
                WeaponFamily::AssaultRifle,
                rarity,
                lvl,
                28.0,
                0.13,
                1.0,
                28,
                1.95,
                Some("corrosive"),
            );
            let shield = make_scaled_standin_shield(
                next_u64(),
                "Raiders Bulwark Shield",
                "Anshin",
                "Rare",
                lvl,
                88.0,
                None,
            );
            let eridium = 2 + (next_u64() % 3) as u32;
            let eridium_flavor = if eridium >= 4 {
                StaticPickupFlavor::EridiumContainer
            } else {
                StaticPickupFlavor::EridiumBar
            };
            let cash = (((32.0 + (next_u64() % 28) as f64) * scale).round() as u32).max(15);
            raw.push((LootPickupKind::Weapon { slot: Box::new(rifle) }, None));
            if gear_slot_allowed_for_map_and_stage(None, GearSlotKind::Shield, lvl) {
                raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
            } else {
                raw.push((
                    LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                    Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                ));
            }
            raw.push((LootPickupKind::Cash { amount: eridium }, Some(eridium_flavor)));
            raw.push((LootPickupKind::Ammo { family: WeaponFamily::AssaultRifle, amount: 18 }, None));
            raw.push((LootPickupKind::Cash { amount: cash }, None));
        }
    }

    let total = raw.len();
    raw.into_iter()
        .enumerate()
        .map(|(i, (kind, flavor))| LootDropEntry {
            kind,
            flavor,
            scatter_velocity: radial_scatter_velocity(i, total, 130.0),
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------
// Procedural Level-Scaled Boss, Badass, Enemy & Weapon-Chest Loot Tables (UNVERIFIED host stand-in)
// ------------------------------------------------------------------------------------------------

/// Canonical rarity tiers for procedural enemy, chest, and boss loot rolls (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LootRarityTier {
    Common,
    Uncommon,
    Rare,
    Epic,
    Legendary,
}

impl LootRarityTier {
    pub const fn name(self) -> &'static str {
        match self {
            LootRarityTier::Common => "Common",
            LootRarityTier::Uncommon => "Uncommon",
            LootRarityTier::Rare => "Rare",
            LootRarityTier::Epic => "Epic",
            LootRarityTier::Legendary => "Legendary",
        }
    }

    pub const fn rank(self) -> u8 {
        match self {
            LootRarityTier::Common => 1,
            LootRarityTier::Uncommon => 2,
            LootRarityTier::Rare => 3,
            LootRarityTier::Epic => 4,
            LootRarityTier::Legendary => 5,
        }
    }

    /// Clean-room host damage/capacity multiplier per rarity tier (**UNVERIFIED**).
    pub const fn stat_multiplier(self) -> f64 {
        match self {
            LootRarityTier::Common => 1.00,
            LootRarityTier::Uncommon => 1.12,
            LootRarityTier::Rare => 1.25,
            LootRarityTier::Epic => 1.38,
            LootRarityTier::Legendary => 1.55,
        }
    }
}

/// Procedural loot pool categories covering early bosses, badasses, standard enemies, and weapon
/// chests (**UNVERIFIED** host stand-in; drop counts, weights, and signature archetypes are our own
/// clean-room approximation and are not confirmed in `Borderlands2.exe`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BossLootPoolKind {
    KnuckleDragger,
    BoomBewm,
    CaptainFlynt,
    BadassEnemy,
    StandardEnemy,
    WeaponChest,
}

impl BossLootPoolKind {
    pub const fn seed_salt(self) -> u64 {
        match self {
            BossLootPoolKind::KnuckleDragger => 0x4B4E_5543_4B4C_0001,
            BossLootPoolKind::BoomBewm => 0x424F_4F4D_4245_0002,
            BossLootPoolKind::CaptainFlynt => 0x4341_5054_464C_0003,
            BossLootPoolKind::BadassEnemy => 0x4241_4441_5353_0004,
            BossLootPoolKind::StandardEnemy => 0x5354_414E_4441_0005,
            BossLootPoolKind::WeaponChest => 0x5745_4150_4348_0006,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            BossLootPoolKind::KnuckleDragger => "Knuckle Dragger",
            BossLootPoolKind::BoomBewm => "Boom Bewm",
            BossLootPoolKind::CaptainFlynt => "Captain Flynt",
            BossLootPoolKind::BadassEnemy => "Badass Enemy",
            BossLootPoolKind::StandardEnemy => "Standard Enemy",
            BossLootPoolKind::WeaponChest => "Weapon Chest",
        }
    }

    pub const fn is_boss(self) -> bool {
        matches!(
            self,
            BossLootPoolKind::KnuckleDragger
                | BossLootPoolKind::BoomBewm
                | BossLootPoolKind::CaptainFlynt
        )
    }
}

/// Rolls a deterministic [`LootRarityTier`] weighted for `pool` (**UNVERIFIED** host drop rates):
/// - `StandardEnemy`: mostly Common (68%) / Uncommon (26%), low Rare (5%) / Epic (1%)
/// - `BadassEnemy`: boosted Uncommon (46%) / Rare (30%) / Epic (10%) / Legendary (2%)
/// - `WeaponChest`: guaranteed Uncommon+ (52% Uncommon, 32% Rare, 13% Epic, 3% Legendary)
/// - Boss pools: guaranteed Uncommon+ (38% Uncommon, 42% Rare, 16% Epic, 4% Legendary)
pub fn roll_rarity_for_pool(pool: BossLootPoolKind, rng_state: &mut u64) -> LootRarityTier {
    let r = next_rng_u64(rng_state) % 100;
    match pool {
        BossLootPoolKind::StandardEnemy => {
            if r < 68 {
                LootRarityTier::Common
            } else if r < 94 {
                LootRarityTier::Uncommon
            } else if r < 99 {
                LootRarityTier::Rare
            } else {
                LootRarityTier::Epic
            }
        }
        BossLootPoolKind::BadassEnemy => {
            if r < 12 {
                LootRarityTier::Common
            } else if r < 58 {
                LootRarityTier::Uncommon
            } else if r < 88 {
                LootRarityTier::Rare
            } else if r < 98 {
                LootRarityTier::Epic
            } else {
                LootRarityTier::Legendary
            }
        }
        BossLootPoolKind::WeaponChest => {
            if r < 52 {
                LootRarityTier::Uncommon
            } else if r < 84 {
                LootRarityTier::Rare
            } else if r < 97 {
                LootRarityTier::Epic
            } else {
                LootRarityTier::Legendary
            }
        }
        BossLootPoolKind::KnuckleDragger
        | BossLootPoolKind::BoomBewm
        | BossLootPoolKind::CaptainFlynt => {
            if r < 38 {
                LootRarityTier::Uncommon
            } else if r < 80 {
                LootRarityTier::Rare
            } else if r < 96 {
                LootRarityTier::Epic
            } else {
                LootRarityTier::Legendary
            }
        }
    }
}

fn roll_scaled_item_level(enemy_level: u32, rng_state: &mut u64) -> u32 {
    let hi = enemy_level.clamp(1, 80);
    let lo = hi.saturating_sub(1).max(1);
    let pick = next_rng_u64(rng_state) & 1;
    if lo == hi || pick == 1 {
        hi
    } else {
        lo
    }
}

/// Generates a level-scaled procedural [`LoadoutSlot`] with valid finite stats (`damage`,
/// `fire_interval` / `fire_rate`, `clip_size` / `mag_size`, `reload_time`, `spread_degrees` /
/// `card_accuracy`, `projectiles` / `pellet_count`, `card_element`, and a synchronized
/// `WeaponFiringProfile` built via `play::weapon_profiles`; **UNVERIFIED** host stand-in).
pub fn roll_procedural_weapon(
    level: u32,
    rarity: LootRarityTier,
    preferred_family: Option<WeaponFamily>,
    preferred_element: Option<&str>,
    rng_state: &mut u64,
) -> LoadoutSlot {
    let lvl = level.clamp(1, 80);
    let scale = bl2_level_scale(lvl) * rarity.stat_multiplier();

    let family = preferred_family.unwrap_or_else(|| {
        const POOL_FAMILIES: [WeaponFamily; 6] = [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ];
        POOL_FAMILIES[(next_rng_u64(rng_state) as usize) % POOL_FAMILIES.len()]
    });

    // Pick manufacturer consistent with family and requested element (clean-room brand traits).
    let elem_norm = preferred_element.map(|e| e.trim().to_ascii_lowercase());
    let manufacturer: &'static str = match elem_norm.as_deref() {
        Some("explosive") => "Torgue",
        Some("fire" | "shock" | "corrosive" | "slag") => match family {
            WeaponFamily::Pistol => {
                const M: [&str; 5] = ["Maliwan", "Dahl", "Vladof", "Hyperion", "Bandit"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::Smg => {
                const M: [&str; 5] = ["Maliwan", "Dahl", "Hyperion", "Tediore", "Bandit"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::AssaultRifle => {
                const M: [&str; 3] = ["Dahl", "Vladof", "Bandit"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::Shotgun => {
                const M: [&str; 3] = ["Hyperion", "Tediore", "Bandit"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::SniperRifle => {
                const M: [&str; 4] = ["Maliwan", "Dahl", "Vladof", "Hyperion"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::Launcher => {
                const M: [&str; 4] = ["Maliwan", "Vladof", "Tediore", "Bandit"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
        },
        _ => match family {
            WeaponFamily::Pistol => {
                const M: [&str; 8] = [
                    "Dahl", "Vladof", "Hyperion", "Maliwan", "Jakobs", "Tediore", "Bandit", "Torgue",
                ];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::Smg => {
                const M: [&str; 5] = ["Dahl", "Hyperion", "Maliwan", "Tediore", "Bandit"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::AssaultRifle => {
                const M: [&str; 5] = ["Dahl", "Vladof", "Jakobs", "Bandit", "Torgue"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::Shotgun => {
                const M: [&str; 5] = ["Hyperion", "Jakobs", "Tediore", "Bandit", "Torgue"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::SniperRifle => {
                const M: [&str; 5] = ["Dahl", "Vladof", "Hyperion", "Maliwan", "Jakobs"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
            WeaponFamily::Launcher => {
                const M: [&str; 5] = ["Vladof", "Maliwan", "Tediore", "Bandit", "Torgue"];
                M[(next_rng_u64(rng_state) as usize) % M.len()]
            }
        },
    };

    // Resolve element cleanly: Torgue is always Explosive, Jakobs is non-elemental, Maliwan is always elemental.
    let element: Option<&'static str> = if manufacturer == "Torgue" {
        Some("explosive")
    } else if manufacturer == "Jakobs" {
        None
    } else if let Some(ref req) = elem_norm {
        match req.as_str() {
            "fire" => Some("fire"),
            "shock" => Some("shock"),
            "corrosive" => Some("corrosive"),
            "slag" => Some("slag"),
            "explosive" => Some("explosive"),
            _ => None,
        }
    } else if manufacturer == "Maliwan" || (rarity.rank() >= 2 && (next_rng_u64(rng_state) % 100) < 35) {
        const ELEMS: [&str; 4] = ["fire", "shock", "corrosive", "slag"];
        Some(ELEMS[(next_rng_u64(rng_state) as usize) % ELEMS.len()])
    } else {
        None
    };

    // Base stats by weapon family (own-words procedural approximation, UNVERIFIED).
    let (base_dmg, base_interval, pellets, base_mag, base_reload, base_spread, range_uu): (
        f64,
        f64,
        f64,
        i32,
        f64,
        f64,
        f64,
    ) = match family {
        WeaponFamily::Pistol => (20.0, 0.21, 1.0, 14, 1.8, 1.5, 5200.0),
        WeaponFamily::Smg => (14.5, 0.11, 1.0, 28, 2.0, 2.3, 4600.0),
        WeaponFamily::AssaultRifle => (23.0, 0.14, 1.0, 26, 2.4, 2.0, 6200.0),
        WeaponFamily::Shotgun => (14.0, 0.68, 6.0, 6, 2.5, 5.8, 3400.0),
        WeaponFamily::SniperRifle => (52.0, 0.62, 1.0, 7, 3.0, 0.45, 11_000.0),
        WeaponFamily::Launcher => (110.0, 1.35, 1.0, 4, 3.8, 2.2, 8500.0),
    };

    // Manufacturer flavor adjustments (clean-room approximation, UNVERIFIED).
    let (dmg_m, int_m, mag_m, rel_m, spr_m, burst_count): (f64, f64, f64, f64, f64, i32) = match manufacturer {
        "Jakobs" => (1.28, 0.90, 0.72, 0.95, 0.80, 1),
        "Vladof" => (0.94, 0.78, 1.25, 1.05, 1.12, 0),
        "Dahl" => (0.98, 0.94, 1.05, 0.92, 0.85, 0),
        "Hyperion" => (0.96, 0.95, 1.08, 1.00, 0.78, 0),
        "Maliwan" => (0.95, 1.02, 0.95, 0.98, 0.90, 0),
        "Tediore" => (0.94, 0.98, 0.92, 0.68, 1.05, 0),
        "Bandit" => (0.92, 1.00, 1.55, 1.28, 1.18, 0),
        "Torgue" => (1.22, 1.18, 0.85, 1.15, 1.10, 0),
        _ => (1.0, 1.0, 1.0, 1.0, 1.0, 0),
    };

    // Slight deterministic per-roll variance (+/- 8%) so two drops aren't clones.
    let var_dmg = 0.92 + next_unit_f64(rng_state) * 0.16;
    let var_int = 0.94 + next_unit_f64(rng_state) * 0.12;
    let damage = (base_dmg * dmg_m * var_dmg * scale).max(1.0).round();
    let fire_interval = (base_interval * int_m * var_int).clamp(0.06, 2.4);
    let mag_size = ((f64::from(base_mag) * mag_m).round() as i32).max(2);
    let reload_time = (base_reload * rel_m).clamp(0.8, 4.8);
    let spread_degrees = (base_spread * spr_m).clamp(0.25, 8.5);

    let elem_prefix = match element {
        Some("fire") => "Thermal",
        Some("shock") => "Voltaic",
        Some("corrosive") => "Caustic",
        Some("slag") => "Amplifying",
        Some("explosive") => "Ordnance",
        _ => match rarity {
            LootRarityTier::Common => "Field",
            LootRarityTier::Uncommon => "Tactical",
            LootRarityTier::Rare => "Precision",
            LootRarityTier::Epic => "Vanguard",
            LootRarityTier::Legendary => "Apex",
        },
    };
    let family_noun = match family {
        WeaponFamily::Pistol => "Repeater",
        WeaponFamily::Smg => "Submachine Gun",
        WeaponFamily::AssaultRifle => "Carbine",
        WeaponFamily::Shotgun => "Scattergun",
        WeaponFamily::SniperRifle => "Longrifle",
        WeaponFamily::Launcher => "Rocket Tube",
    };
    let display_name = format!("{elem_prefix} {family_noun}");

    let mut stats = WeaponStats::new(damage, fire_interval, Some(pellets), Some(range_uu));
    stats.clip_size = Some(mag_size);
    stats.initial_clip = Some(mag_size);
    stats.reload_time = Some(reload_time);
    stats.spread_degrees = spread_degrees;
    stats.automatic_burst_count = burst_count;

    let mut slot = LoadoutSlot::new(
        display_name,
        manufacturer,
        family,
        rarity.name(),
        lvl,
        stats,
        GestaltParts::default(),
    );
    slot.card_accuracy = Some(accuracy_card_from_spread(spread_degrees));
    if let Some(elem) = element {
        slot.card_element = Some(elem.to_string());
        let maliwan_bonus = if manufacturer == "Maliwan" { 1.35 } else { 1.0 };
        if matches!(elem, "fire" | "shock" | "corrosive") {
            let status_dps = ((base_dmg * 0.48 * scale * maliwan_bonus) as f32).max(1.0).round();
            let status_chance = ((14.0 + f32::from(rarity.rank()) * 2.5) * maliwan_bonus as f32).clamp(8.0, 48.0);
            slot.card_status_dps = Some(status_dps);
            slot.card_status_chance = Some(status_chance);
        } else if elem == "slag" {
            let status_chance = ((18.0 + f32::from(rarity.rank()) * 3.0) * maliwan_bonus as f32).clamp(12.0, 55.0);
            slot.card_status_chance = Some(status_chance);
        }
    }
    let profile = fallback_firing_profile_for_slot(&slot);
    attach_firing_profile_to_slot(&mut slot, profile);
    slot
}

/// Builds a level-scaled procedural [`GearItem`] (`GearSlotKind::GrenadeMod`) scaled by BL2's
/// `1.13^(level - 1)` curve (**UNVERIFIED** host stand-in).
#[allow(clippy::too_many_arguments)]
pub fn make_scaled_grenade_mod(
    id_seed: u64,
    title: &str,
    manufacturer: &str,
    rarity: LootRarityTier,
    level: u32,
    base_damage: f64,
    blast_radius: f32,
    fuse_time: f32,
    element: Option<&str>,
    mirv_children: Option<u32>,
) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = bl2_level_scale(lvl) * rarity.stat_multiplier();
    let damage = ((base_damage * scale).max(15.0).round()) as f32;
    let radius = if blast_radius.is_finite() && blast_radius > 50.0 {
        blast_radius
    } else {
        420.0
    };
    let fuse = if fuse_time.is_finite() && fuse_time >= 0.0 {
        fuse_time.clamp(0.0, 4.0)
    } else {
        1.5
    };
    let monetary_value = ((48.0 * scale).round() as i32).max(12);
    let mut rows = vec![
        GearStatRow::new(
            "damage",
            "Grenade Damage",
            damage,
            format!("{}", damage as i32),
            0,
            Some(true),
        ),
        GearStatRow::new(
            "blastradius",
            "Blast Radius",
            radius,
            format!("{}", radius.round() as i32),
            0,
            Some(true),
        ),
        GearStatRow::new(
            "fusetime",
            "Fuse Time",
            fuse,
            fmt_f(f64::from(fuse), 1),
            1,
            Some(false),
        ),
    ];
    if let Some(children) = mirv_children.filter(|&c| c > 0) {
        rows.push(GearStatRow::new(
            "mirvchildren",
            "Child Grenades",
            children as f32,
            format!("x{children}"),
            0,
            Some(true),
        ));
    }
    let mut item = GearItem::new(
        (id_seed & 0x0FFF_FFFF) | 0x5000_0000,
        GearSlotKind::GrenadeMod,
        title,
        manufacturer,
        rarity.name(),
        lvl,
        monetary_value,
        rows,
        None,
    );
    if let Some(elem) = element {
        item = item.with_element(Some(elem.to_string()));
    }
    item
}

/// Builds the clean-room signature boss-pool drop archetype for `pool` at `enemy_level` (scaled by
/// `1.13^(level - 1)` with zero verbatim BL2 item names or quotes; **UNVERIFIED** host stand-in):
/// - `KnuckleDragger`: Legendary Dahl corrosive burst pistol archetype
/// - `BoomBewm`: Legendary Torgue explosive MIRV grenade mod archetype
/// - `CaptainFlynt`: Legendary Bandit fiery pistol archetype
/// - Non-boss pools: `None`
pub fn roll_boss_signature_drop(
    pool: BossLootPoolKind,
    enemy_level: u32,
    seed: u64,
) -> Option<(LootPickupKind, Option<StaticPickupFlavor>)> {
    let lvl = enemy_level.clamp(1, 80);
    let scale = bl2_level_scale(lvl) * LootRarityTier::Legendary.stat_multiplier();
    match pool {
        BossLootPoolKind::KnuckleDragger => {
            let spread = 1.1;
            let mut stats = WeaponStats::new(
                (26.0 * scale).max(1.0).round(),
                0.14,
                Some(1.0),
                Some(5600.0),
            );
            stats.clip_size = Some(18);
            stats.initial_clip = Some(18);
            stats.reload_time = Some(1.65);
            stats.spread_degrees = spread;
            stats.automatic_burst_count = 3;
            stats.burst_interval = 0.08;
            let mut slot = LoadoutSlot::new(
                "Caustic Sting Burst Pistol",
                "Dahl",
                WeaponFamily::Pistol,
                LootRarityTier::Legendary.name(),
                lvl,
                stats,
                GestaltParts::default(),
            );
            slot.card_accuracy = Some(accuracy_card_from_spread(spread));
            slot.card_element = Some("corrosive".to_string());
            slot.card_status_dps = Some(((19.0 * scale) as f32).max(1.0).round());
            slot.card_status_chance = Some(26.0);
            let profile = fallback_firing_profile_for_slot(&slot);
            attach_firing_profile_to_slot(&mut slot, profile);
            Some((LootPickupKind::Weapon { slot: Box::new(slot) }, None))
        }
        BossLootPoolKind::BoomBewm => {
            let mirv = make_scaled_grenade_mod(
                mix_u64(seed ^ pool.seed_salt()),
                "Double-Stage Cluster MIRV",
                "Torgue",
                LootRarityTier::Legendary,
                lvl,
                74.0,
                520.0,
                1.2,
                Some("explosive"),
                Some(8),
            );
            Some((LootPickupKind::Gear { item: Box::new(mirv) }, None))
        }
        BossLootPoolKind::CaptainFlynt => {
            let spread = 1.75;
            let mut stats = WeaponStats::new(
                (28.0 * scale).max(1.0).round(),
                0.17,
                Some(1.0),
                Some(5000.0),
            );
            stats.clip_size = Some(24);
            stats.initial_clip = Some(24);
            stats.reload_time = Some(2.0);
            stats.spread_degrees = spread;
            let mut slot = LoadoutSlot::new(
                "Ember Torch Repeater",
                "Bandit",
                WeaponFamily::Pistol,
                LootRarityTier::Legendary.name(),
                lvl,
                stats,
                GestaltParts::default(),
            );
            slot.card_accuracy = Some(accuracy_card_from_spread(spread));
            slot.card_element = Some("fire".to_string());
            slot.card_status_dps = Some(((22.0 * scale) as f32).max(1.0).round());
            slot.card_status_chance = Some(28.0);
            let profile = fallback_firing_profile_for_slot(&slot);
            attach_firing_profile_to_slot(&mut slot, profile);
            Some((LootPickupKind::Weapon { slot: Box::new(slot) }, None))
        }
        BossLootPoolKind::BadassEnemy
        | BossLootPoolKind::StandardEnemy
        | BossLootPoolKind::WeaponChest => None,
    }
}

/// Deterministic first-hour dedicated boss drop chance in percent (`0..=100`; **UNVERIFIED**
/// host tuning approximating BL2's ~10% dedicated legendary drop rate).
pub const FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT: u64 = 10;

/// Builds Sir Hammerlock's first-hour starter shield reward (Lv 2–3 Tediore/Anshin/Pangolin)
/// so the player's shield bar comes online in Liar's Berg (`SouthernShelf_P`; **UNVERIFIED**
/// clean-room stand-in with zero verbatim item names).
pub fn make_hammerlock_starter_shield(
    level: u32,
    manufacturer_index: u64,
    id_seed: u64,
) -> GearItem {
    let lvl = level.clamp(2, 3);
    let (manufacturer, title, base_capacity, recharge_ratio, delay) =
        match manufacturer_index % 3 {
            0 => ("Tediore", "Liar's Berg Quick-Charge Shield", 46.0_f64, 0.30_f64, 2.2_f32),
            1 => ("Anshin", "Liar's Berg Field Shield", 54.0_f64, 0.22_f64, 2.8_f32),
            _ => ("Pangolin", "Liar's Berg Heavy Shield", 64.0_f64, 0.18_f64, 3.3_f32),
        };
    let scale = bl2_level_scale(lvl);
    let capacity = ((base_capacity * scale).max(30.0).round()) as f32;
    let recharge_rate = ((base_capacity * recharge_ratio * scale).max(6.0).round()) as f32;
    let monetary_value = ((36.0 * scale).round() as i32).max(12);
    let visual = GearVisualSpec::default_for_gear(GearSlotKind::Shield, manufacturer, "Common");
    let mut item = GearItem::new(
        (id_seed & 0x0FFF_FFFF) | 0x4100_0000,
        GearSlotKind::Shield,
        title,
        manufacturer,
        "Common",
        lvl,
        monetary_value,
        vec![
            GearStatRow::new("capacity", "Capacity", capacity, format!("{}", capacity as i32), 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", recharge_rate, format!("{}", recharge_rate as i32), 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", delay, fmt_f(f64::from(delay), 1), 1, Some(false)),
        ],
        None,
    );
    item.visual = visual;
    item
}

/// Builds the unique (`Rare` / Blue) Bandit incendiary pistol archetype guaranteed on the player's
/// first kill of Captain Flynt in `SouthernShelf_P` (own-words stand-in; **UNVERIFIED**).
fn make_flynt_first_kill_incendiary_pistol(enemy_level: u32) -> LoadoutSlot {
    let lvl = enemy_level.clamp(1, 80);
    let scale = bl2_level_scale(lvl) * LootRarityTier::Rare.stat_multiplier();
    let spread = 1.8;
    let mut stats = WeaponStats::new((24.0 * scale).max(1.0).round(), 0.19, Some(1.0), Some(5000.0));
    stats.clip_size = Some(22);
    stats.initial_clip = Some(22);
    stats.reload_time = Some(2.05);
    stats.spread_degrees = spread;
    let mut slot = LoadoutSlot::new(
        "Captains Ember Repeater",
        "Bandit",
        WeaponFamily::Pistol,
        LootRarityTier::Rare.name(),
        lvl,
        stats,
        GestaltParts::default(),
    );
    slot.card_accuracy = Some(accuracy_card_from_spread(spread));
    slot.card_element = Some("fire".to_string());
    slot.card_status_dps = Some(((16.0 * scale) as f32).max(1.0).round());
    slot.card_status_chance = Some(25.0);
    let profile = fallback_firing_profile_for_slot(&slot);
    attach_firing_profile_to_slot(&mut slot, profile);
    slot
}

/// Rolls a first-hour campaign boss loot burst with explicit `first_kill` semantics and
/// [`FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT`] (10%, **UNVERIFIED**):
/// - `KnuckleDragger` (`Glacial_P`): guaranteed starter pistol + ammo/cash/health fountain (never drops
///   shields on `Glacial_P`) + 10% dedicated legendary corrosive Dahl burst pistol archetype.
/// - `BoomBewm` (`SouthernShelf_P`): guaranteed first grenade mod (even below cooked `Gamestage_07`) +
///   real [`LootPickupKind::Grenade`] pickup + ammo/cash fountain + 10% dedicated legendary Torgue MIRV
///   grenade mod archetype.
/// - `CaptainFlynt` (`SouthernShelf_P`): guaranteed unique (`Rare` / Blue) Bandit incendiary pistol
///   archetype on `first_kill == true` (10% on repeat kills) + chest-tier weapon/ammo/cash/Eridium fountain.
/// - Non-boss pools delegate to [`roll_boss_pool_drops`].
pub fn roll_first_hour_boss_drops(
    pool: BossLootPoolKind,
    enemy_level: u32,
    first_kill: bool,
    seed: u64,
) -> Vec<LootDropEntry> {
    if !pool.is_boss() {
        return roll_boss_pool_drops(pool, enemy_level, seed);
    }
    let lvl = enemy_level.clamp(1, 80);
    let scale = bl2_level_scale(lvl);
    let mut rng = mix_u64(seed ^ pool.seed_salt() ^ 0xF157_4800_0000_0001);

    let cash_drop = |rng: &mut u64, base: f64, span: u64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let jitter = (next_rng_u64(rng) % span.max(1)) as f64;
        let amount = (((base + jitter) * scale).round() as u32).max(5);
        (LootPickupKind::Cash { amount }, Some(StaticPickupFlavor::CashStack))
    };
    let health_drop = |lvl_scale: f64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let hp = ((22.0 * lvl_scale).round() as f32).clamp(20.0, 250_000.0);
        (LootPickupKind::Health { amount: hp }, Some(StaticPickupFlavor::HealthVial))
    };

    let mut raw: Vec<(LootPickupKind, Option<StaticPickupFlavor>)> = Vec::new();
    match pool {
        BossLootPoolKind::KnuckleDragger => {
            let starter_rarity = if (next_rng_u64(&mut rng) % 100) < 45 {
                LootRarityTier::Uncommon
            } else {
                LootRarityTier::Common
            };
            let starter_wep = roll_procedural_weapon(
                lvl,
                starter_rarity,
                Some(WeaponFamily::Pistol),
                None,
                &mut rng,
            );
            raw.push((LootPickupKind::Weapon { slot: Box::new(starter_wep) }, None));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push(cash_drop(&mut rng, 18.0, 16));
            raw.push(health_drop(scale));
            if (next_rng_u64(&mut rng) % 100) < FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT
                && let Some(sig) = roll_boss_signature_drop(pool, lvl, next_rng_u64(&mut rng))
            {
                raw.push(sig);
            }
        }
        BossLootPoolKind::BoomBewm => {
            let gren_rarity = if (next_rng_u64(&mut rng) % 100) < 35 {
                LootRarityTier::Rare
            } else {
                LootRarityTier::Uncommon
            };
            let mut starter_gren = make_scaled_grenade_mod(
                next_rng_u64(&mut rng), "Artillery Frag Grenade", "Torgue", gren_rarity, lvl,
                56.0, 440.0, 1.4, Some("explosive"), Some(4),
            );
            starter_gren.visual =
                GearVisualSpec::default_for_gear(GearSlotKind::GrenadeMod, "Torgue", gren_rarity.name());
            raw.push((
                LootPickupKind::Gear {
                    item: Box::new(starter_gren),
                },
                None,
            ));
            raw.push((
                LootPickupKind::Grenade { amount: 2 },
                Some(StaticPickupFlavor::GrenadePickup),
            ));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Shotgun, amount: 8 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Shotgun)),
            ));
            raw.push(cash_drop(&mut rng, 24.0, 22));
            raw.push(cash_drop(&mut rng, 16.0, 14));
            if (next_rng_u64(&mut rng) % 100) < FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT
                && let Some(sig) = roll_boss_signature_drop(pool, lvl, next_rng_u64(&mut rng))
            {
                raw.push(sig);
            }
        }
        BossLootPoolKind::CaptainFlynt => {
            let chest_rarity = roll_rarity_for_pool(BossLootPoolKind::WeaponChest, &mut rng);
            let chest_wep = roll_procedural_weapon(lvl, chest_rarity, None, None, &mut rng);
            raw.push((LootPickupKind::Weapon { slot: Box::new(chest_wep) }, None));
            let drop_unique = first_kill
                || (next_rng_u64(&mut rng) % 100) < FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT;
            if drop_unique {
                let unique_pistol = make_flynt_first_kill_incendiary_pistol(lvl);
                raw.push((
                    LootPickupKind::Weapon {
                        slot: Box::new(unique_pistol),
                    },
                    None,
                ));
            }
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Smg, amount: 24 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Smg)),
            ));
            raw.push(cash_drop(&mut rng, 28.0, 24));
            raw.push((
                LootPickupKind::Eridium { amount: 2 },
                Some(StaticPickupFlavor::EridiumBar),
            ));
        }
        _ => {
            // Non-exhaustive fallback: emit a bounded procedural weapon, ammo, and cash burst.
            let rarity = roll_rarity_for_pool(pool, &mut rng);
            let wep = roll_procedural_weapon(lvl, rarity, None, None, &mut rng);
            raw.push((LootPickupKind::Weapon { slot: Box::new(wep) }, None));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push(cash_drop(&mut rng, 14.0, 16));
        }
    }

    let total = raw.len();
    raw.into_iter()
        .enumerate()
        .map(|(i, (kind, flavor))| LootDropEntry {
            kind,
            flavor,
            scatter_velocity: compute_fountain_velocity(i, total, 0.0, &mut rng),
        })
        .collect()
}

/// Rolls a complete procedural, level-scaled loot table burst for `pool` at `enemy_level` using
/// deterministic `seed` and fountain scatter velocities (**UNVERIFIED** host stand-in).
///
/// - Item levels scale cleanly within `enemy_level.saturating_sub(1).max(1)..=enemy_level.clamp(1, 80)`
///   with BL2's `1.13^(level - 1)` damage/capacity/cash curve.
/// - RNG item selection is keyed on `(pool, seed)` independent of `enemy_level`, ensuring strict
///   monotonic stat scaling when evaluating the same `(pool, seed)` across rising levels.
pub fn roll_boss_pool_drops(
    pool: BossLootPoolKind,
    enemy_level: u32,
    seed: u64,
) -> Vec<LootDropEntry> {
    let lvl = enemy_level.clamp(1, 80);
    let scale = bl2_level_scale(lvl);
    let mut rng = mix_u64(seed ^ pool.seed_salt());

    let ammo_drop = |rng: &mut u64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let (family, amount) = match next_rng_u64(rng) % 4 {
            0 => (WeaponFamily::Pistol, 18),
            1 => (WeaponFamily::Smg, 24),
            2 => (WeaponFamily::AssaultRifle, 18),
            _ => (WeaponFamily::Shotgun, 8),
        };
        (
            LootPickupKind::Ammo { family, amount },
            Some(StaticPickupFlavor::AmmoBox(family)),
        )
    };
    let cash_drop = |rng: &mut u64, base: f64, span: u64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let jitter = (next_rng_u64(rng) % span.max(1)) as f64;
        let amount = (((base + jitter) * scale).round() as u32).max(5);
        (LootPickupKind::Cash { amount }, Some(StaticPickupFlavor::CashStack))
    };
    let health_drop = |lvl_scale: f64| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let hp = ((22.0 * lvl_scale).round() as f32).clamp(20.0, 250_000.0);
        (LootPickupKind::Health { amount: hp }, Some(StaticPickupFlavor::HealthVial))
    };
    let eridium_drop = |bars: u32| -> (LootPickupKind, Option<StaticPickupFlavor>) {
        let clamped = bars.max(1);
        let flavor = if clamped >= 4 {
            StaticPickupFlavor::EridiumContainer
        } else {
            StaticPickupFlavor::EridiumBar
        };
        (LootPickupKind::Cash { amount: clamped }, Some(flavor))
    };

    let mut raw: Vec<(LootPickupKind, Option<StaticPickupFlavor>)> = Vec::new();
    let allow_shield = gear_slot_allowed_for_map_and_stage(None, GearSlotKind::Shield, lvl);
    let allow_grenade = gear_slot_allowed_for_map_and_stage(None, GearSlotKind::GrenadeMod, lvl);

    match pool {
        BossLootPoolKind::StandardEnemy => {
            let first = next_rng_u64(&mut rng) % 100;
            if first < 45 {
                raw.push(cash_drop(&mut rng, 8.0, 12));
            } else if first < 85 {
                raw.push(ammo_drop(&mut rng));
            } else {
                raw.push(health_drop(scale));
            }
            if (next_rng_u64(&mut rng) % 100) < 45 {
                let second = next_rng_u64(&mut rng) % 100;
                if second < 50 {
                    raw.push(ammo_drop(&mut rng));
                } else if second < 80 {
                    raw.push(cash_drop(&mut rng, 6.0, 10));
                } else {
                    raw.push(health_drop(scale));
                }
            }
            if (next_rng_u64(&mut rng) % 100) < 25 {
                let rarity = roll_rarity_for_pool(pool, &mut rng);
                let item_lvl = roll_scaled_item_level(lvl, &mut rng);
                if (next_rng_u64(&mut rng) % 100) < 70 || !allow_shield {
                    let wep = roll_procedural_weapon(item_lvl, rarity, None, None, &mut rng);
                    raw.push((LootPickupKind::Weapon { slot: Box::new(wep) }, None));
                } else {
                    let shield = make_scaled_standin_shield(
                        next_rng_u64(&mut rng),
                        "Frontier Patrol Shield",
                        "Anshin",
                        rarity.name(),
                        item_lvl,
                        56.0 * rarity.stat_multiplier(),
                        None,
                    );
                    raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
                }
            }
        }
        BossLootPoolKind::BadassEnemy => {
            raw.push(cash_drop(&mut rng, 18.0, 22));
            raw.push(ammo_drop(&mut rng));
            if (next_rng_u64(&mut rng) % 100) < 55 {
                if (next_rng_u64(&mut rng) % 4) == 0 {
                    raw.push(eridium_drop(1));
                } else {
                    raw.push(health_drop(scale));
                }
            }
            let rarity_a = roll_rarity_for_pool(pool, &mut rng);
            let wep = roll_procedural_weapon(lvl, rarity_a, None, None, &mut rng);
            raw.push((LootPickupKind::Weapon { slot: Box::new(wep) }, None));
            if (next_rng_u64(&mut rng) % 100) < 35 {
                let rarity_b = roll_rarity_for_pool(pool, &mut rng);
                let item_lvl = roll_scaled_item_level(lvl, &mut rng);
                if (next_rng_u64(&mut rng) & 1) == 0 {
                    if allow_shield {
                        let shield = make_scaled_standin_shield(
                            next_rng_u64(&mut rng),
                            "Badass Vanguard Shield",
                            "Pangolin",
                            rarity_b.name(),
                            item_lvl,
                            68.0 * rarity_b.stat_multiplier(),
                            None,
                        );
                        raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
                    } else {
                        raw.push(ammo_drop(&mut rng));
                    }
                } else if allow_grenade {
                    let gren = make_scaled_grenade_mod(
                        next_rng_u64(&mut rng),
                        "Lobbed Shrapnel Grenade",
                        "Tediore",
                        rarity_b,
                        item_lvl,
                        52.0,
                        420.0,
                        1.4,
                        Some("explosive"),
                        None,
                    );
                    raw.push((LootPickupKind::Gear { item: Box::new(gren) }, None));
                } else {
                    raw.push(ammo_drop(&mut rng));
                }
            }
        }
        BossLootPoolKind::WeaponChest => {
            let rarity_a = roll_rarity_for_pool(pool, &mut rng);
            let wep_a = roll_procedural_weapon(lvl, rarity_a, None, None, &mut rng);
            raw.push((LootPickupKind::Weapon { slot: Box::new(wep_a) }, None));

            let rarity_b = roll_rarity_for_pool(pool, &mut rng);
            let item_lvl_b = roll_scaled_item_level(lvl, &mut rng);
            let second_kind = next_rng_u64(&mut rng) % 3;
            if second_kind == 0 || (second_kind == 1 && !allow_shield) || (second_kind == 2 && !allow_grenade) {
                let wep_b = roll_procedural_weapon(item_lvl_b, rarity_b, None, None, &mut rng);
                raw.push((LootPickupKind::Weapon { slot: Box::new(wep_b) }, None));
            } else if second_kind == 1 {
                let shield = make_scaled_standin_shield(
                    next_rng_u64(&mut rng),
                    "Vault Guard Shield",
                    "Hyperion",
                    rarity_b.name(),
                    item_lvl_b,
                    70.0 * rarity_b.stat_multiplier(),
                    None,
                );
                raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
            } else {
                let gren = make_scaled_grenade_mod(
                    next_rng_u64(&mut rng),
                    "Impact Blast Grenade",
                    "Vladof",
                    rarity_b,
                    item_lvl_b,
                    54.0,
                    400.0,
                    1.3,
                    Some("explosive"),
                    None,
                );
                raw.push((LootPickupKind::Gear { item: Box::new(gren) }, None));
            }
            raw.push(ammo_drop(&mut rng));
            if (next_rng_u64(&mut rng) & 1) == 0 {
                raw.push(cash_drop(&mut rng, 20.0, 24));
            }
        }
        BossLootPoolKind::KnuckleDragger => {
            let primary_rarity = roll_rarity_for_pool(pool, &mut rng);
            let primary_wep = roll_procedural_weapon(
                lvl,
                primary_rarity,
                Some(WeaponFamily::Pistol),
                None,
                &mut rng,
            );
            let gear_rarity = roll_rarity_for_pool(pool, &mut rng);
            let gear_lvl = roll_scaled_item_level(lvl, &mut rng);
            let shield_seed = next_rng_u64(&mut rng);
            raw.push((LootPickupKind::Weapon { slot: Box::new(primary_wep) }, None));
            if allow_shield {
                let shield = make_scaled_standin_shield(
                    shield_seed,
                    "Frostbite Bulwark Shield",
                    "Anshin",
                    gear_rarity.name(),
                    gear_lvl,
                    64.0 * gear_rarity.stat_multiplier(),
                    None,
                );
                raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
            } else {
                raw.push((
                    LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                    Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                ));
            }
            raw.push(cash_drop(&mut rng, 22.0, 20));
            raw.push(cash_drop(&mut rng, 14.0, 16));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push(ammo_drop(&mut rng));
            raw.push(health_drop(scale));
            if (next_rng_u64(&mut rng) % 100) < BOSS_SIGNATURE_DROP_CHANCE_PCT
                && let Some(sig) = roll_boss_signature_drop(pool, lvl, next_rng_u64(&mut rng))
            {
                raw.push(sig);
            }
        }
        BossLootPoolKind::BoomBewm => {
            let primary_rarity = roll_rarity_for_pool(pool, &mut rng);
            let primary_family = if (next_rng_u64(&mut rng) & 1) == 0 {
                WeaponFamily::Shotgun
            } else {
                WeaponFamily::Pistol
            };
            let primary_wep = roll_procedural_weapon(
                lvl,
                primary_rarity,
                Some(primary_family),
                Some("explosive"),
                &mut rng,
            );
            let gear_rarity = roll_rarity_for_pool(pool, &mut rng);
            let gear_lvl = roll_scaled_item_level(lvl, &mut rng);
            let gren_seed = next_rng_u64(&mut rng);
            let eridium_bars = 1 + (next_rng_u64(&mut rng) % 2) as u32;
            raw.push((LootPickupKind::Weapon { slot: Box::new(primary_wep) }, None));
            if allow_grenade {
                let gren = make_scaled_grenade_mod(
                    gren_seed, "Artillery Frag Grenade", "Torgue", gear_rarity, gear_lvl,
                    58.0, 450.0, 1.4, Some("explosive"), Some(4),
                );
                raw.push((LootPickupKind::Gear { item: Box::new(gren) }, None));
            } else {
                raw.push((
                    LootPickupKind::Ammo { family: WeaponFamily::Shotgun, amount: 8 },
                    Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Shotgun)),
                ));
            }
            raw.push(cash_drop(&mut rng, 26.0, 24));
            raw.push(cash_drop(&mut rng, 18.0, 16));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Shotgun, amount: 8 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Shotgun)),
            ));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Launcher, amount: 2 },
                Some(StaticPickupFlavor::GrenadePickup),
            ));
            raw.push(eridium_drop(eridium_bars));
            if (next_rng_u64(&mut rng) % 100) < BOSS_SIGNATURE_DROP_CHANCE_PCT
                && allow_grenade
                && let Some(sig) = roll_boss_signature_drop(pool, lvl, next_rng_u64(&mut rng))
            {
                raw.push(sig);
            }
        }
        BossLootPoolKind::CaptainFlynt => {
            let primary_rarity = roll_rarity_for_pool(pool, &mut rng);
            let primary_wep = roll_procedural_weapon(
                lvl,
                primary_rarity,
                Some(WeaponFamily::Pistol),
                Some("fire"),
                &mut rng,
            );
            let gear_rarity = roll_rarity_for_pool(pool, &mut rng);
            let gear_lvl = roll_scaled_item_level(lvl, &mut rng);
            let shield_seed = next_rng_u64(&mut rng);
            let eridium_bars = 2 + (next_rng_u64(&mut rng) % 3) as u32;
            raw.push((LootPickupKind::Weapon { slot: Box::new(primary_wep) }, None));
            if allow_shield {
                let shield = make_scaled_standin_shield(
                    shield_seed,
                    "Flameproof Deck Shield",
                    "Maliwan",
                    gear_rarity.name(),
                    gear_lvl,
                    76.0 * gear_rarity.stat_multiplier(),
                    Some("fire"),
                );
                raw.push((LootPickupKind::Gear { item: Box::new(shield) }, None));
            } else {
                raw.push((
                    LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                    Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
                ));
            }
            raw.push(cash_drop(&mut rng, 30.0, 28));
            raw.push(cash_drop(&mut rng, 20.0, 20));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            ));
            raw.push((
                LootPickupKind::Ammo { family: WeaponFamily::Smg, amount: 24 },
                Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Smg)),
            ));
            raw.push(eridium_drop(eridium_bars));
            if (next_rng_u64(&mut rng) % 100) < BOSS_SIGNATURE_DROP_CHANCE_PCT
                && let Some(sig) = roll_boss_signature_drop(pool, lvl, next_rng_u64(&mut rng))
            {
                raw.push(sig);
            }
        }
    }

    let total = raw.len();
    raw.into_iter()
        .enumerate()
        .map(|(i, (kind, flavor))| LootDropEntry {
            kind,
            flavor,
            scatter_velocity: compute_fountain_velocity(i, total, 0.0, &mut rng),
        })
        .collect()
}

/// Validates that a rolled weapon [`LoadoutSlot`] carries valid, finite stats (`damage`,
/// `fire_rate` via `fire_interval`, `mag_size` via `clip_size`, `reload_time`, `accuracy` /
/// `spread_degrees`, `pellet_count` via `projectiles`, and matching `element` / `firing_profile`)
/// consistent with `play::weapon_profiles`.
pub fn validate_rolled_weapon_slot(slot: &LoadoutSlot) -> Result<(), &'static str> {
    let ws = &slot.stats;
    if !ws.damage.is_finite() || ws.damage <= 0.0 {
        return Err("damage must be finite and positive");
    }
    if !ws.fire_interval.is_finite() || ws.fire_interval <= 0.0 {
        return Err("fire_interval must be finite and positive");
    }
    let fire_rate = 1.0 / ws.fire_interval;
    if !fire_rate.is_finite() || fire_rate <= 0.0 {
        return Err("fire_rate must be finite and positive");
    }
    match ws.clip_size {
        Some(mag) if mag >= 1 => {}
        _ => return Err("mag_size (clip_size) must be >= 1"),
    }
    match ws.reload_time {
        Some(rt) if rt.is_finite() && rt > 0.0 => {}
        _ => return Err("reload_time must be finite and positive"),
    }
    if !ws.spread_degrees.is_finite() || ws.spread_degrees < 0.0 {
        return Err("spread_degrees must be finite and non-negative");
    }
    match slot.card_accuracy {
        Some(acc) if acc.is_finite() && (0.0..=100.0).contains(&acc) => {}
        _ => return Err("card_accuracy must be present and finite in 0..=100"),
    }
    match ws.projectiles {
        Some(p) if p.is_finite() && p >= 1.0 => {}
        _ => return Err("pellet_count (projectiles) must be finite and >= 1"),
    }
    let expected_elem = slot
        .card_element
        .as_deref()
        .map(DamageElement::from_str_lossy)
        .unwrap_or(DamageElement::Normal);
    let fp = &ws.firing_profile;
    if fp.element != expected_elem {
        return Err("firing_profile element does not match card_element");
    }
    if !fp.speed_uu_s.is_finite()
        || fp.speed_uu_s < 0.0
        || !fp.air_friction.is_finite()
        || !fp.gravity_scale.is_finite()
        || fp.gravity_scale < 0.0
        || !fp.acceleration_uu_s2.iter().all(|c| c.is_finite())
        || !fp.trace_extent_uu.is_finite()
        || fp.trace_extent_uu < 0.0
        || !fp.max_range_uu.is_finite()
        || fp.max_range_uu <= 0.0
        || !fp.max_lifetime_s.is_finite()
        || fp.max_lifetime_s <= 0.0
        || !fp.reload_complete_percent.is_finite()
        || !(0.0..=1.0).contains(&fp.reload_complete_percent)
        || fp.reload_complete_percent <= 0.0
    {
        return Err("firing_profile contains invalid or non-finite parameters");
    }
    if let Some(st) = fp.status
        && (!st.dps.is_finite()
            || st.dps < 0.0
            || !st.duration_s.is_finite()
            || st.duration_s <= 0.0
            || !st.base_chance.is_finite()
            || !(0.0..=1.0).contains(&st.base_chance))
    {
        return Err("firing_profile status spec contains invalid parameters");
    }
    if let Some(sp) = fp.impact_splash
        && (!sp.radius.is_finite()
            || sp.radius <= 0.0
            || !sp.damage_scale.is_finite()
            || sp.damage_scale < 0.0
            || !sp.momentum.is_finite()
            || sp.momentum < 0.0)
    {
        return Err("firing_profile impact_splash spec contains invalid parameters");
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Wave 15B: First-Hour Dedicated Boss Drop Table (UNVERIFIED clean-room stand-in)
// ------------------------------------------------------------------------------------------------

/// Iconic first-hour campaign bosses with dedicated clean-room drop archetypes (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FirstHourBossId {
    KnuckleDragger,
    BoomBewm,
    CaptainFlynt,
    Midgemong,
    SavageLee,
    Boll,
    DocMercy,
}

impl FirstHourBossId {
    pub const ALL: [Self; 7] = [
        Self::KnuckleDragger,
        Self::BoomBewm,
        Self::CaptainFlynt,
        Self::Midgemong,
        Self::SavageLee,
        Self::Boll,
        Self::DocMercy,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::KnuckleDragger => "Knuckle Dragger",
            Self::BoomBewm => "Boom Bewm",
            Self::CaptainFlynt => "Captain Flynt",
            Self::Midgemong => "Midgemong",
            Self::SavageLee => "Savage Lee",
            Self::Boll => "Boll",
            Self::DocMercy => "Doc Mercy",
        }
    }

    pub const fn seed_salt(self) -> u64 {
        match self {
            Self::KnuckleDragger => 0x15B0_0001,
            Self::BoomBewm => 0x15B0_0002,
            Self::CaptainFlynt => 0x15B0_0003,
            Self::Midgemong => 0x15B0_0004,
            Self::SavageLee => 0x15B0_0005,
            Self::Boll => 0x15B0_0006,
            Self::DocMercy => 0x15B0_0007,
        }
    }
}

/// Rarity badge for first-hour dedicated boss drops (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DedicatedRarityBadge {
    Unique,
    Legendary,
}

impl DedicatedRarityBadge {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Unique => "Unique",
            Self::Legendary => "Legendary",
        }
    }

    pub const fn tier(self) -> LootRarityTier {
        match self {
            Self::Unique => LootRarityTier::Rare,
            Self::Legendary => LootRarityTier::Legendary,
        }
    }
}

/// Clean-room special-trait flag describing a dedicated boss drop's behavior (own-words, no
/// verbatim red-text quotes; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BossSpecialTrait {
    CorrosiveBurst,
    DoubleMirv,
    DelayedShockOrb,
    GuaranteedStoryFire,
    RocketAssaultRifle,
    MultiPelletExplosive,
    HighVelocityImpact,
    InfiniteMagazine,
}

impl BossSpecialTrait {
    pub const fn summary(self) -> &'static str {
        match self {
            Self::CorrosiveBurst => "Dahl corrosive burst-fire pistol archetype",
            Self::DoubleMirv => "Torgue double-stage MIRV explosive grenade mod archetype",
            Self::DelayedShockOrb => "Maliwan shock delayed-orb pistol archetype",
            Self::GuaranteedStoryFire => "Bandit incendiary pistol guaranteed story drop archetype",
            Self::RocketAssaultRifle => "Torgue rocket-launching assault rifle archetype",
            Self::MultiPelletExplosive => "Torgue multi-pellet explosive pistol archetype",
            Self::HighVelocityImpact => "Tediore high-velocity direct-impact grenade mod archetype",
            Self::InfiniteMagazine => "Vladof non-depleting magazine pistol archetype",
        }
    }
}

/// Typed result of a deterministic first-hour dedicated boss drop roll (**UNVERIFIED**).
#[derive(Debug, Clone)]
pub struct FirstHourDedicatedDrop {
    pub boss: FirstHourBossId,
    pub archetype_tag: &'static str,
    pub level: u32,
    pub rarity: DedicatedRarityBadge,
    pub trait_flag: BossSpecialTrait,
    pub guaranteed_first_kill: bool,
    pub drop: LootPickupKind,
}

#[allow(clippy::too_many_arguments)]
fn build_dedicated_weapon_drop(
    boss: FirstHourBossId,
    archetype_tag: &'static str,
    title: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity: DedicatedRarityBadge,
    trait_flag: BossSpecialTrait,
    guaranteed_first_kill: bool,
    level: u32,
    base_dmg: f64,
    fire_interval: f64,
    pellets: f64,
    clip_size: i32,
    reload_time: f64,
    spread: f64,
    burst_count: i32,
    element: Option<&str>,
) -> FirstHourDedicatedDrop {
    let lvl = level.clamp(1, 80);
    let tier = rarity.tier();
    let scale = bl2_level_scale(lvl) * tier.stat_multiplier();
    let mut stats = WeaponStats::new((base_dmg * scale).max(1.0).round(), fire_interval, Some(pellets), Some(5400.0));
    stats.clip_size = Some(clip_size);
    stats.initial_clip = Some(clip_size);
    stats.reload_time = Some(reload_time);
    stats.spread_degrees = spread;
    stats.automatic_burst_count = burst_count;
    if burst_count > 1 {
        stats.burst_interval = 0.08;
    }
    let mut slot = LoadoutSlot::new(title, manufacturer, family, tier.name(), lvl, stats, GestaltParts::default());
    slot.card_accuracy = Some(accuracy_card_from_spread(spread));
    if let Some(elem) = element {
        slot.card_element = Some(elem.to_string());
        if matches!(elem, "fire" | "shock" | "corrosive") {
            slot.card_status_dps = Some(((base_dmg * 0.55 * scale) as f32).max(1.0).round());
            slot.card_status_chance = Some(26.0);
        }
    }
    let profile = fallback_firing_profile_for_slot(&slot);
    attach_firing_profile_to_slot(&mut slot, profile);
    FirstHourDedicatedDrop {
        boss,
        archetype_tag,
        level: lvl,
        rarity,
        trait_flag,
        guaranteed_first_kill,
        drop: LootPickupKind::Weapon { slot: Box::new(slot) },
    }
}

/// Deterministic seeded roll for the dedicated boss drop pool of each first-hour campaign boss
/// (`KnuckleDragger`, `BoomBewm`, `CaptainFlynt`, `Midgemong`, `SavageLee`, `Boll`, `DocMercy`;
/// **UNVERIFIED** clean-room stand-in). Level is strictly clamped to `1..=80`.
pub fn roll_first_hour_boss_dedicated_drop(
    boss_id: FirstHourBossId,
    level: u32,
    seed: u64,
) -> FirstHourDedicatedDrop {
    let lvl = level.clamp(1, 80);
    let roll = mix_u64(seed ^ boss_id.seed_salt() ^ u64::from(lvl));
    match boss_id {
        FirstHourBossId::KnuckleDragger => build_dedicated_weapon_drop(
            boss_id, "hornet", "Caustic Sting Burst Pistol", "Dahl", WeaponFamily::Pistol,
            DedicatedRarityBadge::Legendary, BossSpecialTrait::CorrosiveBurst, false,
            lvl, 26.0, 0.14, 1.0, 18, 1.65, 1.1, 3, Some("corrosive"),
        ),
        FirstHourBossId::BoomBewm => FirstHourDedicatedDrop {
            boss: boss_id,
            archetype_tag: "bonus_package",
            level: lvl,
            rarity: DedicatedRarityBadge::Legendary,
            trait_flag: BossSpecialTrait::DoubleMirv,
            guaranteed_first_kill: false,
            drop: LootPickupKind::Gear {
                item: Box::new(make_scaled_grenade_mod(
                    roll, "Double-Stage Cluster MIRV", "Torgue", LootRarityTier::Legendary,
                    lvl, 74.0, 520.0, 1.2, Some("explosive"), Some(8),
                )),
            },
        },
        FirstHourBossId::CaptainFlynt => {
            if (roll & 1) == 0 {
                build_dedicated_weapon_drop(
                    boss_id, "tinderbox", "Captains Ember Repeater", "Bandit", WeaponFamily::Pistol,
                    DedicatedRarityBadge::Unique, BossSpecialTrait::GuaranteedStoryFire, true,
                    lvl, 24.0, 0.19, 1.0, 22, 2.05, 1.8, 0, Some("fire"),
                )
            } else {
                build_dedicated_weapon_drop(
                    boss_id, "thunderball_fists", "Voltaic Orb Repeater", "Maliwan", WeaponFamily::Pistol,
                    DedicatedRarityBadge::Legendary, BossSpecialTrait::DelayedShockOrb, false,
                    lvl, 30.0, 0.24, 1.0, 12, 1.9, 1.3, 0, Some("shock"),
                )
            }
        }
        FirstHourBossId::Midgemong => build_dedicated_weapon_drop(
            boss_id, "kerblaster", "Rocket-Core Assault Carbine", "Torgue", WeaponFamily::AssaultRifle,
            DedicatedRarityBadge::Legendary, BossSpecialTrait::RocketAssaultRifle, false,
            lvl, 38.0, 0.28, 1.0, 16, 2.7, 2.4, 0, Some("explosive"),
        ),
        FirstHourBossId::SavageLee => build_dedicated_weapon_drop(
            boss_id, "unkempt_harold", "Spread-Blast Ordnance Pistol", "Torgue", WeaponFamily::Pistol,
            DedicatedRarityBadge::Legendary, BossSpecialTrait::MultiPelletExplosive, false,
            lvl, 24.0, 0.34, 7.0, 14, 2.3, 3.6, 0, Some("explosive"),
        ),
        FirstHourBossId::Boll => FirstHourDedicatedDrop {
            boss: boss_id,
            archetype_tag: "fastball",
            level: lvl,
            rarity: DedicatedRarityBadge::Legendary,
            trait_flag: BossSpecialTrait::HighVelocityImpact,
            guaranteed_first_kill: false,
            drop: LootPickupKind::Gear {
                item: Box::new(make_scaled_grenade_mod(
                    roll, "Pitch-Line Direct Impact Mod", "Tediore", LootRarityTier::Legendary,
                    lvl, 120.0, 120.0, 0.0, Some("explosive"), None,
                )),
            },
        },
        FirstHourBossId::DocMercy => build_dedicated_weapon_drop(
            boss_id, "infinity", "Endless-Cycle Rapid Pistol", "Vladof", WeaponFamily::Pistol,
            DedicatedRarityBadge::Legendary, BossSpecialTrait::InfiniteMagazine, false,
            lvl, 22.0, 0.11, 1.0, 1, 0.05, 2.6, 0, None,
        ),
    }
}

/// Companion helper returning Captain Flynt's guaranteed first-kill Bandit incendiary story drop
/// when `first_kill == true`, or rolling the standard dedicated pool otherwise (**UNVERIFIED**).
pub fn roll_first_hour_boss_dedicated_drop_with_story_flag(
    boss_id: FirstHourBossId,
    level: u32,
    first_kill: bool,
    seed: u64,
) -> FirstHourDedicatedDrop {
    if boss_id == FirstHourBossId::CaptainFlynt && first_kill {
        return build_dedicated_weapon_drop(
            boss_id, "tinderbox", "Captains Ember Repeater", "Bandit", WeaponFamily::Pistol,
            DedicatedRarityBadge::Unique, BossSpecialTrait::GuaranteedStoryFire, true,
            level.clamp(1, 80), 24.0, 0.19, 1.0, 22, 2.05, 1.8, 0, Some("fire"),
        );
    }
    roll_first_hour_boss_dedicated_drop(boss_id, level, seed)
}

// ------------------------------------------------------------------------------------------------
// Wave 23: First-Hour Boss Loot Fountain Choreography & Hold-[E] Vacuum Sweep (UNVERIFIED)
// ------------------------------------------------------------------------------------------------

/// Minimum items planned in a [`BossLootFountainPlan`] so boss bursts around Knuckle Dragger,
/// Boom & Bewm, Captain Flynt, and Bad Maw always fan out cleanly (**UNVERIFIED** host rule).
pub const BOSS_FOUNTAIN_MIN_ITEMS: usize = 4;

/// Maximum items planned in a [`BossLootFountainPlan`] to prevent excessive overlapping clutter
/// (**UNVERIFIED** host cap).
pub const BOSS_FOUNTAIN_MAX_ITEMS: usize = 12;

/// Golden angle in radians (`pi * (3 - sqrt(5))`) used for low-discrepancy azimuthal radial
/// dispersion of boss loot fountain arcs (**UNVERIFIED** host choreography constant).
pub const GOLDEN_ANGLE_RAD: f64 = 2.399_963_229_728_653_3;

/// Per-item launch stagger delay in seconds between consecutive boss fountain drops (**UNVERIFIED**).
pub const BOSS_FOUNTAIN_STAGGER_SEC: f32 = 0.055;

/// Default and maximum allowed Hold-`[E]` multi-item consumable vacuum sweep radius in uu
/// (strictly `<= 280 uu`; **UNVERIFIED** host ergonomics constant).
pub const AUTO_PICKUP_VACUUM_MAX_RADIUS_UU: f32 = 280.0;

/// Minimum radial magnet pull speed (uu/s) at the outer rim of the Hold-`[E]` sweep (**UNVERIFIED**).
pub const AUTO_PICKUP_VACUUM_MIN_PULL_SPEED_UU_S: f32 = 220.0;

/// Maximum radial magnet pull speed (uu/s) close to the player during Hold-`[E]` sweep (**UNVERIFIED**).
pub const AUTO_PICKUP_VACUUM_MAX_PULL_SPEED_UU_S: f32 = 760.0;

/// Snap-collect distance (uu) at which a vacuum-pulled consumable is collected into the player's
/// inventory (**UNVERIFIED**).
pub const AUTO_PICKUP_VACUUM_COLLECT_DIST_UU: f32 = 34.0;

/// Hold duration (seconds) on `[E]` before the multi-item consumable vacuum sweep activates
/// (**UNVERIFIED**).
pub const AUTO_PICKUP_VACUUM_HOLD_THRESHOLD_SEC: f32 = 0.22;

/// Planned ballistic launch choreography for a single item inside a [`BossLootFountainPlan`]
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossLootFountainArc {
    pub index: usize,
    pub rarity: LootRarityTier,
    pub azimuth_rad: f64,
    pub horizontal_speed_uu_s: f32,
    pub launch_velocity_uu_s: [f32; 3],
    pub stagger_delay_sec: f32,
    pub estimated_flight_sec: f32,
    pub estimated_landing_radius_uu: f32,
}

impl BossLootFountainArc {
    /// True when every kinematic component is finite and physically sane.
    pub fn is_valid(&self) -> bool {
        self.azimuth_rad.is_finite()
            && self.horizontal_speed_uu_s.is_finite()
            && self.horizontal_speed_uu_s >= 0.0
            && self.launch_velocity_uu_s.iter().all(|c| c.is_finite())
            && self.stagger_delay_sec.is_finite()
            && self.stagger_delay_sec >= 0.0
            && self.estimated_flight_sec.is_finite()
            && self.estimated_flight_sec >= 0.0
            && self.estimated_landing_radius_uu.is_finite()
            && self.estimated_landing_radius_uu >= 0.0
    }
}

/// Deterministic radial fan-out launch plan for a boss loot burst (`4..=12` items, golden-angle
/// azimuthal spread, rarity-tiered loft heights; **UNVERIFIED** host choreography).
#[derive(Debug, Clone, PartialEq)]
pub struct BossLootFountainPlan {
    pub origin: [f32; 3],
    pub base_yaw_rad: f64,
    pub requested_count: usize,
    pub arcs: Vec<BossLootFountainArc>,
}

impl BossLootFountainPlan {
    /// Estimated resting `(x, y)` ground position (uu) for `arc` on flat terrain.
    pub fn estimated_landing_xy(&self, arc: &BossLootFountainArc) -> [f32; 2] {
        let dir_x = cos_f64(arc.azimuth_rad);
        let dir_y = sin_f64(arc.azimuth_rad);
        let r = f64::from(arc.estimated_landing_radius_uu);
        let lx = f64::from(self.origin[0]) + dir_x * r;
        let ly = f64::from(self.origin[1]) + dir_y * r;
        [
            if lx.is_finite() { lx as f32 } else { self.origin[0] },
            if ly.is_finite() { ly as f32 } else { self.origin[1] },
        ]
    }

    /// Minimum horizontal Euclidean separation (uu) between any two planned landing spots.
    pub fn min_pairwise_landing_separation_uu(&self) -> f32 {
        if self.arcs.len() < 2 {
            return 0.0;
        }
        let positions: Vec<[f32; 2]> = self
            .arcs
            .iter()
            .map(|arc| self.estimated_landing_xy(arc))
            .collect();
        let mut best_sq = f64::INFINITY;
        for i in 0..positions.len() {
            for j in (i + 1)..positions.len() {
                let dx = f64::from(positions[j][0]) - f64::from(positions[i][0]);
                let dy = f64::from(positions[j][1]) - f64::from(positions[i][1]);
                let d_sq = dx * dx + dy * dy;
                if d_sq.is_finite() && d_sq < best_sq {
                    best_sq = d_sq;
                }
            }
        }
        if best_sq.is_finite() { sqrt_f64(best_sq.max(0.0)) as f32 } else { 0.0 }
    }

    /// True when the plan respects the `4..=12` cap and all arcs carry finite values.
    pub fn is_valid(&self) -> bool {
        self.origin.iter().all(|c| c.is_finite())
            && self.base_yaw_rad.is_finite()
            && self.arcs.len() >= BOSS_FOUNTAIN_MIN_ITEMS
            && self.arcs.len() <= BOSS_FOUNTAIN_MAX_ITEMS
            && self.arcs.iter().all(BossLootFountainArc::is_valid)
    }
}

/// Rarity-tiered `(horizontal_speed_base, vertical_loft_base)` in uu/s so higher-tier boss drops
/// soar noticeably higher and land on an outer celebratory ring (**UNVERIFIED** host curve).
const fn fountain_rarity_kinematics(rarity: LootRarityTier) -> (f64, f64) {
    match rarity {
        LootRarityTier::Common => (122.0, 250.0),
        LootRarityTier::Uncommon => (136.0, 278.0),
        LootRarityTier::Rare => (152.0, 310.0),
        LootRarityTier::Epic => (170.0, 345.0),
        LootRarityTier::Legendary => (190.0, 385.0),
    }
}

/// Builds a deterministic [`BossLootFountainPlan`] with `4..=12` golden-angle staggered radial
/// arcs and rarity-tiered loft heights (**UNVERIFIED** host choreography).
///
/// - If `rarities.len() > BOSS_FOUNTAIN_MAX_ITEMS`, the plan caps cleanly at `12`.
/// - If `rarities.len() < BOSS_FOUNTAIN_MIN_ITEMS`, remaining slots pad with `LootRarityTier::Common`.
/// - Non-finite `origin` or `base_yaw_rad` inputs are sanitized cleanly to `0.0`.
pub fn plan_boss_loot_fountain_arcs(
    origin: [f32; 3],
    base_yaw_rad: f64,
    rarities: &[LootRarityTier],
    seed: u64,
) -> BossLootFountainPlan {
    let safe_origin = sanitize_finite_vec3(origin, [0.0; 3]);
    let safe_yaw = if base_yaw_rad.is_finite() { base_yaw_rad } else { 0.0 };
    let requested_count = rarities.len();
    let count = requested_count.clamp(BOSS_FOUNTAIN_MIN_ITEMS, BOSS_FOUNTAIN_MAX_ITEMS);
    let mut rng_state = mix_u64(seed ^ 0x464F_554E_5441_494E);
    let gravity = f64::from(LOOT_FOUNTAIN_GRAVITY_UU_S2);
    let drop_height = (24.0_f64 - f64::from(LOOT_REST_Z_OFFSET_UU)).max(0.0);

    let mut arcs = Vec::with_capacity(count);
    for i in 0..count {
        let rarity = rarities.get(i).copied().unwrap_or(LootRarityTier::Common);
        let (h_base, v_base) = fountain_rarity_kinematics(rarity);
        let r_ang = next_unit_f64(&mut rng_state);
        let r_spd = next_unit_f64(&mut rng_state);
        let r_loft = next_unit_f64(&mut rng_state);

        // Tight jitter around the golden-angle spiral keeps consecutive drops widely separated.
        let jitter = (r_ang - 0.5) * 0.14;
        let azimuth_rad = (safe_yaw + (i as f64) * GOLDEN_ANGLE_RAD + jitter).rem_euclid(std::f64::consts::TAU);
        let ring_band = ((i % 3) as f64) * 14.0;
        let horiz_speed = h_base + ring_band + (r_spd - 0.5) * 18.0;
        let vz = v_base + (r_loft - 0.5) * 20.0;

        let vel = sanitize_scatter_velocity([
            (cos_f64(azimuth_rad) * horiz_speed) as f32,
            (sin_f64(azimuth_rad) * horiz_speed) as f32,
            vz as f32,
        ]);
        let vx_f = f64::from(vel[0]);
        let vy_f = f64::from(vel[1]);
        let vz_f = f64::from(vel[2]);
        let actual_horiz = sqrt_f64((vx_f * vx_f + vy_f * vy_f).max(0.0));
        let disc = (vz_f * vz_f + 2.0 * gravity * drop_height).max(0.0);
        let flight_sec = if gravity > 1e-4 { ((vz_f + sqrt_f64(disc)) / gravity).max(0.0) } else { 0.0 };
        let landing_r = (actual_horiz * flight_sec).max(0.0);
        let stagger_delay_sec = (i as f32) * BOSS_FOUNTAIN_STAGGER_SEC;

        arcs.push(BossLootFountainArc {
            index: i,
            rarity,
            azimuth_rad,
            horizontal_speed_uu_s: actual_horiz as f32,
            launch_velocity_uu_s: vel,
            stagger_delay_sec,
            estimated_flight_sec: flight_sec as f32,
            estimated_landing_radius_uu: landing_r as f32,
        });
    }

    BossLootFountainPlan {
        origin: safe_origin,
        base_yaw_rad: safe_yaw,
        requested_count,
        arcs,
    }
}

impl LootWorldState {
    /// Spawns up to `plan.arcs.len()` drops into collision-aware ballistic flight using the
    /// golden-angle radial fan-out velocities computed by [`plan_boss_loot_fountain_arcs`]
    /// (**UNVERIFIED** host choreography helper).
    pub fn spawn_planned_boss_fountain(
        &mut self,
        plan: &BossLootFountainPlan,
        drops: Vec<(LootPickupKind, Option<StaticPickupFlavor>)>,
    ) -> Vec<u64> {
        let base = sanitize_finite_vec3(plan.origin, [0.0; 3]);
        let pop_origin = [base[0], base[1], base[2] + 24.0];
        let floor_z = base[2] + LOOT_REST_Z_OFFSET_UU;
        let limit = plan.arcs.len().min(drops.len());
        let mut ids = Vec::with_capacity(limit);
        for (arc, (kind, flavor)) in plan.arcs.iter().zip(drops).take(limit) {
            let id = self.spawn_pickup_ballistic(
                pop_origin,
                arc.launch_velocity_uu_s,
                floor_z,
                kind,
                flavor,
                None,
            );
            ids.push(id);
        }
        ids
    }
}

/// Priority ranking for loot drop/pickup audio chimes so higher-value pickups always win when
/// multiple items are collected or swept on the same frame:
/// `Legendary > Epic > Eridium > Rare > Cash > Ammo` (**UNVERIFIED** host audio ranking).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LootChimePriority {
    Ammo = 0,
    Cash = 1,
    Rare = 2,
    Eridium = 3,
    Epic = 4,
    Legendary = 5,
}

impl LootChimePriority {
    /// Maps a [`LootPickupKind`] to its chime priority rank (**UNVERIFIED**).
    pub fn from_pickup_kind(kind: &LootPickupKind) -> Self {
        match kind {
            LootPickupKind::Eridium { .. } => LootChimePriority::Eridium,
            LootPickupKind::Cash { .. } => LootChimePriority::Cash,
            LootPickupKind::Ammo { .. } | LootPickupKind::Grenade { .. } | LootPickupKind::Health { .. } => {
                LootChimePriority::Ammo
            }
            LootPickupKind::Weapon { slot } => Self::from_rarity_name(&slot.rarity_name),
            LootPickupKind::Gear { item } => Self::from_rarity_name(&item.rarity_name),
        }
    }

    /// Maps a rarity band name (`"Legendary"`, `"Epic"`, `"Rare"`, `"Eridium"`, `"Cash"`, `"Ammo"`, etc.)
    /// to its [`LootChimePriority`] (**UNVERIFIED**).
    pub fn from_rarity_name(rarity_name: &str) -> Self {
        let norm = rarity_name
            .trim()
            .strip_prefix("RARITY_")
            .unwrap_or(rarity_name.trim());
        match norm.to_ascii_lowercase().as_str() {
            "legendary" | "orange" | "legendaryplus" => LootChimePriority::Legendary,
            "epic" | "veryrare" | "very_rare" | "purple" | "e-tech" | "etech" | "e_tech"
            | "magenta" | "seraph" | "pink" | "pearlescent" | "pearl" | "cyan" | "rainbow"
            | "effervescent" => LootChimePriority::Epic,
            "eridium" => LootChimePriority::Eridium,
            "rare" | "blue" | "mission" => LootChimePriority::Rare,
            "cash" | "money" | "credits" => LootChimePriority::Cash,
            _ => LootChimePriority::Ammo,
        }
    }

    /// Selects the highest-priority chime across a batch of pickups, returning `None` if empty.
    pub fn highest_from_kinds<'a>(
        kinds: impl IntoIterator<Item = &'a LootPickupKind>,
    ) -> Option<Self> {
        kinds.into_iter().map(Self::from_pickup_kind).max()
    }

    /// Canonical one-shot audio cue associated with this priority rank (**UNVERIFIED** host stand-in).
    pub const fn audio_cue(self) -> WorldAudioCue {
        match self {
            LootChimePriority::Legendary | LootChimePriority::Epic | LootChimePriority::Rare => {
                WorldAudioCue::PickupWeapon
            }
            LootChimePriority::Eridium | LootChimePriority::Cash => WorldAudioCue::PickupCash,
            LootChimePriority::Ammo => WorldAudioCue::PickupAmmo,
        }
    }
}

/// Sanitized configuration parameters for [`AutoPickupVacuumSweep`] (**UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VacuumSweepConfig {
    /// Horizontal magnet sweep radius in uu (always clamped `<= 280.0 uu`).
    pub radius_uu: f32,
    /// Pull speed (uu/s) at the outer rim of the magnet radius.
    pub min_pull_speed_uu_s: f32,
    /// Pull speed (uu/s) near the player's feet.
    pub max_pull_speed_uu_s: f32,
    /// Snap-collect distance (uu) from player feet.
    pub collect_dist_uu: f32,
    /// Maximum vertical distance (uu) eligible for magnet pulling.
    pub vertical_delta_uu: f32,
    /// Hold duration (seconds) on `[E]` required to trigger sweeping.
    pub hold_threshold_sec: f32,
}

impl Default for VacuumSweepConfig {
    fn default() -> Self {
        Self {
            radius_uu: AUTO_PICKUP_VACUUM_MAX_RADIUS_UU,
            min_pull_speed_uu_s: AUTO_PICKUP_VACUUM_MIN_PULL_SPEED_UU_S,
            max_pull_speed_uu_s: AUTO_PICKUP_VACUUM_MAX_PULL_SPEED_UU_S,
            collect_dist_uu: AUTO_PICKUP_VACUUM_COLLECT_DIST_UU,
            vertical_delta_uu: AUTO_PICKUP_VERTICAL_DELTA_UU,
            hold_threshold_sec: AUTO_PICKUP_VACUUM_HOLD_THRESHOLD_SEC,
        }
    }
}

impl VacuumSweepConfig {
    /// Returns a finite, clamped copy ensuring `radius_uu <= 280.0 uu` and monotonic speeds.
    pub fn sanitized(self) -> Self {
        let radius_uu = if self.radius_uu.is_finite() {
            self.radius_uu.clamp(0.0, AUTO_PICKUP_VACUUM_MAX_RADIUS_UU)
        } else {
            AUTO_PICKUP_VACUUM_MAX_RADIUS_UU
        };
        let min_pull_speed_uu_s = if self.min_pull_speed_uu_s.is_finite() {
            self.min_pull_speed_uu_s.clamp(1.0, MAX_SCATTER_SPEED_UU_S)
        } else {
            AUTO_PICKUP_VACUUM_MIN_PULL_SPEED_UU_S
        };
        let max_pull_speed_uu_s = if self.max_pull_speed_uu_s.is_finite() {
            self.max_pull_speed_uu_s.clamp(min_pull_speed_uu_s, MAX_SCATTER_SPEED_UU_S)
        } else {
            AUTO_PICKUP_VACUUM_MAX_PULL_SPEED_UU_S.max(min_pull_speed_uu_s)
        };
        let collect_dist_uu = if self.collect_dist_uu.is_finite() {
            self.collect_dist_uu.clamp(0.0, radius_uu)
        } else {
            AUTO_PICKUP_VACUUM_COLLECT_DIST_UU.min(radius_uu)
        };
        let vertical_delta_uu = if self.vertical_delta_uu.is_finite() {
            self.vertical_delta_uu.clamp(0.0, AUTO_PICKUP_MAX_VERTICAL_CAP)
        } else {
            AUTO_PICKUP_VERTICAL_DELTA_UU
        };
        let hold_threshold_sec = if self.hold_threshold_sec.is_finite() {
            self.hold_threshold_sec.clamp(0.0, 5.0)
        } else {
            AUTO_PICKUP_VACUUM_HOLD_THRESHOLD_SEC
        };
        Self {
            radius_uu,
            min_pull_speed_uu_s,
            max_pull_speed_uu_s,
            collect_dist_uu,
            vertical_delta_uu,
            hold_threshold_sec,
        }
    }
}

const AUTO_PICKUP_MAX_VERTICAL_CAP: f32 = 300.0;

/// Telemetry for one pickup acted on during an [`AutoPickupVacuumSweep::step_sweep`] tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VacuumPulledItem {
    pub pickup_id: u64,
    pub distance_uu: f32,
    pub pull_speed_uu_s: f32,
    pub velocity_uu_s: [f32; 3],
    pub chime_priority: LootChimePriority,
    pub collected: bool,
    pub audio_cue: WorldAudioCue,
}

/// Summary outcome returned by [`AutoPickupVacuumSweep::step_sweep`].
#[derive(Debug, Clone, PartialEq)]
pub struct VacuumSweepResult {
    pub active: bool,
    pub pulled_items: Vec<VacuumPulledItem>,
    pub collected: Vec<CollectedPickup>,
    pub highest_chime: Option<LootChimePriority>,
    pub primary_audio_cue: Option<WorldAudioCue>,
}

/// Hold-`[E]` multi-item consumable magnet sweep controller pulling settled `Cash`, `Eridium`,
/// `Ammo`, `Grenade`, and `Health` ground pickups within `<= 280 uu` along an accelerating pull
/// velocity curve while ranking chimes `Legendary > Epic > Eridium > Rare > Cash > Ammo`
/// (**UNVERIFIED** host ergonomics controller).
#[derive(Debug, Clone, PartialEq)]
pub struct AutoPickupVacuumSweep {
    config: VacuumSweepConfig,
    hold_elapsed_sec: f32,
    sweeping: bool,
}

impl Default for AutoPickupVacuumSweep {
    fn default() -> Self {
        Self::new(VacuumSweepConfig::default())
    }
}

impl AutoPickupVacuumSweep {
    /// Creates a new sweep controller with sanitized config (`radius_uu <= 280.0`).
    pub fn new(config: VacuumSweepConfig) -> Self {
        Self {
            config: config.sanitized(),
            hold_elapsed_sec: 0.0,
            sweeping: false,
        }
    }

    /// Creates a sweep controller with `radius_uu` clamped to `0.0..=280.0`.
    pub fn with_radius(radius_uu: f32) -> Self {
        Self::new(VacuumSweepConfig {
            radius_uu,
            ..VacuumSweepConfig::default()
        })
    }

    pub const fn config(&self) -> VacuumSweepConfig {
        self.config
    }

    pub const fn is_active(&self) -> bool {
        self.sweeping
    }

    pub const fn hold_elapsed_sec(&self) -> f32 {
        self.hold_elapsed_sec
    }

    /// Updates Hold-`[E]` button state; returns `true` once held at least `hold_threshold_sec`.
    pub fn update_hold(&mut self, held: bool, dt: f32) -> bool {
        if !held {
            self.hold_elapsed_sec = 0.0;
            self.sweeping = false;
            return false;
        }
        let step = if dt.is_finite() && dt > 0.0 { dt.min(MAX_LOOT_STEP_DT_SEC) } else { 0.0 };
        self.hold_elapsed_sec = (self.hold_elapsed_sec + step).min(MAX_PICKUP_AGE_SEC);
        self.sweeping = self.hold_elapsed_sec >= self.config.hold_threshold_sec;
        self.sweeping
    }

    /// Evaluates the accelerating radial pull speed (uu/s) at horizontal distance `distance_uu`.
    /// Pickups at the outer rim move at `min_pull_speed_uu_s`, accelerating quadratically to
    /// `max_pull_speed_uu_s` as they approach the player's feet (**UNVERIFIED**).
    pub fn pull_speed_at_distance(&self, distance_uu: f32) -> f32 {
        let cfg = self.config;
        if !distance_uu.is_finite() || distance_uu < 0.0 || cfg.radius_uu <= 0.0 {
            return 0.0;
        }
        if distance_uu > cfg.radius_uu {
            return 0.0;
        }
        let t = (distance_uu / cfg.radius_uu).clamp(0.0, 1.0);
        let proximity = 1.0 - t;
        let curve = proximity * proximity;
        let speed = cfg.min_pull_speed_uu_s + (cfg.max_pull_speed_uu_s - cfg.min_pull_speed_uu_s) * curve;
        if speed.is_finite() {
            speed.clamp(cfg.min_pull_speed_uu_s, cfg.max_pull_speed_uu_s)
        } else {
            cfg.min_pull_speed_uu_s
        }
    }

    /// Advances active Hold-`[E]` vacuum pulling across `world.pickups` for `dt` seconds.
    /// Only settled non-perched auto-pickup items (`Cash`, `Eridium`, `Ammo`, `Grenade`, `Health`)
    /// within `radius_uu <= 280 uu` are pulled; weapons and gear remain untouched for manual `[E]`.
    pub fn step_sweep(
        &mut self,
        world: &mut LootWorldState,
        player_feet_uu: [f32; 3],
        dt: f32,
    ) -> VacuumSweepResult {
        if !self.sweeping
            || !dt.is_finite()
            || dt <= 0.0
            || !player_feet_uu.iter().all(|c| c.is_finite())
        {
            return VacuumSweepResult {
                active: self.sweeping,
                pulled_items: Vec::new(),
                collected: Vec::new(),
                highest_chime: None,
                primary_audio_cue: None,
            };
        }
        let step_dt = dt.min(MAX_LOOT_STEP_DT_SEC);
        let cfg = self.config;
        let fx = f64::from(player_feet_uu[0]);
        let fy = f64::from(player_feet_uu[1]);
        let fz = f64::from(player_feet_uu[2]);
        let r_max = f64::from(cfg.radius_uu);
        let max_dz = f64::from(cfg.vertical_delta_uu);
        let collect_r = f64::from(cfg.collect_dist_uu);

        let mut pulled_items = Vec::new();
        let mut collected = Vec::new();
        let mut remaining = Vec::with_capacity(world.pickups.len());

        for mut pickup in world.pickups.drain(..) {
            let eligible = !pickup.perched
                && pickup.is_auto_pickup()
                && pickup.age_sec.is_finite()
                && pickup.age_sec >= AUTO_PICKUP_SETTLE_SEC
                && pickup.position.iter().all(|c| c.is_finite());

            if !eligible {
                remaining.push(pickup);
                continue;
            }

            let dx = fx - f64::from(pickup.position[0]);
            let dy = fy - f64::from(pickup.position[1]);
            let dz = fz - f64::from(pickup.position[2]);
            let dist_sq = dx * dx + dy * dy;
            if !dx.is_finite()
                || !dy.is_finite()
                || !dz.is_finite()
                || !dist_sq.is_finite()
                || dz.abs() > max_dz
                || dist_sq > r_max * r_max
            {
                remaining.push(pickup);
                continue;
            }

            let horiz_dist = sqrt_f64(dist_sq.max(0.0));
            let speed = self.pull_speed_at_distance(horiz_dist as f32);
            let chime_priority = LootChimePriority::from_pickup_kind(&pickup.kind);
            let audio_cue = pickup.kind.audio_cue();

            let (vel, will_collect) = if horiz_dist <= collect_r || horiz_dist <= 1e-4 {
                ([0.0, 0.0, 0.0], true)
            } else {
                let travel = f64::from(speed) * f64::from(step_dt);
                let nx = dx / horiz_dist;
                let ny = dy / horiz_dist;
                let nz = dz / horiz_dist.max(1.0);
                let clamped_travel = travel.min(horiz_dist);
                pickup.position[0] = (f64::from(pickup.position[0]) + nx * clamped_travel) as f32;
                pickup.position[1] = (f64::from(pickup.position[1]) + ny * clamped_travel) as f32;
                pickup.position[2] = (f64::from(pickup.position[2]) + nz * clamped_travel * 0.5) as f32;
                let new_dist = horiz_dist - clamped_travel;
                (
                    [
                        (nx * f64::from(speed)) as f32,
                        (ny * f64::from(speed)) as f32,
                        (nz * f64::from(speed) * 0.5) as f32,
                    ],
                    new_dist <= collect_r,
                )
            };

            pulled_items.push(VacuumPulledItem {
                pickup_id: pickup.id,
                distance_uu: horiz_dist as f32,
                pull_speed_uu_s: speed,
                velocity_uu_s: vel,
                chime_priority,
                collected: will_collect,
                audio_cue,
            });

            if will_collect {
                if world.aimed == Some(LootAimTarget::Pickup(pickup.id)) {
                    world.aimed = None;
                    world.active_prompt = None;
                }
                let label = pickup.display_label();
                collected.push(CollectedPickup {
                    id: pickup.id,
                    label,
                    kind: pickup.kind,
                    audio_cue,
                    flavor: pickup.flavor,
                });
            } else {
                remaining.push(pickup);
            }
        }
        world.pickups = remaining;

        let highest_chime = LootChimePriority::highest_from_kinds(collected.iter().map(|c| &c.kind));
        let primary_audio_cue = highest_chime.map(LootChimePriority::audio_cue);

        VacuumSweepResult {
            active: true,
            pulled_items,
            collected,
            highest_chime,
            primary_audio_cue,
        }
    }
}

#[cfg(test)]
mod perf_fast_load_tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder};

    fn loot_disk_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct LootScratchDir(PathBuf);

    impl LootScratchDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow_loot_w64_{label}_{}_{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for LootScratchDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn build_empty_map_with_treasure_name_mention() -> Vec<u8> {
        // Mirrors Glacial_P / Glacial_Dynamic: name table mentions `GD_Population_Treasure`, but
        // exports zero `WillowPopulationOpportunityPoint` actors.
        let mut b = PackageBuilder::new_empty();
        let cls_pkg = b.add_import("Core", "Class", 0, "Package");
        let _unused = b.add_export(cls_pkg, "GD_Population_Treasure", Vec::new());
        let world = b.add_export(cls_pkg, "TheWorld", Vec::new());
        b.add_export_with(Export {
            outer: world,
            ..Export::new(cls_pkg, "PersistentLevel", Vec::new())
        });
        b.build()
    }

    fn build_map_with_enemy_only_opportunity_point() -> Vec<u8> {
        // Has a placed `WillowPopulationOpportunityPoint` AND `GD_Population_Treasure` in names,
        // but the point targets `GD_Population_Marauder.PopDef_Bandit` (not treasure or shopping).
        let mut b = PackageBuilder::new_empty();
        let cls_pkg = b.add_import("Core", "Class", 0, "Package");
        let cls_pop_def = b.add_import("WillowGame", "Class", 0, "PopulationDefinition");
        let cls_point = b.add_import("WillowGame", "Class", 0, "WillowPopulationOpportunityPoint");
        let _mention = b.add_export(cls_pkg, "GD_Population_Treasure", Vec::new());
        let enemy_grp = b.add_export(cls_pkg, "GD_Population_Marauder", Vec::new());
        let pop_ref = b.add_export_with(Export {
            outer: enemy_grp,
            ..Export::new(cls_pop_def, "PopDef_Bandit", vec![0u8; 4])
        });
        let world = b.add_export(cls_pkg, "TheWorld", Vec::new());
        let level = b.add_export_with(Export {
            outer: world,
            ..Export::new(cls_pkg, "PersistentLevel", Vec::new())
        });
        let mut pt_payload = vec![0u8; 4];
        pt_payload.extend_from_slice(&b.object_tag("PopulationDef", pop_ref));
        pt_payload.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: level,
            ..Export::new(cls_point, "WillowPopulationOpportunityPoint_0", pt_payload)
        });
        b.build()
    }

    fn build_map_with_treasure_opportunity_point() -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let cls_pkg = b.add_import("Core", "Class", 0, "Package");
        let cls_pop_def = b.add_import("WillowGame", "Class", 0, "PopulationDefinition");
        let cls_point = b.add_import("WillowGame", "Class", 0, "WillowPopulationOpportunityPoint");
        let treasure_grp = b.add_export(cls_pkg, "GD_Population_Treasure", Vec::new());
        let pop_ref = b.add_export_with(Export {
            outer: treasure_grp,
            ..Export::new(cls_pop_def, "PopDef_SynthChest", vec![0u8; 4])
        });
        let world = b.add_export(cls_pkg, "TheWorld", Vec::new());
        let level = b.add_export_with(Export {
            outer: world,
            ..Export::new(cls_pkg, "PersistentLevel", Vec::new())
        });
        let mut loc_bytes = Vec::with_capacity(12);
        for c in [100.0f32, 200.0, 50.0] {
            loc_bytes.extend_from_slice(&c.to_le_bytes());
        }
        let mut pt_payload = vec![0u8; 4];
        pt_payload.extend_from_slice(&b.object_tag("PopulationDef", pop_ref));
        pt_payload.extend_from_slice(&b.struct_tag("Location", "Vector", &loc_bytes));
        pt_payload.extend_from_slice(&b.none());
        b.add_export_with(Export {
            outer: level,
            ..Export::new(cls_point, "WillowPopulationOpportunityPoint_0", pt_payload)
        });
        b.build()
    }

    fn build_synthetic_willow_game_with_globals_and_noise() -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let cls_globals = b.add_import("Core", "Class", 0, "GlobalsDefinition");
        let cls_fn = b.add_import("Core", "Class", 0, "Function");
        let mut g_payload = vec![0u8; 4];
        g_payload.extend_from_slice(&b.float_tag("MinutesBetweenShopResets", 20.0));
        g_payload.extend_from_slice(&b.none());
        b.add_export(cls_globals, "Default__GlobalsDefinition", g_payload);
        // Non-default script export should be excluded by interactive WillowGame defaults-only scan.
        b.add_export(cls_fn, "UnusedScriptFunction", vec![0u8; 4]);
        b.build()
    }

    #[test]
    fn build_scoped_interactive_map_census_handles_empty_and_missing_dirs_cleanly() {
        let dir = LootScratchDir::new("missing");
        let census = build_scoped_interactive_map_census(&dir.0, &["Sanctuary_P", "Sanctuary_Lighting"]);
        assert!(census.files.is_empty());
        assert!(census.entries.is_empty());
    }

    #[test]
    fn empty_map_fast_path_skips_startup_and_returns_empty_census_immediately() {
        let _guard = loot_disk_test_guard();
        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);

        let cooked = LootScratchDir::new("empty_fast_path");
        let cache_dir = LootScratchDir::new("empty_fast_cache");

        // Glacial-like map: persistent + sublevel mention GD_Population_Treasure and enemy-only
        // opportunity points, with ZERO treasure or shopping opportunity points.
        fs::write(cooked.0.join("SynthGlacial_P.upk"), build_empty_map_with_treasure_name_mention())
            .unwrap();
        fs::write(
            cooked.0.join("SynthGlacial_Dynamic.upk"),
            build_map_with_enemy_only_opportunity_point(),
        )
        .unwrap();
        // Deliberately write corrupt Startup.upk + WillowGame.upk bytes: fast path must NOT load them!
        fs::write(cooked.0.join("Startup.upk"), b"NOT_A_VALID_UPK_MUST_NOT_LOAD").unwrap();
        fs::write(cooked.0.join("WillowGame.upk"), b"NOT_A_VALID_UPK_MUST_NOT_LOAD").unwrap();

        assert!(!map_has_interactive_loot_or_vendors(
            &cooked.0,
            &["SynthGlacial_P", "SynthGlacial_Dynamic"],
        ));

        let cold = build_scoped_interactive_map_census_with_cache_dir(
            &cooked.0,
            &["SynthGlacial_P", "SynthGlacial_Dynamic"],
            Some(&cache_dir.0),
        );
        assert!(cold.files.is_empty(), "empty map fast path must return empty Census");
        assert!(cold.entries.is_empty());
        assert!(cold.class_defaults.is_empty());
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);

        // Warm disk-cache hit returns bit-identical empty Census without opening packages.
        Package::clear_load_cache();
        let warm = build_scoped_interactive_map_census_with_cache_dir(
            &cooked.0,
            &["SynthGlacial_P", "SynthGlacial_Dynamic"],
            Some(&cache_dir.0),
        );
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(cold, warm);
    }

    #[test]
    fn populated_interactive_census_prunes_empty_sublevels_and_disk_cache_recovers_from_corruption() {
        let _guard = loot_disk_test_guard();
        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);

        let cooked = LootScratchDir::new("populated_disk");
        let cache_dir = LootScratchDir::new("populated_cache");

        // Persistent level has no points itself, sublevel A has a real treasure point, sublevel B has none.
        fs::write(cooked.0.join("SynthTown_P.upk"), build_empty_map_with_treasure_name_mention())
            .unwrap();
        fs::write(
            cooked.0.join("SynthTown_Treasure.upk"),
            build_map_with_treasure_opportunity_point(),
        )
        .unwrap();
        fs::write(
            cooked.0.join("SynthTown_Lighting.upk"),
            build_map_with_enemy_only_opportunity_point(),
        )
        .unwrap();
        let mut startup_b = PackageBuilder::new_empty();
        let cls_pool = startup_b.add_import("WillowGame", "Class", 0, "ItemPoolDefinition");
        startup_b.add_export(cls_pool, "Pool_SynthTest", vec![0u8; 4]);
        fs::write(cooked.0.join("Startup.upk"), startup_b.build()).unwrap();
        fs::write(
            cooked.0.join("WillowGame.upk"),
            build_synthetic_willow_game_with_globals_and_noise(),
        )
        .unwrap();

        let levels = ["SynthTown_P", "SynthTown_Treasure", "SynthTown_Lighting"];
        assert!(map_has_interactive_loot_or_vendors(&cooked.0, &levels));

        let cold = build_scoped_interactive_map_census_with_cache_dir(
            &cooked.0,
            &levels,
            Some(&cache_dir.0),
        );
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        // Retained: SynthTown_P (persistent), SynthTown_Treasure (interactive), Startup.upk, WillowGame.upk.
        // Pruned: SynthTown_Lighting (enemy-only).
        let file_stems: Vec<String> = cold
            .files
            .iter()
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(
            file_stems,
            vec!["SynthTown_P", "SynthTown_Treasure", "Startup", "WillowGame"]
        );
        assert!(
            cold.class_defaults
                .iter()
                .any(|e| e.path == "Default__GlobalsDefinition"),
            "WillowGame.upk Default__GlobalsDefinition must be retained"
        );
        assert!(
            !cold.entries.iter().any(|e| e.path == "UnusedScriptFunction"),
            "WillowGame.upk non-default script exports must be omitted in interactive census"
        );
        assert!(
            cold.entries.iter().any(|e| e.path == "Pool_SynthTest"),
            "Startup.upk pool exports must be retained"
        );

        // Warm disk-cache hit matches cold Census bit-for-bit.
        Package::clear_load_cache();
        let warm = build_scoped_interactive_map_census_with_cache_dir(
            &cooked.0,
            &levels,
            Some(&cache_dir.0),
        );
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(cold, warm);

        // Stale mtime invalidation on a source file forces clean rebuild.
        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let bumped = SystemTime::now() + std::time::Duration::from_secs(10);
        fs::OpenOptions::new()
            .write(true)
            .open(cooked.0.join("SynthTown_Treasure.upk"))
            .unwrap()
            .set_modified(bumped)
            .unwrap();
        let after_mtime = build_scoped_interactive_map_census_with_cache_dir(
            &cooked.0,
            &levels,
            Some(&cache_dir.0),
        );
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(cold, after_mtime);

        // Corruption recovery across magic, version, checksum flip, truncation, and trailing byte.
        let level_files = resolve_level_files(&cooked.0, &levels);
        let manifest = build_loot_census_disk_manifest(
            &cooked.0,
            &level_files,
            Some(&cooked.0.join("Startup.upk")),
            Some(&cooked.0.join("WillowGame.upk")),
        );
        let cache_file = loot_disk_cache_path(&cache_dir.0, &manifest);
        let valid_blob = fs::read(&cache_file).expect("cache blob must exist");

        let mut bad_magic = valid_blob.clone();
        bad_magic[0] ^= 0xFF;
        let mut bad_ver = valid_blob.clone();
        bad_ver[8..12].copy_from_slice(&99u32.to_le_bytes());
        let mut flipped = valid_blob.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        let truncated = valid_blob[..valid_blob.len() / 2].to_vec();
        let mut trailing = valid_blob.clone();
        trailing.push(0xCC);

        for (label, bad) in [
            ("bad_magic", bad_magic),
            ("bad_ver", bad_ver),
            ("checksum_flip", flipped),
            ("truncated", truncated),
            ("trailing", trailing),
        ] {
            LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
            fs::write(&cache_file, &bad).unwrap();
            let recovered = build_scoped_interactive_map_census_with_cache_dir(
                &cooked.0,
                &levels,
                Some(&cache_dir.0),
            );
            assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0, "corrupt loot cache case {label} must miss");
            assert_eq!(recovered, cold, "corrupt loot cache case {label} must recover exact census");

            // Self-healed cache hits cleanly next time.
            let healed = build_scoped_interactive_map_census_with_cache_dir(
                &cooked.0,
                &levels,
                Some(&cache_dir.0),
            );
            assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1, "loot cache must self-heal after {label}");
            assert_eq!(healed, cold);
        }
    }

    #[test]
    #[ignore = "benchmarks Glacial_P and Sanctuary_P interactive loot/vendor census pruning + disk cache parity on installed BL2"]
    fn real_install_glacial_and_sanctuary_loot_vendor_benchmark() {
        let _guard = loot_disk_test_guard();
        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .expect("set OPENWILLOW_BL2 or OW_BL2_ROOT");
        let install = crate::find_install(&root).expect("installed Borderlands 2");
        let cache_dir = LootScratchDir::new("real_bench");

        // 1. Glacial_P: verify interactive census prunes non-interactive sublevels to <= 4 files
        //    (Glacial_P + Glacial_Dynamic + Startup + WillowGame), hits disk cache on warm pass,
        //    and extracts >= 70 real PopulationOpportunityPoint treasure containers.
        let glacial_levels = [
            "Glacial_P",
            "Glacial_Audio",
            "Glacial_Dynamic",
            "Glacial_FX",
            "Glacial_Light",
            "Glacial_Px",
            "Glacial_Skybox",
            "Glacial_Tundra",
        ];
        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_g_cold = std::time::Instant::now();
        let g_census_cold = build_scoped_interactive_map_census_with_cache_dir(
            &install.cooked,
            &glacial_levels,
            Some(&cache_dir.0),
        );
        let g_cold_us = t_g_cold.elapsed().as_micros();
        assert!(
            g_census_cold.files.len() <= 4,
            "Glacial_P interactive census must prune non-interactive sublevels (Glacial_P + Glacial_Dynamic + Startup + WillowGame)"
        );
        let g_mv_cold = MapView::open_for_mode(
            &g_census_cold,
            &install.root,
            "Glacial_P",
            ow_core::ParityMode::Off,
        )
        .expect("Glacial_P MapView with PopulationOpportunityPoint treasure containers");
        let g_treasure = extract_treasure_points(&g_mv_cold);
        assert!(
            g_treasure.len() >= 70,
            "expected >= 70 real Glacial_P PopulationOpportunityPoint containers, got {}",
            g_treasure.len()
        );

        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_g_warm = std::time::Instant::now();
        let g_census_warm = build_scoped_interactive_map_census_with_cache_dir(
            &install.cooked,
            &glacial_levels,
            Some(&cache_dir.0),
        );
        let g_warm_us = t_g_warm.elapsed().as_micros();
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(g_census_cold, g_census_warm);
        let g_mv_warm = MapView::open_for_mode(
            &g_census_warm,
            &install.root,
            "Glacial_P",
            ow_core::ParityMode::Off,
        )
        .expect("Glacial_P warm MapView");
        assert_eq!(extract_treasure_points(&g_mv_warm).len(), g_treasure.len());

        // 2. Sanctuary_P: verify populated map produces 100% identical treasure containers & vendors
        //    vs unfiltered build_scoped_map_census, AND warm disk-cache Census matches cold bit-for-bit!
        let sanctuary_levels = [
            "Sanctuary_P",
            "Sanctuary_Audio",
            "Sanctuary_Combat",
            "Sanctuary_Dynamic",
            "Sanctuary_FX",
            "Sanctuary_Land",
            "Sanctuary_Light",
            "Sanctuary_Outer",
            "Sanctuary_Px",
            "Sanctuary_Side",
        ];
        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_s_cold = std::time::Instant::now();
        let s_census_cold = build_scoped_interactive_map_census_with_cache_dir(
            &install.cooked,
            &sanctuary_levels,
            Some(&cache_dir.0),
        );
        let s_cold_us = t_s_cold.elapsed().as_micros();

        LOOT_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_s_warm = std::time::Instant::now();
        let s_census_warm = build_scoped_interactive_map_census_with_cache_dir(
            &install.cooked,
            &sanctuary_levels,
            Some(&cache_dir.0),
        );
        let s_warm_us = t_s_warm.elapsed().as_micros();
        assert_eq!(LOOT_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(s_census_cold, s_census_warm, "Sanctuary_P warm Census must match cold bit-for-bit");

        // Compare extracted treasure points and vendor machines against unfiltered reference census!
        let ref_census = build_scoped_map_census(&install.cooked, &sanctuary_levels);
        let mv_ref = MapView::open_for_mode(&ref_census, &install.root, "Sanctuary_P", ow_core::ParityMode::Off)
            .expect("reference MapView Sanctuary_P");
        let mv_opt = MapView::open_for_mode(&s_census_warm, &install.root, "Sanctuary_P", ow_core::ParityMode::Off)
            .expect("optimized MapView Sanctuary_P");

        let ref_treasure = extract_treasure_points(&mv_ref);
        let opt_treasure = extract_treasure_points(&mv_opt);
        assert_eq!(ref_treasure.len(), opt_treasure.len(), "Sanctuary_P treasure count must match exactly");
        for (a, b) in ref_treasure.iter().zip(opt_treasure.iter()) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.path, b.path);
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.world_min.map(f32::to_bits), b.world_min.map(f32::to_bits));
            assert_eq!(a.world_max.map(f32::to_bits), b.world_max.map(f32::to_bits));
        }
        let ref_machines: Vec<_> = mv_ref
            .machines()
            .into_iter()
            .filter_map(|(_, r)| match r {
                ow_mission::vendors::MachineRead::Machine(m) => Some((m.id, m.point, m.kind, m.inventory.len(), m.featured.len())),
                _ => None,
            })
            .collect();
        let opt_machines: Vec<_> = mv_opt
            .machines()
            .into_iter()
            .filter_map(|(_, r)| match r {
                ow_mission::vendors::MachineRead::Machine(m) => Some((m.id, m.point, m.kind, m.inventory.len(), m.featured.len())),
                _ => None,
            })
            .collect();
        assert_eq!(ref_machines, opt_machines, "Sanctuary_P vendor machines must match exactly");
        assert_eq!(
            mv_ref.minutes_between_resets().ok().map(f64::to_bits),
            mv_opt.minutes_between_resets().ok().map(f64::to_bits),
            "MinutesBetweenShopResets must match exactly"
        );

        println!(
            "loot benchmark: Glacial_P census files={} treasure={} cold={}.{:03} ms, warm={}.{:03} ms | Sanctuary_P census files={} (ref={}), treasure={}, vendors={}, cold={}.{:03} ms, warm={}.{:03} ms",
            g_census_warm.files.len(),
            g_treasure.len(),
            g_cold_us / 1000,
            g_cold_us % 1000,
            g_warm_us / 1000,
            g_warm_us % 1000,
            s_census_warm.files.len(),
            ref_census.files.len(),
            opt_treasure.len(),
            opt_machines.len(),
            s_cold_us / 1000,
            s_cold_us % 1000,
            s_warm_us / 1000,
            s_warm_us % 1000,
        );
        assert!(g_warm_us < g_cold_us, "Glacial_P warm census cache must beat cold scan ({g_warm_us} us vs {g_cold_us} us)");
        assert!(g_warm_us < 100_000, "Glacial_P warm interactive census cache must be < 100 ms, got {g_warm_us} us");
    }

    #[test]
    fn glacial_p_containers_and_stage1_drops_never_emit_shields_or_locked_gear() {
        // 1. Direct stage/map helper checks (aligned with Startup.upk GD_Itempools MinGameStage).
        assert!(is_opening_glacial_map_name("Glacial_P"));
        assert!(is_opening_glacial_map_name("glacial_p.upk"));
        assert!(!is_opening_glacial_map_name("SouthernShelf_P"));
        assert!(!is_opening_glacial_map_name("Ice_P"));
        assert!(!is_opening_glacial_map_name("Sanctuary_P"));

        for slot in [
            GearSlotKind::Shield,
            GearSlotKind::GrenadeMod,
            GearSlotKind::ClassMod,
            GearSlotKind::Relic,
        ] {
            assert!(!gear_slot_allowed_for_map_and_stage(Some("Glacial_P"), slot, 1));
            assert!(!gear_slot_allowed_for_map_and_stage(Some("Glacial_P"), slot, 8));
            assert!(!gear_slot_allowed_for_map_and_stage(None, slot, 1));
            assert!(gear_slot_allowed_for_map_and_stage(Some("SouthernShelf_P"), slot, 3));
            assert!(gear_slot_allowed_for_map_and_stage(Some("Ice_P"), slot, 5));
            assert!(gear_slot_allowed_for_map_and_stage(Some("Sanctuary_P"), slot, 8));
        }
        // Shields require MinGameStage >= 3 (GD_Itempools.Scheduling.Gamestage_03).
        assert!(!gear_slot_allowed_for_map_and_stage(None, GearSlotKind::Shield, 2));
        assert!(gear_slot_allowed_for_map_and_stage(None, GearSlotKind::Shield, 3));

        // 2. Glacial_P lockers across 200 seeds must NEVER emit shields or grenade/class/relic mods,
        //    whereas SouthernShelf_P lockers DO still emit shields/grenade mods.
        let make_locker = |i: usize| LootContainer {
            id: format!("Glacial_Dynamic:Locker_{i}"),
            path: format!("TheWorld.PersistentLevel.Locker_{i}"),
            mesh: "Prop_Locker".to_string(),
            display_name: "Locker".to_string(),
            kind: ContainerKind::Locker,
            placement_key: None,
            collision_source: None,
            rest_affine: Affine::IDENTITY,
            local_min: [-20.0, -20.0, 0.0],
            local_max: [20.0, 20.0, 80.0],
            world_min: [-20.0, -20.0, 0.0],
            world_max: [20.0, 20.0, 80.0],
            forward: [1.0, 0.0, 0.0],
            phase: ContainerPhase::Closed,
            progress: 0.0,
        };

        let mut glacial_state = LootWorldState::from_containers((0..200).map(make_locker).collect())
            .with_map_name("Glacial_P");
        for i in 0..200 {
            glacial_state.open_container(i).expect("open Glacial_P locker");
        }
        assert!(
            !glacial_state.pickups().is_empty(),
            "Glacial_P lockers must still emit early-game cash/ammo/health"
        );
        for pickup in glacial_state.pickups() {
            assert!(
                !matches!(pickup.kind, LootPickupKind::Gear { .. }),
                "Glacial_P container must NEVER emit shield/grenade/classmod/relic gear: {:?}",
                pickup.kind
            );
        }

        let mut shelf_state = LootWorldState::from_containers((0..200).map(make_locker).collect())
            .with_map_name("SouthernShelf_P");
        for i in 0..200 {
            shelf_state.open_container(i).expect("open SouthernShelf_P locker");
        }
        assert!(
            shelf_state.pickups().iter().any(|p| matches!(
                &p.kind,
                LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield
            )),
            "SouthernShelf_P lockers must still emit shields"
        );

        // 3. WD2 perched/arc/ballistic spawn entry points on Glacial_P intercept any shield/mod drop.
        let mut wd2_glacial = LootWorldState::empty().with_map_name("Glacial_P");
        let drop_origin = [0.0, 0.0, 40.0];
        let drop_rest = [50.0, 0.0, 0.0];
        let drop_vel = [60.0, 0.0, 120.0];
        let container_idx = 1u32;
        for slot in [
            GearSlotKind::Shield,
            GearSlotKind::GrenadeMod,
            GearSlotKind::ClassMod,
            GearSlotKind::Relic,
        ] {
            let item = GearItem::new(99, slot, "Synth Early Gear", "Pangolin", "Uncommon", 1, 45, Vec::new(), None);
            wd2_glacial.spawn_perched_container_pickup(
                drop_origin, 0.0, 0.0,
                LootPickupKind::Gear { item: Box::new(item.clone()) },
                None, container_idx, "LootSocket_0", 0.0,
            );
            wd2_glacial.spawn_pickup_with_arc(
                drop_origin, drop_rest,
                LootPickupKind::Gear { item: Box::new(item.clone()) },
                None,
            );
            wd2_glacial.spawn_pickup_ballistic(
                drop_origin, drop_vel, 0.0,
                LootPickupKind::Gear { item: Box::new(item) },
                None, None,
            );
        }
        assert_eq!(wd2_glacial.pickups().len(), 12);
        for pickup in wd2_glacial.pickups() {
            assert!(
                !matches!(pickup.kind, LootPickupKind::Gear { .. }),
                "Glacial_P WD2/world drop entry must substitute shield/mod with early consumable, got {:?}",
                pickup.kind
            );
        }

        // 4. Boss & enemy pool rolls at GameStage <= 1 emit ZERO shields/grenade/class/relic drops,
        //    while level 3+ keeps SouthernShelf_P / Sanctuary_P shields intact.
        for pool in [
            BossLootPoolKind::StandardEnemy,
            BossLootPoolKind::BadassEnemy,
            BossLootPoolKind::WeaponChest,
            BossLootPoolKind::KnuckleDragger,
            BossLootPoolKind::BoomBewm,
            BossLootPoolKind::CaptainFlynt,
        ] {
            for seed in 0..50u64 {
                let drops = roll_boss_pool_drops(pool, 1, 0x1000 + seed);
                for d in &drops {
                    assert!(
                        !matches!(d.kind, LootPickupKind::Gear { .. }),
                        "pool {:?} at GameStage 1 must never emit shields/mods: {:?}",
                        pool,
                        d.kind
                    );
                }
            }
        }
        // KnuckleDragger at level 2 (still < MIN_SHIELD_DROP_GAME_STAGE 3) also drops no shield.
        for seed in 0..20u64 {
            let drops = roll_boss_pool_drops(BossLootPoolKind::KnuckleDragger, 2, 0x2000 + seed);
            for d in &drops {
                assert!(
                    !matches!(
                        &d.kind,
                        LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield
                    ),
                    "KnuckleDragger at level 2 must not emit shields"
                );
            }
        }
        // SouthernShelf_P level 3+ bosses still drop shields cleanly.
        let shelf_drops = roll_southern_shelf_boss_drops(SouthernShelfBossKind::Boom, 3, 42);
        assert!(shelf_drops.iter().any(|d| matches!(
            &d.kind,
            LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield
        )));
        let flynt_drops = roll_boss_pool_drops(BossLootPoolKind::CaptainFlynt, 5, 42);
        assert!(flynt_drops.iter().any(|d| matches!(
            &d.kind,
            LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield
        )));
    }

    #[test]
    fn loot_disk_cache_env_and_default_dir_resolution_rules() {
        use std::ffi::OsStr;

        assert!(loot_default_disk_cache_dir().is_none());
        let repo = LootScratchDir::new("loot_repo_root");
        fs::write(repo.0.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::create_dir_all(repo.0.join("crates").join("sub")).unwrap();
        let nested = repo.0.join("crates").join("sub");

        assert_eq!(
            loot_resolve_default_disk_cache_dir_from(None, None, Some(&nested), None),
            Some(repo.0.join("local").join("cache").join("meta_v1")),
        );
        assert_eq!(
            loot_resolve_default_disk_cache_dir_from(
                Some(OsStr::new("1")),
                Some(OsStr::new("/tmp/ignored")),
                Some(&nested),
                None,
            ),
            None,
        );
        assert_eq!(
            loot_resolve_default_disk_cache_dir_from(
                Some(OsStr::new("0")),
                Some(OsStr::new("/tmp/custom_meta_cache")),
                Some(&nested),
                None,
            ),
            Some(PathBuf::from("/tmp/custom_meta_cache")),
        );
    }

    #[test]
    #[ignore = "W6-4 combined real-install Glacial_P benchmark: loot < 50 ms and localization+challenges+fast_travel warm < 30 ms"]
    fn real_install_glacial_w6_4_combined_startup_benchmark() {
        use crate::fast_travel_station::{
            FastTravelStationsState, discover_installed_travel_destinations_sorted_with_cache_dir,
        };
        use ow_assets::challenges::{clear_challenges_cache, extract_challenges_from_cooked_with_cache_dir};
        use ow_assets::localization::{GameTextCatalog, clear_localization_cache};

        let _guard = loot_disk_test_guard();
        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .expect("set OPENWILLOW_BL2 or OW_BL2_ROOT");
        let install = crate::find_install(&root).expect("installed Borderlands 2");
        let cache_dir = LootScratchDir::new("w6_4_combined_bench");

        let glacial_levels = [
            "Glacial_P",
            "Glacial_Audio",
            "Glacial_Dynamic",
            "Glacial_FX",
            "Glacial_Light",
            "Glacial_Px",
            "Glacial_Skybox",
            "Glacial_Tundra",
        ];
        let map_pkgs: Vec<PathBuf> = glacial_levels
            .iter()
            .filter_map(|lvl| ow_core::install::resolve(&install.cooked, &format!("{lvl}.upk")).ok().flatten())
            .collect();

        // Load Glacial_P scene once for FastTravelStationsState::load_from_scene_with_cache_dir.
        let loaded = ow_assets::movement::sanctuary::load(&install.cooked, "Glacial_P")
            .expect("load Glacial_P scene");
        let mut defs = loaded.defs;
        let mut space = ow_object::heap::ObjectSpace::new();

        // --- COLD PASS ---
        Package::clear_load_cache();
        clear_localization_cache();
        clear_challenges_cache();

        let t_loot_c = std::time::Instant::now();
        let loot_cold = build_scoped_interactive_map_census_with_cache_dir(
            &install.cooked,
            &glacial_levels,
            Some(&cache_dir.0),
        );
        let loot_cold_us = t_loot_c.elapsed().as_micros();
        assert!(loot_cold.files.len() <= 4);
        let mv_cold = MapView::open_for_mode(&loot_cold, &install.root, "Glacial_P", ow_core::ParityMode::Off);
        assert!(mv_cold.is_ok());

        let t_loc_c = std::time::Instant::now();
        let loc_cold = GameTextCatalog::load_for_map_with_cache_dir(&install.cooked, &map_pkgs, Some(&cache_dir.0));
        let loc_cold_us = t_loc_c.elapsed().as_micros();

        let t_ch_c = std::time::Instant::now();
        let ch_cold = extract_challenges_from_cooked_with_cache_dir(&install.cooked, Some(&cache_dir.0))
            .expect("cold challenges");
        let ch_cold_us = t_ch_c.elapsed().as_micros();

        let t_ftd_c = std::time::Instant::now();
        let ftd_cold = discover_installed_travel_destinations_sorted_with_cache_dir(&install.cooked, Some(&cache_dir.0));
        let ftd_cold_us = t_ftd_c.elapsed().as_micros();

        let t_fts_c = std::time::Instant::now();
        let fts_cold = FastTravelStationsState::load_from_scene_with_cache_dir(
            &loaded.scene,
            &mut defs,
            &mut space,
            Some(&cache_dir.0),
        )
        .expect("cold ft scene");
        let fts_cold_us = t_fts_c.elapsed().as_micros();

        // --- WARM PASS (all in-memory caches cleared -> pure on-disk meta cache load!) ---
        Package::clear_load_cache();
        clear_localization_cache();
        clear_challenges_cache();

        let t_loot_w = std::time::Instant::now();
        let loot_warm = build_scoped_interactive_map_census_with_cache_dir(
            &install.cooked,
            &glacial_levels,
            Some(&cache_dir.0),
        );
        let loot_warm_us = t_loot_w.elapsed().as_micros();
        assert_eq!(loot_cold, loot_warm);
        let mv_warm = MapView::open_for_mode(&loot_warm, &install.root, "Glacial_P", ow_core::ParityMode::Off);
        assert!(mv_warm.is_ok());

        let t_loc_w = std::time::Instant::now();
        let loc_warm = GameTextCatalog::load_for_map_with_cache_dir(&install.cooked, &map_pkgs, Some(&cache_dir.0));
        let loc_warm_us = t_loc_w.elapsed().as_micros();
        assert_eq!(loc_cold, loc_warm);

        let t_ch_w = std::time::Instant::now();
        let ch_warm = extract_challenges_from_cooked_with_cache_dir(&install.cooked, Some(&cache_dir.0))
            .expect("warm challenges");
        let ch_warm_us = t_ch_w.elapsed().as_micros();
        assert_eq!(ch_cold, ch_warm);

        let t_ftd_w = std::time::Instant::now();
        let ftd_warm = discover_installed_travel_destinations_sorted_with_cache_dir(&install.cooked, Some(&cache_dir.0));
        let ftd_warm_us = t_ftd_w.elapsed().as_micros();
        assert_eq!(ftd_cold, ftd_warm);

        let t_fts_w = std::time::Instant::now();
        let fts_warm = FastTravelStationsState::load_from_scene_with_cache_dir(
            &loaded.scene,
            &mut defs,
            &mut space,
            Some(&cache_dir.0),
        )
        .expect("warm ft scene");
        let fts_warm_us = t_fts_w.elapsed().as_micros();
        assert_eq!(fts_cold.counts(), fts_warm.counts());
        assert_eq!(fts_cold.stations().len(), fts_warm.stations().len());

        let meta_warm_combined_us = loc_warm_us + ch_warm_us + ftd_warm_us + fts_warm_us;
        println!(
            "W6-4 Glacial_P combined benchmark:\n  loot & vendors : cold={}.{:03} ms, warm={}.{:03} ms (was 1943.068 ms)\n  localization   : cold={}.{:03} ms, warm={}.{:03} ms ({} subs, {} missions, {} prompts, {} areas)\n  challenges     : cold={}.{:03} ms, warm={}.{:03} ms ({} defs)\n  ft destinations: cold={}.{:03} ms, warm={}.{:03} ms ({} dests)\n  ft scene state : cold={}.{:03} ms, warm={}.{:03} ms (counts={:?})\n  COMBINED meta warm (loc+ch+ftd+fts): {}.{:03} ms",
            loot_cold_us / 1000, loot_cold_us % 1000, loot_warm_us / 1000, loot_warm_us % 1000,
            loc_cold_us / 1000, loc_cold_us % 1000, loc_warm_us / 1000, loc_warm_us % 1000,
            loc_warm.subtitles.len(), loc_warm.missions.len(), loc_warm.map_text.interaction_prompts.len(), loc_warm.map_text.discovery_areas.len(),
            ch_cold_us / 1000, ch_cold_us % 1000, ch_warm_us / 1000, ch_warm_us % 1000, ch_warm.len(),
            ftd_cold_us / 1000, ftd_cold_us % 1000, ftd_warm_us / 1000, ftd_warm_us % 1000, ftd_warm.len(),
            fts_cold_us / 1000, fts_cold_us % 1000, fts_warm_us / 1000, fts_warm_us % 1000, fts_warm.counts(),
            meta_warm_combined_us / 1000, meta_warm_combined_us % 1000,
        );
        assert!(loot_warm_us < loot_cold_us, "Glacial_P warm loot census cache must beat cold scan ({loot_warm_us} us vs {loot_cold_us} us)");
        assert!(loot_warm_us < 100_000, "Glacial_P loot census warm cache must be < 100 ms, got {loot_warm_us} us");
        assert!(meta_warm_combined_us < 30_000, "combined meta warm must be < 30 ms, got {meta_warm_combined_us} us");
    }
}

#[cfg(test)]
mod cooked_globals_tests {
    use super::*;
    use crate::loadout::{CookedRarityColorEntry, GestaltParts};
    use crate::weapon::WeaponStats;

    fn synthetic_weapon_pickup(rarity: &str) -> LootPickup {
        let stats = WeaponStats::new(24.0, 0.18, Some(1.0), Some(4000.0));
        let slot = LoadoutSlot::new(
            "ToyRepeater",
            "Synth",
            WeaponFamily::Pistol,
            rarity,
            4,
            stats,
            GestaltParts::default(),
        );
        LootPickup {
            id: 42,
            position: [10.0, 20.0, 30.0],
            kind: LootPickupKind::Weapon { slot: Box::new(slot) },
            source_container: None,
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            orientation: None,
            perched: false,
            suppress_beam: false,
            non_interactive: false,
            container_socket: None,
            flavor: None,
            bounce_arc: None,
            ballistic: None,
            age_sec: 0.0,
        }
    }

    #[test]
    fn loot_beam_color_uses_cooked_globals_when_present_and_falls_back_when_absent() {
        let cooked = CookedGlobalsData {
            rarity_colors: vec![
                CookedRarityColorEntry {
                    min_level: 3,
                    max_level: 3,
                    linear_rgb: [0.05, 0.25, 0.85],
                    srgb_rgba: [64, 136, 238, 255],
                },
                CookedRarityColorEntry {
                    min_level: 5,
                    max_level: 5,
                    linear_rgb: [0.90, 0.40, 0.04],
                    srgb_rgba: [244, 169, 57, 255],
                },
            ],
            player_damage_by_level_diff: Vec::new(),
            ai_damage_by_level_diff: Vec::new(),
        };

        let rare_pickup = synthetic_weapon_pickup("Rare");
        let default_beam = rare_pickup.beam_visual_with(None);
        let cooked_beam = rare_pickup.beam_visual_with(Some(&cooked));
        assert!(default_beam.is_valid());
        assert!(cooked_beam.is_valid());
        assert_ne!(default_beam.color_rgb, cooked_beam.color_rgb);
        // Rare pillar applies 1.10 HDR boost to cooked linear RGB.
        assert!((cooked_beam.color_rgb[0] - 0.05 * 1.10).abs() < 1e-5);
        assert!((cooked_beam.color_rgb[1] - 0.25 * 1.10).abs() < 1e-5);
        assert!((cooked_beam.color_rgb[2] - 0.85 * 1.10).abs() < 1e-5);

        // Unmatched tier ("Epic", level 4) falls back cleanly to default stand-in beam color.
        let epic_default = beam_color_for_rarity_with(None, "Epic");
        let epic_with_partial = beam_color_for_rarity_with(Some(&cooked), "Epic");
        assert_eq!(epic_default, epic_with_partial);

        // Cash/Ammo/Health static pickups stay unchanged regardless of cooked rarity table.
        let cash = LootPickupKind::Cash { amount: 50 };
        assert_eq!(cash.beam_style_with(None), cash.beam_style_with(Some(&cooked)));
    }
}

#[cfg(test)]
mod auto_pickup_tests {
    use super::*;
    use crate::inventory::GearItem;
    use crate::loadout::GestaltParts;
    use crate::weapon::WeaponStats;

    fn make_synthetic_weapon() -> LootPickupKind {
        let stats = WeaponStats::new(20.0, 0.2, Some(1.0), Some(3000.0));
        let slot = LoadoutSlot::new(
            "SynthPistol",
            "SynthMfr",
            WeaponFamily::Pistol,
            "Uncommon",
            3,
            stats,
            GestaltParts::default(),
        );
        LootPickupKind::Weapon { slot: Box::new(slot) }
    }

    fn make_synthetic_gear(slot: GearSlotKind, title: &str) -> LootPickupKind {
        LootPickupKind::Gear {
            item: Box::new(GearItem::new(
                100,
                slot,
                title,
                "SynthMfr",
                "Rare",
                5,
                250,
                Vec::new(),
                None,
            )),
        }
    }

    #[test]
    fn settled_walk_over_auto_pickup_collects_consumables_and_currency_only() {
        let mut world = LootWorldState::empty();
        let feet = [100.0, 200.0, 50.0];

        let cash_id = world.spawn_pickup([120.0, 210.0, 50.0], LootPickupKind::Cash { amount: 25 }, None);
        let ammo_id = world.spawn_pickup(
            [140.0, 200.0, 55.0],
            LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
            None,
        );
        let health_id = world.spawn_pickup([100.0, 260.0, 150.0], LootPickupKind::Health { amount: 35.0 }, None);
        let eridium_id = world.spawn_eridium_pickup([100.0, 200.0, 70.0], [130.0, 220.0, 50.0], 2, false, None);
        let grenade_id = world.spawn_grenade_pickup([100.0, 200.0, 70.0], [90.0, 220.0, 50.0], 1, None);

        // Freshly spawned pickups (< AUTO_PICKUP_SETTLE_SEC = 0.55 s) must wait before auto-collecting,
        // even after the 0.38 s parabolic bounce arc has landed.
        assert!(AUTO_PICKUP_SETTLE_SEC > DEFAULT_PICKUP_ARC_SECONDS);
        assert!(world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true).is_empty());
        world.step(0.20);
        assert!(world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true).is_empty());
        world.step(0.20);
        assert!(
            world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true).is_empty(),
            "pickups at t=0.40s must stay visible before AUTO_PICKUP_SETTLE_SEC (0.55s)"
        );
        assert_eq!(world.pickups().len(), 5);

        // Once settled (>= 0.55 s), walking over collects all 5 floor-ejected currency/consumable pickups.
        world.step(0.20);
        let collected = world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true);
        let ids: Vec<u64> = collected.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![cash_id, ammo_id, health_id, eridium_id, grenade_id]);
        assert!(world.pickups().is_empty());
    }

    #[test]
    fn cash_stack_resolves_cooked_cash_pickup_mesh_and_perched_consumables_skip_auto_collect() {
        assert!(
            AUTO_PICKUP_SETTLE_SEC > DEFAULT_PICKUP_ARC_SECONDS,
            "AUTO_PICKUP_SETTLE_SEC ({AUTO_PICKUP_SETTLE_SEC}) must exceed DEFAULT_PICKUP_ARC_SECONDS ({DEFAULT_PICKUP_ARC_SECONDS})"
        );
        let cash_spec = StaticPickupFlavor::CashStack.gear_visual_spec();
        assert_eq!(
            cash_spec.skeletal_mesh_path.as_deref(),
            Some(crate::gear_visuals::CASH_PICKUP_MESH)
        );
        assert_eq!(
            cash_spec.skeletal_mesh_path.as_deref(),
            Some("Prop_Pickups.Meshes.CashPickup")
        );

        let mut world = LootWorldState::empty();
        let feet = [100.0_f32, 200.0, 50.0];
        let perched_cash = world.spawn_perched_pickup(
            feet,
            45.0,
            0.0,
            LootPickupKind::Cash { amount: 25 },
            Some(StaticPickupFlavor::CashStack),
            None,
        );
        let perched_ammo = world.spawn_perched_pickup(
            feet,
            45.0,
            0.0,
            LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
            None,
            None,
        );
        let perched_health = world.spawn_perched_pickup(
            feet,
            45.0,
            0.0,
            LootPickupKind::Health { amount: 30.0 },
            Some(StaticPickupFlavor::HealthVial),
            None,
        );
        let floor_cash = world.spawn_pickup(feet, LootPickupKind::Cash { amount: 10 }, None);

        // Even well past AUTO_PICKUP_SETTLE_SEC, perched shelf consumables NEVER auto-vacuum.
        world.step(2.0);
        let collected = world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true);
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].id, floor_cash);

        // All 3 perched shelf pickups remain visible and manually collectible via collect_pickup.
        let remaining_ids: Vec<u64> = world.pickups().iter().map(|p| p.id).collect();
        assert_eq!(remaining_ids, vec![perched_cash, perched_ammo, perched_health]);
        assert!(world.pickups().iter().all(|p| p.perched && !p.is_airborne() && !p.is_auto_pickup()));
        assert!(world.collect_pickup(perched_cash).is_some());
        assert_eq!(world.pickups().len(), 2);
    }

    #[test]
    fn auto_pickup_respects_can_collect_cap_distance_and_never_collects_weapons_or_gear() {
        let mut world = LootWorldState::empty();
        let feet = [0.0, 0.0, 0.0];

        // Health vial at player feet when player is at full HP -> skipped by can_collect.
        let health_id = world.spawn_pickup([10.0, 0.0, 0.0], LootPickupKind::Health { amount: 25.0 }, None);
        // Cash within exact radius (100 uu) and vertical cap (110 uu) -> collected.
        let near_cash_id = world.spawn_pickup([100.0, 0.0, 110.0], LootPickupKind::Cash { amount: 15 }, None);
        // Cash beyond horizontal radius (101 uu) -> skipped.
        let far_horiz_id = world.spawn_pickup([101.0, 0.0, 0.0], LootPickupKind::Cash { amount: 15 }, None);
        // Cash beyond vertical delta (111 uu) -> skipped.
        let far_vert_id = world.spawn_pickup([0.0, 0.0, 111.0], LootPickupKind::Cash { amount: 15 }, None);
        // Weapon & all four equippable GearSlotKinds right at player feet -> NEVER auto-collect.
        let wep_id = world.spawn_pickup([0.0, 0.0, 0.0], make_synthetic_weapon(), None);
        let shield_id = world.spawn_pickup([0.0, 0.0, 0.0], make_synthetic_gear(GearSlotKind::Shield, "Shield"), None);
        let com_id = world.spawn_pickup([0.0, 0.0, 0.0], make_synthetic_gear(GearSlotKind::ClassMod, "Com"), None);
        let relic_id = world.spawn_pickup([0.0, 0.0, 0.0], make_synthetic_gear(GearSlotKind::Relic, "Relic"), None);
        let gmod_id = world.spawn_pickup([0.0, 0.0, 0.0], make_synthetic_gear(GearSlotKind::GrenadeMod, "GMod"), None);

        for p in world.pickups() {
            let expected_auto = matches!(p.id, id if id == health_id || id == near_cash_id || id == far_horiz_id || id == far_vert_id);
            assert_eq!(p.is_auto_pickup(), expected_auto, "pickup id={} is_auto_pickup mismatch", p.id);
        }

        world.step(AUTO_PICKUP_SETTLE_SEC);

        // Full HP: predicate refuses Health pickups, allows everything else.
        let collected = world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |p| {
            !matches!(p.kind, LootPickupKind::Health { .. })
        });
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].id, near_cash_id);

        // Health, out-of-range cash, weapon, and all 4 gear items remain untouched on the ground.
        let remaining_ids: Vec<u64> = world.pickups().iter().map(|p| p.id).collect();
        assert_eq!(
            remaining_ids,
            vec![health_id, far_horiz_id, far_vert_id, wep_id, shield_id, com_id, relic_id, gmod_id]
        );

        // Non-finite feet or negative radius safely return empty.
        assert!(world.collect_auto_pickups([f32::NAN, 0.0, 0.0], AUTO_PICKUP_RADIUS_UU, |_| true).is_empty());
        assert!(world.collect_auto_pickups(feet, -5.0, |_| true).is_empty());
    }

    #[test]
    fn spawn_perched_weapon_pickup_stays_stationary_at_socket_coords() {
        let mut world = LootSystem::empty();
        let stats = WeaponStats::new(15.0, 0.20, Some(1.0), Some(4500.0));
        let slot = LoadoutSlot::new(
            "Synth Basic Repeater",
            "SynthDahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            stats,
            GestaltParts::default(),
        );
        let socket_pos = [320.5_f32, -144.25, 64.0];
        let socket_yaw_deg = 127.5_f32;
        let socket_pitch_deg = 18.25_f32;

        let id = world.spawn_perched_weapon_pickup(socket_pos, socket_yaw_deg, socket_pitch_deg, slot);
        assert_eq!(world.pickups().len(), 1);
        let p0 = &world.pickups()[0];
        assert_eq!(p0.id, id);
        assert!(p0.perched);
        assert!(!p0.is_airborne(), "perched weapon pickup must start settled with zero bounce arc");
        assert_eq!(p0.position, socket_pos);
        assert_eq!(p0.rest_position(), socket_pos);
        assert!((p0.yaw_deg - socket_yaw_deg).abs() < 1e-4);
        assert!((p0.pitch_deg - socket_pitch_deg).abs() < 1e-4);

        // Stepping simulation repeatedly must never scatter or drop the perched weapon.
        for _ in 0..120 {
            let updates = world.step(1.0 / 60.0);
            assert!(updates.is_empty());
        }
        let p1 = &world.pickups()[0];
        assert_eq!(p1.position, socket_pos);
        assert!((p1.current_yaw_deg() - socket_yaw_deg).abs() < 1e-4);
        assert!((p1.pitch_deg - socket_pitch_deg).abs() < 1e-4);
        assert!(p1.age_sec >= 1.9);

        // Walk-over auto-pickup never collects perched weapons.
        assert!(world.collect_auto_pickups(socket_pos, AUTO_PICKUP_RADIUS_UU, |_| true).is_empty());
        assert_eq!(world.pickups().len(), 1);

        // 3D visual descriptor carries exact perched position, yaw, pitch, and weapon display metadata.
        let visuals = world.pickup_3d_visuals();
        assert_eq!(visuals.len(), 1);
        assert_eq!(visuals[0].id, id);
        assert_eq!(visuals[0].position, socket_pos);
        assert!((visuals[0].yaw_deg - socket_yaw_deg).abs() < 1e-4);
        assert!((visuals[0].pitch_deg - socket_pitch_deg).abs() < 1e-4);
        assert!(matches!(visuals[0].kind, LootPickup3dKind::Weapon { .. }));

        // Display gate cleanly suppresses beam and aim interaction while cabinet is closed.
        assert_eq!(world.loot_beams().len(), 1);
        assert!(world.set_pickup_display_gate(id, true, true));
        assert!(world.loot_beams().is_empty());
        let empty_world = CollisionWorld::new(Vec::new());
        assert!(
            world
                .update_aim(
                    &empty_world,
                    [f64::from(socket_pos[0]) - 60.0, f64::from(socket_pos[1]), f64::from(socket_pos[2]) + 10.0],
                    Rotator::new(0, 0, 0),
                )
                .is_none()
        );

        // Unlocking restores beam and aim interaction; remove_pickup clears it cleanly.
        assert!(world.set_pickup_display_gate(id, false, false));
        assert_eq!(world.loot_beams().len(), 1);
        assert!(world.remove_pickup(id));
        assert!(world.pickups().is_empty());
        assert!(!world.remove_pickup(id));
    }
}

#[cfg(test)]
mod w2_boss_chest_and_eridium_tests {
    use super::*;

    #[test]
    fn eridium_bar_has_purple_beam_auto_pickups_at_cash_radius_and_clamps_player_counter() {
        let mut world = LootWorldState::empty();
        let feet = [200.0_f32, -100.0, 40.0];
        let bar_id = world.spawn_eridium_bar([260.0, -100.0, 40.0], 3, None);
        let cash_id = world.spawn_pickup([240.0, -100.0, 40.0], LootPickupKind::Cash { amount: 25 }, None);

        let bar = world.pickups().iter().find(|p| p.id == bar_id).expect("eridium bar present");
        assert!(bar.is_eridium());
        assert_eq!(bar.eridium_amount(), Some(3));
        assert!(bar.is_auto_pickup());
        assert_eq!(bar.display_label(), "3 Eridium");
        let beam = bar.beam_visual();
        assert_eq!(beam.color_rgb, LOOT_BEAM_COLOR_ERIDIUM);
        assert_eq!(beam.rarity_label, "Eridium");

        // Must wait for AUTO_PICKUP_SETTLE_SEC before collecting.
        let mut eridium_counter = MAX_PLAYER_ERIDIUM - 2;
        assert!(
            world
                .collect_auto_pickups_with_eridium(feet, AUTO_PICKUP_RADIUS_UU, &mut eridium_counter, |_| true)
                .is_empty()
        );
        assert_eq!(eridium_counter, MAX_PLAYER_ERIDIUM - 2);

        // Once settled, both Eridium bar and cash auto-collect; Eridium counter clamps cleanly at MAX_PLAYER_ERIDIUM.
        world.step(AUTO_PICKUP_SETTLE_SEC);
        let collected = world.collect_auto_pickups_with_eridium(
            feet,
            AUTO_PICKUP_RADIUS_UU,
            &mut eridium_counter,
            |_| true,
        );
        assert_eq!(collected.len(), 2);
        assert_eq!(eridium_counter, MAX_PLAYER_ERIDIUM);
        let eridium_receipt = collected.iter().find(|c| c.id == bar_id).expect("eridium receipt");
        assert!(eridium_receipt.is_eridium());
        assert_eq!(eridium_receipt.eridium_amount(), Some(3));
        let mut sdu_wallet = crate::loadout::EridiumSduState::new(4);
        assert_eq!(eridium_receipt.apply_eridium_to_sdu(&mut sdu_wallet), 3);
        assert_eq!(sdu_wallet.eridium(), 7);
        let cash_receipt = collected.iter().find(|c| c.id == cash_id).expect("cash receipt");
        assert!(!cash_receipt.is_eridium());
        assert_eq!(cash_receipt.eridium_amount(), None);
        assert_eq!(cash_receipt.apply_eridium_to(&mut eridium_counter), 0);
        assert_eq!(cash_receipt.apply_eridium_to_sdu(&mut sdu_wallet), 0);
    }

    #[test]
    fn southern_shelf_boss_drop_tables_scale_by_level_and_guarantee_weapon_shield_and_eridium() {
        for (boss, expected_elem) in [
            (SouthernShelfBossKind::Boom, "explosive"),
            (SouthernShelfBossKind::Bewm, "explosive"),
            (SouthernShelfBossKind::CaptainFlynt, "fire"),
        ] {
            let low = roll_southern_shelf_boss_drops(boss, 3, 0x1234_5678);
            let high = roll_southern_shelf_boss_drops(boss, 15, 0x1234_5678);
            assert!(low.len() >= 5);

            let low_wep = low
                .iter()
                .find_map(|d| match &d.kind {
                    LootPickupKind::Weapon { slot } => Some(slot.as_ref()),
                    _ => None,
                })
                .expect("boss must drop guaranteed weapon");
            let high_wep = high
                .iter()
                .find_map(|d| match &d.kind {
                    LootPickupKind::Weapon { slot } => Some(slot.as_ref()),
                    _ => None,
                })
                .expect("high-level boss must drop guaranteed weapon");

            assert_eq!(low_wep.level, 3);
            assert_eq!(high_wep.level, 15);
            assert_eq!(low_wep.card_element.as_deref(), Some(expected_elem));
            assert_eq!(low_wep.rarity_name, "Rare");
            assert!(
                high_wep.stats.damage > low_wep.stats.damage * 2.0,
                "level 15 boss weapon damage ({}) must scale above level 3 ({})",
                high_wep.stats.damage,
                low_wep.stats.damage
            );

            assert!(low.iter().any(|d| matches!(
                &d.kind,
                LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield && item.level == 3
            )));
            assert!(low.iter().any(|d| matches!(
                d.flavor,
                Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
            )));
        }

        // Spawning boss loot into LootWorldState produces finite airborne scatter arcs that settle cleanly.
        let mut world = LootWorldState::empty();
        let ids = world.spawn_southern_shelf_boss_loot(
            SouthernShelfBossKind::CaptainFlynt,
            [500.0, 200.0, 100.0],
            4,
        );
        assert_eq!(ids.len(), 5);
        assert!(world.pickups().iter().all(|p| p.position.iter().all(|c| c.is_finite())));
        world.step(1.0);
        assert!(world.pickups().iter().all(|p| !p.is_airborne() && p.position.iter().all(|c| c.is_finite())));
    }

    #[test]
    fn sanctuary_chest_drop_tables_cover_white_red_moxxi_and_crimson_raiders_hq() {
        let white = roll_sanctuary_chest_drops(SanctuaryChestKind::WhiteChest, 8, 42);
        let red = roll_sanctuary_chest_drops(SanctuaryChestKind::RedChest, 8, 42);
        let moxxi = roll_sanctuary_chest_drops(SanctuaryChestKind::MoxxiTipJar, 9, 42);
        let hq = roll_sanctuary_chest_drops(SanctuaryChestKind::CrimsonRaidersHq, 8, 42);

        assert!(white.iter().any(|d| matches!(&d.kind, LootPickupKind::Weapon { slot } if slot.level == 8)));
        assert_eq!(
            red.iter().filter(|d| matches!(d.kind, LootPickupKind::Weapon { .. })).count(),
            2
        );
        assert!(red.iter().any(|d| matches!(d.flavor, Some(StaticPickupFlavor::EridiumBar))));
        assert!(moxxi.iter().any(|d| matches!(
            &d.kind,
            LootPickupKind::Weapon { slot }
            if slot.weapon_type == WeaponFamily::Smg
                && matches!(slot.card_element.as_deref(), Some("fire" | "corrosive"))
                && slot.level == 9
        )));
        assert!(hq.iter().any(|d| matches!(
            &d.kind,
            LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield && item.level == 8
        )));
        assert!(hq.iter().any(|d| matches!(
            d.flavor,
            Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
        )));

        let mut world = LootWorldState::empty();
        let spawned = world.spawn_sanctuary_chest_loot(SanctuaryChestKind::RedChest, [0.0, 0.0, 0.0], 8);
        assert_eq!(spawned.len(), red.len());
    }

    #[test]
    fn nan_inf_and_huge_scatter_velocity_settle_time_and_auto_pickup_radius_are_guarded() {
        let mut world = LootWorldState::empty();

        // NaN/Inf scatter velocity, huge velocity, and NaN/negative/huge arc duration & apex sanitize cleanly.
        let pid_nan = world.spawn_pickup_with_scatter(
            [f32::NAN, 10.0, 20.0],
            [f32::INFINITY, f32::NAN, -100.0],
            f32::NAN,
            f32::NEG_INFINITY,
            LootPickupKind::Cash { amount: 15 },
            None,
            None,
        );
        let pid_fast = world.spawn_pickup_with_scatter(
            [0.0, 0.0, 0.0],
            [100_000.0, 0.0, 0.0],
            100.0,
            10_000.0,
            LootPickupKind::Cash { amount: 20 },
            Some(StaticPickupFlavor::EridiumBar),
            None,
        );

        let p_nan = world.pickups().iter().find(|p| p.id == pid_nan).unwrap();
        assert!(p_nan.position.iter().all(|c| c.is_finite()));
        assert!(p_nan.rest_position().iter().all(|c| c.is_finite()));

        let p_fast = world.pickups().iter().find(|p| p.id == pid_fast).unwrap();
        let rest_fast = p_fast.rest_position();
        assert!(rest_fast.iter().all(|c| c.is_finite()));
        let max_expected_reach = MAX_SCATTER_SPEED_UU_S * MAX_PICKUP_ARC_SECONDS + 1.0;
        assert!(rest_fast[0] <= max_expected_reach);

        // Huge finite dt clamps cleanly without overflowing age_sec to Inf.
        world.step(f32::MAX);
        for p in world.pickups() {
            assert!(p.age_sec.is_finite() && p.age_sec <= MAX_PICKUP_AGE_SEC);
            assert!(p.position.iter().all(|c| c.is_finite()));
            assert!(!p.is_airborne());
        }

        // Auto-pickup clamps huge finite radius at MAX_AUTO_PICKUP_RADIUS_UU and rejects NaN/Inf/negative.
        let far_id = world.spawn_eridium_bar([MAX_AUTO_PICKUP_RADIUS_UU + 50.0, 0.0, 0.0], 2, None);
        world.step(AUTO_PICKUP_SETTLE_SEC);
        assert!(world.collect_auto_pickups([0.0, 0.0, 0.0], f32::INFINITY, |_| true).is_empty());
        assert!(world.collect_auto_pickups([0.0, 0.0, 0.0], f32::NAN, |_| true).is_empty());
        assert!(world.collect_auto_pickups([0.0, 0.0, 0.0], -10.0, |_| true).is_empty());
        let collected = world.collect_auto_pickups([0.0, 0.0, 0.0], 99_999.0, |_| true);
        assert!(!collected.iter().any(|c| c.id == far_id), "radius must clamp to MAX_AUTO_PICKUP_RADIUS_UU");
    }

    #[test]
    fn w6_5_perched_container_pickups_ride_sockets_and_gate_beam_until_reveal_threshold() {
        let mut world = LootWorldState::empty();
        let pid = world.spawn_perched_container_pickup(
            [10.0, 20.0, 13.3],
            0.0,
            0.0,
            LootPickupKind::Ammo {
                family: WeaponFamily::Pistol,
                amount: 18,
            },
            Some(StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol)),
            7,
            "Ammo3",
            0.0,
        );
        let p0 = world.pickups().iter().find(|p| p.id == pid).expect("spawned pickup");
        assert!(p0.perched);
        assert_eq!(p0.container_socket, Some((7, "Ammo3".to_string())));
        assert!(p0.suppress_beam, "beam must stay hidden on closed frame 0");
        assert!(p0.non_interactive, "prompt/aim must stay hidden on closed frame 0");
        assert!(world.loot_beams().is_empty(), "no beams piercing closed container lid");
        assert_eq!(world.pickup_3d_visuals().len(), 1, "3D mesh rides tray during open");

        // Just below reveal threshold (0.44): position updates along tray, beam/aim still gated.
        let n_mid = world.sync_perched_container_pickups(|cid, sock| {
            assert_eq!((cid, sock), (7, "Ammo3"));
            Some((0.44, [15.0, 42.0, 41.8], 45.0, 0.0))
        });
        assert_eq!(n_mid, 1);
        assert!(world.loot_beams().is_empty());
        let p_mid = world.pickups().iter().find(|p| p.id == pid).unwrap();
        assert_eq!(p_mid.position, [15.0, 42.0, 41.8]);
        assert!((p_mid.yaw_deg - 45.0).abs() < 1e-4);
        assert!(p_mid.non_interactive);

        // At reveal threshold (0.45): beam & interaction unlock.
        let n_rev = world.sync_perched_container_pickups(|_, _| {
            Some((PERCHED_CONTAINER_REVEAL_FRACTION, [18.0, 56.0, 52.0], 72.0, 0.0))
        });
        assert_eq!(n_rev, 1);
        assert_eq!(world.loot_beams().len(), 1);
        let p_rev = world.pickups().iter().find(|p| p.id == pid).unwrap();
        assert!(!p_rev.suppress_beam && !p_rev.non_interactive);

        // At open_fraction = 1.0: rests at final open tray socket pose.
        let n_open = world.sync_perched_container_pickups(|_, _| {
            Some((1.0, [20.2, 67.3, 60.8], 90.0, 0.0))
        });
        assert_eq!(n_open, 1);
        let p_open = world.pickups().iter().find(|p| p.id == pid).unwrap();
        assert_eq!(p_open.position, [20.2, 67.3, 60.8]);
        assert!((p_open.yaw_deg - 90.0).abs() < 1e-4);

        // set_pickup_pose updates valid coordinates and rejects NaN/Inf without corrupting state.
        assert!(world.set_pickup_pose(pid, [21.0, 68.0, 61.0], 450.0, 12.5));
        let p_set = world.pickups().iter().find(|p| p.id == pid).unwrap();
        assert_eq!(p_set.position, [21.0, 68.0, 61.0]);
        assert!((p_set.yaw_deg - 90.0).abs() < 1e-4);
        assert!((p_set.pitch_deg - 12.5).abs() < 1e-4);
        assert!(!world.set_pickup_pose(pid, [f32::NAN, 0.0, 0.0], 0.0, 0.0));
        assert_eq!(world.pickups().iter().find(|p| p.id == pid).unwrap().position, [21.0, 68.0, 61.0]);
    }

    #[test]
    fn w7_3_consumable_and_weapon_loot_beam_colors_heights_and_radii_match_bl2_spires() {
        // Consumables use cooked Startup.upk RarityLevelColors linear RGBs & PickupFlagScale-derived heights.
        let (ammo_rgb, ammo_h, ammo_r, _) = LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            amount: 18,
        }
        .beam_style_with(None);
        assert_eq!(ammo_rgb, LOOT_BEAM_COLOR_AMMO);
        assert!((ammo_h - 46.0).abs() < 1e-5 && (ammo_r - 1.65).abs() < 1e-5);

        let (cash_rgb, cash_h, cash_r, _) = LootPickupKind::Cash { amount: 25 }.beam_style_with(None);
        assert_eq!(cash_rgb, LOOT_BEAM_COLOR_CASH);
        assert!(
            cash_rgb[0] > 0.95 && cash_rgb[1] > 0.95 && cash_rgb[2] < 0.02,
            "Cash beam must match cooked Startup.upk warm gold-yellow (lvl 181 #FFFF0D): {cash_rgb:?}"
        );
        assert!((cash_h - 58.0).abs() < 1e-5 && (cash_r - 1.85).abs() < 1e-5);

        let (hp_rgb, hp_h, hp_r, _) = LootPickupKind::Health { amount: 25.0 }.beam_style_with(None);
        assert_eq!(hp_rgb, LOOT_BEAM_COLOR_HEALTH);
        assert!(hp_rgb[0] > hp_rgb[1] * 8.0 && hp_rgb[0] > hp_rgb[2] * 8.0);
        assert!((hp_h - 68.0).abs() < 1e-5 && (hp_r - 2.00).abs() < 1e-5);

        let (erid_rgb, erid_h, erid_r, _) = StaticPickupFlavor::EridiumBar.beam_style();
        assert_eq!(erid_rgb, LOOT_BEAM_COLOR_ERIDIUM);
        assert!(erid_rgb[2] > erid_rgb[0] && erid_rgb[0] > erid_rgb[1] * 6.0);
        assert!((erid_h - 96.0).abs() < 1e-5 && (erid_r - 2.55).abs() < 1e-5);

        // StaticPickupFlavor agrees with LootPickupKind for consumables.
        assert_eq!(StaticPickupFlavor::AmmoBox(WeaponFamily::Smg).beam_style().1, 46.0);
        assert_eq!(StaticPickupFlavor::CashStack.beam_style().1, 58.0);
        assert_eq!(StaticPickupFlavor::HealthVial.beam_style().1, 68.0);

        // Weapon rarity spires center around cooked Part_ItemLocatorStick (120 uu) and scale monotonically
        // from Common (96/2.00) to Legendary (168/3.50).
        let expected = [
            ("Common", 96.0f32, 2.00f32),
            ("Uncommon", 110.0, 2.25),
            ("Rare", 124.0, 2.50),
            ("Epic", 138.0, 2.80),
            ("E-Tech", 150.0, 3.05),
            ("Seraph", 158.0, 3.25),
            ("Pearlescent", 158.0, 3.25),
            ("Legendary", 168.0, 3.50),
        ];
        for (band, want_h, want_r) in expected {
            let (_, h, r) = beam_style_for_rarity_with(None, band);
            assert!((h - want_h).abs() < 1e-5, "{band}: expected h={want_h:?}, got {h:?}");
            assert!((r - want_r).abs() < 1e-5, "{band}: expected r={want_r:?}, got {r:?}");
        }
    }

    #[test]
    fn p5_08_cooked_globals_override_consumables_and_beam_origin_clears_weapon_and_chest_silhouettes() {
        use crate::loadout::{CookedRarityColorEntry, GestaltParts};
        use crate::weapon::WeaponStats;

        // Synthetic custom CookedGlobalsData covering consumable & rarity levels verifies live lookup priority.
        let custom_globals = CookedGlobalsData {
            rarity_colors: vec![
                CookedRarityColorEntry {
                    min_level: COOKED_RARITY_LEVEL_AMMO,
                    max_level: COOKED_RARITY_LEVEL_AMMO,
                    linear_rgb: [0.50, 0.45, 0.35],
                    srgb_rgba: [188, 179, 160, 0],
                },
                CookedRarityColorEntry {
                    min_level: COOKED_RARITY_LEVEL_HEALTH,
                    max_level: 175,
                    linear_rgb: [0.70, 0.05, 0.05],
                    srgb_rgba: [218, 63, 63, 255],
                },
                CookedRarityColorEntry {
                    min_level: COOKED_RARITY_LEVEL_CASH,
                    max_level: 499,
                    linear_rgb: [0.95, 0.90, 0.01],
                    srgb_rgba: [249, 243, 25, 0],
                },
                CookedRarityColorEntry {
                    min_level: COOKED_RARITY_LEVEL_ERIDIUM,
                    max_level: COOKED_RARITY_LEVEL_ERIDIUM,
                    linear_rgb: [0.30, 0.04, 0.62],
                    srgb_rgba: [149, 56, 206, 255],
                },
                CookedRarityColorEntry {
                    min_level: COOKED_RARITY_LEVEL_MISSION,
                    max_level: COOKED_RARITY_LEVEL_MISSION,
                    linear_rgb: [0.0, 0.92, 0.96],
                    srgb_rgba: [0, 246, 250, 0],
                },
            ],
            player_damage_by_level_diff: Vec::new(),
            ai_damage_by_level_diff: Vec::new(),
        };

        assert_eq!(
            LootPickupKind::Cash { amount: 12 }.beam_style_with(Some(&custom_globals)).0,
            [0.95, 0.90, 0.01]
        );
        assert_eq!(
            LootPickupKind::Ammo {
                family: WeaponFamily::Pistol,
                amount: 18
            }
            .beam_style_with(Some(&custom_globals))
            .0,
            [0.50, 0.45, 0.35]
        );
        assert_eq!(
            LootPickupKind::Health { amount: 25.0 }
                .beam_style_with(Some(&custom_globals))
                .0,
            [0.70, 0.05, 0.05]
        );
        assert_eq!(
            StaticPickupFlavor::EridiumBar
                .beam_style_with(Some(&custom_globals))
                .0,
            [0.30, 0.04, 0.62]
        );
        assert_eq!(
            beam_color_for_rarity_with(Some(&custom_globals), "Mission"),
            [0.0, 0.92 * 1.15, 0.96 * 1.15]
        );

        // Chest-tray side-resting rifle (pitch = +90 deg) and upright ground rifle MUST offset
        // beam base Z cleanly above the weapon receiver silhouette rather than piercing through it.
        let mut world = LootWorldState::empty();
        let make_rifle = |rarity: &str| {
            LoadoutSlot::new(
                "Synth Dahl Rifle",
                "SynthDahl",
                WeaponFamily::AssaultRifle,
                rarity,
                2,
                WeaponStats::new(22.0, 0.14, Some(1.0), Some(5000.0)),
                GestaltParts::default(),
            )
        };
        let tray_pos = [100.0_f32, 200.0, 80.0];
        let chest_pid = world.spawn_perched_container_pickup(
            tray_pos,
            270.0,
            90.0,
            LootPickupKind::Weapon {
                slot: Box::new(make_rifle("Legendary")),
            },
            None,
            1,
            "Gun2",
            1.0,
        );
        let ground_pos = [140.0_f32, 200.0, 6.0];
        let ground_pid = world.spawn_pickup(
            ground_pos,
            LootPickupKind::Weapon {
                slot: Box::new(make_rifle("Rare")),
            },
            None,
        );

        let chest_p = world.pickups().iter().find(|p| p.id == chest_pid).unwrap();
        let ground_p = world.pickups().iter().find(|p| p.id == ground_pid).unwrap();
        let chest_beam = chest_p.beam_visual_with(None);
        let ground_beam = ground_p.beam_visual_with(None);

        assert!(
            chest_beam.position[2] >= tray_pos[2] + 10.0,
            "chest rifle beam must rise cleanly above side-resting receiver: {chest_beam:?}"
        );
        assert!(
            ground_beam.position[2] >= ground_pos[2] + 17.0,
            "ground rifle beam must rise cleanly above upright rail: {ground_beam:?}"
        );
        assert_eq!(chest_beam.position[0], tray_pos[0]);
        assert_eq!(chest_beam.position[1], tray_pos[1]);

        // Suppressed closed-chest pickup sets `visual_3d().beam = None`; revealed sets `Some(...)`.
        let vis_open = chest_p.visual_3d().expect("3D visual");
        assert_eq!(vis_open.beam, Some(chest_beam));
        assert!(world.set_pickup_display_gate(chest_pid, true, true));
        let vis_closed = world
            .pickups()
            .iter()
            .find(|p| p.id == chest_pid)
            .unwrap()
            .visual_3d()
            .expect("3D visual while closed");
        assert!(
            vis_closed.beam.is_none(),
            "closed chest pickup must not expose beam visual to WorldPickupMeshLayer"
        );
    }

    #[test]
    #[ignore = "reads the installed game (OPENWILLOW_BL2 / OW_BL2_ROOT or default Steam path)"]
    fn real_install_startup_upk_rarity_colors_match_cooked_loot_beam_constants() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked_globals =
            crate::loadout::load_cooked_globals_data(&root).expect("load Startup.upk Globals");
        assert!(
            cooked_globals.rarity_colors.len() >= 15,
            "expected full Startup.upk RarityLevelColors table, got {}",
            cooked_globals.rarity_colors.len()
        );

        let checks: [(&str, i32, [f32; 3], [u8; 3]); 14] = [
            ("Ammo", COOKED_RARITY_LEVEL_AMMO, LOOT_BEAM_COLOR_AMMO, [205, 193, 175]),
            ("Common", COOKED_RARITY_LEVEL_COMMON, LOOT_BEAM_COLOR_COMMON, [255, 255, 255]),
            ("Uncommon", COOKED_RARITY_LEVEL_UNCOMMON, LOOT_BEAM_COLOR_UNCOMMON, [61, 210, 11]),
            ("Rare", COOKED_RARITY_LEVEL_RARE, LOOT_BEAM_COLOR_RARE, [60, 142, 255]),
            ("VeryRare", COOKED_RARITY_LEVEL_VERY_RARE, LOOT_BEAM_COLOR_VERY_RARE, [168, 63, 229]),
            ("Legendary", COOKED_RARITY_LEVEL_LEGENDARY, LOOT_BEAM_COLOR_LEGENDARY, [255, 180, 0]),
            ("E-Tech", COOKED_RARITY_LEVEL_ETECH, LOOT_BEAM_COLOR_ETECH, [202, 0, 168]),
            ("Health", COOKED_RARITY_LEVEL_HEALTH, LOOT_BEAM_COLOR_HEALTH, [207, 71, 71]),
            ("Cash", COOKED_RARITY_LEVEL_CASH, LOOT_BEAM_COLOR_CASH, [255, 255, 13]),
            ("Mission", COOKED_RARITY_LEVEL_MISSION, LOOT_BEAM_COLOR_MISSION, [0, 255, 255]),
            ("Seraph", COOKED_RARITY_LEVEL_SERAPH, LOOT_BEAM_COLOR_SERAPH, [255, 154, 184]),
            ("Eridium", COOKED_RARITY_LEVEL_ERIDIUM, LOOT_BEAM_COLOR_ERIDIUM, [145, 50, 200]),
            ("Pearlescent", COOKED_RARITY_LEVEL_PEARLESCENT, LOOT_BEAM_COLOR_PEARLESCENT, [0, 255, 255]),
            ("Rainbow", COOKED_RARITY_LEVEL_RAINBOW, LOOT_BEAM_COLOR_RAINBOW, [242, 255, 161]),
        ];
        for (label, level, want_lin, want_srgb) in checks {
            let got_srgb = cooked_globals
                .rarity_srgb_for_level(level)
                .unwrap_or_else(|| panic!("{label} (level {level}) missing from Startup.upk RarityLevelColors"));
            assert_eq!(
                [got_srgb[0], got_srgb[1], got_srgb[2]],
                want_srgb,
                "{label} (level {level}) sRGB mismatch against Startup.upk"
            );
            let got_lin = cooked_globals
                .rarity_color_for_level(level)
                .expect("cooked linear color");
            for ch in 0..3 {
                assert!(
                    (got_lin[ch] - want_lin[ch]).abs() < 1e-4,
                    "{label} (level {level}) channel {ch} linear mismatch: Startup.upk {:?} vs const {:?}",
                    got_lin,
                    want_lin
                );
            }
        }
    }

    #[test]
    fn open_affine_at_hinge_pivots_without_floor_sink_for_lockers_and_chests() {
        // Synthetic fixtures only (AGENTS.md rule 9): locker & wide weapon chest resting on z = 0.
        let make_container = |kind: ContainerKind, local_min: [f32; 3], local_max: [f32; 3]| {
            LootContainer {
                id: format!("Synth:{kind:?}"),
                path: format!("TheWorld.PersistentLevel.{kind:?}_0"),
                mesh: format!("SynthMesh_{kind:?}"),
                display_name: kind.display_name().to_string(),
                kind,
                placement_key: None,
                collision_source: None,
                rest_affine: Affine::IDENTITY,
                local_min,
                local_max,
                world_min: local_min,
                world_max: local_max,
                forward: [1.0, 0.0, 0.0],
                phase: ContainerPhase::Closed,
                progress: 0.0,
            }
        };

        let locker = make_container(ContainerKind::Locker, [-24.0, -24.0, 0.0], [24.0, 24.0, 110.0]);
        let chest = make_container(ContainerKind::WeaponChest, [-52.0, -34.0, 0.0], [52.0, 34.0, 46.0]);
        let crate_c = make_container(ContainerKind::AmmoCrate, [-30.0, -22.0, 0.0], [30.0, 22.0, 34.0]);

        for c in [&locker, &chest, &crate_c] {
            // Non-finite eased progress falls back cleanly to rest pose.
            assert_eq!(c.open_affine_at(f32::NAN), c.rest_affine);
            assert_eq!(c.open_affine_at(0.0), c.rest_affine);

            for frac in [0.25_f32, 0.5, 0.75, 1.0] {
                let aff = c.open_affine_at(frac);
                assert!(aff.is_finite());
                for mask in 0..8u8 {
                    let pt = [
                        f64::from(if mask & 1 == 0 { c.local_min[0] } else { c.local_max[0] }),
                        f64::from(if mask & 2 == 0 { c.local_min[1] } else { c.local_max[1] }),
                        f64::from(if mask & 4 == 0 { c.local_min[2] } else { c.local_max[2] }),
                    ];
                    let wp = aff.point(pt);
                    assert!(
                        wp[2] >= f64::from(c.local_min[2]) - 1e-6,
                        "{:?} corner {pt:?} at frac={frac} sank below floor: z={}",
                        c.kind,
                        wp[2]
                    );
                }
            }
        }
        // Locker hinge stays fixed at (local_min.x, local_min.y) and preserves exact Z on every corner.
        let locker_open = locker.open_affine_at(1.0);
        let hinge = locker_open.point([-24.0, -24.0, 0.0]);
        assert!((hinge[0] + 24.0).abs() < 1e-5 && (hinge[1] + 24.0).abs() < 1e-5 && hinge[2].abs() < 1e-5);
        let swing_corner = locker_open.point([24.0, 24.0, 0.0]);
        assert!(swing_corner[2].abs() < 1e-5, "locker open must stay level at z=0");
        assert!((swing_corner[0] - 24.0).abs() > 1.0 || (swing_corner[1] - 24.0).abs() > 1.0);
    }

    #[test]
    fn early_campaign_and_sublevel_shield_gate_blocks_lv1_2_and_rolls_early_loot() {
        // Sublevel & display name variants of Windshear Waste are all gated.
        for name in [
            "Glacial_P",
            "Glacial_Dynamic",
            "Glacial_Dynamic.upk",
            "Windshear_Waste",
            "Windshear Waste",
        ] {
            assert!(is_opening_glacial_map_name(name), "expected glacial match for {name:?}");
        }
        assert!(!is_opening_glacial_map_name("SouthernShelf_P"));

        // Even with map_name = None or SouthernShelf_P at Lv 1..=2 (before Hammerlock's shield quest),
        // world/container spawns MUST block shields and substitute ammo/cash/health/starter pistols.
        for map_opt in [None, Some("Glacial_P"), Some("SouthernShelf_P")] {
            for level in [1u32, 2u32] {
                let mut state = LootWorldState::empty();
                if let Some(m) = map_opt {
                    state = state.with_map_name(m);
                }
                for i in 0..24u64 {
                    let shield = GearItem::new(
                        100 + i, GearSlotKind::Shield, "Early Synth Shield",
                        "Pangolin", "Uncommon", level, 45, Vec::new(), None,
                    );
                    state.spawn_perched_container_pickup(
                        [0.0, 0.0, 40.0], 0.0, 0.0,
                        LootPickupKind::Gear { item: Box::new(shield) },
                        None, 1, "Shield", 1.0,
                    );
                }
                assert_eq!(state.pickups().len(), 24);
                let (mut ammo, mut cash, mut health, mut pistol) = (0usize, 0usize, 0usize, 0usize);
                for p in state.pickups() {
                    match &p.kind {
                        LootPickupKind::Gear { item } => {
                            panic!(
                                "map={map_opt:?} level={level} must not emit gear {:?}",
                                item.slot
                            );
                        }
                        LootPickupKind::Ammo { .. } => ammo += 1,
                        LootPickupKind::Cash { .. } => cash += 1,
                        LootPickupKind::Health { .. } => health += 1,
                        LootPickupKind::Grenade { .. } | LootPickupKind::Eridium { .. } => {}
                        LootPickupKind::Weapon { slot } => {
                            assert_eq!(slot.weapon_type, WeaponFamily::Pistol);
                            pistol += 1;
                        }
                    }
                }
                assert!(
                    ammo > 0 && cash > 0 && health > 0 && pistol > 0,
                    "expected balanced early-game substitution (ammo={ammo}, cash={cash}, health={health}, pistol={pistol})"
                );
            }
        }

        // SouthernShelf_P at level 3+ still permits shields cleanly.
        let mut shelf_lv3 = LootWorldState::empty().with_map_name("SouthernShelf_P");
        let lv3_shield = GearItem::new(
            777, GearSlotKind::Shield, "Berg Patrol Shield",
            "Pangolin", "Uncommon", 3, 90, Vec::new(), None,
        );
        shelf_lv3.spawn_perched_container_pickup(
            [0.0, 0.0, 40.0], 0.0, 0.0,
            LootPickupKind::Gear { item: Box::new(lv3_shield) },
            None, 1, "Shield", 1.0,
        );
        assert!(matches!(
            &shelf_lv3.pickups()[0].kind,
            LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield
        ));

        // Sanctuary chest tables at Lv 1..=2 also gate shields, while Lv 8 keeps them.
        for chest in [SanctuaryChestKind::RedChest, SanctuaryChestKind::CrimsonRaidersHq] {
            for lvl in [1u32, 2u32] {
                let drops = roll_sanctuary_chest_drops(chest, lvl, 42);
                assert!(
                    !drops.iter().any(|d| matches!(
                        &d.kind,
                        LootPickupKind::Gear { item } if item.slot == GearSlotKind::Shield
                    )),
                    "{chest:?} at level {lvl} must not emit shields"
                );
            }
        }
    }

    #[test]
    fn cabinet_pistol_readiness_gates_behind_closed_doors_and_aims_cleanly_when_open() {
        use ow_assets::movement::collide::Brush;

        // Synthetic cabinet enclosure: back wall at x=120, top shelf at z=96, open front facing -X.
        let make_box = |lo: [f64; 3], hi: [f64; 3], src: u32| -> Brush {
            let mut pts = Vec::with_capacity(8);
            for m in 0..8u8 {
                pts.push([
                    if m & 1 == 0 { lo[0] } else { hi[0] },
                    if m & 2 == 0 { lo[1] } else { hi[1] },
                    if m & 4 == 0 { lo[2] } else { hi[2] },
                ]);
            }
            Brush::from_hull(&pts, &[], src).expect("box brush")
        };
        let back_wall = make_box([120.0, -40.0, 0.0], [130.0, 40.0, 120.0], 10);
        let top_shelf = make_box([80.0, -40.0, 96.0], [120.0, 40.0, 102.0], 11);
        let world = CollisionWorld::new(vec![back_wall, top_shelf]);

        let mut loot = LootWorldState::empty().with_map_name("Glacial_P");
        let pistol = make_scaled_standin_weapon(
            "Basic Repeater", "Dahl", WeaponFamily::Pistol, "Common",
            1, 15.0, 0.22, 1.0, 12, 1.6, None,
        );
        let pid = loot.spawn_perched_weapon_pickup([100.0, 0.0, 68.0], 341.0, 55.5, pistol);

        // Closed doors (0.0, 0.05, NaN) hide beam and block interaction.
        for closed in [0.0_f32, 0.05, f32::NAN] {
            assert!(loot.sync_cabinet_pickup_readiness(pid, closed));
            assert!(loot.loot_beams().is_empty());
            assert!(loot.update_aim(&world, [20.0, 0.0, 78.0], Rotator::default()).is_none());
        }

        // Opening doors (> 0.05 -> 1.0) immediately exposes beam + [E] aim interaction cleanly.
        assert!(loot.sync_cabinet_pickup_readiness(pid, 0.5));
        assert_eq!(loot.loot_beams().len(), 1);
        let (target, prompt) = loot
            .update_aim(&world, [20.0, 0.0, 78.0], Rotator::default())
            .expect("opened cabinet pistol must be aimable");
        assert_eq!(target, LootAimTarget::Pickup(pid));
        assert!(prompt.contains("Basic Repeater"));
    }
}
