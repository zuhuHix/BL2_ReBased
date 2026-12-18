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

use std::path::{Path, PathBuf};

use ow_assets::movement::collide::{CollisionWorld, Shape};
use ow_assets::movement::geom::V3;
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{ExportKey, Placement, Scene};
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet};
use ow_defs::identity::{Census, CensusEntry, Owner};
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_mission::vendors::MapView;
use ow_package::package::Package;

use crate::doors::{mesh_local_bounds, smoothstep, transform_aabb};
use crate::draw::world_affine;
use crate::frame::{Affine, Placement as FramePlacement, ToEngine, rotator_axes};
use crate::gear_visuals::GearVisualSpec;
use crate::inventory::{GearItem, GearSlotKind};
use crate::loadout::{
    CookedGlobalsData, LoadoutSlot, WeaponFamily, installed_cooked_globals, rarity_color_for_band,
    rarity_linear_color_for_band_with,
};
use crate::sim::WorldAudioCue;

#[cfg(test)]
mod tests;

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const LOOT_INTERACT_DISTANCE: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Default container opening animation duration in seconds (**UNVERIFIED** host stand-in).
pub const DEFAULT_CONTAINER_OPEN_SECONDS: f32 = 0.45;

/// Default pop-out parabolic bounce arc duration for newly spawned ground pickups in seconds (**UNVERIFIED**).
pub const DEFAULT_PICKUP_ARC_SECONDS: f32 = 0.38;

/// Default pop-out parabolic bounce arc vertical apex height above midpoint in uu (**UNVERIFIED**).
pub const DEFAULT_PICKUP_ARC_APEX_UU: f32 = 42.0;

/// Minimum age in seconds before a ground pickup is eligible for walk-over auto-pickup (**UNVERIFIED**).
pub const AUTO_PICKUP_SETTLE_SEC: f32 = 0.35;

/// Default horizontal walk-over auto-pickup collection radius in uu (**UNVERIFIED**).
pub const AUTO_PICKUP_RADIUS_UU: f32 = 100.0;

/// Maximum vertical delta in uu between the player's feet and a walk-over auto-pickup (**UNVERIFIED**).
pub const AUTO_PICKUP_VERTICAL_DELTA_UU: f32 = 110.0;

/// Borderlands Eridium beam linear RGB colour (**UNVERIFIED** host palette).
pub const LOOT_BEAM_COLOR_ERIDIUM: [f32; 3] = [0.76, 0.34, 0.98];

/// Borderlands Ammo / Grenade beam linear RGB colour (**UNVERIFIED** host palette).
pub const LOOT_BEAM_COLOR_AMMO: [f32; 3] = [0.20, 0.96, 0.35];

/// Borderlands Health Vial beam linear RGB colour (**UNVERIFIED** host palette).
pub const LOOT_BEAM_COLOR_HEALTH: [f32; 3] = [0.98, 0.24, 0.28];

/// Borderlands Cash beam linear RGB colour (**UNVERIFIED** host palette).
pub const LOOT_BEAM_COLOR_CASH: [f32; 3] = [0.98, 0.84, 0.22];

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
    pub fn is_closed(&self) -> bool {
        matches!(self.phase, ContainerPhase::Closed)
    }

    pub fn prompt_text(&self) -> String {
        format!("[E] Open {}", self.display_name)
    }

    pub fn world_center(&self) -> [f32; 3] {
        [
            0.5 * (self.world_min[0] + self.world_max[0]),
            0.5 * (self.world_min[1] + self.world_max[1]),
            0.5 * (self.world_min[2] + self.world_max[2]),
        ]
    }

    /// Evaluates a gentle lid-pop / open tilt affine transform at normalized eased progress `eased` in `0.0..=1.0`
    /// for dynamic scene placements (**UNVERIFIED** host stand-in).
    pub fn open_affine_at(&self, eased: f32) -> Affine {
        let t = f64::from(eased.clamp(0.0, 1.0));
        let height = f64::from((self.local_max[2] - self.local_min[2]).abs().max(12.0));
        let lift_z = (height * 0.14).min(12.0) * t;
        let tilt = 0.22 * t;
        let c = cos_f64(tilt);
        let s = sin_f64(tilt);
        let local_motion = Affine {
            rows: [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
            translation: [0.0, 0.0, lift_z],
        };
        local_motion.then(&self.rest_affine)
    }
}

/// Payload carried by a 3D ground loot pickup.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum LootPickupKind {
    Cash { amount: u32 },
    Ammo { family: WeaponFamily, amount: i32 },
    Health { amount: f32 },
    Weapon { slot: Box<LoadoutSlot> },
    Gear { item: Box<GearItem> },
}

impl LootPickupKind {
    /// Player-facing pickup label for `[E] Pick up <label>`.
    pub fn display_label(&self) -> String {
        match self {
            LootPickupKind::Cash { amount } => format!("${amount} Cash"),
            LootPickupKind::Ammo { family, amount } => format!("{amount} {} Ammo", family.label()),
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
    /// explicit optional [`CookedGlobalsData`] table (falls back to the `UNVERIFIED` stand-in palette when `None` or
    /// unmatched; Lane PERF-2, **UNVERIFIED**).
    pub fn beam_style_with(
        &self,
        globals: Option<&CookedGlobalsData>,
    ) -> ([f32; 3], f32, f32, String) {
        match self {
            LootPickupKind::Cash { .. } => (LOOT_BEAM_COLOR_CASH, 94.0, 3.2, "Cash".to_string()),
            LootPickupKind::Ammo { .. } => (LOOT_BEAM_COLOR_AMMO, 90.0, 3.0, "Ammo".to_string()),
            LootPickupKind::Health { .. } => (LOOT_BEAM_COLOR_HEALTH, 90.0, 3.0, "Health".to_string()),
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
    /// runtime-installed [`CookedGlobalsData`] when present and falling back cleanly to the `UNVERIFIED` stand-in
    /// palette when absent.
    pub fn beam_style(&self) -> ([f32; 3], f32, f32, String) {
        let installed = installed_cooked_globals();
        self.beam_style_with(installed.as_deref())
    }

    /// One-shot audio cue played when collecting this pickup.
    pub const fn audio_cue(&self) -> WorldAudioCue {
        match self {
            LootPickupKind::Cash { .. } => WorldAudioCue::PickupCash,
            LootPickupKind::Ammo { .. } => WorldAudioCue::PickupAmmo,
            LootPickupKind::Health { .. } => WorldAudioCue::PickupHealth,
            LootPickupKind::Weapon { .. } | LootPickupKind::Gear { .. } => WorldAudioCue::PickupWeapon,
        }
    }
}

fn beam_style_for_rarity_with(
    globals: Option<&CookedGlobalsData>,
    rarity_name: &str,
) -> ([f32; 3], f32, f32) {
    let base = rarity_linear_color_for_band_with(globals, rarity_name);
    let norm = rarity_name.trim().strip_prefix("RARITY_").unwrap_or(rarity_name.trim());
    let (height, radius, boost) = match norm.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => (136.0, 3.9, 1.04),
        "rare" | "blue" => (158.0, 4.3, 1.10),
        "epic" | "veryrare" | "very_rare" | "purple" => (182.0, 4.8, 1.18),
        "e-tech" | "etech" | "e_tech" | "magenta" | "seraph" | "pink" | "pearlescent" | "pearl" | "cyan" => {
            (198.0, 5.2, 1.24)
        }
        "legendary" | "orange" | "legendaryplus" => (228.0, 5.8, 1.38),
        _ => (118.0, 3.5, 1.00),
    };
    ([base[0] * boost, base[1] * boost, base[2] * boost], height, radius)
}

/// Computes the HDR linear RGB loot beam pillar colour for `rarity_name` using an explicit optional
/// [`CookedGlobalsData`] table (falls back to the `UNVERIFIED` stand-in palette when `None` or unmatched; Lane PERF-2).
pub fn beam_color_for_rarity_with(
    globals: Option<&CookedGlobalsData>,
    rarity_name: &str,
) -> [f32; 3] {
    beam_style_for_rarity_with(globals, rarity_name).0
}

/// Computes the HDR linear RGB loot beam pillar colour for `rarity_name`, preferring the runtime-installed
/// [`CookedGlobalsData`] rarity table and falling back cleanly when absent (Lane PERF-2).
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
            // Clean-room stand-in using the verified Startup.upk ingot StaticMesh tinted gold (UNVERIFIED).
            StaticPickupFlavor::CashStack => GearVisualSpec::eridium_bar(),
        }
    }

    /// Returns `(color_rgb, height_uu, radius_uu, rarity_label)` for this static pickup's light beam (**UNVERIFIED**).
    pub const fn beam_style(self) -> ([f32; 3], f32, f32, &'static str) {
        match self {
            StaticPickupFlavor::AmmoBox(_) => (LOOT_BEAM_COLOR_AMMO, 90.0, 3.0, "Ammo"),
            StaticPickupFlavor::GrenadePickup => (LOOT_BEAM_COLOR_AMMO, 96.0, 3.2, "Grenade"),
            StaticPickupFlavor::HealthVial => (LOOT_BEAM_COLOR_HEALTH, 90.0, 3.0, "Health"),
            StaticPickupFlavor::EridiumBar => (LOOT_BEAM_COLOR_ERIDIUM, 144.0, 4.2, "Eridium"),
            StaticPickupFlavor::EridiumContainer => (LOOT_BEAM_COLOR_ERIDIUM, 156.0, 4.4, "Eridium"),
            StaticPickupFlavor::CashStack => (LOOT_BEAM_COLOR_CASH, 94.0, 3.2, "Cash"),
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
    pub scale: f32,
    pub kind: LootPickup3dKind,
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
        (self.elapsed / self.duration).clamp(0.0, 1.0)
    }

    pub fn is_settled(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// Evaluates the parabolic arc position: linear XY + chord Z plus `4 * apex * t * (1 - t)`.
    pub fn position_at(&self) -> [f32; 3] {
        let t = self.progress();
        if t >= 1.0 {
            return self.rest_pos;
        }
        let arc_z = 4.0 * self.apex_uu * t * (1.0 - t);
        [
            self.spawn_pos[0] + (self.rest_pos[0] - self.spawn_pos[0]) * t,
            self.spawn_pos[1] + (self.rest_pos[1] - self.spawn_pos[1]) * t,
            self.spawn_pos[2] + (self.rest_pos[2] - self.spawn_pos[2]) * t + arc_z,
        ]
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
    /// `true` for stationary socket-perched pickups (e.g. Chapter 1 starter pistol inside
    /// `Ep1_WeaponLocker`) that never bounce or scatter.
    pub perched: bool,
    /// When `true`, suppresses emitting a vertical rarity light pillar (e.g. while sealed inside
    /// a closed locker).
    pub suppress_beam: bool,
    /// When `true`, skips aim targeting and `[E]` pickup interaction (e.g. while sealed behind
    /// closed cabinet doors).
    pub non_interactive: bool,
    /// Optional static-mesh & beam flavor override (e.g. Grenade pickup or Eridium bar/container).
    pub flavor: Option<StaticPickupFlavor>,
    /// Optional parabolic pop-out bounce arc active until settled (`None` when resting on the ground).
    pub bounce_arc: Option<PickupBounceArc>,
    /// Elapsed world time in seconds since this pickup spawned (gates settled walk-over auto-pickup).
    pub age_sec: f32,
}

impl LootPickup {
    /// Returns `true` for consumable/currency ground pickups that BL2 auto-collects on walk-over
    /// (`Cash`, `Eridium`, `Ammo`, `Grenade`, and `Health`), and `false` for equippable gear
    /// (`Weapon`, `Shield`, `ClassMod`, `Relic`, `GrenadeMod`).
    pub const fn is_auto_pickup(&self) -> bool {
        matches!(
            self.kind,
            LootPickupKind::Cash { .. }
                | LootPickupKind::Ammo { .. }
                | LootPickupKind::Health { .. }
        )
    }

    /// Human-readable item label honoring `self.flavor` (e.g. `"4 Eridium"`, `"3 Grenades"`)
    /// so prompts and collection receipts stay in lockstep.
    pub fn display_label(&self) -> String {
        match (self.flavor, &self.kind) {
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

    /// True while this pickup is still travelling along its parabolic pop-out bounce arc.
    pub fn is_airborne(&self) -> bool {
        self.bounce_arc.is_some()
    }

    /// Final resting ground position (equals [`Self::position`] once settled).
    pub fn rest_position(&self) -> [f32; 3] {
        self.bounce_arc.map_or(self.position, |arc| arc.rest_pos)
    }

    /// Current live yaw in degrees (spins gently while airborne, settling cleanly onto [`Self::yaw_deg`]).
    pub fn current_yaw_deg(&self) -> f32 {
        if let Some(arc) = self.bounce_arc {
            let spin = (1.0 - arc.progress()) * 180.0;
            (self.yaw_deg + spin).rem_euclid(360.0)
        } else {
            self.yaw_deg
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

    /// Builds the vertical rarity light pillar descriptor evaluated against an explicit optional
    /// [`CookedGlobalsData`] table (falls back cleanly to `UNVERIFIED` stand-in colours when absent; Lane PERF-2).
    pub fn beam_visual_with(&self, globals: Option<&CookedGlobalsData>) -> LootBeamVisual {
        let (color_rgb, height, radius, rarity_label) = if let Some(flavor) = self.flavor {
            let (c, h, r, lbl) = flavor.beam_style();
            (c, h, r, lbl.to_string())
        } else {
            self.kind.beam_style_with(globals)
        };
        LootBeamVisual {
            position: self.position,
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
            }
        };

        Some(LootPickup3dVisual {
            id: self.id,
            position: self.position,
            yaw_deg: self.current_yaw_deg(),
            pitch_deg: self.pitch_deg,
            scale,
            kind,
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
}

/// Interactive Sanctuary loot container & 3D ground pickup controller owned by [`crate::play::PlayWorld`].
#[derive(Debug, Clone)]
pub struct LootWorldState {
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
            containers: Vec::new(),
            pickups: Vec::new(),
            weapon_pool: Vec::new(),
            next_pickup_id: 1,
            seed: DEFAULT_LOOT_SEED,
            aimed: None,
            active_prompt: None,
        }
    }

    /// Discovers placed `WillowGame.WillowInteractiveObject` loot containers from `scene`, strictly excluding
    /// vending machines, doors, switches, fast-travel stations, banks, Claptrap's stash, vault symbols, and
    /// customization stations (**UNVERIFIED** host heuristic).
    pub fn from_scene(scene: &Scene) -> Self {
        Self::from_scene_with_collision(scene, None)
    }

    /// Same as [`Self::from_scene`], additionally linking each placed container to its collision source when present.
    pub fn from_scene_with_collision(scene: &Scene, collision: Option<&LevelCollision>) -> Self {
        let mut state = Self::empty();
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
        self.spawn_pickup_internal(init_pos, arc, kind, None, source_container)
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
            LootPickupKind::Cash { amount: amount.max(1) },
            Some(flavor),
            source_container,
        )
    }

    /// Spawns a 3D Grenade ammo pickup (`GearVisualSpec::ammo_pickup(_, true)` -> `GrenadePickup`) with green
    /// ammo beam and optional parabolic pop-out arc (**UNVERIFIED** host stand-in).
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
            LootPickupKind::Ammo {
                family: WeaponFamily::Launcher,
                amount: amount.max(1),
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
        let id = self.next_pickup_id;
        self.next_pickup_id = self.next_pickup_id.saturating_add(1);
        let yaw_deg = deterministic_pickup_yaw_deg(id);
        self.pickups.push(LootPickup {
            id,
            position,
            kind,
            source_container,
            yaw_deg,
            pitch_deg: 0.0,
            perched: false,
            suppress_beam: false,
            non_interactive: false,
            flavor,
            bounce_arc,
            age_sec: 0.0,
        });
        id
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
            kind: LootPickupKind::Weapon { slot: Box::new(slot) },
            source_container: None,
            yaw_deg: safe_yaw,
            pitch_deg: safe_pitch,
            perched: true,
            suppress_beam: false,
            non_interactive: false,
            flavor: None,
            bounce_arc: None,
            age_sec: 0.0,
        });
        id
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
        })
    }

    /// Collects all settled walk-over auto-pickups (`Cash`, `Eridium`, `Ammo`, `Grenade`, `Health`)
    /// within horizontal `radius_uu` and vertical `AUTO_PICKUP_VERTICAL_DELTA_UU` (`110.0 uu`) of
    /// `player_feet_uu` whose age is at least [`AUTO_PICKUP_SETTLE_SEC`] (`0.35 s`) and for which
    /// `can_collect(pickup)` returns `true` (**UNVERIFIED** host walk-over heuristic).
    pub fn collect_auto_pickups(
        &mut self,
        player_feet_uu: [f32; 3],
        radius_uu: f32,
        can_collect: impl Fn(&LootPickup) -> bool,
    ) -> Vec<CollectedPickup> {
        if !player_feet_uu.iter().all(|c| c.is_finite()) || !radius_uu.is_finite() || radius_uu < 0.0 {
            return Vec::new();
        }
        let r = f64::from(radius_uu);
        let r_sq = r * r;
        let max_dz = f64::from(AUTO_PICKUP_VERTICAL_DELTA_UU);
        let fx = f64::from(player_feet_uu[0]);
        let fy = f64::from(player_feet_uu[1]);
        let fz = f64::from(player_feet_uu[2]);

        let mut collected = Vec::new();
        let mut remaining = Vec::with_capacity(self.pickups.len());
        for pickup in self.pickups.drain(..) {
            let eligible = pickup.is_auto_pickup()
                && pickup.age_sec.is_finite()
                && pickup.age_sec >= AUTO_PICKUP_SETTLE_SEC
                && pickup.position.iter().all(|c| c.is_finite())
                && {
                    let dx = f64::from(pickup.position[0]) - fx;
                    let dy = f64::from(pickup.position[1]) - fy;
                    let dz = (f64::from(pickup.position[2]) - fz).abs();
                    dx * dx + dy * dy <= r_sq && dz <= max_dz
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
                });
            } else {
                remaining.push(pickup);
            }
        }
        self.pickups = remaining;
        collected
    }

    /// Opens the currently aimed closed container and spawns 1–3 deterministic BL2 loot drops in front of it.
    pub fn open_aimed_container(&mut self) -> Option<OpenedContainerReport> {
        let LootAimTarget::Container(idx) = self.aimed? else {
            return None;
        };
        self.open_container(idx)
    }

    /// Opens closed container `idx` and spawns 1–3 deterministic BL2 loot drops in front of it.
    pub fn open_container(&mut self, idx: usize) -> Option<OpenedContainerReport> {
        let container = self.containers.get_mut(idx)?;
        if !container.is_closed() {
            return None;
        }
        container.phase = ContainerPhase::Opening(0.0);
        container.progress = 0.0;
        let kind = container.kind;
        let container_name = container.display_name.clone();
        let center = container.world_center();
        let base_z = container.world_min[2];
        let forward = container.forward;
        let right = [-forward[1], forward[0], 0.0];
        let extent_xy = ((container.world_max[0] - container.world_min[0])
            .abs()
            .max((container.world_max[1] - container.world_min[1]).abs())
            * 0.5)
            .clamp(22.0, 56.0);

        let mut rng_state = mix_u64(
            self.seed
                ^ (idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ hash_str_fnv1a(&container.id),
        );
        let drops = roll_container_drops(kind, &mut rng_state, &mut self.weapon_pool);
        let drop_count = drops.len();
        let mut spawned_pickup_ids = Vec::with_capacity(drop_count);

        for (drop_i, drop_kind) in drops.into_iter().enumerate() {
            let lateral = if drop_count <= 1 {
                0.0f32
            } else {
                let frac = (drop_i as f32) / ((drop_count - 1) as f32) - 0.5;
                frac * 44.0
            };
            let forward_dist = extent_xy + 22.0;
            let rest_pos = [
                center[0] + forward[0] * forward_dist + right[0] * lateral,
                center[1] + forward[1] * forward_dist + right[1] * lateral,
                base_z + 6.0,
            ];
            let pop_origin = [center[0], center[1], base_z + 20.0];
            let pid = self.spawn_pickup_with_arc(pop_origin, rest_pos, drop_kind, Some(idx));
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
    pub fn step(&mut self, dt: f32) -> Vec<LootTransformUpdate> {
        if !dt.is_finite() || dt <= 0.0 {
            return Vec::new();
        }
        for pickup in &mut self.pickups {
            pickup.age_sec += dt;
            pickup.step_arc(dt);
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
            let lo = [px - 18.0, py - 18.0, pz - 4.0];
            let hi = [px + 18.0, py + 18.0, pz + 72.0];
            let center = [px, py, pz + 16.0];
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

    const INCLUDE: [&str; 12] = [
        "chest",
        "locker",
        "safe",
        "strongbox",
        "cardboard",
        "trash",
        "laundry",
        "dumpster",
        "ammocrate",
        "ammo_crate",
        "dahl_ammo",
        "lootbox",
    ];
    INCLUDE.iter().any(|kw| mesh_lower.contains(kw))
}

/// Classifies a `WillowInteractiveObject` mesh name or `GD_Population_Treasure.*` path into a [`ContainerKind`].
pub fn classify_treasure_population(name: &str) -> ContainerKind {
    let lower = name.to_ascii_lowercase();
    if lower.contains("golden") {
        ContainerKind::GoldenChest
    } else if lower.contains("epicchest") || lower.contains("weaponchest") || lower.contains("chest") {
        ContainerKind::WeaponChest
    } else if lower.contains("ammo") {
        ContainerKind::AmmoCrate
    } else if lower.contains("locker") {
        ContainerKind::Locker
    } else if lower.contains("strongbox") || lower.contains("safe") {
        ContainerKind::Safe
    } else if lower.contains("cardboard") || lower.contains("trash") {
        ContainerKind::CardboardBox
    } else if lower.contains("laundry") {
        ContainerKind::LaundryMachine
    } else if lower.contains("dumpster") {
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
    let (world_min, world_max) = transform_aabb(local_min, local_max, &rest_affine);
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

/// Extracts every `GD_Population_Treasure.*` `WillowPopulationOpportunityPoint` container across `map_view.levels`
/// into plain `Send` [`LootContainer`] values so callers can drop `map_view` immediately after extraction.
pub fn extract_treasure_points(map_view: &MapView) -> Vec<LootContainer> {
    let mut containers = Vec::new();
    for lvl in &map_view.levels {
        for (path, class) in &lvl.exports {
            if path.matches('.').count() != 2 || !path.starts_with("TheWorld.PersistentLevel.") {
                continue;
            }
            if class.rsplit('.').next() != Some("WillowPopulationOpportunityPoint") {
                continue;
            }
            let Ok(Some(pv)) = lvl.props(path) else {
                continue;
            };
            let Some(pop) = pv.at("PopulationDef").as_str() else {
                continue;
            };
            if !pop.starts_with(TREASURE_POPULATION_PREFIX) {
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
            let [fwd_d, _, _] = rotator_axes(rot);
            let forward = normalize_xy_or_default([fwd_d[0], fwd_d[1]], [1.0, 0.0, 0.0]);
            let short_name = path.rsplit('.').next().unwrap_or(path);
            let id = format!("{}:{short_name}", lvl.name);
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

/// Scans one package into `(file, has_interactive_points, rows)` and drops the `Package` buffer immediately.
///
/// When `skip_if_non_interactive` is true (streaming sublevels in [`build_scoped_interactive_map_census`]), checks the
/// package's UE3 name table in O(|names|) before scanning exports: any sublevel lacking `GD_Population_Shopping`,
/// `GD_Population_Treasure`, `PopulationFactoryVendingMachine`, and `PopulationFactoryBlackMarket` cannot hold any
/// vending machine (`ow_mission::vendors::read_machine`) or treasure point (`extract_treasure_points`) and is skipped
/// without allocating export rows or opening redundant `MapView` `TagLookup`/`PoolData` copies.
fn scan_scoped_census_file(file: &Path, skip_if_non_interactive: bool) -> (PathBuf, bool, Vec<(String, bool, Owner)>) {
    let Ok(pkg) = Package::load(file) else {
        return (file.to_path_buf(), false, Vec::new());
    };
    let has_interactive = pkg.names.iter().any(|n| {
        n.eq_ignore_ascii_case("GD_Population_Shopping")
            || n.eq_ignore_ascii_case("GD_Population_Treasure")
            || n.eq_ignore_ascii_case("PopulationFactoryVendingMachine")
            || n.eq_ignore_ascii_case("PopulationFactoryBlackMarket")
    });
    if skip_if_non_interactive && !has_interactive {
        return (file.to_path_buf(), false, Vec::new());
    }
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut rows = Vec::with_capacity(pkg.exports.len());
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        let Ok(path) = pkg.path_of(export_i32) else {
            continue;
        };
        let class_ref = pkg.exports[idx - 1].class;
        let class = if class_ref == 0 {
            "Class".to_string()
        } else {
            pkg.path_of(class_ref).unwrap_or_default()
        };
        let owner = Owner::new(stem.clone(), file.to_path_buf(), export_i32, class, None);
        let is_def = path.split('.').any(|seg| seg.starts_with("Default__"));
        rows.push((path, is_def, owner));
    }
    (file.to_path_buf(), has_interactive, rows)
}

fn build_scoped_map_census_impl(cooked: &Path, level_names: &[&str], filter_empty_sublevels: bool) -> Census {
    let mut files: Vec<(PathBuf, bool)> = Vec::new();
    let mut seen_files: DetSet<PathBuf> = DetSet::new();
    let mut push_pkg = |name: &str, always_keep: bool| {
        let file_name = if name.ends_with(".upk") {
            name.to_string()
        } else {
            format!("{name}.upk")
        };
        if let Ok(path) = ow_core::install::resolve_or_join(cooked, &file_name)
            && path.is_file()
            && seen_files.insert(path.clone())
        {
            files.push((path, always_keep));
        }
    };
    for (idx, &name) in level_names.iter().enumerate() {
        // Always retain the persistent map (index 0); streaming sublevels can be pruned when they hold zero
        // vending machines / treasure opportunity points.
        push_pkg(name, idx == 0);
    }
    push_pkg("Startup.upk", true);
    push_pkg("WillowGame.upk", true);

    let scanned: Vec<(bool, PathBuf, bool, Vec<(String, bool, Owner)>)> = if files.len() <= 2 {
        files
            .iter()
            .map(|(f, always_keep)| {
                let (p, has_i, rows) = scan_scoped_census_file(f, filter_empty_sublevels && !*always_keep);
                (*always_keep, p, has_i, rows)
            })
            .collect()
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
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|(f, always_keep)| {
                                let (p, has_i, rows) =
                                    scan_scoped_census_file(f, filter_empty_sublevels && !*always_keep);
                                (*always_keep, p, has_i, rows)
                            })
                            .collect::<Vec<_>>()
                    })
                })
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

    let mut census = Census::default();
    let mut entry_idx: DetMap<String, usize> = DetMap::new();
    let mut default_idx: DetMap<String, usize> = DetMap::new();

    for (always_keep, file, has_interactive, rows) in scanned {
        if filter_empty_sublevels && !always_keep && !has_interactive {
            continue;
        }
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

/// Builds a fast, scoped [`Census`] over only the active map's level packages plus `Startup.upk` and `WillowGame.upk`
/// so [`MapView::open_for_mode`] opens in under a second instead of scanning all 600+ install packages.
///
/// Packages are decoded in bounded parallel chunks (at most 4 workers, dropping each `Package` buffer immediately)
/// and merged in strict deterministic `files` order.
pub fn build_scoped_map_census(cooked: &Path, level_names: &[&str]) -> Census {
    build_scoped_map_census_impl(cooked, level_names, false)
}

/// Like [`build_scoped_map_census`], but prunes streaming sublevel packages (`level_names[1..]`) that export zero
/// `WillowPopulationOpportunityPoint` or vending-machine objects so `MapView::open_for_mode` does not duplicate
/// `Startup.upk` `TagLookup` and `PoolData` tables for pure geometry/lighting/FX/audio sublevels (lane
/// PERF-FAST-LOAD-RAM, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
pub fn build_scoped_interactive_map_census(cooked: &Path, level_names: &[&str]) -> Census {
    build_scoped_map_census_impl(cooked, level_names, true)
}

/// Deterministic BL2 container loot roll (1–3 drops) using package ammo pickup amounts (`VENDORS.md` §7)
/// and real rolled weapons from `weapon_pool` for weapon/golden chests (**UNVERIFIED** drop table stand-in).
fn roll_container_drops(
    kind: ContainerKind,
    rng: &mut u64,
    weapon_pool: &mut Vec<LoadoutSlot>,
) -> Vec<LootPickupKind> {
    let mut next_u64 = || -> u64 {
        *rng = mix_u64(*rng);
        *rng
    };
    let ammo_pick = |r: u64| -> LootPickupKind {
        match r % 4 {
            0 => LootPickupKind::Ammo { family: WeaponFamily::Pistol, amount: 18 },
            1 => LootPickupKind::Ammo { family: WeaponFamily::Smg, amount: 24 },
            2 => LootPickupKind::Ammo { family: WeaponFamily::AssaultRifle, amount: 18 },
            _ => LootPickupKind::Ammo { family: WeaponFamily::Shotgun, amount: 8 },
        }
    };
    let cash_pick = |r: u64| -> LootPickupKind {
        let amount = 5 + (r % 41) as u32; // $5..=$45
        LootPickupKind::Cash { amount }
    };
    let health_pick = || LootPickupKind::Health { amount: 25.0 };

    let mut out = Vec::new();
    match kind {
        ContainerKind::GoldenChest => {
            if let Some(slot) = take_best_weapon(weapon_pool) {
                out.push(LootPickupKind::Weapon { slot: Box::new(slot) });
            }
            if let Some(slot) = take_best_weapon(weapon_pool) {
                out.push(LootPickupKind::Weapon { slot: Box::new(slot) });
            }
            if out.is_empty() {
                out.push(cash_pick(next_u64()));
            }
            out.push(LootPickupKind::Cash { amount: 45 });
        }
        ContainerKind::WeaponChest => {
            if let Some(slot) = take_next_weapon(weapon_pool) {
                out.push(LootPickupKind::Weapon { slot: Box::new(slot) });
            } else {
                out.push(cash_pick(next_u64()));
            }
            out.push(ammo_pick(next_u64()));
            if (next_u64() % 2) == 0 {
                out.push(cash_pick(next_u64()));
            }
        }
        ContainerKind::AmmoCrate => {
            let count = 2 + (next_u64() % 2) as usize;
            for _ in 0..count {
                out.push(ammo_pick(next_u64()));
            }
        }
        ContainerKind::Safe => {
            let count = 1 + (next_u64() % 3) as usize;
            for i in 0..count {
                let r = next_u64();
                if i == 0 && (r % 5) == 0 && !weapon_pool.is_empty() {
                    if let Some(slot) = take_next_weapon(weapon_pool) {
                        out.push(LootPickupKind::Weapon { slot: Box::new(slot) });
                        continue;
                    }
                }
                match r % 10 {
                    0..=4 => out.push(cash_pick(next_u64())),
                    5..=7 => out.push(ammo_pick(next_u64())),
                    _ => out.push(health_pick()),
                }
            }
        }
        ContainerKind::Locker
        | ContainerKind::CardboardBox
        | ContainerKind::LaundryMachine
        | ContainerKind::Dumpster
        | ContainerKind::LootBox => {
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

#[cfg(test)]
mod perf_fast_load_tests {
    use super::*;

    #[test]
    fn build_scoped_interactive_map_census_handles_empty_and_missing_dirs_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "ow-loot-interactive-census-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let census = build_scoped_interactive_map_census(&dir, &["Sanctuary_P", "Sanctuary_Lighting"]);
        assert!(census.files.is_empty());
        assert!(census.entries.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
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
            perched: false,
            suppress_beam: false,
            non_interactive: false,
            flavor: None,
            bounce_arc: None,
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

        // Freshly spawned pickups (< 0.35 s) must wait before auto-collecting.
        assert!(world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true).is_empty());
        world.step(0.20);
        assert!(world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true).is_empty());
        assert_eq!(world.pickups().len(), 5);

        // Once settled (>= 0.35 s), walking over collects all 5 currency/consumable pickups.
        world.step(0.20);
        let collected = world.collect_auto_pickups(feet, AUTO_PICKUP_RADIUS_UU, |_| true);
        let ids: Vec<u64> = collected.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![cash_id, ammo_id, health_id, eridium_id, grenade_id]);
        assert!(world.pickups().is_empty());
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
