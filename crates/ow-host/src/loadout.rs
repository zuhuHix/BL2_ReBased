//! Owner: lane G3-PLAY-LOADOUT-AND-ROLL (Track G Wave 1). Maya's 4-slot rolled weapon loadout, gestalt part & skin
//! material extraction, weapon switching, first-person weapon feel (recoil, equip dip, walk bob, reload offset), and
//! host-side Phaselock play controller for `ow-host --play`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-07-19-play-maya-loadout-and-roll.md`.
//!
//! **UNVERIFIED status.** Every host gameplay, starter loadout selection, rarity display palette, recoil/bob/equip
//! spring, and Phaselock play-controller approximation in this module is a labelled host stand-in and remains
//! **UNVERIFIED** in the running game (no live `bl-sdk` session was run on this lane):
//! - **Starter loadout selection (`roll_starter_loadout`)**: rolls up to 4 real Borderlands 2 weapons from the
//!   player's installed `.upk` packages across distinct families (`Pistol`, `Smg`, `AssaultRifle`, `Shotgun`,
//!   supporting a `--weapon FILE` override in slot 0) using `ow_items::roll::roll` (in `ParityMode::Reference` for
//!   offline name-part evaluation without a pre-instantiated world weapon) and evaluates each gun via
//!   [`crate::weapon::evaluate`] (with `ow_items::stats::weapon_attributes` fallback when an install lacks full
//!   `WillowGame.upk` reflection). The starter-family selection order and deterministic seed mixing are host choices
//!   (**UNVERIFIED**).
//! - **Base + DLC weapon registry discovery & arbitrary balance rolling (`WeaponRegistryScope`,
//!   `discover_weapon_packages`, `list_weapon_balances`, `roll_weapon_balance`, `roll_all_weapon_balances_census`)**:
//!   extends the `Startup.upk`-only starter fast path (`WeaponRegistryScope::BaseStartupOnly`) with an opt-in
//!   `WeaponRegistryScope::BaseAndDlc` scan over `Startup.upk` plus installed `DLC/*/{Compat,Lic}/Content/**/*.upk`
//!   packages (package census reference: `docs/verification/WEAPON_PARTS_CATALOG.md`, 369 weapon balances / 908 weapon
//!   parts across base + 9 weapon DLCs: Anemone, Aster, Orchid, Sage, Iris, Gladiolus, Lobelia, Lilac, Allium). Host
//!   package discovery, query resolution, family classification fallback, and census helpers are **UNVERIFIED** in the
//!   running game.
//! - **Gestalt fragment and skin material extraction (`extract_gestalt_parts_from_data`,
//!   `extract_gestalt_parts_from_package`)**: reads `WeaponTypeDefinition.GestaltMesh`, walks the 9 weapon part slots
//!   in `WEAPON_ALL_PARTS` order (matching `ow_inventory::gestalt` and `tools/weapon_assembly_oracle.py`), honours
//!   `bIsGestaltMode` (class default `true` when untagged, **UNVERIFIED**), `GestaltModeSkeletalMeshName`,
//!   `NongestaltSkeletalMesh` (when `bIsGestaltMode == false`), and `AdditionalGestaltModeSkeletalMeshNames`, and
//!   reads `MaterialPartDefinition`'s `GestaltModeMaterial` (falling back to `Material`). Multi-package rolling resolves
//!   each weapon type and part through its owning `.upk` in `PathHolders` rather than assuming `Startup.upk`.
//! - **Rarity display colours & level-difference damage scaling (Lane PERF-2; `CookedGlobalsData`,
//!   `load_cooked_globals_data`, `load_cooked_globals_from_store`, `install_cooked_globals`, `rarity_color_for_band`,
//!   `level_difference_damage_multiplier`)**: dynamically extracts `GD_Globals.General.Globals`
//!   (`WillowGame.GlobalsDefinition`) `RarityLevelColors`, `PlayerDamageScaleByLevelDifference`, and
//!   `AIDamageScaleByLevelDifference` at runtime from the player's installed `Startup.upk` via `SchemaTyper` /
//!   `DefStore` (zero game-derived colour or damage-table payloads are shipped in the repository). When installed at
//!   runtime, `rarity_color_for_band` returns linear RGB decoded from cooked `RarityLevelColors` and falls back to the
//!   host stand-in RGB palette (**UNVERIFIED**) only when cooked globals have not been installed (e.g. synthetic tests).
//!   Host wiring and display-space mapping remain **UNVERIFIED** in the running game.
//! - **First-person weapon feel (`WeaponFeel`)**: deterministic critically-damped springs for fire kickback, equip
//!   dip, walk bob, and reload tilt with strict finite-float clamping (host stand-in, **UNVERIFIED**).
//! - **Phaselock play controller (`PhaselockPlayState`)**: host-side `F` Action Skill timer and targeting helper
//!   (`duration = 5.0 s`, `cooldown = 13.0 s`, `range = 2500.0 uu`, strictly hostile enemy-only targeting using
//!   BL2's `ow_skills::phaselock` auto-aim magnetism cone with BL2's `1.0 s` `ReleaseBufferTime` `FizzleOut`
//!   cooldown-pool drain/snap lifecycle and no fake mid-air orb; host stand-in, **UNVERIFIED**).
//! - **Equipped non-weapon gear combat stats & Badass Rank profile (Lane WD6; `EquippedGearCombatStats`,
//!   `EquippedShieldStats`, `EquippedGrenadeStats`, `ShieldSpecialKind`, `BadassRankProfile`, `eval_amp_shot`,
//!   `eval_shield_break_nova`, `eval_roid_melee_bonus`)**: aggregates live combat bonuses from equipped Shield,
//!   Grenade Mod, Class Mod, and Relic cards plus an optional toggleable 10-stat Badass Rank profile using a
//!   diminishing-returns `tokens^0.75` stand-in curve (host stand-in, **UNVERIFIED** in the running game;
//!   AI-assisted (Antigravity / Gemini 4 Neon)).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::RwLock;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_combat::firing::{AccuracyPool, Kick, KickData};
use ow_core::fmt::fmt_f;
use ow_core::num::{cos_f64, exp_f64, pow_f64, sin_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::rand::{CrtRand, CrtStream, Rand15};
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, ParityMode};
use ow_defs::identity::IdentityPolicy;
use ow_defs::store::DefStore;
use ow_inventory::equip::natives::WEAPON_ALL_PARTS;
use ow_items::cards::{CardText, MISSION_BALANCE_CLASS, WeaponCard, fun_stats_markup, weapon_card};
use ow_items::data::{WeaponSlot, WeaponSpec};
use ow_items::merge::{RollData, WEAPON_BALANCE_CLASSES};
use ow_items::registry::{
    CensusInput, Holder, PathHolders, Pv, Registry, WEAPON_SLOTS, build_from_census, python_path_text,
};
use ow_items::roll::{RollCx, RollResult, RollWorld, Rolled, roll};
use ow_items::stats::{StatsData, Values, WeaponRecipe, weapon_attributes};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{self, PropValue};
use ow_package::schema::SchemaTyper;
use ow_skills::phaselock::{self, AutoAim, Candidate as PhaselockAimCandidate};

use crate::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryItemCardView};
use crate::sim::PhaselockHudState;
use crate::viewmodel::FiringGlowImpulse;
use crate::weapon::{
    ADS_SWAY_TIME_WRAP_S, DEFAULT_RELOAD_COMPLETE_PERCENT, DEFAULT_ZOOMED_RECOIL_ANIM_SCALE, Gun,
    HYPERION_DECAY_STEP_S, HYPERION_INITIAL_KICK_SCALE, HYPERION_MAX_SUSTAINED_SHOTS,
    HYPERION_STABILIZED_KICK_SCALE, WeaponEvaluator, WeaponStats, amp_bonus_per_pellet,
    evaluate_ads_sway_rad, hyperion_reverse_accuracy_pool, standard_accuracy_pool,
};

#[cfg(test)]
mod tests;

/// Record cited by `NotYet` / diagnostic notes in this module.
pub const RECORD: &str = "docs/decisions/2026-12/2026-12-07-19-play-maya-loadout-and-roll.md; lane G3-PLAY-LOADOUT-AND-ROLL";

/// Maximum number of quick-select weapon slots in Maya's loadout (matches BL2's 1-4 weapon slots; UNVERIFIED).
pub const MAX_LOADOUT_SLOTS: usize = 4;

/// Default deterministic seed for [`roll_starter_loadout`] (host choice, UNVERIFIED).
pub const DEFAULT_LOADOUT_SEED: u64 = 0x5349_5245_4E01;

/// Default item level / game stage for starter rolled weapons (Sanctuary arrival level 8; host choice, UNVERIFIED).
pub const DEFAULT_LOADOUT_LEVEL: u32 = 8;

/// Borderlands 2 Mission 1 (*My First Gun*) starter pistol `WeaponBalanceDefinition` object path in `Startup.upk`
/// (Level 1 Common Dahl "Basic Repeater"; host starter-loadout selection is **UNVERIFIED** in the running game).
pub const BL2_STARTER_PISTOL_BALANCE: &str = "GD_Weap_Pistol.A_Weapons_Unique.Pistol_Dahl_Starter";

/// Default starter weapon families rolled across slots 1..4 (host choice, UNVERIFIED).
pub const STARTER_FAMILIES: [WeaponFamily; 4] = [
    WeaponFamily::Pistol,
    WeaponFamily::Smg,
    WeaponFamily::AssaultRifle,
    WeaponFamily::Shotgun,
];

/// Borderlands 2 player max health curve `round(80.0 * 1.13^L)` clamped to `level` in `1..=80`
/// (Level 1 = `90.0`, Level 2 = `102.0`, Level 3 = `115.0`, Level 6 = `167.0`, Level 8 = `213.0`).
///
/// The base formula `HealthPool.MaxValueBaseValue = 80 * 1.13^L` is live-confirmed in the running
/// game (`docs/verification/REALGAME_GROUND_TRUTH.md`: 102.152 at L2, 212.6755 at L8, 638.886 at
/// L17, 415,509.44 at L70); integer rounding is a host HUD display convention (**UNVERIFIED**).
pub fn bl2_player_max_health_for_level(level: u32) -> f32 {
    let exp = f64::from(level.clamp(1, 80));
    (80.0 * pow_f64(1.13, exp)).round() as f32
}

/// Campaign-accurate per-map starting progression profile for `ow-host --play` (player level, max health, unlocked
/// weapon slots, unarmed-until-locker opening flag, starter weapon balances/families, early-game rarity preference,
/// non-weapon gear slot unlocks, starting grenades, currencies, and backpack seeding; host stand-in, **UNVERIFIED**
/// in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignStartProfile {
    pub level: u32,
    pub max_health: f32,
    pub unlocked_weapon_slots: usize,
    pub starts_unarmed: bool,
    pub starter_weapon_balances: Vec<&'static str>,
    pub extra_common_families: Vec<WeaponFamily>,
    pub prefer_common_rarity: bool,
    pub equip_starter_shield: bool,
    pub equip_starter_grenade_mod: bool,
    pub equip_starter_class_mod: bool,
    pub equip_starter_relic: bool,
    pub starting_grenades: u32,
    pub starting_eridium: u32,
    pub starting_money: u32,
    pub include_starter_backpack_weapons: bool,
    pub is_sanctuary_sandbox: bool,
}

impl Default for CampaignStartProfile {
    fn default() -> Self {
        Self::for_map("Sanctuary_P")
    }
}

impl CampaignStartProfile {
    /// Returns the campaign-accurate starting profile for `map_name` (accepting bare map stems, `.upk` filenames,
    /// or paths in any ASCII case). Unrecognized maps and `Sanctuary_P` preserve the exact Level 8 Sanctuary
    /// sandbox defaults (**UNVERIFIED** host progression profile).
    pub fn for_map(map_name: &str) -> Self {
        let lower = map_name.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
        match stem {
            "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" | "windshearwaste" => Self {
                level: 1,
                max_health: bl2_player_max_health_for_level(1),
                unlocked_weapon_slots: 2,
                starts_unarmed: true,
                starter_weapon_balances: vec![BL2_STARTER_PISTOL_BALANCE],
                extra_common_families: Vec::new(),
                prefer_common_rarity: true,
                equip_starter_shield: false,
                equip_starter_grenade_mod: false,
                equip_starter_class_mod: false,
                equip_starter_relic: false,
                starting_grenades: 0,
                starting_eridium: 0,
                starting_money: 0,
                include_starter_backpack_weapons: false,
                is_sanctuary_sandbox: false,
            },
            "southernshelf_p" | "southernshelf" => Self {
                level: 3,
                max_health: bl2_player_max_health_for_level(3),
                unlocked_weapon_slots: 2,
                starts_unarmed: false,
                starter_weapon_balances: vec![BL2_STARTER_PISTOL_BALANCE],
                extra_common_families: vec![WeaponFamily::Smg],
                prefer_common_rarity: true,
                equip_starter_shield: true,
                equip_starter_grenade_mod: false,
                equip_starter_class_mod: false,
                equip_starter_relic: false,
                starting_grenades: 0,
                starting_eridium: 0,
                starting_money: 120,
                include_starter_backpack_weapons: false,
                is_sanctuary_sandbox: false,
            },
            "ice_p" | "ice" | "threehornsdivide_p" | "threehornsdivide" => Self {
                level: 6,
                max_health: bl2_player_max_health_for_level(6),
                unlocked_weapon_slots: 3,
                starts_unarmed: false,
                starter_weapon_balances: Vec::new(),
                extra_common_families: vec![WeaponFamily::Pistol, WeaponFamily::Smg, WeaponFamily::Shotgun],
                prefer_common_rarity: true,
                equip_starter_shield: true,
                equip_starter_grenade_mod: true,
                equip_starter_class_mod: false,
                equip_starter_relic: false,
                starting_grenades: 3,
                starting_eridium: 2,
                starting_money: 600,
                include_starter_backpack_weapons: true,
                is_sanctuary_sandbox: false,
            },
            _ => Self {
                level: DEFAULT_LOADOUT_LEVEL,
                max_health: bl2_player_max_health_for_level(DEFAULT_LOADOUT_LEVEL),
                unlocked_weapon_slots: MAX_LOADOUT_SLOTS,
                starts_unarmed: false,
                starter_weapon_balances: Vec::new(),
                extra_common_families: STARTER_FAMILIES.to_vec(),
                prefer_common_rarity: false,
                equip_starter_shield: true,
                equip_starter_grenade_mod: true,
                equip_starter_class_mod: true,
                equip_starter_relic: true,
                starting_grenades: 3,
                starting_eridium: 8,
                starting_money: 1250,
                include_starter_backpack_weapons: true,
                is_sanctuary_sandbox: true,
            },
        }
    }

    /// Returns whether this campaign profile starts with the given non-weapon gear slot equipped.
    pub const fn equips_gear_slot(&self, kind: GearSlotKind) -> bool {
        match kind {
            GearSlotKind::Shield => self.equip_starter_shield,
            GearSlotKind::GrenadeMod => self.equip_starter_grenade_mod,
            GearSlotKind::ClassMod => self.equip_starter_class_mod,
            GearSlotKind::Relic => self.equip_starter_relic,
        }
    }

    /// Returns the number of earned skill points at this profile's starting level (Action Skill unlocks at
    /// Level 5, giving `0` at Levels 1–4, `1` at Level 5, `2` at Level 6, `4` at Level 8; **UNVERIFIED**).
    pub const fn starting_skill_points(&self) -> u32 {
        self.level.saturating_sub(4)
    }
}

/// Host stand-in Phaselock active duration, seconds (UNVERIFIED in the running game).
pub const PHASELOCK_DURATION_SECONDS: f32 = 5.0;

/// Host stand-in Phaselock cooldown duration, seconds (UNVERIFIED in the running game).
pub const PHASELOCK_COOLDOWN_SECONDS: f32 = 13.0;

/// Host stand-in Phaselock maximum cast range, uu (UNVERIFIED in the running game).
pub const PHASELOCK_RANGE_UU: f32 = 2500.0;

/// Host stand-in levitation lift height above locked pawn centre, uu (UNVERIFIED in the running game).
pub const PHASELOCK_LIFT_HEIGHT_UU: f32 = 95.0;

/// Host stand-in chest aim-point vertical offset above pawn centre for Phaselock LOS and magnetism projection, uu
/// (`docs/verification/NATIVE_PHASELOCK_TARGETING.md` section 3, UNVERIFIED in the running game).
pub const PHASELOCK_CHEST_AIM_Z_OFFSET_UU: f32 = 32.0;

/// Borderlands 2 `Default__LiftActionSkill.ReleaseBufferTime` (`1.0 s`, live-confirmed at `~1.01 s` in
/// `docs/verification/ACTION_SKILL_HUD.md` line 49 & `docs/verification/PHASELOCK_STOCK_DATA.md` lines 31, 52–53,
/// 190): duration of the Phaselock miss (`FizzleOut`) window during which re-casting is blocked and the cooldown pool
/// drains from `13.0 s` at `1.0 /s` before `EndSkill` snaps it immediately back to `0.0`.
pub const PHASELOCK_RELEASE_BUFFER_SECONDS: f32 = 1.0;

/// Borderlands 2 `GD_Autoaim.Default` auto-aim magnetism parameters (`docs/verification/NATIVE_PHASELOCK_TARGETING.md`
/// section 2, UNVERIFIED in the running game).
pub fn phaselock_auto_aim() -> AutoAim {
    AutoAim::new(50_000.0, 0.0, 0.8, 0.5, 275.0)
}

/// The 9 weapon part slots walked for gestalt fragment extraction (`WEAPON_ALL_PARTS[..9]`).
const GESTALT_WALK_SLOTS: [(WeaponSlot, &str); 9] = [
    (WeaponSlot::Body, WEAPON_ALL_PARTS[0]),
    (WeaponSlot::Grip, WEAPON_ALL_PARTS[1]),
    (WeaponSlot::Barrel, WEAPON_ALL_PARTS[2]),
    (WeaponSlot::Sight, WEAPON_ALL_PARTS[3]),
    (WeaponSlot::Stock, WEAPON_ALL_PARTS[4]),
    (WeaponSlot::Elemental, WEAPON_ALL_PARTS[5]),
    (WeaponSlot::Accessory1, WEAPON_ALL_PARTS[6]),
    (WeaponSlot::Accessory2, WEAPON_ALL_PARTS[7]),
    (WeaponSlot::Material, WEAPON_ALL_PARTS[8]),
];

// ---------------------------------------------------------------------------------------------------------------
// Weapon family & rarity display helpers
// ---------------------------------------------------------------------------------------------------------------

/// Broad weapon archetype family used to diversify Maya's 4-slot starter loadout and scale host recoil feel.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WeaponFamily {
    Pistol,
    Smg,
    AssaultRifle,
    Shotgun,
    SniperRifle,
    Launcher,
}

impl WeaponFamily {
    /// All 6 Borderlands 2 weapon archetype families in canonical order.
    pub const ALL: [WeaponFamily; 6] = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ];

    /// Human-readable weapon family label.
    pub const fn label(self) -> &'static str {
        match self {
            WeaponFamily::Pistol => "Pistol",
            WeaponFamily::Smg => "SMG",
            WeaponFamily::AssaultRifle => "Assault Rifle",
            WeaponFamily::Shotgun => "Shotgun",
            WeaponFamily::SniperRifle => "Sniper Rifle",
            WeaponFamily::Launcher => "Launcher",
        }
    }

    /// Decodes a `WeaponTypeDefinition.WeaponType` (`EWeaponType`) enum tag (`WT_*` name or byte index `0..=5`) into a
    /// [`WeaponFamily`] (`ow_combat::second_wind` / `WillowGame.WeaponTypeDefinition`, **UNVERIFIED** in game).
    pub fn from_weapon_type_tag(value: &Pv) -> Option<WeaponFamily> {
        match value {
            Pv::Str(s) => {
                let norm = s.trim().rsplit('.').next().unwrap_or(s.trim()).to_ascii_lowercase();
                match norm.as_str() {
                    "wt_pistol" | "pistol" => Some(WeaponFamily::Pistol),
                    "wt_shotgun" | "shotgun" => Some(WeaponFamily::Shotgun),
                    "wt_smg" | "smg" => Some(WeaponFamily::Smg),
                    "wt_sniperrifle" | "sniperrifle" | "sniper" => Some(WeaponFamily::SniperRifle),
                    "wt_assaultrifle" | "assaultrifle" | "assault" => Some(WeaponFamily::AssaultRifle),
                    "wt_rocketlauncher" | "rocketlauncher" | "launcher" => Some(WeaponFamily::Launcher),
                    _ => None,
                }
            }
            Pv::Int(i) => match *i {
                0 => Some(WeaponFamily::Pistol),
                1 => Some(WeaponFamily::Shotgun),
                2 => Some(WeaponFamily::Smg),
                3 => Some(WeaponFamily::SniperRifle),
                4 => Some(WeaponFamily::AssaultRifle),
                5 => Some(WeaponFamily::Launcher),
                _ => None,
            },
            _ => None,
        }
    }

    /// Attempts to infer a weapon family from a UE3 balance, weapon-type, or gestalt-mesh object path across base and
    /// DLC naming conventions (`GD_Weap_*`, `GD_Anemone_*`, `GD_Aster_*`, `GD_Orchid_*`, `GD_Sage_*`, `GD_Iris_*`,
    /// `GD_Gladiolus_*`, `GD_Lobelia_*`, `GD_Lilac_*`, `GD_Allium_*`), returning `None` when no family token matches
    /// (host heuristic, **UNVERIFIED**).
    pub fn try_infer_from_path(path: &str) -> Option<WeaponFamily> {
        let lower = path.to_ascii_lowercase();
        let has_token = |tok: &str| {
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|part| part == tok)
        };
        // Pass 1: explicit full family keywords take precedence over secondary nouns
        // (e.g., `Pistols.*Rocket` must classify as Pistol rather than Launcher).
        if lower.contains("smg") || lower.contains("submachine") {
            Some(WeaponFamily::Smg)
        } else if lower.contains("shotgun") {
            Some(WeaponFamily::Shotgun)
        } else if lower.contains("sniper") {
            Some(WeaponFamily::SniperRifle)
        } else if lower.contains("launcher") {
            Some(WeaponFamily::Launcher)
        } else if lower.contains("assault") {
            Some(WeaponFamily::AssaultRifle)
        } else if lower.contains("pistol") {
            Some(WeaponFamily::Pistol)
        // Pass 2: secondary family nouns and two-letter abbreviations (matched as whole tokens or `weap_<abbr>`).
        } else if lower.contains("weap_sg") || has_token("sg") {
            Some(WeaponFamily::Shotgun)
        } else if lower.contains("weap_sr") || has_token("sr") {
            Some(WeaponFamily::SniperRifle)
        } else if lower.contains("rocket") || lower.contains("weap_rl") || has_token("rl") {
            Some(WeaponFamily::Launcher)
        } else if lower.contains("rifle") || lower.contains("weap_ar") || has_token("ar") {
            Some(WeaponFamily::AssaultRifle)
        } else if lower.contains("revolver")
            || lower.contains("repeater")
            || lower.contains("weap_pi")
            || has_token("pi")
        {
            Some(WeaponFamily::Pistol)
        } else {
            None
        }
    }

    /// Infers a weapon family from a UE3 balance or weapon-type object path, defaulting to [`WeaponFamily::Pistol`]
    /// when no family token matches (host heuristic, **UNVERIFIED**).
    pub fn infer_from_path(path: &str) -> WeaponFamily {
        Self::try_infer_from_path(path).unwrap_or(WeaponFamily::Pistol)
    }

    /// Classifies a weapon's family from its decoded `WeaponTypeDefinition` (`WeaponType` enum tag and `GestaltMesh`
    /// path) plus its `WeaponTypeDefinition` and `WeaponBalanceDefinition` object paths (host heuristic, **UNVERIFIED**).
    pub fn classify(
        data: Option<&RollData>,
        balance_path: Option<&str>,
        weapon_type_path: Option<&str>,
    ) -> WeaponFamily {
        if let (Some(d), Some(wt)) = (data, weapon_type_path.filter(|s| !s.is_empty()))
            && let Some(props) = d.get(wt)
            && let Some(fam) = Self::from_weapon_type_tag(props.at("WeaponType"))
        {
            return fam;
        }
        if let Some(wt) = weapon_type_path.filter(|s| !s.is_empty())
            && let Some(fam) = Self::try_infer_from_path(wt)
        {
            return fam;
        }
        if let Some(bal) = balance_path.filter(|s| !s.is_empty())
            && let Some(fam) = Self::try_infer_from_path(bal)
        {
            return fam;
        }
        if let (Some(d), Some(wt)) = (data, weapon_type_path.filter(|s| !s.is_empty()))
            && let Some(props) = d.get(wt)
            && let Some(gestalt) = props.at("GestaltMesh").as_str()
            && let Some(fam) = Self::try_infer_from_path(gestalt)
        {
            return fam;
        }
        WeaponFamily::Pistol
    }
}

/// Normalizes a rarity band name from `ow_items::rarity` into a concise HUD label (host choice, UNVERIFIED).
pub fn normalize_rarity_name(band: Option<&str>) -> String {
    let Some(raw) = band.map(str::trim).filter(|s| !s.is_empty()) else {
        return "Common".to_string();
    };
    let stripped = raw.strip_prefix("RARITY_").unwrap_or(raw);
    match stripped.to_ascii_lowercase().as_str() {
        "common" | "white" => "Common".to_string(),
        "uncommon" | "green" => "Uncommon".to_string(),
        "rare" | "blue" => "Rare".to_string(),
        "veryrare" | "very_rare" | "epic" | "purple" => "Epic".to_string(),
        "legendary" | "orange" | "legendaryplus" => "Legendary".to_string(),
        "etech" | "e-tech" | "e_tech" | "magenta" => "E-Tech".to_string(),
        "seraph" | "pink" => "Seraph".to_string(),
        "pearlescent" | "pearl" | "cyan" => "Pearlescent".to_string(),
        _ => stripped.to_string(),
    }
}

/// Normalizes an `ow_items::cards::WeaponCard::element` string into a BL2 Scaleform SWF frame name
/// (`"fire"`, `"shock"`, `"corrosive"`, `"explosive"`, `"slag"`), returning `None` for non-elemental weapons.
pub fn normalize_card_element(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "" | "none" | "non" | "normal" => None,
        "fire" | "incendiary" | "incindiary" | "burn" => Some("fire".to_string()),
        "shock" | "electric" | "electrocute" => Some("shock".to_string()),
        "corrosive" | "corrode" | "acid" => Some("corrosive".to_string()),
        "explosive" | "explosion" | "blast" => Some("explosive".to_string()),
        "slag" | "amp" => Some("slag".to_string()),
        _ => {
            if lower.contains("fire") || lower.contains("incind") || lower.contains("incend") {
                Some("fire".to_string())
            } else if lower.contains("shock") {
                Some("shock".to_string())
            } else if lower.contains("corros") {
                Some("corrosive".to_string())
            } else if lower.contains("explos") {
                Some("explosive".to_string())
            } else if lower.contains("slag") {
                Some("slag".to_string())
            } else {
                None
            }
        }
    }
}

/// Object path of Borderlands 2's cooked `WillowGame.GlobalsDefinition` in `Startup.upk`.
pub const COOKED_GLOBALS_PATH: &str = "GD_Globals.General.Globals";

/// Minimum finite positive clamp for host combat level-difference damage scaling (Lane PERF-2, **UNVERIFIED**).
pub const LEVEL_DIFF_DAMAGE_MIN_MULT: f32 = 0.01;

/// Maximum finite positive clamp for host combat level-difference damage scaling (Lane PERF-2, **UNVERIFIED**).
pub const LEVEL_DIFF_DAMAGE_MAX_MULT: f32 = 10.0;

/// One decoded `WillowGame.GlobalsDefinition.RarityLevelColor` row extracted at runtime from `Startup.upk`.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane PERF-2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedRarityColorEntry {
    pub min_level: i32,
    pub max_level: i32,
    pub linear_rgb: [f32; 3],
    pub srgb_rgba: [u8; 4],
}

/// One decoded `PlayerDamageScaleByLevelDifference` / `AIDamageScaleByLevelDifference` row extracted at runtime from
/// `GD_Globals.General.Globals` in `Startup.upk` (`LevelDifference`, `HigherLevelAttackerDmgScale`,
/// `LowerLevelAttackerDmgScale`; matches `ow_combat::damage` stage 2).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane PERF-2.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedLevelDamageEntry {
    pub level_diff: i32,
    pub higher_level_attacker_scale: f32,
    pub lower_level_attacker_scale: f32,
}

/// Runtime-extracted `GD_Globals.General.Globals` (`WillowGame.GlobalsDefinition`) rarity colour and level-difference
/// damage scaling tables from the player's installed `Startup.upk` (zero game-derived values shipped in source).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane PERF-2.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CookedGlobalsData {
    pub rarity_colors: Vec<CookedRarityColorEntry>,
    pub player_damage_by_level_diff: Vec<CookedLevelDamageEntry>,
    pub ai_damage_by_level_diff: Vec<CookedLevelDamageEntry>,
}

fn srgb_byte_to_linear(channel: u8) -> f32 {
    let s = f64::from(channel) / 255.0;
    let lin = if s <= 0.04045 {
        s / 12.92
    } else {
        pow_f64((s + 0.055) / 1.055, 2.4)
    };
    (lin as f32).clamp(0.0, 1.0)
}

fn linear_to_srgb_byte(channel: f32) -> u8 {
    if !channel.is_finite() || channel <= 0.0 {
        return 0;
    }
    let c = f64::from(channel.clamp(0.0, 1.0));
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * pow_f64(c, 1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn srgb_bytes_to_linear_rgb(rgb: [u8; 3]) -> [f32; 3] {
    [
        srgb_byte_to_linear(rgb[0]),
        srgb_byte_to_linear(rgb[1]),
        srgb_byte_to_linear(rgb[2]),
    ]
}

fn eval_level_damage_table(
    entries: &[CookedLevelDamageEntry],
    attacker_level: i32,
    target_level: i32,
) -> Option<f32> {
    if entries.is_empty() {
        return None;
    }
    if attacker_level == target_level {
        return Some(1.0);
    }
    let higher_attacker = attacker_level > target_level;
    let diff = i32::try_from(attacker_level.abs_diff(target_level)).unwrap_or(i32::MAX);

    let mut exact: Option<f32> = None;
    let mut below: Option<(i32, f32)> = None;
    let mut above: Option<(i32, f32)> = None;

    for entry in entries {
        if entry.level_diff <= 0 {
            continue;
        }
        let scale = if higher_attacker {
            entry.higher_level_attacker_scale
        } else {
            entry.lower_level_attacker_scale
        };
        if !scale.is_finite() || scale <= 0.0 {
            continue;
        }
        if entry.level_diff == diff {
            exact = Some(scale);
            break;
        }
        if entry.level_diff < diff {
            if below.is_none_or(|(best_d, _)| entry.level_diff > best_d) {
                below = Some((entry.level_diff, scale));
            }
        } else if above.is_none_or(|(best_d, _)| entry.level_diff < best_d) {
            above = Some((entry.level_diff, scale));
        }
    }

    if let Some(scale) = exact {
        return Some(scale);
    }
    match (below, above) {
        (Some((d0, s0)), Some((d1, s1))) => {
            let t = f64::from(diff - d0) / f64::from(d1 - d0);
            let interp = (f64::from(s0) + (f64::from(s1) - f64::from(s0)) * t) as f32;
            interp.is_finite().then_some(interp)
        }
        (Some((_, s_max)), None) => Some(s_max),
        (None, Some((d1, s1))) => {
            let t = f64::from(diff) / f64::from(d1);
            let interp = (1.0 + (f64::from(s1) - 1.0) * t) as f32;
            interp.is_finite().then_some(interp)
        }
        (None, None) => None,
    }
}

impl CookedGlobalsData {
    /// Returns the cooked linear RGB rarity colour for `rarity_level`, selecting the first `RarityLevelColors` entry
    /// whose `[min_level, max_level]` interval contains `rarity_level` (matches BL2 first-match ordering).
    pub fn rarity_color_for_level(&self, rarity_level: i32) -> Option<[f32; 3]> {
        self.rarity_colors
            .iter()
            .find(|e| e.min_level <= rarity_level && rarity_level <= e.max_level)
            .filter(|e| e.linear_rgb.iter().all(|c| c.is_finite() && *c >= 0.0))
            .map(|e| e.linear_rgb)
    }

    /// Returns the cooked sRGB `[R, G, B, A]` bytes for `rarity_level` from the first matching `RarityLevelColors`
    /// entry.
    pub fn rarity_srgb_for_level(&self, rarity_level: i32) -> Option<[u8; 4]> {
        self.rarity_colors
            .iter()
            .find(|e| e.min_level <= rarity_level && rarity_level <= e.max_level)
            .map(|e| e.srgb_rgba)
    }

    /// Returns the cooked normalized sRGB `[r, g, b]` (`0.0..=1.0`) for `rarity_level` from the first matching
    /// `RarityLevelColors` entry (matches the sRGB `[0..1]` contract of UI/card/gear callers).
    pub fn rarity_srgb_f32_for_level(&self, rarity_level: i32) -> Option<[f32; 3]> {
        self.rarity_srgb_for_level(rarity_level)
            .map(|[r, g, b, _]| [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0])
    }

    /// Resolves a rarity tier name (`"Common"`, `"Uncommon"`, `"Rare"`, `"Epic"`, `"Legendary"`, `"E-Tech"`,
    /// `"Seraph"`, `"Pearlescent"`, `"Rainbow"`, or `"RARITY_*"`) to normalized sRGB `[0.0..=1.0]` through this
    /// table's cooked `RarityLevelColors`.
    pub fn rarity_srgb_f32_for_band(&self, rarity_name: &str) -> Option<[f32; 3]> {
        self.rarity_srgb_f32_for_level(rarity_level_for_band(rarity_name))
    }

    /// Resolves a rarity tier name (`"Common"`, `"Uncommon"`, `"Rare"`, `"Epic"`, `"Legendary"`, `"E-Tech"`,
    /// `"Seraph"`, `"Pearlescent"`, `"Rainbow"`, or `"RARITY_*"`) to linear RGB through this table's cooked
    /// `RarityLevelColors` (for HDR 3D VFX such as loot beams).
    pub fn rarity_color_for_band(&self, rarity_name: &str) -> Option<[f32; 3]> {
        self.rarity_color_for_level(rarity_level_for_band(rarity_name))
    }

    /// Evaluates cooked `PlayerDamageScaleByLevelDifference` for a player of `attacker_level` hitting a target of
    /// `target_level` (`Some(1.0)` when equal; exact lookup when present; clamps above max table delta; linearly
    /// interpolates sparse tables).
    pub fn player_damage_scale(&self, attacker_level: i32, target_level: i32) -> Option<f32> {
        eval_level_damage_table(&self.player_damage_by_level_diff, attacker_level, target_level)
    }

    /// Evaluates cooked `AIDamageScaleByLevelDifference` for an AI attacker of `attacker_level` hitting a target of
    /// `target_level` (`Some(1.0)` when equal; exact lookup when present; clamps above max table delta; linearly
    /// interpolates sparse tables).
    pub fn ai_damage_scale(&self, attacker_level: i32, target_level: i32) -> Option<f32> {
        eval_level_damage_table(&self.ai_damage_by_level_diff, attacker_level, target_level)
    }

    /// True when at least one of the three cooked tables decoded cleanly.
    pub fn has_any_data(&self) -> bool {
        !self.rarity_colors.is_empty()
            || !self.player_damage_by_level_diff.is_empty()
            || !self.ai_damage_by_level_diff.is_empty()
    }

    fn is_complete(&self) -> bool {
        !self.rarity_colors.is_empty()
            && !self.player_damage_by_level_diff.is_empty()
            && !self.ai_damage_by_level_diff.is_empty()
    }
}

#[cfg(not(test))]
static COOKED_GLOBALS_CACHE: RwLock<Option<Arc<CookedGlobalsData>>> = RwLock::new(None);

#[cfg(test)]
thread_local! {
    /// Thread-isolated runtime cache under `#[cfg(test)]` so parallel unit tests calling
    /// `install_cooked_globals` / `clear_cooked_globals` never leak into sibling test threads.
    static TEST_COOKED_GLOBALS_CACHE: std::cell::RefCell<Option<Arc<CookedGlobalsData>>> =
        const { std::cell::RefCell::new(None) };
}

/// Installs runtime-loaded [`CookedGlobalsData`] into the process-wide cache (thread-local under `#[cfg(test)]`)
/// so `rarity_color_for_band`, loot beams, and combat level-difference damage scaling use real cooked `Startup.upk`
/// data.
pub fn install_cooked_globals(data: CookedGlobalsData) -> Arc<CookedGlobalsData> {
    let arc = Arc::new(data);
    #[cfg(not(test))]
    match COOKED_GLOBALS_CACHE.write() {
        Ok(mut guard) => *guard = Some(Arc::clone(&arc)),
        Err(poisoned) => *poisoned.into_inner() = Some(Arc::clone(&arc)),
    }
    #[cfg(test)]
    TEST_COOKED_GLOBALS_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(Arc::clone(&arc));
    });
    arc
}

/// Clears the [`CookedGlobalsData`] runtime cache (reverting callers to `UNVERIFIED` stand-in fallbacks).
pub fn clear_cooked_globals() {
    #[cfg(not(test))]
    match COOKED_GLOBALS_CACHE.write() {
        Ok(mut guard) => *guard = None,
        Err(poisoned) => *poisoned.into_inner() = None,
    }
    #[cfg(test)]
    TEST_COOKED_GLOBALS_CACHE.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

/// Returns the currently installed [`CookedGlobalsData`], or `None` when running without installed cooked globals
/// (e.g. offline synthetic unit tests).
pub fn installed_cooked_globals() -> Option<Arc<CookedGlobalsData>> {
    #[cfg(not(test))]
    {
        match COOKED_GLOBALS_CACHE.read() {
            Ok(guard) => guard.as_ref().map(Arc::clone),
            Err(poisoned) => poisoned.into_inner().as_ref().map(Arc::clone),
        }
    }
    #[cfg(test)]
    {
        TEST_COOKED_GLOBALS_CACHE.with(|cell| cell.borrow().as_ref().map(Arc::clone))
    }
}

fn globals_schema_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "RarityLevelColors=StructProperty:RarityLevelColor\n\
         PlayerDamageScaleByLevelDifference=StructProperty:DamageScaleByLevelDifferenceData\n\
         AIDamageScaleByLevelDifference=StructProperty:DamageScaleByLevelDifferenceData\n",
    );
    typer
}

fn read_color_from_prop(value: &PropValue) -> Option<([f32; 3], [u8; 4])> {
    let PropValue::Struct { fields, .. } = value else {
        return None;
    };
    let byte_field = |name: &str| -> Option<u8> {
        fields.iter().find_map(|f| {
            if f.name.eq_ignore_ascii_case(name) {
                match f.value {
                    PropValue::Byte(b) => Some(b),
                    PropValue::Int(i) => u8::try_from(i).ok(),
                    _ => None,
                }
            } else {
                None
            }
        })
    };
    if let (Some(r), Some(g), Some(b)) = (byte_field("R"), byte_field("G"), byte_field("B")) {
        let a = byte_field("A").unwrap_or(255);
        return Some((srgb_bytes_to_linear_rgb([r, g, b]), [r, g, b, a]));
    }
    if let Some([r, g, b, a]) = read_linear_color_from_prop(value) {
        let lin = [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
        let srgb = [
            linear_to_srgb_byte(lin[0]),
            linear_to_srgb_byte(lin[1]),
            linear_to_srgb_byte(lin[2]),
            (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ];
        return Some((lin, srgb));
    }
    None
}

fn normalize_damage_entries(mut entries: Vec<CookedLevelDamageEntry>) -> Vec<CookedLevelDamageEntry> {
    entries.sort_by_key(|e| e.level_diff);
    let mut deduped: Vec<CookedLevelDamageEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if deduped.last().is_some_and(|prev| prev.level_diff == entry.level_diff) {
            continue;
        }
        deduped.push(entry);
    }
    deduped
}

fn parse_level_damage_from_prop_items(items: &[PropValue]) -> Vec<CookedLevelDamageEntry> {
    let mut out = Vec::new();
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let int_field = |name: &str| -> Option<i32> {
            fields.iter().find_map(|f| {
                if f.name.eq_ignore_ascii_case(name) {
                    match f.value {
                        PropValue::Int(i) => Some(i),
                        PropValue::Byte(b) => Some(i32::from(b)),
                        _ => None,
                    }
                } else {
                    None
                }
            })
        };
        let float_field = |name: &str| -> Option<f32> {
            fields.iter().find_map(|f| {
                if f.name.eq_ignore_ascii_case(name) {
                    match f.value {
                        PropValue::Float(v) if v.is_finite() => Some(v),
                        PropValue::Int(i) => Some(i as f32),
                        _ => None,
                    }
                } else {
                    None
                }
            })
        };
        let Some(level_diff) = int_field("LevelDifference") else {
            continue;
        };
        let Some(higher) = float_field("HigherLevelAttackerDmgScale") else {
            continue;
        };
        let Some(lower) = float_field("LowerLevelAttackerDmgScale") else {
            continue;
        };
        if level_diff > 0 && higher > 0.0 && lower > 0.0 {
            out.push(CookedLevelDamageEntry {
                level_diff,
                higher_level_attacker_scale: higher,
                lower_level_attacker_scale: lower,
            });
        }
    }
    normalize_damage_entries(out)
}

/// Extracts `GD_Globals.General.Globals` (`RarityLevelColors`, `PlayerDamageScaleByLevelDifference`,
/// `AIDamageScaleByLevelDifference`) directly from a loaded `Startup.upk` [`Package`] via [`SchemaTyper`].
pub fn load_cooked_globals_from_package(pkg: &Package) -> Result<CookedGlobalsData, String> {
    let mut globals_export: Option<i32> = None;
    for raw_idx in 1..=pkg.exports.len() {
        let Ok(idx) = i32::try_from(raw_idx) else {
            break;
        };
        if let Ok(path) = pkg.path_of(idx)
            && path.eq_ignore_ascii_case(COOKED_GLOBALS_PATH)
        {
            globals_export = Some(idx);
            break;
        }
    }
    let Some(export_idx) = globals_export else {
        return Err(format!("{COOKED_GLOBALS_PATH} not found in package {}", pkg.name));
    };

    let typer = globals_schema_typer();
    let tagged = props::read_tagged(pkg, export_idx, 4, &typer)
        .map_err(|e| format!("failed to decode tagged properties of {COOKED_GLOBALS_PATH}: {e}"))?;

    let mut data = CookedGlobalsData::default();
    for entry in &tagged.entries {
        if entry.name.eq_ignore_ascii_case("RarityLevelColors") {
            if let PropValue::Array(items) = &entry.value {
                for item in items {
                    let PropValue::Struct { fields, .. } = item else {
                        continue;
                    };
                    let int_field = |name: &str| -> Option<i32> {
                        fields.iter().find_map(|f| {
                            if f.name.eq_ignore_ascii_case(name) {
                                match f.value {
                                    PropValue::Int(i) => Some(i),
                                    PropValue::Byte(b) => Some(i32::from(b)),
                                    _ => None,
                                }
                            } else {
                                None
                            }
                        })
                    };
                    let color = fields.iter().find_map(|f| {
                        if f.name.eq_ignore_ascii_case("Color") {
                            read_color_from_prop(&f.value)
                        } else {
                            None
                        }
                    });
                    let min_level = int_field("MinLevel").unwrap_or(0);
                    let max_level = int_field("MaxLevel").unwrap_or(0);
                    if let Some((linear_rgb, srgb_rgba)) = color
                        && min_level <= max_level
                    {
                        data.rarity_colors.push(CookedRarityColorEntry {
                            min_level,
                            max_level,
                            linear_rgb,
                            srgb_rgba,
                        });
                    }
                }
            }
        } else if entry.name.eq_ignore_ascii_case("PlayerDamageScaleByLevelDifference") {
            if let PropValue::Array(items) = &entry.value {
                data.player_damage_by_level_diff = parse_level_damage_from_prop_items(items);
            }
        } else if entry.name.eq_ignore_ascii_case("AIDamageScaleByLevelDifference")
            && let PropValue::Array(items) = &entry.value
        {
            data.ai_damage_by_level_diff = parse_level_damage_from_prop_items(items);
        }
    }

    if !data.has_any_data() {
        return Err(format!(
            "{COOKED_GLOBALS_PATH} in {} contained no decodable rarity or level-damage tables",
            pkg.name
        ));
    }
    Ok(data)
}

fn struct_field_value<'a>(space: &ObjectSpace, val: &'a Value, field_name: &str) -> Option<&'a Value> {
    let Value::Struct(s) = val else {
        return None;
    };
    let layout = space.classes.struct_layout(s.ty)?;
    let name_id = space.names.find(field_name)?;
    let (idx, _) = layout.field(name_id)?;
    s.fields.get(idx as usize)
}

fn value_as_i32(val: &Value) -> Option<i32> {
    match *val {
        Value::Int(i) => Some(i),
        Value::Byte(b) => Some(i32::from(b)),
        _ => None,
    }
}

fn value_as_f32(val: &Value) -> Option<f32> {
    match *val {
        Value::Float(v) if v.is_finite() => Some(v),
        Value::Int(i) => Some(i as f32),
        Value::Byte(b) => Some(f32::from(b)),
        _ => None,
    }
}

fn value_as_u8(val: &Value) -> Option<u8> {
    match *val {
        Value::Byte(b) => Some(b),
        Value::Int(i) => u8::try_from(i).ok(),
        _ => None,
    }
}

fn read_color_from_value(space: &ObjectSpace, val: &Value) -> Option<([f32; 3], [u8; 4])> {
    if let (Some(r), Some(g), Some(b)) = (
        struct_field_value(space, val, "R").and_then(value_as_u8),
        struct_field_value(space, val, "G").and_then(value_as_u8),
        struct_field_value(space, val, "B").and_then(value_as_u8),
    ) {
        let a = struct_field_value(space, val, "A")
            .and_then(value_as_u8)
            .unwrap_or(255);
        return Some((srgb_bytes_to_linear_rgb([r, g, b]), [r, g, b, a]));
    }
    if let (Some(r), Some(g), Some(b)) = (
        struct_field_value(space, val, "R").and_then(value_as_f32),
        struct_field_value(space, val, "G").and_then(value_as_f32),
        struct_field_value(space, val, "B").and_then(value_as_f32),
    ) {
        let a = struct_field_value(space, val, "A")
            .and_then(value_as_f32)
            .unwrap_or(1.0);
        let lin = [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
        let srgb = [
            linear_to_srgb_byte(lin[0]),
            linear_to_srgb_byte(lin[1]),
            linear_to_srgb_byte(lin[2]),
            (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ];
        return Some((lin, srgb));
    }
    None
}

fn parse_level_damage_from_values(space: &ObjectSpace, items: &[Value]) -> Vec<CookedLevelDamageEntry> {
    let mut out = Vec::new();
    for item in items {
        let Some(level_diff) = struct_field_value(space, item, "LevelDifference").and_then(value_as_i32) else {
            continue;
        };
        let Some(higher) =
            struct_field_value(space, item, "HigherLevelAttackerDmgScale").and_then(value_as_f32)
        else {
            continue;
        };
        let Some(lower) =
            struct_field_value(space, item, "LowerLevelAttackerDmgScale").and_then(value_as_f32)
        else {
            continue;
        };
        if level_diff > 0 && higher > 0.0 && lower > 0.0 {
            out.push(CookedLevelDamageEntry {
                level_diff,
                higher_level_attacker_scale: higher,
                lower_level_attacker_scale: lower,
            });
        }
    }
    normalize_damage_entries(out)
}

/// Extracts [`CookedGlobalsData`] from an already-open [`DefStore`] + [`ObjectSpace`] by loading
/// `GD_Globals.General.Globals` (`WillowGame.GlobalsDefinition`).
pub fn load_cooked_globals_from_store(defs: &mut DefStore, space: &mut ObjectSpace) -> Option<CookedGlobalsData> {
    let path = ObjectPath::parse(COOKED_GLOBALS_PATH).ok()?;
    let obj = defs.find(space, &path).ok()??;
    let class = space.heap.get(obj).ok()?.class;

    let read_array = |prop_name: &str| -> Option<Vec<Value>> {
        let prop = space.prop(class, prop_name)?;
        match space.read(obj, PropAddr::scalar(prop)).ok()? {
            Value::Array(items) => Some(items.as_ref().clone()),
            _ => None,
        }
    };

    let mut data = CookedGlobalsData::default();
    if let Some(items) = read_array("RarityLevelColors") {
        for item in &items {
            let Some(min_level) = struct_field_value(space, item, "MinLevel").and_then(value_as_i32) else {
                continue;
            };
            let Some(max_level) = struct_field_value(space, item, "MaxLevel").and_then(value_as_i32) else {
                continue;
            };
            let Some(color_val) = struct_field_value(space, item, "Color") else {
                continue;
            };
            let Some((linear_rgb, srgb_rgba)) = read_color_from_value(space, color_val) else {
                continue;
            };
            if min_level <= max_level {
                data.rarity_colors.push(CookedRarityColorEntry {
                    min_level,
                    max_level,
                    linear_rgb,
                    srgb_rgba,
                });
            }
        }
    }
    if let Some(items) = read_array("PlayerDamageScaleByLevelDifference") {
        data.player_damage_by_level_diff = parse_level_damage_from_values(space, &items);
    }
    if let Some(items) = read_array("AIDamageScaleByLevelDifference") {
        data.ai_damage_by_level_diff = parse_level_damage_from_values(space, &items);
    }

    data.has_any_data().then_some(data)
}

/// Loads `GD_Globals.General.Globals` (`RarityLevelColors`, `PlayerDamageScaleByLevelDifference`,
/// `AIDamageScaleByLevelDifference`) from a Borderlands 2 install root or `CookedPCConsole` folder.
///
/// Uses the fast `Startup.upk` + [`SchemaTyper`] path first (avoiding a full tree scan), and falls back to
/// [`DefStore`] + [`load_cooked_globals_from_store`] if `Startup.upk` is absent or omits any table via CDO
/// inheritance.
pub fn load_cooked_globals_data(cooked: &Path) -> Result<CookedGlobalsData, String> {
    let (cooked_dir, _) = resolve_cooked_and_content_root(cooked);
    let mut fast_result: Option<CookedGlobalsData> = None;
    let mut fast_err: Option<String> = None;

    if let Ok(Some(startup_path)) = ow_core::install::resolve_child(&cooked_dir, "Startup.upk")
        && startup_path.is_file()
    {
        match Package::load(&startup_path) {
            Ok(pkg) => match load_cooked_globals_from_package(&pkg) {
                Ok(data) if data.is_complete() => return Ok(data),
                Ok(partial) => fast_result = Some(partial),
                Err(e) => fast_err = Some(e),
            },
            Err(e) => fast_err = Some(format!("failed to load {}: {e}", startup_path.display())),
        }
    }

    // Fallback: full DefStore + ObjectSpace reflection decode (handles CDO inheritance or non-Startup holders).
    if let Ok(mut defs) = DefStore::open(cooked_dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off) {
        let mut space = ObjectSpace::new();
        if let Some(store_data) = load_cooked_globals_from_store(&mut defs, &mut space) {
            if let Some(mut merged) = fast_result {
                if merged.rarity_colors.is_empty() {
                    merged.rarity_colors = store_data.rarity_colors;
                }
                if merged.player_damage_by_level_diff.is_empty() {
                    merged.player_damage_by_level_diff = store_data.player_damage_by_level_diff;
                }
                if merged.ai_damage_by_level_diff.is_empty() {
                    merged.ai_damage_by_level_diff = store_data.ai_damage_by_level_diff;
                }
                return Ok(merged);
            }
            return Ok(store_data);
        }
    }

    if let Some(partial) = fast_result {
        return Ok(partial);
    }
    Err(fast_err.unwrap_or_else(|| {
        format!(
            "could not load {COOKED_GLOBALS_PATH} from {}",
            cooked_dir.display()
        )
    }))
}

/// Maps a rarity band name (`"Common"`, `"Uncommon"`, `"Rare"`, `"Epic"`, `"Legendary"`, `"E-Tech"`, `"Seraph"`,
/// `"Pearlescent"`, `"Rainbow"`, or `"RARITY_*"`) into its Borderlands 2 `GlobalsDefinition.RarityLevelColors`
/// numeric rarity level (**UNVERIFIED** band-to-level mapping).
pub fn rarity_level_for_band(rarity_name: &str) -> i32 {
    let norm = rarity_name.trim().strip_prefix("RARITY_").unwrap_or(rarity_name.trim());
    match norm.to_ascii_lowercase().as_str() {
        "common" | "white" => 1,
        "uncommon" | "green" => 2,
        "rare" | "blue" => 3,
        "epic" | "veryrare" | "very_rare" | "purple" => 4,
        "legendary" | "orange" => 5,
        "e-tech" | "etech" | "e_tech" | "magenta" => 6,
        "legendaryplus" => 7,
        "mission" => 500,
        "seraph" | "pink" => 501,
        "pearlescent" | "pearl" | "cyan" => 504,
        "rainbow" | "effervescent" => 506,
        _ => 1,
    }
}

fn fallback_rarity_color_for_band(rarity_name: &str) -> [f32; 3] {
    let norm = rarity_name.trim().strip_prefix("RARITY_").unwrap_or(rarity_name.trim());
    match norm.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => [0.22, 0.85, 0.28],
        "rare" | "blue" => [0.20, 0.56, 0.96],
        "epic" | "veryrare" | "very_rare" | "purple" => [0.68, 0.30, 0.95],
        "legendary" | "orange" | "legendaryplus" => [0.98, 0.62, 0.12],
        "e-tech" | "etech" | "e_tech" | "magenta" => [0.95, 0.28, 0.72],
        "seraph" | "pink" => [0.95, 0.45, 0.65],
        "pearlescent" | "pearl" | "cyan" => [0.22, 0.90, 0.95],
        _ => [0.92, 0.92, 0.92], // Common white (UNVERIFIED host palette)
    }
}

/// Resolves normalized sRGB display colour (`[r, g, b]` in `0.0..=1.0`) for `rarity_name`, preferring explicit
/// runtime-extracted `CookedGlobalsData::rarity_srgb_f32_for_band` when present and falling back to the `UNVERIFIED`
/// host stand-in sRGB palette when absent or unmatched (matches UI/card/gear sRGB callers with zero double-gamma).
pub fn rarity_color_for_band_with(globals: Option<&CookedGlobalsData>, rarity_name: &str) -> [f32; 3] {
    if let Some(cooked) = globals
        && let Some(rgb) = cooked.rarity_srgb_f32_for_band(rarity_name)
    {
        return rgb;
    }
    fallback_rarity_color_for_band(rarity_name)
}

/// Resolves linear RGB colour for `rarity_name` (for HDR 3D VFX such as loot beams), preferring explicit
/// runtime-extracted `CookedGlobalsData::rarity_color_for_band` when present and falling back to the `UNVERIFIED`
/// host stand-in palette when absent or unmatched.
pub fn rarity_linear_color_for_band_with(globals: Option<&CookedGlobalsData>, rarity_name: &str) -> [f32; 3] {
    if let Some(cooked) = globals
        && let Some(rgb) = cooked.rarity_color_for_band(rarity_name)
    {
        return rgb;
    }
    fallback_rarity_color_for_band(rarity_name)
}

/// Normalized sRGB display colour (`[r, g, b]` in `0.0..=1.0`) for a rarity tier: uses runtime-loaded
/// `GD_Globals.General.Globals.RarityLevelColors` whenever [`install_cooked_globals`] has been called, falling back
/// to the **UNVERIFIED** host stand-in palette only when no cooked globals are installed.
pub fn rarity_color_for_band(rarity_name: &str) -> [f32; 3] {
    let installed = installed_cooked_globals();
    rarity_color_for_band_with(installed.as_deref(), rarity_name)
}

/// Evaluates the level-difference combat damage multiplier against an explicit [`CookedGlobalsData`] table, clamped
/// safely to [`LEVEL_DIFF_DAMAGE_MIN_MULT`]..=[`LEVEL_DIFF_DAMAGE_MAX_MULT`] (`0.01..=10.0`; returns `1.0` if the
/// relevant table is empty or returns a non-finite value; Lane PERF-2, **UNVERIFIED** host clamp).
pub fn level_difference_damage_multiplier_with(
    globals: &CookedGlobalsData,
    attacker_level: u32,
    target_level: u32,
    attacker_is_player: bool,
) -> f32 {
    let attacker = i32::try_from(attacker_level.max(1)).unwrap_or(i32::MAX);
    let target = i32::try_from(target_level.max(1)).unwrap_or(i32::MAX);
    let raw = if attacker_is_player {
        globals.player_damage_scale(attacker, target)
    } else {
        globals.ai_damage_scale(attacker, target)
    };
    match raw {
        Some(v) if v.is_finite() && v > 0.0 => v.clamp(LEVEL_DIFF_DAMAGE_MIN_MULT, LEVEL_DIFF_DAMAGE_MAX_MULT),
        _ => 1.0,
    }
}

/// Evaluates the level-difference combat damage multiplier from runtime-installed [`CookedGlobalsData`], returning
/// `1.0` when cooked globals are not installed (preserving offline synthetic tests & `--slice-gate` determinism;
/// Lane PERF-2, **UNVERIFIED**).
pub fn level_difference_damage_multiplier(
    attacker_level: u32,
    target_level: u32,
    attacker_is_player: bool,
) -> f32 {
    let Some(globals) = installed_cooked_globals() else {
        return 1.0;
    };
    level_difference_damage_multiplier_with(&globals, attacker_level, target_level, attacker_is_player)
}

// ---------------------------------------------------------------------------------------------------------------
// Gestalt part & skin material extraction
// ---------------------------------------------------------------------------------------------------------------

/// Extracted gestalt mesh definition path, part fragment names, non-gestalt skeletal mesh paths, manufacturer skin
/// material path, and per-part `MaterialVectorParameterValues` overrides (walked in `WEAPON_ALL_PARTS` order, later
/// part wins) for one weapon.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GestaltParts {
    /// `WeaponTypeDefinition.GestaltMesh` object path (e.g. `Weap_Pistol.GestaltDef_Pistol`), if present.
    pub gestalt_def_path: Option<String>,
    /// Gestalt fragment names walked in `WEAPON_ALL_PARTS` order (9 weapon part slots, unique, non-`"None"`).
    pub gestalt_fragments: Vec<String>,
    /// Full UE3 object paths of `NongestaltSkeletalMesh` references on parts with `bIsGestaltMode == false`
    /// (walked in `WEAPON_ALL_PARTS` order, unique, non-`"None"`).
    pub nongestalt_meshes: Vec<String>,
    /// Skin material path from `MaterialPartDefinition` (`GestaltModeMaterial` preferred, else `Material`).
    pub skin_material_path: Option<String>,
    /// Linear RGBA vector parameter overrides from `WillowInventoryPartDefinition.MaterialVectorParameterValues`
    /// walked in `WEAPON_ALL_PARTS` order (e.g. elemental `p_EmissiveColor`; later part wins, **UNVERIFIED**).
    pub part_vector_overrides: Vec<(String, [f32; 4])>,
}

fn short_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn clean_fragment_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("None") {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn push_unique_fragment(out: &mut Vec<String>, name: Option<String>) {
    if let Some(frag) = name
        && !out.iter().any(|existing| existing == &frag)
    {
        out.push(frag);
    }
}

fn part_is_none_placeholder(path: &str) -> bool {
    short_name(path).to_ascii_lowercase().ends_with("_none")
}

/// Inserts or case-insensitively overwrites `(name, value)` in `out`, rejecting empty/`"None"` names and non-finite
/// RGBA components (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 1, **UNVERIFIED**).
pub(crate) fn upsert_vector_override(
    out: &mut Vec<(String, [f32; 4])>,
    name: &str,
    value: [f32; 4],
) {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("None")
        || !value.iter().all(|c| c.is_finite())
    {
        return;
    }
    if let Some(existing) = out.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(trimmed)) {
        existing.1 = value;
    } else {
        out.push((trimmed.to_string(), value));
    }
}

fn read_linear_color_from_prop(value: &PropValue) -> Option<[f32; 4]> {
    let PropValue::Struct { fields, .. } = value else {
        return None;
    };
    let float_field = |name: &str| -> Option<f32> {
        fields.iter().find_map(|f| {
            if f.name.eq_ignore_ascii_case(name)
                && let PropValue::Float(v) = f.value
            {
                Some(v)
            } else {
                None
            }
        })
    };
    let r = float_field("R")?;
    let g = float_field("G")?;
    let b = float_field("B")?;
    let a = float_field("A").unwrap_or(1.0);
    if r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite() {
        Some([r, g, b, a])
    } else {
        None
    }
}

fn collect_part_vector_overrides_from_entries(
    entries: &[props::PropEntry],
    out: &mut Vec<(String, [f32; 4])>,
) {
    for entry in entries {
        if !entry.name.eq_ignore_ascii_case("MaterialVectorParameterValues") {
            continue;
        }
        let PropValue::Array(items) = &entry.value else {
            continue;
        };
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let param_name = fields.iter().find_map(|f| {
                if f.name.eq_ignore_ascii_case("ParameterName") {
                    match &f.value {
                        PropValue::Name(n) | PropValue::Str(n) => Some(n.as_str()),
                        _ => None,
                    }
                } else {
                    None
                }
            });
            let param_val = fields.iter().find_map(|f| {
                if f.name.eq_ignore_ascii_case("ParameterValue") {
                    read_linear_color_from_prop(&f.value)
                } else {
                    None
                }
            });
            if let (Some(name), Some(rgba)) = (param_name, param_val) {
                upsert_vector_override(out, name, rgba);
            }
        }
    }
}

/// Bounded LRU cache of loaded [`Package`]s keyed by file path, used when reading part properties (such as
/// `MaterialVectorParameterValues`, dynamic-array `AdditionalGestaltModeSkeletalMeshNames`, or case-folded DLC
/// fallbacks) from each export's owning base or DLC `.upk` without pinning hundreds of packages in memory at once.
struct PackageCache {
    entries: Vec<(PathBuf, Arc<Package>)>,
    capacity: usize,
}

impl PackageCache {
    fn new(capacity: usize) -> Self {
        Self { entries: Vec::with_capacity(capacity.min(64)), capacity: capacity.max(1) }
    }

    fn insert(&mut self, path: PathBuf, pkg: Arc<Package>) {
        if let Some(pos) = self.entries.iter().position(|(p, _)| p == &path) {
            self.entries.remove(pos);
        }
        self.entries.insert(0, (path, pkg));
        if self.entries.len() > self.capacity {
            self.entries.truncate(self.capacity);
        }
    }

    fn get_or_load(&mut self, path: &Path) -> Option<Arc<Package>> {
        if let Some(pos) = self.entries.iter().position(|(p, _)| p == path) {
            let entry = self.entries.remove(pos);
            let pkg = Arc::clone(&entry.1);
            self.entries.insert(0, entry);
            return Some(pkg);
        }
        let pkg = Package::load(path).ok()?;
        self.insert(path.to_path_buf(), Arc::clone(&pkg));
        Some(pkg)
    }
}

fn gestalt_and_vector_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(
        "AdditionalGestaltModeSkeletalMeshNames=NameProperty\n\
         MaterialVectorParameterValues=StructProperty:VectorParameterValue\n",
    );
    typer
}

fn gestalt_fallback_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("AdditionalGestaltModeSkeletalMeshNames=NameProperty\n");
    typer
}

fn lookup_holder<'a>(
    holders: &'a DetMap<String, (PathBuf, i32)>,
    object_path: &str,
) -> Option<&'a (PathBuf, i32)> {
    let lower = object_path.to_ascii_lowercase();
    if let Some(hit) = holders.get(&lower) {
        return Some(hit);
    }
    if lower.contains(':') {
        let dotted = lower.replace(':', ".");
        if let Some(hit) = holders.get(&dotted) {
            return Some(hit);
        }
        if let Some((_, tail)) = lower.rsplit_once(':')
            && let Some(hit) = holders.get(tail)
        {
            return Some(hit);
        }
    }
    None
}

fn build_holder_index(census_input: &CensusInput) -> DetMap<String, (PathBuf, i32)> {
    let mut holders: DetMap<String, (PathBuf, i32)> = DetMap::new();
    for entry in &census_input.paths {
        if let Some(first) = entry.holders.first() {
            // Keep the first owning package (`Startup.upk` precedence), and within that owning file take the last
            // holder export to match `ow_items::registry::Census::add` overwrite order.
            let chosen = entry
                .holders
                .iter()
                .rev()
                .find(|h| h.file == first.file)
                .unwrap_or(first);
            holders
                .entry(entry.path.to_ascii_lowercase())
                .or_insert_with(|| (chosen.file.clone(), chosen.export));
        }
    }
    holders
}

fn extract_gestalt_from_package_export(
    pkg: &Package,
    export_idx: i32,
    slot: WeaponSlot,
    typer: &SchemaTyper,
    fallback_typer: &SchemaTyper,
    out: &mut GestaltParts,
) -> bool {
    let Ok(tagged) = props::read_tagged(pkg, export_idx, 4, typer)
        .or_else(|_| props::read_tagged(pkg, export_idx, 4, fallback_typer))
    else {
        return false;
    };

    let mut is_gestalt_mode = true;
    let mut gestalt_name: Option<String> = None;
    let mut nongestalt_path: Option<String> = None;
    let mut nongestalt_name: Option<String> = None;
    let mut additional_indexed: Vec<(i32, String)> = Vec::new();
    let mut gestalt_mode_material: Option<String> = None;
    let mut fallback_material: Option<String> = None;

    for entry in &tagged.entries {
        match (entry.name.as_str(), &entry.value) {
            ("bIsGestaltMode", PropValue::Bool(b)) => is_gestalt_mode = *b,
            ("GestaltModeSkeletalMeshName", PropValue::Name(n) | PropValue::Str(n)) => {
                gestalt_name = clean_fragment_name(n);
            }
            ("NongestaltSkeletalMesh", PropValue::Object(r)) if *r != 0 => {
                if let Ok(path) = pkg.path_of(*r)
                    && !path.is_empty()
                {
                    nongestalt_name = clean_fragment_name(short_name(&path));
                    nongestalt_path = Some(path);
                }
            }
            ("AdditionalGestaltModeSkeletalMeshNames", PropValue::Name(n) | PropValue::Str(n)) => {
                if let Some(cleaned) = clean_fragment_name(n) {
                    additional_indexed.push((entry.index, cleaned));
                }
            }
            ("AdditionalGestaltModeSkeletalMeshNames", PropValue::Array(items)) => {
                for (sub_i, item) in items.iter().enumerate() {
                    if let PropValue::Name(n) | PropValue::Str(n) = item
                        && let Some(cleaned) = clean_fragment_name(n)
                    {
                        let idx = i32::try_from(sub_i).unwrap_or(i32::MAX);
                        additional_indexed.push((idx, cleaned));
                    }
                }
            }
            ("GestaltModeMaterial", PropValue::Object(r)) if *r != 0 => {
                if let Ok(path) = pkg.path_of(*r)
                    && !path.is_empty()
                {
                    gestalt_mode_material = Some(path);
                }
            }
            ("Material", PropValue::Object(r)) if *r != 0 => {
                if let Ok(path) = pkg.path_of(*r)
                    && !path.is_empty()
                {
                    fallback_material = Some(path);
                }
            }
            _ => {}
        }
    }

    collect_part_vector_overrides_from_entries(&tagged.entries, &mut out.part_vector_overrides);

    if !is_gestalt_mode
        && let Some(ng_path) = nongestalt_path
        && !out.nongestalt_meshes.iter().any(|existing| existing == &ng_path)
    {
        out.nongestalt_meshes.push(ng_path);
    }

    let primary = if is_gestalt_mode { gestalt_name } else { nongestalt_name };
    if let Some(primary_name) = primary {
        push_unique_fragment(&mut out.gestalt_fragments, Some(primary_name));
        additional_indexed.sort_by_key(|(idx, _)| *idx);
        for (_, extra) in additional_indexed {
            push_unique_fragment(&mut out.gestalt_fragments, Some(extra));
        }
    }

    if slot == WeaponSlot::Material
        && let Some(m) = gestalt_mode_material.or(fallback_material)
    {
        out.skin_material_path = Some(m);
    }
    true
}

/// Extracts [`GestaltParts`] (including `NongestaltSkeletalMesh` full paths, dynamic-array
/// `AdditionalGestaltModeSkeletalMeshNames`, `MaterialPartDefinition` skin materials, and per-part
/// `MaterialVectorParameterValues` overrides) across multi-package Base + DLC registries by resolving each
/// `WeaponTypeDefinition` and part export through its owning `.upk` in `holders` (with [`RollData`] as fallback).
fn extract_gestalt_parts_from_holders_and_data(
    data: Option<&RollData>,
    holders: &DetMap<String, (PathBuf, i32)>,
    packages: &mut PackageCache,
    weapon_type: &str,
    parts: &[(WeaponSlot, String)],
) -> GestaltParts {
    let typer = gestalt_and_vector_typer();
    let fallback_typer = gestalt_fallback_typer();
    let mut out = GestaltParts::default();

    if !weapon_type.is_empty() {
        if let Some(d) = data
            && let Some(wt_props) = d.get(weapon_type)
            && let Some(g) = wt_props.at("GestaltMesh").as_str()
            && !g.is_empty()
        {
            out.gestalt_def_path = Some(g.to_string());
        }
        if out.gestalt_def_path.is_none()
            && let Some((file, export_idx)) = lookup_holder(holders, weapon_type)
            && let Some(pkg) = packages.get_or_load(file)
            && let Ok(tagged) = props::read_tagged(&pkg, *export_idx, 4, &typer)
                .or_else(|_| props::read_tagged(&pkg, *export_idx, 4, &fallback_typer))
        {
            for entry in &tagged.entries {
                if entry.name == "GestaltMesh"
                    && let PropValue::Object(r) = entry.value
                    && r != 0
                    && let Ok(path) = pkg.path_of(r)
                    && !path.is_empty()
                {
                    out.gestalt_def_path = Some(path);
                }
            }
        }
    }

    for &(slot, _field_name) in &GESTALT_WALK_SLOTS {
        let Some((_, part_path)) = parts.iter().find(|(s, _)| *s == slot) else {
            continue;
        };
        if part_path.is_empty() || part_is_none_placeholder(part_path) {
            continue;
        }
        let extracted_from_pkg = if let Some((file, export_idx)) = lookup_holder(holders, part_path)
            && let Some(pkg) = packages.get_or_load(file)
        {
            extract_gestalt_from_package_export(&pkg, *export_idx, slot, &typer, &fallback_typer, &mut out)
        } else {
            false
        };
        if !extracted_from_pkg && let Some(d) = data {
            // Fallback to RollData if the part wasn't present in the holder index or its package tags failed to decode.
            let single = extract_gestalt_parts_from_data(d, "", &[(slot, part_path.clone())]);
            for frag in single.gestalt_fragments {
                push_unique_fragment(&mut out.gestalt_fragments, Some(frag));
            }
            for ng in single.nongestalt_meshes {
                if !out.nongestalt_meshes.iter().any(|existing| existing == &ng) {
                    out.nongestalt_meshes.push(ng);
                }
            }
            if slot == WeaponSlot::Material
                && let Some(m) = single.skin_material_path
            {
                out.skin_material_path = Some(m);
            }
        }
    }

    out
}

/// Extracts `GestaltMesh`, fragment names (in `WEAPON_ALL_PARTS` order), and `MaterialPartDefinition` skin material
/// from decoded `RollData` tag streams (`ow_items::merge::RollData`).
///
/// Follows `ow_inventory::gestalt` and `tools/weapon_assembly_oracle.py`:
/// - `WeaponTypeDefinition.GestaltMesh` -> `gestalt_def_path`.
/// - Walks `WeaponSlot::ALL` (`WEAPON_ALL_PARTS[..9]`).
/// - Reads `bIsGestaltMode` (class default `true` when untagged in cooked tag streams; **UNVERIFIED**).
///   - When `true`: reads `GestaltModeSkeletalMeshName`.
///   - When `false`: reads `NongestaltSkeletalMesh` object short name.
/// - When a non-`None` primary fragment was resolved, appends `AdditionalGestaltModeSkeletalMeshNames` (static array
///   elements first, else list items).
/// - On `WeaponSlot::Material` (`MaterialPartDefinition`), reads `GestaltModeMaterial`, falling back to `Material`.
pub fn extract_gestalt_parts_from_data(
    data: &RollData,
    weapon_type: &str,
    parts: &[(WeaponSlot, String)],
) -> GestaltParts {
    let mut out = GestaltParts::default();
    if !weapon_type.is_empty()
        && let Some(wt_props) = data.get(weapon_type)
        && let Some(g) = wt_props.at("GestaltMesh").as_str()
        && !g.is_empty()
    {
        out.gestalt_def_path = Some(g.to_string());
    }

    for &(slot, _field_name) in &GESTALT_WALK_SLOTS {
        let Some((_, part_path)) = parts.iter().find(|(s, _)| *s == slot) else {
            continue;
        };
        if part_path.is_empty() || part_is_none_placeholder(part_path) {
            continue;
        }
        let Some(props) = data.get(part_path) else {
            continue;
        };

        // In cooked BL2 packages, Default__WeaponPartDefinition.bIsGestaltMode is true, so untagged means true
        // (UNVERIFIED in the running game).
        let is_gestalt_mode = match props.at("bIsGestaltMode") {
            Pv::Bool(b) => *b,
            Pv::Int(i) => *i != 0,
            _ => true,
        };

        let primary = if is_gestalt_mode {
            props
                .at("GestaltModeSkeletalMeshName")
                .as_str()
                .and_then(clean_fragment_name)
        } else {
            if let Some(ng_path) = props
                .at("NongestaltSkeletalMesh")
                .as_str()
                .filter(|s| !s.is_empty() && !part_is_none_placeholder(s))
                && !out.nongestalt_meshes.iter().any(|existing| existing == ng_path)
            {
                out.nongestalt_meshes.push(ng_path.to_string());
            }
            props
                .at("NongestaltSkeletalMesh")
                .as_str()
                .map(short_name)
                .and_then(clean_fragment_name)
        };

        if let Some(primary_name) = primary {
            push_unique_fragment(&mut out.gestalt_fragments, Some(primary_name));
            let statics = props.statics("AdditionalGestaltModeSkeletalMeshNames");
            if !statics.is_empty() {
                for entry in statics {
                    push_unique_fragment(
                        &mut out.gestalt_fragments,
                        entry.as_str().and_then(clean_fragment_name),
                    );
                }
            } else {
                for entry in props.at("AdditionalGestaltModeSkeletalMeshNames").items() {
                    push_unique_fragment(
                        &mut out.gestalt_fragments,
                        entry.as_str().and_then(clean_fragment_name),
                    );
                }
            }
        }

        if slot == WeaponSlot::Material {
            let mat = props
                .at("GestaltModeMaterial")
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| props.at("Material").as_str().filter(|s| !s.is_empty()));
            if let Some(m) = mat {
                out.skin_material_path = Some(m.to_string());
            }
        }
    }

    out
}

/// Finds an export by exact path first, then falls back to [`Package::find_export`] (which strips `<pkg.name>.`).
fn find_export_in_package(pkg: &Package, object_path: &str) -> Option<i32> {
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        if let Ok(p) = pkg.path_of(export_i32)
            && p.eq_ignore_ascii_case(object_path)
        {
            return Some(export_i32);
        }
    }
    pkg.find_export(object_path).ok().flatten()
}

/// Extracts [`GestaltParts`] directly from a single decoded [`Package`] (useful for single-package inspection and
/// synthetic `PackageBuilder` tests).
///
/// Reads tagged properties starting at byte offset 4 (standard UE3 `NetIndex` prefix), using a `SchemaTyper` that
/// understands `AdditionalGestaltModeSkeletalMeshNames=NameProperty` and
/// `MaterialVectorParameterValues=StructProperty:VectorParameterValue` in addition to static-array entries.
pub fn extract_gestalt_parts_from_package(
    pkg: &Package,
    weapon_type: &str,
    parts: &[(WeaponSlot, String)],
) -> GestaltParts {
    let typer = gestalt_and_vector_typer();
    let fallback_typer = gestalt_fallback_typer();

    let mut out = GestaltParts::default();
    if !weapon_type.is_empty()
        && let Some(export_idx) = find_export_in_package(pkg, weapon_type)
        && let Ok(tagged) = props::read_tagged(pkg, export_idx, 4, &typer)
            .or_else(|_| props::read_tagged(pkg, export_idx, 4, &fallback_typer))
    {
        for entry in &tagged.entries {
            if entry.name == "GestaltMesh"
                && let PropValue::Object(r) = entry.value
                && r != 0
                && let Ok(path) = pkg.path_of(r)
                && !path.is_empty()
            {
                out.gestalt_def_path = Some(path);
            }
        }
    }

    for &(slot, _field_name) in &GESTALT_WALK_SLOTS {
        let Some((_, part_path)) = parts.iter().find(|(s, _)| *s == slot) else {
            continue;
        };
        if part_path.is_empty() || part_is_none_placeholder(part_path) {
            continue;
        }
        let Some(export_idx) = find_export_in_package(pkg, part_path) else {
            continue;
        };
        extract_gestalt_from_package_export(pkg, export_idx, slot, &typer, &fallback_typer, &mut out);
    }

    out
}

// ---------------------------------------------------------------------------------------------------------------
// LoadoutSlot & PlayLoadout
// ---------------------------------------------------------------------------------------------------------------

/// One weapon slot in Maya's live 4-slot loadout (`ow-host --play`; host stand-in, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LoadoutSlot {
    /// Human-readable display name (prefix + title from `ow_items::names` / `PartName`, or fallback).
    pub display_name: String,
    /// Manufacturer display name (e.g. `"Vladof"`, `"Hyperion"`, `"Maliwan"`).
    pub manufacturer: String,
    /// Weapon archetype family.
    pub weapon_type: WeaponFamily,
    /// Rarity tier name (e.g. `"Common"`, `"Uncommon"`, `"Rare"`, `"Epic"`, `"Legendary"`).
    pub rarity_name: String,
    /// Rarity RGB display colour in `0.0..=1.0` (`UNVERIFIED` host display palette).
    pub rarity_color: [f32; 3],
    /// Weapon level (`1..=80`).
    pub level: u32,
    /// Evaluated gameplay weapon stats (fire rate, burst, spread, pellets, damage, clip size, reload time, range).
    pub stats: WeaponStats,
    /// `WeaponTypeDefinition.GestaltMesh` object path, when resolved.
    pub gestalt_def_path: Option<String>,
    /// Gestalt fragment names walked in `WEAPON_ALL_PARTS` order.
    pub gestalt_fragments: Vec<String>,
    /// Full UE3 object paths of `NongestaltSkeletalMesh` references on parts with `bIsGestaltMode == false`
    /// (walked in `WEAPON_ALL_PARTS` order).
    pub nongestalt_meshes: Vec<String>,
    /// Manufacturer skin material object path from `MaterialPartDefinition` (`GestaltModeMaterial` / `Material`).
    pub skin_material_path: Option<String>,
    /// Linear RGBA vector parameter overrides from each part's `MaterialVectorParameterValues` (walked in
    /// `WEAPON_ALL_PARTS` order, later part wins; e.g. elemental `p_EmissiveColor`; **UNVERIFIED**).
    pub part_vector_overrides: Vec<(String, [f32; 4])>,
    /// Live firing, magazine ammo, burst, and reload state preserved across weapon switches.
    pub gun: Gun,
    /// Optional source `WeaponBalanceDefinition` object path.
    pub balance_path: Option<String>,
    /// Optional source `WeaponTypeDefinition` object path.
    pub weapon_type_path: Option<String>,
    /// BL2 `MonetaryValue` (base sale value in Credits; `ow_items::cards::weapon_card` when rolled, fallback otherwise).
    pub monetary_value: i32,
    /// BL2 Scaleform SWF elemental frame name (`"fire"`, `"shock"`, `"corrosive"`, `"explosive"`, `"slag"`),
    /// retained from `ow_items::cards::weapon_card()` when rolled.
    pub card_element: Option<String>,
    /// BL2 elemental status damage-per-second from `ow_items::cards::weapon_card().status.status_dps`.
    pub card_status_dps: Option<f32>,
    /// BL2 elemental status effect chance (%) from `ow_items::cards::weapon_card().status.status_chance`.
    pub card_status_chance: Option<f32>,
    /// Exact `AttrPresent_WeaponSpread` remapped accuracy from `ow_items::cards::weapon_card().accuracy`.
    pub card_accuracy: Option<f32>,
    /// Card plain text lines (red flavor text, `Nx Weapon Zoom`, `Consumes N ammo per shot.`, custom presentations)
    /// from `ow_items::cards::weapon_card().text_lines`.
    pub card_text_lines: Vec<String>,
    /// Scaleform Flash `<font color>` HTML markup from `ow_items::cards::fun_stats_markup(&card.text_lines)`
    /// (for `ItemCard.SetFunStats`, matching `tools/hud_overlay/item_card.js:218`; never for browser HTML).
    pub card_fun_stats_markup: Option<String>,
    /// True when this weapon comes from a `MissionWeaponBalanceDefinition` (sorted first under `"MISSION WEAPONS"`).
    pub mission_weapon: bool,
    /// Manufacturer grade index (`Rolled::grade`) used by BL2's `BRANDS` sort comparator (`NATIVE_INVENTORY_SORT.md`).
    pub grade_index: i32,
}

/// Returns `true` when `manufacturer` identifies Hyperion (enables reverse recoil / stabilizing accuracy; UNVERIFIED).
pub fn is_hyperion_manufacturer(manufacturer: &str) -> bool {
    manufacturer.trim().to_ascii_lowercase().contains("hyperion")
}

/// Returns `true` when `manufacturer` identifies Tediore (enables reload-throw on mid-mag & empty-mag reload; UNVERIFIED).
pub fn is_tediore_manufacturer(manufacturer: &str) -> bool {
    let lower = manufacturer.trim().to_ascii_lowercase();
    lower.contains("tediore") || lower.contains("tedior")
}

/// Returns `true` when `(manufacturer, family)` uses Vladof's automatic spin-up fire-rate ramp (`0.65x -> 1.15x`
/// over `0.9 s` for Vladof Assault Rifles, Pistols, and Shotguns; UNVERIFIED).
pub fn is_vladof_spin_up_weapon(manufacturer: &str, family: WeaponFamily) -> bool {
    manufacturer.trim().to_ascii_lowercase().contains("vladof")
        && matches!(
            family,
            WeaponFamily::AssaultRifle | WeaponFamily::Pistol | WeaponFamily::Shotgun
        )
}

impl LoadoutSlot {
    /// Builds a [`LoadoutSlot`] from its metadata, evaluated [`WeaponStats`], and extracted [`GestaltParts`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        display_name: impl Into<String>,
        manufacturer: impl Into<String>,
        weapon_type: WeaponFamily,
        rarity_name: impl Into<String>,
        level: u32,
        stats: WeaponStats,
        gestalt: GestaltParts,
    ) -> Self {
        let manufacturer: String = manufacturer.into();
        let rarity_name = rarity_name.into();
        let rarity_color = rarity_color_for_band(&rarity_name);
        let mut gun = Gun::new(Ok(stats.clone()));
        let (impulse_deg, kick_data) = default_kick_profile_for_family(weapon_type);
        gun.set_kick_data(kick_data);
        gun.set_per_shot_accuracy_impulse(impulse_deg);
        gun.set_weapon_family(weapon_type);
        if is_hyperion_manufacturer(&manufacturer) {
            gun.set_hyperion_reverse_recoil(true);
        }
        if is_tediore_manufacturer(&manufacturer) {
            gun.set_tediore_reload_throw_enabled(true);
        }
        if is_vladof_spin_up_weapon(&manufacturer, weapon_type) && stats.automatic_burst_count == 0 {
            gun.set_vladof_spin_up(true);
        }
        let monetary_value = fallback_weapon_monetary_value(level, &rarity_name);
        Self {
            display_name: display_name.into(),
            manufacturer,
            weapon_type,
            rarity_name,
            rarity_color,
            level,
            stats,
            gestalt_def_path: gestalt.gestalt_def_path,
            gestalt_fragments: gestalt.gestalt_fragments,
            nongestalt_meshes: gestalt.nongestalt_meshes,
            skin_material_path: gestalt.skin_material_path,
            part_vector_overrides: gestalt.part_vector_overrides,
            gun,
            balance_path: None,
            weapon_type_path: None,
            monetary_value,
            card_element: None,
            card_status_dps: None,
            card_status_chance: None,
            card_accuracy: None,
            card_text_lines: Vec::new(),
            card_fun_stats_markup: None,
            mission_weapon: false,
            grade_index: 0,
        }
    }

    /// Formats the weapon title (`"<Manufacturer> <DisplayName>"` without repeating a leading manufacturer word).
    pub fn formatted_title(&self) -> String {
        let maker = self.manufacturer.trim();
        let name = self.display_name.trim();
        if maker.is_empty() || maker.eq_ignore_ascii_case("Unknown") {
            if name.is_empty() {
                return self.weapon_type.label().to_string();
            }
            return name.to_string();
        }
        if name.is_empty() {
            return format!("{maker} {}", self.weapon_type.label());
        }
        if name.to_ascii_lowercase().starts_with(&maker.to_ascii_lowercase()) {
            name.to_string()
        } else {
            format!("{maker} {name}")
        }
    }

    /// Compact magazine/reload string for HUD summaries (`"28/32"`, `"12/32 [RELOAD]"`, or `"INF"`).
    pub fn ammo_summary(&self) -> String {
        match self.gun.ammo() {
            Some(ammo) => {
                if self.gun.is_reloading() {
                    format!("{}/{} [RELOAD]", ammo.in_clip, ammo.clip_size)
                } else {
                    format!("{}/{}", ammo.in_clip, ammo.clip_size)
                }
            }
            None => "INF".to_string(),
        }
    }

    /// Normalized reload progress in `0.0..=1.0`, or `None` when not reloading.
    pub fn reload_progress(&self) -> Option<f32> {
        let r = self.gun.reload_state()?;
        if r.duration.is_finite() && r.duration > 0.0 && r.elapsed.is_finite() {
            Some((r.elapsed / r.duration).clamp(0.0, 1.0) as f32)
        } else {
            None
        }
    }

    /// Cooked `ZoomedRecoilAnimScale` for this weapon's manufacturer (`0.9` for Maliwan,
    /// `DEFAULT_ZOOMED_RECOIL_ANIM_SCALE = 0.1` otherwise; `WEAPON_VISUALS.md` section 23).
    pub fn zoomed_recoil_anim_scale(&self) -> f64 {
        zoomed_recoil_anim_scale_for_manufacturer(Some(&self.manufacturer))
    }
}

/// Maya's 4-slot equipped weapon loadout controller (`1`-`4` selection, wrap-around cycling, per-slot magazine
/// retention, and reload abort on switch; host stand-in, **UNVERIFIED** in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlayLoadout {
    pub slots: Vec<LoadoutSlot>,
    pub active: usize,
}

impl Default for PlayLoadout {
    fn default() -> Self {
        Self::empty()
    }
}

impl PlayLoadout {
    /// Creates an empty loadout with no weapons.
    pub fn empty() -> Self {
        Self { slots: Vec::new(), active: 0 }
    }

    /// Creates a loadout from up to `slots` (clamping `active` to `0`).
    pub fn new(slots: Vec<LoadoutSlot>) -> Self {
        Self { slots, active: 0 }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    /// Returns the currently equipped weapon slot, if any.
    pub fn active_slot(&self) -> Option<&LoadoutSlot> {
        self.slots.get(self.active)
    }

    /// Returns a mutable reference to the currently equipped weapon slot, if any.
    pub fn active_slot_mut(&mut self) -> Option<&mut LoadoutSlot> {
        self.slots.get_mut(self.active)
    }

    /// Selects a 0-based weapon slot index (`0..slots.len()`), clamping out-of-range indices to the last valid slot.
    ///
    /// Returns `true` if the active slot changed. Switching away from an active weapon cleanly aborts any in-progress
    /// reload via [`Gun::abort_reload`] while preserving each slot's magazine ammo count.
    pub fn select_slot(&mut self, index: usize) -> bool {
        if self.slots.is_empty() {
            self.active = 0;
            return false;
        }
        let target = index.min(self.slots.len() - 1);
        if target == self.active {
            return false;
        }
        if let Some(current) = self.slots.get_mut(self.active) {
            current.gun.abort_reload();
        }
        self.active = target;
        true
    }

    /// Convenience helper for `1`-`4` number keys (1-based; `0` is ignored).
    pub fn select_key(&mut self, key_1_based: u8) -> bool {
        if key_1_based == 0 {
            return false;
        }
        self.select_slot(usize::from(key_1_based - 1))
    }

    /// Cycles the active weapon slot by `delta` (e.g. `+1` / `-1` for mouse wheel or `Q`) with wrap-around.
    ///
    /// Returns `true` if the active slot changed, aborting any in-progress reload on the outgoing weapon.
    pub fn cycle(&mut self, delta: i32) -> bool {
        if self.slots.len() <= 1 || delta == 0 {
            return false;
        }
        let n = self.slots.len() as i64;
        let next = (self.active as i64 + i64::from(delta)).rem_euclid(n) as usize;
        self.select_slot(next)
    }

    /// Compact single-line HUD summary for the active weapon, e.g. `"[1] Vladof Anarchist (Rare) | 28/32"`.
    pub fn hud_summary(&self) -> String {
        let Some(slot) = self.active_slot() else {
            return "[--] Unarmed".to_string();
        };
        format!(
            "[{}] {} ({}) | {}",
            self.active + 1,
            slot.formatted_title(),
            slot.rarity_name,
            slot.ammo_summary()
        )
    }

    /// Compact single-line HUD summary including Phaselock state, e.g.
    /// `"[1] Vladof Anarchist (Rare) | 28/32 | Phaselock READY"`.
    pub fn hud_summary_with_phaselock(&self, phaselock: &PhaselockPlayState) -> String {
        format!("{} | {}", self.hud_summary(), phaselock.hud_label())
    }

    /// Returns the SDU-modified maximum reserve ammo cap for each equipped weapon slot in order
    /// (**UNVERIFIED** host stand-in).
    pub fn slot_ammo_caps_with_sdu(&self, sdu: &EridiumSduState) -> Vec<i32> {
        self.slots
            .iter()
            .map(|slot| sdu.max_ammo_reserve(slot.weapon_type))
            .collect()
    }

    /// Clamps `active` strictly within `0..slots.len()` (or `0` when empty) and returns the
    /// normalized active index (`UNVERIFIED` invariant guard).
    pub fn validate_active(&mut self) -> usize {
        if self.slots.is_empty() {
            self.active = 0;
        } else if self.active >= self.slots.len() {
            self.active = self.slots.len() - 1;
        }
        self.active
    }

    /// Swaps two weapon slots `a` and `b` in bounds, keeping `active` pointing at the same
    /// equipped weapon and returning `true` when the two distinct slots were swapped
    /// (`UNVERIFIED` host helper).
    pub fn swap_slots(&mut self, a: usize, b: usize) -> bool {
        if a >= self.slots.len() || b >= self.slots.len() || a == b {
            return false;
        }
        self.validate_active();
        if let Some(current) = self.slots.get_mut(self.active) {
            current.gun.abort_reload();
        }
        self.slots.swap(a, b);
        if self.active == a {
            self.active = b;
        } else if self.active == b {
            self.active = a;
        }
        true
    }

    /// Atomically replaces the weapon at `index`, aborting any active reload on that outgoing
    /// weapon and returning it on success. Returns `Err(incoming)` untouched if `index` is out
    /// of bounds (`UNVERIFIED` host helper).
    pub fn replace_slot(&mut self, index: usize, incoming: LoadoutSlot) -> Result<LoadoutSlot, LoadoutSlot> {
        let Some(slot) = self.slots.get_mut(index) else {
            return Err(incoming);
        };
        slot.gun.abort_reload();
        Ok(std::mem::replace(slot, incoming))
    }

    /// Removes and returns the weapon at `index` (if in bounds), aborting its reload and keeping
    /// `active` strictly within `0..slots.len()` (or `0` when empty; `UNVERIFIED` host helper).
    pub fn remove_slot(&mut self, index: usize) -> Option<LoadoutSlot> {
        if index >= self.slots.len() {
            return None;
        }
        let mut removed = self.slots.remove(index);
        removed.gun.abort_reload();
        if self.slots.is_empty() {
            self.active = 0;
        } else if index < self.active {
            self.active -= 1;
        } else if self.active >= self.slots.len() {
            self.active = self.slots.len() - 1;
        }
        Some(removed)
    }
}

/// Failure reasons returned by atomic weapon/gear swap and unequip transactions (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadoutSwapError {
    SlotOutOfBounds { index: usize, limit: usize },
    SlotLocked { index: usize, unlocked: usize },
    BackpackFull { capacity: usize, occupied: usize },
    BackpackIndexOutOfBounds { index: usize, len: usize },
    WrongGearSlotKind { expected: GearSlotKind, actual: GearSlotKind },
    EmptyEquippedSlot { slot: GearSlotKind },
}

/// Atomically swaps or equips a backpack weapon into `loadout` slot `weapon_slot` (`UNVERIFIED`).
///
/// Enforces:
/// - `weapon_slot < MAX_LOADOUT_SLOTS` and `weapon_slot < unlocked_slots.clamp(2, MAX_LOADOUT_SLOTS)`.
/// - Swapping into an occupied slot succeeds even when `backpack.len() == backpack_capacity`.
/// - On any error, both `loadout` and `backpack` remain completely untouched.
pub fn try_swap_weapon_with_backpack(
    loadout: &mut PlayLoadout,
    unlocked_slots: usize,
    weapon_slot: usize,
    backpack: &mut Vec<LoadoutSlot>,
    backpack_index: usize,
    _backpack_capacity: usize,
) -> Result<(), LoadoutSwapError> {
    let unlocked = unlocked_slots.clamp(2, MAX_LOADOUT_SLOTS);
    if weapon_slot >= MAX_LOADOUT_SLOTS {
        return Err(LoadoutSwapError::SlotOutOfBounds {
            index: weapon_slot,
            limit: MAX_LOADOUT_SLOTS,
        });
    }
    if weapon_slot >= unlocked {
        return Err(LoadoutSwapError::SlotLocked {
            index: weapon_slot,
            unlocked,
        });
    }
    if backpack_index >= backpack.len() {
        return Err(LoadoutSwapError::BackpackIndexOutOfBounds {
            index: backpack_index,
            len: backpack.len(),
        });
    }
    if weapon_slot < loadout.slots.len() {
        loadout.slots[weapon_slot].gun.abort_reload();
        std::mem::swap(&mut loadout.slots[weapon_slot], &mut backpack[backpack_index]);
        loadout.validate_active();
        Ok(())
    } else if weapon_slot == loadout.slots.len() {
        let mut incoming = backpack.remove(backpack_index);
        incoming.gun.abort_reload();
        loadout.slots.push(incoming);
        loadout.validate_active();
        Ok(())
    } else {
        Err(LoadoutSwapError::SlotOutOfBounds {
            index: weapon_slot,
            limit: loadout.slots.len().saturating_add(1),
        })
    }
}

/// Atomically unequips `loadout` slot `weapon_slot` into `backpack`, rejecting without mutation
/// whenever `backpack.len() >= backpack_capacity` (`UNVERIFIED`).
pub fn try_unequip_weapon_to_backpack(
    loadout: &mut PlayLoadout,
    weapon_slot: usize,
    backpack: &mut Vec<LoadoutSlot>,
    backpack_capacity: usize,
) -> Result<(), LoadoutSwapError> {
    if weapon_slot >= loadout.slots.len() {
        return Err(LoadoutSwapError::SlotOutOfBounds {
            index: weapon_slot,
            limit: loadout.slots.len(),
        });
    }
    if backpack.len() >= backpack_capacity {
        return Err(LoadoutSwapError::BackpackFull {
            capacity: backpack_capacity,
            occupied: backpack.len(),
        });
    }
    let Some(removed) = loadout.remove_slot(weapon_slot) else {
        return Err(LoadoutSwapError::SlotOutOfBounds {
            index: weapon_slot,
            limit: loadout.slots.len(),
        });
    };
    backpack.push(removed);
    Ok(())
}

/// Atomically swaps or equips a backpack gear item (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`)
/// into `equipped_gear[slot.index()]` and returns sanitized aggregated combat stats (`UNVERIFIED`).
///
/// Swapping into an occupied slot succeeds even when the backpack is full; kind mismatches or
/// out-of-bounds indices leave both `equipped_gear` and `backpack` untouched.
pub fn try_swap_gear_with_backpack(
    equipped_gear: &mut [Option<GearItem>; 4],
    slot: GearSlotKind,
    backpack: &mut Vec<GearItem>,
    backpack_index: usize,
    _backpack_capacity: usize,
) -> Result<EquippedGearCombatStats, LoadoutSwapError> {
    let Some(candidate) = backpack.get(backpack_index) else {
        return Err(LoadoutSwapError::BackpackIndexOutOfBounds {
            index: backpack_index,
            len: backpack.len(),
        });
    };
    if candidate.slot != slot {
        return Err(LoadoutSwapError::WrongGearSlotKind {
            expected: slot,
            actual: candidate.slot,
        });
    }
    let slot_idx = slot.index();
    if let (Some(eq), Some(bp)) = (
        equipped_gear.get_mut(slot_idx).and_then(Option::as_mut),
        backpack.get_mut(backpack_index),
    ) {
        std::mem::swap(eq, bp);
    } else {
        let incoming = backpack.remove(backpack_index);
        if let Some(eq_slot) = equipped_gear.get_mut(slot_idx) {
            *eq_slot = Some(incoming);
        }
    }
    Ok(EquippedGearCombatStats::from_equipped_cards(equipped_gear))
}

/// Atomically unequips `equipped_gear[slot.index()]` into `backpack`, rejecting without mutation
/// when the slot is empty or `backpack.len() >= backpack_capacity` (`UNVERIFIED`).
pub fn try_unequip_gear_to_backpack(
    equipped_gear: &mut [Option<GearItem>; 4],
    slot: GearSlotKind,
    backpack: &mut Vec<GearItem>,
    backpack_capacity: usize,
) -> Result<EquippedGearCombatStats, LoadoutSwapError> {
    let slot_idx = slot.index();
    if equipped_gear[slot_idx].is_none() {
        return Err(LoadoutSwapError::EmptyEquippedSlot { slot });
    }
    if backpack.len() >= backpack_capacity {
        return Err(LoadoutSwapError::BackpackFull {
            capacity: backpack_capacity,
            occupied: backpack.len(),
        });
    }
    if let Some(removed) = equipped_gear[slot_idx].take() {
        backpack.push(removed);
    }
    Ok(EquippedGearCombatStats::from_equipped_cards(equipped_gear))
}

// ---------------------------------------------------------------------------------------------------------------
// Starter 4-slot rolled weapon loadout builder (from installed .upk packages)
// ---------------------------------------------------------------------------------------------------------------

/// Configuration for [`roll_starter_loadout_with_config`] (host stand-in, **UNVERIFIED** in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadoutConfig {
    /// Deterministic seed controlling balance selection and `CrtRand` part draws.
    pub seed: u64,
    /// Target item level / game stage (`1..=80`, clamped).
    pub level: u32,
    /// Maximum number of slots to populate (default `4`).
    pub max_slots: usize,
    /// Preferred weapon families in slot order.
    pub families: Vec<WeaponFamily>,
}

impl Default for LoadoutConfig {
    fn default() -> Self {
        Self {
            seed: DEFAULT_LOADOUT_SEED,
            level: DEFAULT_LOADOUT_LEVEL,
            max_slots: MAX_LOADOUT_SLOTS,
            families: STARTER_FAMILIES.to_vec(),
        }
    }
}

/// Deterministic splitmix64 mixer used to derive independent `u32` roll seeds per slot from a `u64` loadout seed
/// (host choice, UNVERIFIED).
fn mix_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn slot_seed(base_seed: u64, slot_index: usize, attempt: usize) -> u32 {
    let mixed = mix_u64(
        base_seed
            ^ ((slot_index as u64).wrapping_mul(0x517C_C1B7_2722_0A95))
            ^ ((attempt as u64).wrapping_mul(0x2545_F491_4F6C_DD1D)),
    );
    (mixed as u32) | 1
}

/// Minimal `AttrWorld` implementation backed by an empty `ObjectSpace`, used when rolling weapons in
/// `ParityMode::Reference` (mirrors `ow-cli`'s `BareWorld`; Reference rolls read tag streams from `RollData`).
struct RollAttrWorld {
    space: ObjectSpace,
    slots: GlobalSlots,
}

impl RollAttrWorld {
    fn new() -> Self {
        Self { space: ObjectSpace::new(), slots: GlobalSlots::default() }
    }
}

impl AttrWorld for RollAttrWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, None)
    }

    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        Err(NotYet::layer_absent("engine globals during offline loadout roll", "ow-world", RECORD).into())
    }

    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }

    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }

    fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
        Err(NotYet::layer_absent("attribute change notification during offline loadout roll", "ow-world", RECORD).into())
    }

    fn rng(&mut self, s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Err(NotYet::layer_absent(format!("random source for {s:?}"), "ow-world", RECORD).into())
    }
}

/// UE3 cooked package magic tag (`0x9E2A83C1`, little-endian `[0xC1, 0x83, 0x2A, 0x9E]`; matches
/// `ow_container::chunks::PACKAGE_TAG`).
const UE3_PACKAGE_MAGIC_LE: [u8; 4] = [0xC1, 0x83, 0x2A, 0x9E];

/// Maximum number of per-balance failure summaries retained in [`WeaponCensusReport::failures`].
pub const MAX_CENSUS_FAILURE_SUMMARIES: usize = 64;

/// Scope of installed `.upk` packages scanned by weapon-registry discovery (host scope selector, **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum WeaponRegistryScope {
    /// Fast path: `Startup.upk` only (or `.upk` files directly inside a synthetic test folder), keeping Sanctuary
    /// startup time unchanged.
    #[default]
    BaseStartupOnly,
    /// Full Base + DLC scan: `Startup.upk` plus installed `DLC/*/{Compat,Lic}/Content/**/*.upk` packages with valid
    /// UE3 package magic (skipping non-UPK / invalid-magic files such as `Mancana_Textures_Meta.upk`).
    /// Package census reference: `docs/verification/WEAPON_PARTS_CATALOG.md` (369 balances / 908 parts across base +
    /// Anemone, Aster, Orchid, Sage, Iris, Gladiolus, Lobelia, Lilac, Allium).
    BaseAndDlc,
}

/// One discovered weapon balance entry returned by [`list_weapon_balances`] (host catalog entry, **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponCatalogEntry {
    pub balance_path: String,
    pub family: WeaponFamily,
    pub source_package: PathBuf,
}

/// One bounded failure summary recorded by [`roll_all_weapon_balances_census`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponCensusFailure {
    pub balance_path: String,
    pub family: WeaponFamily,
    pub reason: String,
}

/// Aggregate roll and visual-extraction coverage summary returned by [`roll_all_weapon_balances_census`]
/// (host diagnostic census, **UNVERIFIED**; package census reference: `docs/verification/WEAPON_PARTS_CATALOG.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponCensusReport {
    pub scope: WeaponRegistryScope,
    pub packages_scanned: usize,
    pub total_balances: usize,
    pub rolled_ok: usize,
    pub with_gestalt_or_mesh: usize,
    pub with_material: usize,
    pub per_family_counts: DetMap<WeaponFamily, usize>,
    pub per_family_rolled_ok: DetMap<WeaponFamily, usize>,
    pub failures: Vec<WeaponCensusFailure>,
    pub total_failures: usize,
}

fn resolve_cooked_and_content_root(path: &Path) -> (PathBuf, PathBuf) {
    if let Ok(Some(cooked)) = ow_core::install::cooked_folder(path) {
        let content = ow_core::install::content_root(path)
            .unwrap_or_else(|_| path.to_path_buf());
        return (cooked, content);
    }
    if ow_core::install::ends_with(path, "WillowGame/CookedPCConsole")
        && let Some(content) = path.parent().and_then(Path::parent)
    {
        return (path.to_path_buf(), content.to_path_buf());
    }
    let content = ow_core::install::content_root(path)
        .unwrap_or_else(|_| path.to_path_buf());
    (path.to_path_buf(), content)
}

fn is_upk_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("upk"))
}

/// Checks whether `path` begins with the 4-byte UE3 package tag (`0x9E2A83C1`), cleanly rejecting non-UPK / bad-magic
/// files (e.g. `Mancana_Textures_Meta.upk` and `Mancana_Textures_Data.upk`) without reading or decompressing them.
fn has_valid_upk_magic(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && magic == UE3_PACKAGE_MAGIC_LE
}

fn is_non_weapon_dlc_package_name(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return true;
    };
    let lower = stem.to_ascii_lowercase();
    lower.starts_with("guidcache") || lower.starts_with("cd_")
}

fn collect_valid_upks_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<(String, PathBuf, bool)> = entries
        .flatten()
        .map(|e| {
            let p = e.path();
            let key = e.file_name().to_string_lossy().to_ascii_lowercase();
            // Use DirEntry::file_type (lstat) so symlinked directories are not followed recursively.
            let is_real_dir = e.file_type().is_ok_and(|t| t.is_dir());
            (key, p, is_real_dir)
        })
        .collect();
    children.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    for (_, p, is_real_dir) in children {
        if is_real_dir {
            collect_valid_upks_recursive(&p, out);
        } else if is_upk_file(&p) && !is_non_weapon_dlc_package_name(&p) && has_valid_upk_magic(&p) {
            out.push(p);
        }
    }
}

/// Discovers installed weapon-data `.upk` packages under `cooked_or_install` for `scope`, skipping non-UPK and
/// invalid-magic files cleanly (host discovery helper, **UNVERIFIED**).
///
/// Supports both Windows mixed-case (`WillowGame/CookedPCConsole` + `DLC/`) and Linux lowercase
/// (`steamassets/willowgame/cookedpcconsole` + `steamassets/dlc/`) install layouts via `ow_core::install`, accepts
/// either the install root or the cooked folder directly, and gracefully tolerates installs with no `DLC/` directory.
pub fn discover_weapon_packages(cooked_or_install: &Path, scope: WeaponRegistryScope) -> Vec<PathBuf> {
    let (cooked, content_root) = resolve_cooked_and_content_root(cooked_or_install);
    let mut files: Vec<PathBuf> = Vec::new();

    if let Ok(Some(startup)) = ow_core::install::resolve_child(&cooked, "Startup.upk")
        && is_upk_file(&startup)
        && has_valid_upk_magic(&startup)
    {
        files.push(startup);
    } else if let Ok(entries) = std::fs::read_dir(&cooked) {
        let mut base_upks: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let p = entry.path();
                if is_upk_file(&p) && has_valid_upk_magic(&p) {
                    let key = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    Some((key, p))
                } else {
                    None
                }
            })
            .collect();
        base_upks.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        files.extend(base_upks.into_iter().map(|(_, p)| p));
    }

    if scope == WeaponRegistryScope::BaseAndDlc
        && let Ok(Some(dlc_root)) = ow_core::install::resolve_child(&content_root, "DLC")
        && dlc_root.is_dir()
        && let Ok(dlc_entries) = std::fs::read_dir(&dlc_root)
    {
        let mut dlc_dirs: Vec<(String, PathBuf)> = dlc_entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_dir() {
                    let key = e.file_name().to_string_lossy().to_ascii_lowercase();
                    Some((key, p))
                } else {
                    None
                }
            })
            .collect();
        dlc_dirs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        for (_, dlc_dir) in dlc_dirs {
            for branch in ["Compat", "Lic"] {
                if let Ok(Some(branch_dir)) = ow_core::install::resolve_child(&dlc_dir, branch)
                    && branch_dir.is_dir()
                    && let Ok(Some(content_dir)) = ow_core::install::resolve_child(&branch_dir, "Content")
                    && content_dir.is_dir()
                {
                    collect_valid_upks_recursive(&content_dir, &mut files);
                }
            }
        }
    }

    files
}

fn is_weapon_registry_class(class: &str) -> bool {
    let short = class.rsplit('.').next().unwrap_or(class);
    short.ends_with("WeaponBalanceDefinition")
        || short.ends_with("WeaponTypeDefinition")
        || matches!(
            short,
            "WeaponPartDefinition"
                | "WeaponPartListCollectionDefinition"
                | "WeaponPartListDefinition"
                | "WeaponNamePartDefinition"
                | "ManufacturerDefinition"
                | "GestaltSkeletalMeshDefinition"
        )
}

struct ScannedPackageExports {
    file: PathBuf,
    pkg: Option<Arc<Package>>,
    defaults: Vec<(String, String)>,
    exports: Vec<(String, String, i32)>,
    load_error: Option<String>,
}

fn scan_one_package_exports(file: &Path, retain_if_weapon: bool) -> ScannedPackageExports {
    let pkg = match Package::load(file) {
        Ok(p) => p,
        Err(e) => {
            return ScannedPackageExports {
                file: file.to_path_buf(),
                pkg: None,
                defaults: Vec::new(),
                exports: Vec::new(),
                load_error: Some(format!("ow-package: {e}")),
            };
        }
    };
    let mut defaults = Vec::new();
    let mut exports = Vec::new();
    let mut has_weapon_exports = false;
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
        if path.split('.').any(|seg| seg.starts_with("Default__")) {
            defaults.push((path, class));
            continue;
        }
        if !has_weapon_exports && is_weapon_registry_class(&class) {
            has_weapon_exports = true;
        }
        exports.push((path, class, export_i32));
    }
    ScannedPackageExports {
        file: file.to_path_buf(),
        pkg: if retain_if_weapon && has_weapon_exports { Some(pkg) } else { None },
        defaults,
        exports,
        load_error: None,
    }
}

/// Scans discovered weapon `.upk` packages for `scope` into a deterministic [`CensusInput`] and bounded
/// [`PackageCache`] (preserving the fast single-file `Startup.upk` path for `BaseStartupOnly` and scanning DLC
/// packages in parallel with deterministic merge order for `BaseAndDlc`).
fn build_weapon_census_with_packages(
    cooked_or_install: &Path,
    scope: WeaponRegistryScope,
) -> (CensusInput, PackageCache, Vec<String>) {
    let (cooked, content_root) = resolve_cooked_and_content_root(cooked_or_install);
    let files = discover_weapon_packages(cooked_or_install, scope);
    let mut diagnostics = Vec::new();

    let census_root = match scope {
        WeaponRegistryScope::BaseStartupOnly => cooked,
        WeaponRegistryScope::BaseAndDlc => content_root,
    };
    let mut input = CensusInput::new(census_root);
    input.files = files.clone();

    let scanned: Vec<ScannedPackageExports> = if files.len() <= 2 {
        files.iter().map(|f| scan_one_package_exports(f, true)).collect()
    } else {
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8)
            .min(files.len());
        let chunk_size = files.len().div_ceil(worker_count);
        let mut per_chunk: Vec<Vec<ScannedPackageExports>> = std::thread::scope(|s| {
            let handles: Vec<_> = files
                .chunks(chunk_size)
                .map(|chunk| {
                    s.spawn(move || {
                        chunk
                            .iter()
                            .map(|f| scan_one_package_exports(f, false))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        let mut flat = Vec::with_capacity(files.len());
        for chunk in per_chunk.drain(..) {
            flat.extend(chunk);
        }
        flat
    };

    let mut holders_by_path: DetMap<String, Vec<Holder>> = DetMap::new();
    let mut path_order: Vec<String> = Vec::new();
    let mut seen_paths: DetSet<String> = DetSet::new();
    let mut pkg_cache = PackageCache::new(24);

    for item in scanned {
        if let Some(msg) = item.load_error {
            diagnostics.push(format!("skipping {}: {msg}", item.file.display()));
            input.load_failures.push((item.file, msg));
            continue;
        }
        input.defaults.extend(item.defaults);
        for (path, class, export_i32) in item.exports {
            if seen_paths.insert(path.clone()) {
                path_order.push(path.clone());
            }
            holders_by_path
                .entry(path)
                .or_default()
                .push(Holder::new(item.file.clone(), class, export_i32));
        }
        if let Some(pkg) = item.pkg {
            pkg_cache.insert(item.file, pkg);
        }
    }

    input.paths = path_order
        .into_iter()
        .filter_map(|p| holders_by_path.remove(&p).map(|h| PathHolders::new(p, h)))
        .collect();

    (input, pkg_cache, diagnostics)
}

#[cfg(test)]
fn build_fast_weapon_census(cooked: &Path) -> (CensusInput, Vec<String>) {
    let (input, _packages, diagnostics) =
        build_weapon_census_with_packages(cooked, WeaponRegistryScope::BaseStartupOnly);
    (input, diagnostics)
}

fn balance_snapshot(level: i32) -> Result<BalanceSnapshot, ow_items::ItemError> {
    Ok(BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0)?,
        PlayerCount::SINGLE,
        ExpLevel::new(level.clamp(1, 80)),
        GameStage(level.clamp(1, 80)),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )?)
}

fn clean_manufacturer_name(data: &RollData, path: Option<&str>) -> String {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return "Unknown".to_string();
    };
    if let Some(props) = data.get(path)
        && let Some(name) = props.at("ManufacturerName").as_str()
        && !name.trim().is_empty()
    {
        return name.trim().to_string();
    }
    let tail = short_name(path);
    for prefix in ["Manufacturer_", "Mfg_", "MFG_"] {
        if let Some(rest) = tail.strip_prefix(prefix)
            && !rest.is_empty()
        {
            return rest.to_string();
        }
    }
    tail.to_string()
}

fn build_display_name(
    data: &RollData,
    prefix: Option<&str>,
    title: Option<&str>,
    definition: &str,
    balance: Option<&str>,
    family: WeaponFamily,
) -> String {
    let part_text = |p: Option<&str>| -> Option<String> {
        let p = p.filter(|s| !s.is_empty())?;
        data.get(p)
            .and_then(|d| d.at("PartName").as_str().map(str::trim).map(str::to_string))
            .filter(|s| !s.is_empty())
    };
    let pieces: Vec<String> = [part_text(prefix), part_text(title)]
        .into_iter()
        .flatten()
        .collect();
    if !pieces.is_empty() {
        return pieces.join(" ");
    }
    if let Some(bal) = balance.filter(|b| !b.is_empty()) {
        return short_name(bal).replace('_', " ");
    }
    if !definition.is_empty() {
        return short_name(definition).replace('_', " ");
    }
    family.label().to_string()
}

fn weapon_spec_from_rolled(rolled: &Rolled) -> WeaponSpec {
    let mut spec = WeaponSpec::default();
    spec.definition = rolled.definition.clone();
    spec.balance = Some(rolled.balance.clone());
    spec.manufacturer = rolled.manufacturer.clone();
    spec.parts = rolled
        .slots
        .iter()
        .map(|s| (s.slot.clone(), s.part.clone()))
        .collect();
    spec.prefix = rolled.prefix.clone();
    spec.title = rolled.title.clone();
    spec.level = i32::try_from(rolled.level).unwrap_or(1).clamp(1, 80);
    spec
}

fn typed_parts_from_pairs(pairs: &[(String, String)]) -> Vec<(WeaponSlot, String)> {
    let mut out = Vec::new();
    for (slot_name, path) in pairs {
        if let Some(idx) = WEAPON_SLOTS.iter().position(|s| *s == slot_name.as_str())
            && let Some(slot) = WeaponSlot::from_index(idx)
        {
            out.push((slot, path.clone()));
        }
    }
    out
}

/// Converts `ow_items::stats::weapon_attributes` into host [`WeaponStats`] when `crate::weapon::evaluate` cannot run
/// (e.g. a partial or synthetic package set lacking `WillowGame.upk` class reflection).
fn stats_from_attributes(data: &RollData, recipe: &WeaponRecipe, level: i64) -> Option<WeaponStats> {
    let stats_data = StatsData::new(data);
    let mut values = Values::new(&stats_data, recipe.maker(), level);
    let attrs = weapon_attributes(&mut values, recipe).ok()?;
    let damage = attrs.stat("WeaponDamage").filter(|v| v.is_finite() && *v >= 0.0)?;
    let fire_interval = attrs
        .stat("WeaponFireInterval")
        .filter(|v| v.is_finite() && *v > 0.0)?;
    let projectiles = attrs.stat("WeaponProjectilesPerShot").filter(|v| v.is_finite() && *v > 0.0);
    let spread_degrees = attrs
        .stat("WeaponSpread")
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    let clip_size = attrs
        .stat("WeaponClipSize")
        .filter(|v| v.is_finite() && *v >= 1.0)
        .map(trunc_i32_f64)
        .filter(|c| *c > 0);
    let reload_time = attrs.stat("WeaponReloadSpeed").filter(|v| v.is_finite() && *v > 0.0);
    let shot_cost = attrs
        .stat("WeaponShotCost")
        .filter(|v| v.is_finite())
        .map(trunc_i32_f64)
        .unwrap_or(1);
    let automatic_burst_count = attrs
        .stat("WeaponAutomaticBurstCount")
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(trunc_i32_f64)
        .unwrap_or(0);
    let burst_interval = attrs
        .stat("WeaponBurstInterval")
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0);
    let wtd = data.get(&recipe.weapon_type);
    let range = wtd
        .as_ref()
        .and_then(|p| p.at("WeaponRange").number().or_else(|| p.at("Range").number()))
        .filter(|r| r.is_finite() && *r > 0.0);
    let reload_complete_percent = wtd
        .as_ref()
        .and_then(|p| p.at("ReloadCompletePercent").number())
        .filter(|pct| pct.is_finite() && *pct > 0.0 && *pct <= 1.0)
        .unwrap_or(DEFAULT_RELOAD_COMPLETE_PERCENT);

    let mut ws = WeaponStats::new(damage, fire_interval, projectiles, range);
    ws.automatic_burst_count = automatic_burst_count;
    ws.burst_interval = burst_interval;
    ws.spread_degrees = spread_degrees;
    ws.clip_size = clip_size;
    ws.shot_cost = shot_cost;
    ws.reload_time = reload_time;
    ws.reload_complete_percent = reload_complete_percent;
    ws.initial_clip = clip_size;
    ws.initial_total_ammo = None;
    Some(ws)
}

/// Evaluates `spec` via the shared [`WeaponEvaluator`] first, falling back to [`stats_from_attributes`] when full VM
/// class reflection is unavailable (e.g. minimal/synthetic package sets).
fn evaluate_with_fallback(
    evaluator: &mut Option<WeaponEvaluator>,
    spec: &WeaponSpec,
    data: Option<&RollData>,
    recipe: Option<&WeaponRecipe>,
) -> Option<WeaponStats> {
    if let Some(eval) = evaluator.as_mut()
        && let Ok(mut ws) = eval.evaluate(spec)
    {
        // Fill any missing magazine/reload/range metadata from the cooked WeaponTypeDefinition when available.
        if let (Some(d), Some(r)) = (data, recipe) {
            if let Some(wtd) = d.get(&r.weapon_type) {
                if ws.range.is_none() {
                    ws.range = wtd
                        .at("WeaponRange")
                        .number()
                        .or_else(|| wtd.at("Range").number())
                        .filter(|v| v.is_finite() && *v > 0.0);
                }
                if let Some(pct) = wtd
                    .at("ReloadCompletePercent")
                    .number()
                    .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1.0)
                {
                    ws.reload_complete_percent = pct;
                }
            }
            if (ws.clip_size.is_none() || ws.reload_time.is_none())
                && let Some(fallback) = stats_from_attributes(d, r, i64::from(spec.level))
            {
                if ws.clip_size.is_none() {
                    ws.clip_size = fallback.clip_size;
                    ws.initial_clip = fallback.clip_size;
                }
                if ws.reload_time.is_none() {
                    ws.reload_time = fallback.reload_time;
                }
            }
        }
        return Some(ws);
    }
    if let (Some(d), Some(r)) = (data, recipe) {
        return stats_from_attributes(d, r, i64::from(spec.level));
    }
    None
}

fn is_preferred_starter_balance(path: &str, record: &Pv) -> bool {
    let cls = record.at("class").as_str().unwrap_or("");
    if cls != WEAPON_BALANCE_CLASSES[0] {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("mission")
        || lower.contains("enemy")
        || lower.contains("turret")
        || lower.contains("vehicle")
        || lower.contains("test")
        || lower.contains("debug")
    {
        return false;
    }
    true
}

fn is_high_rarity_balance_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        "_3_rare",
        "_4_veryrare",
        "_5_alien",
        "_6_legendary",
        "_legendary",
        "weapons_legendary",
        "weapons_unique",
        "_unique",
        "_veryrare",
        "_epic",
        "_etech",
        "_e_tech",
        "_seraph",
        "_pearlescent",
        "_rare",
    ]
    .iter()
    .any(|tok| lower.contains(tok))
}

fn is_uncommon_balance_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("_2_uncommon") || lower.contains("_uncommon")
}

fn is_explicit_common_balance_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("_1_common") || lower.contains("_common")
}

/// Filters a weapon family's candidate balance paths for early-campaign `prefer_common_rarity` rolling, rejecting
/// high-rarity tiers (`_3_Rare`, `_4_VeryRare`, `_5_Alien`, `_6_Legendary`, `_Legendary`, `_Unique`, `_ETech`, etc.).
///
/// - When `allow_uncommon` is `false` (Levels 1–4, e.g. `Glacial_P` / `SouthernShelf_P`), prefers explicit `_1_Common`
///   balances first, falling back to untagged base balances, then `_2_Uncommon`, and finally the unfiltered list only
///   if no lower-tier balance exists.
/// - When `allow_uncommon` is `true` (Level 5+, e.g. `Ice_P`), combines explicit `_1_Common` and `_2_Uncommon`
///   balances first, falling back to untagged base balances and finally the unfiltered list.
///
/// Host heuristic (**UNVERIFIED** in the running game).
pub fn filter_early_campaign_balances(candidates: &[String], allow_uncommon: bool) -> Vec<String> {
    let mut explicit_common: Vec<String> = Vec::new();
    let mut untagged_base: Vec<String> = Vec::new();
    let mut uncommon: Vec<String> = Vec::new();

    for path in candidates {
        if is_high_rarity_balance_path(path) {
            continue;
        }
        if is_explicit_common_balance_path(path) {
            explicit_common.push(path.clone());
        } else if is_uncommon_balance_path(path) {
            uncommon.push(path.clone());
        } else {
            untagged_base.push(path.clone());
        }
    }

    if allow_uncommon {
        let mut combined = explicit_common;
        combined.extend(uncommon);
        combined.sort();
        if !combined.is_empty() {
            return combined;
        }
        if !untagged_base.is_empty() {
            return untagged_base;
        }
    } else {
        if !explicit_common.is_empty() {
            return explicit_common;
        }
        if !untagged_base.is_empty() {
            return untagged_base;
        }
        if !uncommon.is_empty() {
            return uncommon;
        }
    }

    candidates.to_vec()
}

fn is_early_campaign_acceptable_rarity(rarity_name: &str, allow_uncommon: bool) -> bool {
    match rarity_name.trim().to_ascii_lowercase().as_str() {
        "common" | "white" => true,
        "uncommon" | "green" => allow_uncommon,
        _ => false,
    }
}

/// Groups rollable weapon balance paths from `reg` by [`WeaponFamily`], placing preferred regular player weapon
/// balances ahead of fallback weapon balances in deterministic sorted order.
fn weapon_balances_by_family(reg: &Registry, data: Option<&RollData>) -> DetMap<WeaponFamily, Vec<String>> {
    let mut preferred: DetMap<WeaponFamily, Vec<String>> = DetMap::new();
    let mut fallback: DetMap<WeaponFamily, Vec<String>> = DetMap::new();
    if let Pv::Map(balances) = reg.tree().at("balances") {
        for (path, record) in balances {
            if record.at("kind").as_str() != Some("weapon") {
                continue;
            }
            let def_path = record
                .at("inventory_definition")
                .as_str()
                .or_else(|| record.at("definitions").items().first().and_then(Pv::as_str));
            let family = WeaponFamily::classify(data, Some(path), def_path);
            if is_preferred_starter_balance(path, record) {
                preferred.entry(family).or_default().push(path.clone());
            } else {
                fallback.entry(family).or_default().push(path.clone());
            }
        }
    }
    let mut merged: DetMap<WeaponFamily, Vec<String>> = DetMap::new();
    for family in WeaponFamily::ALL {
        let mut list = preferred.remove(&family).unwrap_or_default();
        list.sort();
        let mut extra = fallback.remove(&family).unwrap_or_default();
        extra.sort();
        list.extend(extra);
        if !list.is_empty() {
            merged.insert(family, list);
        }
    }
    merged
}

/// Shared slot assembly helper used by starter loadout rolling, pool rolling, arbitrary balance rolling, and census.
#[allow(clippy::too_many_arguments)]
fn build_rolled_slot(
    rolled: Rolled,
    data: &RollData,
    evaluator: &mut Option<WeaponEvaluator>,
    part_holders: &DetMap<String, (PathBuf, i32)>,
    packages: &mut PackageCache,
) -> Result<LoadoutSlot, String> {
    let spec = weapon_spec_from_rolled(&rolled);
    let recipe = WeaponRecipe::from_rolled(&rolled);
    let Some(stats) = evaluate_with_fallback(evaluator, &spec, Some(data), Some(&recipe)) else {
        return Err(format!(
            "weapon stat evaluation failed for {} (definition {})",
            rolled.balance, rolled.definition
        ));
    };
    let family = WeaponFamily::classify(Some(data), Some(&rolled.balance), Some(&rolled.definition));
    let typed_parts = typed_parts_from_pairs(&spec.parts);
    let gestalt = extract_gestalt_parts_from_holders_and_data(
        Some(data),
        part_holders,
        packages,
        &rolled.definition,
        &typed_parts,
    );
    let maker = clean_manufacturer_name(data, rolled.manufacturer.as_deref());
    let display_name = build_display_name(
        data,
        rolled.prefix.as_deref(),
        rolled.title.as_deref(),
        &rolled.definition,
        Some(&rolled.balance),
        family,
    );
    let rarity_name = normalize_rarity_name(rolled.rarity.band.as_deref());
    let item_level = u32::try_from(rolled.level.clamp(1, 80)).unwrap_or(1);
    let mut slot = LoadoutSlot::new(display_name, maker, family, rarity_name, item_level, stats, gestalt);
    populate_weapon_card_fields(&mut slot, data, &recipe, i64::from(item_level));
    slot.grade_index = rolled.grade.map_or(0, |g| i32::try_from(g).unwrap_or(i32::MAX));
    slot.balance_path = Some(rolled.balance);
    slot.weapon_type_path = Some(rolled.definition);
    Ok(slot)
}

fn build_override_slot(
    evaluator: &mut Option<WeaponEvaluator>,
    spec: &WeaponSpec,
    data: Option<&RollData>,
    part_holders: &DetMap<String, (PathBuf, i32)>,
    packages: &mut PackageCache,
) -> Option<LoadoutSlot> {
    let recipe = {
        let mut r = WeaponRecipe::new(&spec.definition);
        if let Some(b) = &spec.balance {
            r = r.with_balance(b);
        }
        if let Some(m) = &spec.manufacturer {
            r = r.with_manufacturer(m);
        }
        for (slot, part) in &spec.parts {
            r = r.with_part(slot, part);
        }
        r = r.with_names(spec.prefix.as_deref(), spec.title.as_deref());
        r
    };
    let stats = evaluate_with_fallback(evaluator, spec, data, Some(&recipe))?;
    let family = WeaponFamily::classify(data, spec.balance.as_deref(), Some(&spec.definition));
    let typed_parts = typed_parts_from_pairs(&spec.parts);
    let gestalt = extract_gestalt_parts_from_holders_and_data(
        data,
        part_holders,
        packages,
        &spec.definition,
        &typed_parts,
    );
    let (display_name, manufacturer, rarity_name) = match data {
        Some(d) => {
            let maker = clean_manufacturer_name(d, spec.manufacturer.as_deref());
            let name = build_display_name(
                d,
                spec.prefix.as_deref(),
                spec.title.as_deref(),
                &spec.definition,
                spec.balance.as_deref(),
                family,
            );
            let part_refs: Vec<&str> = spec.parts.iter().map(|(_, p)| p.as_str()).collect();
            let name_refs = [spec.prefix.as_deref(), spec.title.as_deref()];
            let band = ow_items::rarity::rarity(d, &spec.definition, &part_refs, &name_refs, &mut |v| {
                Ok(d.number(v))
            })
            .ok()
            .and_then(|r| r.band);
            (name, maker, normalize_rarity_name(band.as_deref()))
        }
        None => {
            let maker = spec
                .manufacturer
                .as_deref()
                .map(|m| short_name(m).to_string())
                .unwrap_or_else(|| "Unknown".to_string());
            let name = short_name(&spec.definition).replace('_', " ");
            (name, maker, "Common".to_string())
        }
    };
    let level = u32::try_from(spec.level.clamp(1, 80)).unwrap_or(1);
    let mut slot = LoadoutSlot::new(display_name, manufacturer, family, rarity_name, level, stats, gestalt);
    if let Some(d) = data {
        populate_weapon_card_fields(&mut slot, d, &recipe, i64::from(level));
    }
    slot.balance_path = spec.balance.clone();
    slot.weapon_type_path = Some(spec.definition.clone());
    Some(slot)
}

/// Fallback weapon `MonetaryValue` when `ow_items::cards::weapon_card` cannot evaluate (synthetic tests, **UNVERIFIED**).
pub fn fallback_weapon_monetary_value(level: u32, rarity_name: &str) -> i32 {
    let base = 24.0 * ow_core::num::pow_f64(1.12, f64::from(level.clamp(1, 80)));
    let mult = match rarity_name.to_ascii_lowercase().as_str() {
        "uncommon" | "green" => 1.6,
        "rare" | "blue" => 2.6,
        "epic" | "veryrare" | "very_rare" | "purple" => 3.8,
        "legendary" | "orange" | "e-tech" | "etech" => 5.6,
        _ => 1.0,
    };
    trunc_i32_f64((base * mult).max(1.0))
}

/// Applies all evaluated [`WeaponCard`] fields onto `slot` (sale value, BL2 SWF element frame name, status DPS &
/// chance, exact `AttrPresent_WeaponSpread` accuracy, plain card text lines, and Scaleform Flash fun-stats markup).
pub fn apply_weapon_card_to_slot(slot: &mut LoadoutSlot, card: &WeaponCard) {
    if let Some(val) = card.sale_value
        && let Ok(clamped) = i32::try_from(val.clamp(1, 99_999_999))
    {
        slot.monetary_value = clamped;
    }
    slot.card_element = card.element.as_deref().and_then(normalize_card_element);
    if let Some(status) = &card.status {
        slot.card_status_dps = status
            .status_dps
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v as f32);
        slot.card_status_chance = status
            .status_chance
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v as f32);
    } else {
        slot.card_status_dps = None;
        slot.card_status_chance = None;
    }
    slot.card_accuracy = card.accuracy.filter(|v| v.is_finite()).map(|v| v as f32);
    slot.card_text_lines = card
        .text_lines
        .iter()
        .map(|line| line.text.clone())
        .filter(|t| !t.is_empty())
        .collect();
    slot.card_fun_stats_markup = fun_stats_markup(&card.text_lines);
}

fn populate_weapon_card_fields(slot: &mut LoadoutSlot, data: &RollData, recipe: &WeaponRecipe, level: i64) {
    if let Some(bal) = recipe.balance.as_deref() {
        let cls = data.class_of(bal);
        let short_cls = cls.rsplit('.').next().unwrap_or(&cls);
        slot.mission_weapon = short_cls == MISSION_BALANCE_CLASS;
    }
    let stats_data = StatsData::new(data);
    if let Ok(card) = weapon_card(&stats_data, recipe, level, &CardText::default()) {
        apply_weapon_card_to_slot(slot, &card);
    }
}

/// Reusable `BaseStartupOnly` weapon rolling session sharing one `Startup.upk` census, [`RollData`], [`Registry`],
/// [`PackageCache`], and [`WeaponEvaluator`] across starter loadout rolls, loot/backpack weapon pool rolls, and vendor
/// weapon evaluation so `Startup.upk` and `CookedPCConsole` are scanned once instead of once per call (lane
/// PERF-FAST-LOAD-RAM, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host policy).
pub struct WeaponRollSession {
    cooked: PathBuf,
    census_input: Option<CensusInput>,
    census_empty: bool,
    part_holders: DetMap<String, (PathBuf, i32)>,
    loaded_packages: PackageCache,
    init_notes: Vec<String>,
    roll_data: Option<RollData>,
    reg: Option<Registry>,
    by_family: DetMap<WeaponFamily, Vec<String>>,
    evaluator: Option<WeaponEvaluator>,
    sys: Option<AttributeSystem>,
    attr_world: RollAttrWorld,
}

impl WeaponRollSession {
    /// Opens a single `BaseStartupOnly` weapon-rolling session over `cooked_or_install`.
    pub fn open(cooked_or_install: &Path) -> Self {
        let (cooked, _) = resolve_cooked_and_content_root(cooked_or_install);
        let (census_input, loaded_packages, init_notes) =
            build_weapon_census_with_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly);
        let census_empty = census_input.paths.is_empty();
        let part_holders = build_holder_index(&census_input);
        let roll_data = RollData::new(&census_input).ok();
        // Share a single DefStore/Vm/World evaluator across all starter, pool, and vendor weapon rolls.
        let evaluator = WeaponEvaluator::open(&cooked).ok();
        let sys = AttributeSystem::standard().ok();
        Self {
            cooked,
            census_input: Some(census_input),
            census_empty,
            part_holders,
            loaded_packages,
            init_notes,
            roll_data,
            reg: None,
            by_family: DetMap::new(),
            evaluator,
            sys,
            attr_world: RollAttrWorld::new(),
        }
    }

    fn ensure_registry(&mut self) -> bool {
        if self.reg.is_some() {
            return true;
        }
        if self.census_empty {
            return false;
        }
        let Some(census_input) = self.census_input.take() else {
            return false;
        };
        let reg = build_from_census(census_input, &python_path_text(&self.cooked.to_string_lossy()));
        self.by_family = weapon_balances_by_family(&reg, self.roll_data.as_ref());
        self.reg = Some(reg);
        true
    }

    /// Borrows the session's shared [`WeaponEvaluator`] so sibling systems (such as vendor stock rolling) can
    /// evaluate weapon stats without opening another `DefStore` over `CookedPCConsole`.
    pub fn evaluator_mut(&mut self) -> &mut Option<WeaponEvaluator> {
        &mut self.evaluator
    }

    /// Consumes this session, immediately releasing `Startup.upk`'s `RollData`, `Registry`, and `PackageCache`
    /// while returning the warm [`WeaponEvaluator`] for downstream reuse (lane PERF-FAST-LOAD-RAM).
    pub fn into_evaluator(self) -> Option<WeaponEvaluator> {
        self.evaluator
    }

    /// Rolls Maya's starter weapon loadout reusing this session's loaded `Startup.upk` registry and evaluator.
    /// Produces the exact same deterministic slots and notes as [`roll_starter_loadout_with_report`].
    pub fn roll_starter_with_report(
        &mut self,
        config: &LoadoutConfig,
        weapon_override: Option<&WeaponSpec>,
    ) -> (PlayLoadout, Vec<String>) {
        let mut notes = self.init_notes.clone();
        let max_slots = config.max_slots.clamp(1, MAX_LOADOUT_SLOTS);
        let level_i32 = i32::try_from(config.level).unwrap_or(DEFAULT_LOADOUT_LEVEL as i32).clamp(1, 80);

        let mut slots: Vec<LoadoutSlot> = Vec::with_capacity(max_slots);
        let mut used_families: DetSet<WeaponFamily> = DetSet::new();

        // Optional --weapon FILE override occupies slot 0.
        if let Some(override_spec) = weapon_override {
            match build_override_slot(
                &mut self.evaluator,
                override_spec,
                self.roll_data.as_ref(),
                &self.part_holders,
                &mut self.loaded_packages,
            ) {
                Some(slot) => {
                    used_families.insert(slot.weapon_type);
                    slots.push(slot);
                }
                None => {
                    notes.push(format!(
                        "weapon override {} could not be evaluated; continuing with rolled slots",
                        override_spec.definition
                    ));
                }
            }
        }

        if slots.len() >= max_slots {
            return (PlayLoadout::new(slots), notes);
        }

        if self.roll_data.is_none() {
            notes.push("could not initialize RollData from cooked packages".to_string());
            return (PlayLoadout::new(slots), notes);
        }

        if self.census_empty {
            notes.push(format!("no .upk weapon exports found under {}", self.cooked.display()));
            return (PlayLoadout::new(slots), notes);
        }

        if !self.ensure_registry() {
            notes.push(format!("no .upk weapon exports found under {}", self.cooked.display()));
            return (PlayLoadout::new(slots), notes);
        }

        let Ok(snap) = balance_snapshot(level_i32) else {
            notes.push(format!("invalid balance snapshot for level {level_i32}"));
            return (PlayLoadout::new(slots), notes);
        };
        let Some(sys) = self.sys.as_ref() else {
            notes.push("could not initialize AttributeSystem".to_string());
            return (PlayLoadout::new(slots), notes);
        };
        let Some(data) = self.roll_data.as_ref() else {
            notes.push("could not initialize RollData from cooked packages".to_string());
            return (PlayLoadout::new(slots), notes);
        };
        let Some(reg) = self.reg.as_ref() else {
            return (PlayLoadout::new(slots), notes);
        };

        // Build target family list: configured families not yet filled, then remaining families as fallback.
        let mut target_families: Vec<WeaponFamily> = config
            .families
            .iter()
            .copied()
            .filter(|f| !used_families.contains(f))
            .collect();
        for extra in WeaponFamily::ALL {
            if !used_families.contains(&extra) && !target_families.contains(&extra) {
                target_families.push(extra);
            }
        }

        for family in target_families {
            if slots.len() >= max_slots {
                break;
            }
            let Some(candidates) = self.by_family.get(&family) else {
                continue;
            };
            if candidates.is_empty() {
                continue;
            }

            let slot_idx = slots.len();
            let start = (mix_u64(config.seed ^ (slot_idx as u64).wrapping_mul(0x9E37_79B9)) as usize)
                % candidates.len();
            let max_attempts = candidates.len().min(12);
            let mut rolled_slot: Option<LoadoutSlot> = None;

            for attempt in 0..max_attempts {
                let bal_path = &candidates[(start + attempt) % candidates.len()];
                let Ok(obj_path) = ObjectPath::parse(bal_path) else {
                    continue;
                };
                let seed_u32 = slot_seed(config.seed, slot_idx, attempt);
                let mut rng = CrtRand::new(seed_u32);
                let mut rw = RollWorld::new(&mut self.attr_world, &mut rng, false);
                let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), sys, data, ParityMode::Reference);
                let rolled = match roll(reg, &obj_path, &mut cx) {
                    Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
                    _ => continue,
                };

                let Ok(mut slot) = build_rolled_slot(
                    rolled,
                    data,
                    &mut self.evaluator,
                    &self.part_holders,
                    &mut self.loaded_packages,
                ) else {
                    continue;
                };
                slot.weapon_type = family;
                rolled_slot = Some(slot);
                break;
            }

            if let Some(slot) = rolled_slot {
                used_families.insert(family);
                slots.push(slot);
            } else {
                notes.push(format!("no rollable {} weapon found at level {level_i32}", family.label()));
            }
        }

        (PlayLoadout::new(slots), notes)
    }

    /// Resolves a single weapon balance path in this session's `Registry` (exact match, then case-insensitive exact
    /// match, then case-insensitive short-name match).
    fn resolve_session_balance_path(&self, query: &str) -> Option<String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        let reg = self.reg.as_ref()?;
        let Pv::Map(balances) = reg.tree().at("balances") else {
            return None;
        };
        if let Some(rec) = balances.get(trimmed)
            && rec.at("kind").as_str() == Some("weapon")
        {
            return Some(trimmed.to_string());
        }
        let mut ci_match: Option<String> = None;
        let mut short_match: Option<String> = None;
        for (path, rec) in balances {
            if rec.at("kind").as_str() != Some("weapon") {
                continue;
            }
            if path.eq_ignore_ascii_case(trimmed) {
                ci_match = Some(path.clone());
                break;
            }
            if short_match.is_none() && short_name(path).eq_ignore_ascii_case(trimmed) {
                short_match = Some(path.clone());
            }
        }
        ci_match.or(short_match)
    }

    /// Rolls any single weapon balance by exact path (or case-insensitive path/short name) reusing this session's
    /// loaded `Startup.upk` registry, [`RollData`], [`PackageCache`], and [`WeaponEvaluator`]
    /// (**UNVERIFIED** host helper).
    pub fn roll_balance_slot(
        &mut self,
        balance_path: &str,
        level: u32,
        seed: u64,
    ) -> Result<LoadoutSlot, String> {
        let trimmed = balance_path.trim();
        if trimmed.is_empty() {
            return Err("weapon balance path is empty".to_string());
        }
        if self.roll_data.is_none() {
            return Err("could not initialize RollData from cooked packages".to_string());
        }
        if self.census_empty || !self.ensure_registry() {
            return Err(format!("no .upk weapon exports found under {}", self.cooked.display()));
        }
        let canonical = self
            .resolve_session_balance_path(trimmed)
            .ok_or_else(|| format!("weapon balance {trimmed:?} not found in Startup registry"))?;
        let level_i32 = i32::try_from(level.clamp(1, 80)).unwrap_or(1);
        let snap = balance_snapshot(level_i32)
            .map_err(|e| format!("invalid balance snapshot for level {level_i32}: {e}"))?;
        let Some(sys) = self.sys.as_ref() else {
            return Err("could not initialize AttributeSystem".to_string());
        };
        let Some(data) = self.roll_data.as_ref() else {
            return Err("could not initialize RollData from cooked packages".to_string());
        };
        let Some(reg) = self.reg.as_ref() else {
            return Err("weapon registry unavailable".to_string());
        };
        let obj_path = ObjectPath::parse(&canonical)
            .map_err(|e| format!("invalid balance object path {canonical}: {e}"))?;

        let seed_u32 = slot_seed(seed, 0, 0);
        let mut rng = CrtRand::new(seed_u32);
        let mut rw = RollWorld::new(&mut self.attr_world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), sys, data, ParityMode::Reference);
        let rolled = match roll(reg, &obj_path, &mut cx) {
            Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
            Ok(RollResult::Item(item)) => {
                return Err(format!("balance {canonical} rolled non-weapon kind {:?}", item.kind));
            }
            Ok(RollResult::NotRollable(nr)) => {
                return Err(format!(
                    "balance {canonical} is not rollable at level {level_i32}: {} ({})",
                    nr.reason, nr.detail
                ));
            }
            Ok(other) => {
                return Err(format!("balance {canonical} returned unsupported roll outcome: {other:?}"));
            }
            Err(e) => {
                return Err(format!("rolling balance {canonical} failed: {e}"));
            }
        };

        build_rolled_slot(
            rolled,
            data,
            &mut self.evaluator,
            &self.part_holders,
            &mut self.loaded_packages,
        )
    }

    /// Rolls Borderlands 2's Mission 1 starter pistol (`BL2_STARTER_PISTOL_BALANCE`,
    /// `GD_Weap_Pistol.A_Weapons_Unique.Pistol_Dahl_Starter` — Level 1 Common "Basic Repeater") with full Gestalt
    /// 3D parts, skin material, stats, and card metadata reusing this session's `Startup.upk` registry
    /// (**UNVERIFIED** host helper).
    pub fn roll_starter_pistol_slot(&mut self, level: u32, seed: u64) -> Result<LoadoutSlot, String> {
        self.roll_balance_slot(BL2_STARTER_PISTOL_BALANCE, level, seed)
    }

    /// Rolls a single weapon from `family` at `level_i32`, honoring `prefer_common_rarity` and `allow_uncommon`.
    fn roll_one_family_slot(
        &mut self,
        family: WeaponFamily,
        level_i32: i32,
        seed: u64,
        slot_idx: usize,
        prefer_common_rarity: bool,
        allow_uncommon: bool,
    ) -> Option<LoadoutSlot> {
        let raw_candidates = self.by_family.get(&family)?;
        if raw_candidates.is_empty() {
            return None;
        }
        let candidates: Vec<String> = if prefer_common_rarity {
            filter_early_campaign_balances(raw_candidates, allow_uncommon)
        } else {
            raw_candidates.clone()
        };
        if candidates.is_empty() {
            return None;
        }

        let snap = balance_snapshot(level_i32).ok()?;
        let sys = self.sys.as_ref()?;
        let data = self.roll_data.as_ref()?;
        let reg = self.reg.as_ref()?;

        let start = (mix_u64(seed ^ (slot_idx as u64).wrapping_mul(0x9E37_79B9)) as usize) % candidates.len();
        let max_attempts = candidates.len().min(12);
        let mut fallback_slot: Option<LoadoutSlot> = None;

        for attempt in 0..max_attempts {
            let bal_path = &candidates[(start + attempt) % candidates.len()];
            let Ok(obj_path) = ObjectPath::parse(bal_path) else {
                continue;
            };
            let seed_u32 = slot_seed(seed, slot_idx, attempt);
            let mut rng = CrtRand::new(seed_u32);
            let mut rw = RollWorld::new(&mut self.attr_world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), sys, data, ParityMode::Reference);
            let rolled = match roll(reg, &obj_path, &mut cx) {
                Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
                _ => continue,
            };

            let Ok(mut slot) = build_rolled_slot(
                rolled,
                data,
                &mut self.evaluator,
                &self.part_holders,
                &mut self.loaded_packages,
            ) else {
                continue;
            };
            slot.weapon_type = family;
            if !prefer_common_rarity || is_early_campaign_acceptable_rarity(&slot.rarity_name, allow_uncommon) {
                return Some(slot);
            }
            if fallback_slot.is_none() {
                fallback_slot = Some(slot);
            }
        }
        fallback_slot
    }

    /// Rolls Maya's campaign-accurate starting weapon loadout for `profile` reusing this session's loaded
    /// `Startup.upk` registry and evaluator (**UNVERIFIED** host progression policy).
    ///
    /// - When `profile.is_sanctuary_sandbox` is `true` (`Sanctuary_P` and unrecognized maps), delegates identically
    ///   to [`Self::roll_starter_with_report`] with [`LoadoutConfig::default`] (preserving `seed`) so Sanctuary
    ///   behaviour is byte-for-byte unchanged.
    /// - For `Glacial_P` (`profile.starts_unarmed == true`), returns an empty [`PlayLoadout`] when no explicit
    ///   `weapon_override` is passed (unarmed until `Ep1_WeaponLocker` pickup; callers pre-roll the starter pistol
    ///   via [`Self::roll_starter_pistol_slot`] or [`roll_starter_pistol_slot`]). When `weapon_override` is `Some`,
    ///   honours the explicit override cleanly in slot 0.
    /// - For `SouthernShelf_P`, rolls Level 3 `Pistol_Dahl_Starter` plus 1 Level 3 Common SMG.
    /// - For `Ice_P`, rolls Level 6 Common/Uncommon Pistol + SMG + Shotgun across 3 slots.
    pub fn roll_campaign_loadout_with_report(
        &mut self,
        profile: &CampaignStartProfile,
        seed: u64,
        weapon_override: Option<&WeaponSpec>,
    ) -> (PlayLoadout, Vec<String>) {
        if profile.is_sanctuary_sandbox {
            let config = LoadoutConfig {
                seed,
                ..LoadoutConfig::default()
            };
            return self.roll_starter_with_report(&config, weapon_override);
        }

        let mut notes = self.init_notes.clone();
        if profile.starts_unarmed && weapon_override.is_none() {
            notes.push(
                "unarmed campaign start until Ep1_WeaponLocker starter pistol pickup (Glacial_P)"
                    .to_string(),
            );
            return (PlayLoadout::new(Vec::new()), notes);
        }
        let unlocked = profile.unlocked_weapon_slots.clamp(1, MAX_LOADOUT_SLOTS);
        let requested_count = profile.starter_weapon_balances.len() + profile.extra_common_families.len();
        let target_slots = requested_count.min(unlocked);
        if target_slots == 0 {
            return (PlayLoadout::empty(), notes);
        }

        let level_u32 = profile.level.clamp(1, 80);
        let level_i32 = i32::try_from(level_u32).unwrap_or(1);
        let allow_uncommon = level_u32 >= 5;

        let mut slots: Vec<LoadoutSlot> = Vec::with_capacity(target_slots);
        let mut used_families: DetSet<WeaponFamily> = DetSet::new();

        // Optional --weapon FILE override occupies slot 0.
        if let Some(override_spec) = weapon_override {
            match build_override_slot(
                &mut self.evaluator,
                override_spec,
                self.roll_data.as_ref(),
                &self.part_holders,
                &mut self.loaded_packages,
            ) {
                Some(slot) => {
                    used_families.insert(slot.weapon_type);
                    slots.push(slot);
                }
                None => {
                    notes.push(format!(
                        "weapon override {} could not be evaluated; continuing with campaign profile slots",
                        override_spec.definition
                    ));
                }
            }
        }

        if slots.len() >= target_slots {
            return (PlayLoadout::new(slots), notes);
        }
        if self.roll_data.is_none() {
            notes.push("could not initialize RollData from cooked packages".to_string());
            return (PlayLoadout::new(slots), notes);
        }
        if self.census_empty || !self.ensure_registry() {
            notes.push(format!("no .upk weapon exports found under {}", self.cooked.display()));
            return (PlayLoadout::new(slots), notes);
        }

        // 1. Roll explicit campaign starter balances (e.g. Pistol_Dahl_Starter for Glacial_P & SouthernShelf_P).
        for &bal_path in &profile.starter_weapon_balances {
            if slots.len() >= target_slots {
                break;
            }
            let inferred_fam = WeaponFamily::infer_from_path(bal_path);
            if weapon_override.is_some() && used_families.contains(&inferred_fam) {
                continue;
            }
            let bal_seed = seed.wrapping_add(slots.len() as u64);
            match self.roll_balance_slot(bal_path, level_u32, bal_seed) {
                Ok(slot) => {
                    used_families.insert(slot.weapon_type);
                    slots.push(slot);
                }
                Err(err) => {
                    notes.push(format!(
                        "campaign starter balance {bal_path} failed ({err}); falling back to {} pool",
                        inferred_fam.label()
                    ));
                    let slot_idx = slots.len();
                    if let Some(fallback) = self.roll_one_family_slot(
                        inferred_fam,
                        level_i32,
                        seed,
                        slot_idx,
                        profile.prefer_common_rarity,
                        allow_uncommon,
                    ) {
                        used_families.insert(fallback.weapon_type);
                        slots.push(fallback);
                    }
                }
            }
        }

        // 2. Roll configured extra weapon families (preferring Common / Uncommon early-game balances).
        for &family in &profile.extra_common_families {
            if slots.len() >= target_slots {
                break;
            }
            if used_families.contains(&family) {
                continue;
            }
            let slot_idx = slots.len();
            if let Some(slot) = self.roll_one_family_slot(
                family,
                level_i32,
                seed,
                slot_idx,
                profile.prefer_common_rarity,
                allow_uncommon,
            ) {
                used_families.insert(family);
                slots.push(slot);
            } else {
                notes.push(format!(
                    "no rollable early-campaign {} weapon found at level {level_i32}",
                    family.label()
                ));
            }
        }

        (PlayLoadout::new(slots), notes)
    }

    /// Rolls a deterministic batch of `count` weapons reusing this session's loaded `Startup.upk` registry and
    /// evaluator. Produces the exact same weapons as [`roll_weapon_pool`].
    pub fn roll_pool(
        &mut self,
        seed: u64,
        level: u32,
        count: usize,
        preferred_balances: &[String],
    ) -> Vec<LoadoutSlot> {
        if count == 0 || self.census_empty || !self.ensure_registry() {
            return Vec::new();
        }
        let level_i32 = i32::try_from(level.clamp(1, 80)).unwrap_or(DEFAULT_LOADOUT_LEVEL as i32);
        let Ok(snap) = balance_snapshot(level_i32) else {
            return Vec::new();
        };
        let (Some(data), Some(reg), Some(sys)) = (self.roll_data.as_ref(), self.reg.as_ref(), self.sys.as_ref()) else {
            return Vec::new();
        };

        let mut out = Vec::with_capacity(count);
        for idx in 0..count {
            let mut rolled_slot: Option<LoadoutSlot> = None;
            let candidates: Vec<&str> = if !preferred_balances.is_empty() {
                let start = (mix_u64(seed ^ (idx as u64).wrapping_mul(0x9E37_79B9)) as usize)
                    % preferred_balances.len();
                (0..preferred_balances.len().min(12))
                    .map(|a| preferred_balances[(start + a) % preferred_balances.len()].as_str())
                    .collect()
            } else {
                let fam = WeaponFamily::ALL[idx % WeaponFamily::ALL.len()];
                match self.by_family.get(&fam) {
                    Some(list) if !list.is_empty() => {
                        let start = (mix_u64(seed ^ (idx as u64).wrapping_mul(0x9E37_79B9)) as usize)
                            % list.len();
                        (0..list.len().min(12))
                            .map(|a| list[(start + a) % list.len()].as_str())
                            .collect()
                    }
                    _ => Vec::new(),
                }
            };

            for (attempt, bal_path) in candidates.iter().enumerate() {
                let Ok(obj_path) = ObjectPath::parse(bal_path) else {
                    continue;
                };
                let seed_u32 = slot_seed(seed, idx, attempt);
                let mut rng = CrtRand::new(seed_u32);
                let mut rw = RollWorld::new(&mut self.attr_world, &mut rng, false);
                let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), sys, data, ParityMode::Reference);
                let rolled = match roll(reg, &obj_path, &mut cx) {
                    Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
                    _ => continue,
                };
                if let Ok(slot) = build_rolled_slot(
                    rolled,
                    data,
                    &mut self.evaluator,
                    &self.part_holders,
                    &mut self.loaded_packages,
                ) {
                    rolled_slot = Some(slot);
                    break;
                }
            }
            if let Some(slot) = rolled_slot {
                out.push(slot);
            }
        }
        out
    }
}

/// Rolls both Maya's starter weapon loadout and a secondary weapon pool (e.g. loot chests / vendor fallback) in a
/// single `Startup.upk` + [`WeaponEvaluator`] pass, returning the exact same outputs as calling
/// [`roll_starter_loadout_with_report`] followed by [`roll_weapon_pool`] (lane PERF-FAST-LOAD-RAM, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host policy).
pub fn roll_starter_and_pool(
    cooked_or_install: &Path,
    config: &LoadoutConfig,
    weapon_override: Option<&WeaponSpec>,
    pool_seed: u64,
    pool_level: u32,
    pool_count: usize,
    preferred_balances: &[String],
) -> (PlayLoadout, Vec<String>, Vec<LoadoutSlot>) {
    let mut session = WeaponRollSession::open(cooked_or_install);
    let (loadout, notes) = session.roll_starter_with_report(config, weapon_override);
    let pool = session.roll_pool(pool_seed, pool_level, pool_count, preferred_balances);
    (loadout, notes, pool)
}

/// Rolls Maya's starter 4-slot weapon loadout from the player's installed cooked `.upk` packages using `ow-items`
/// and [`crate::weapon::evaluate`], returning both the [`PlayLoadout`] and non-fatal diagnostic notes.
///
/// - When `weapon_override` is `Some(spec)` (`--weapon FILE`), slot 0 receives that weapon and the remaining slots
///   roll distinct weapon families from the installed packages.
/// - Missing or unrollable balances/packages fall back gracefully without panicking and never invent game data.
///
/// Host starter-loadout policy (**UNVERIFIED** in the running game).
pub fn roll_starter_loadout_with_report(
    cooked_or_install: &Path,
    config: &LoadoutConfig,
    weapon_override: Option<&WeaponSpec>,
) -> (PlayLoadout, Vec<String>) {
    let mut session = WeaponRollSession::open(cooked_or_install);
    session.roll_starter_with_report(config, weapon_override)
}

/// Convenience entry point for rolling Maya's 4-slot starter loadout with deterministic `seed`, target `level`, and
/// optional `--weapon FILE` override in slot 0 (host stand-in, **UNVERIFIED** in game).
pub fn roll_starter_loadout(
    cooked_or_install: &Path,
    seed: u64,
    level: u32,
    weapon_override: Option<&WeaponSpec>,
) -> PlayLoadout {
    let config = LoadoutConfig {
        seed,
        level: level.clamp(1, 80),
        ..LoadoutConfig::default()
    };
    roll_starter_loadout_with_report(cooked_or_install, &config, weapon_override).0
}

/// Standalone helper rolling Borderlands 2's Mission 1 starter pistol (`BL2_STARTER_PISTOL_BALANCE`,
/// `GD_Weap_Pistol.A_Weapons_Unique.Pistol_Dahl_Starter` — Level 1 Common "Basic Repeater") from `cooked_dir`'s
/// `Startup.upk` with full Gestalt 3D parts, skin material, evaluated stats, and card metadata
/// (**UNVERIFIED** host helper).
pub fn roll_bl2_starter_pistol(cooked_dir: &Path, level: u32, seed: u64) -> Result<LoadoutSlot, String> {
    if !cooked_dir.exists() {
        return Err(format!("cooked/install path does not exist: {}", cooked_dir.display()));
    }
    let mut session = WeaponRollSession::open(cooked_dir);
    session.roll_starter_pistol_slot(level, seed)
}

/// Pre-rolls the cooked starter pistol slot configured by `profile` (`profile.starter_weapon_balances[0]`,
/// defaulting to [`BL2_STARTER_PISTOL_BALANCE`] — Level 1 Common Dahl "Basic Repeater") at `profile.level`
/// so callers can arm Chapter 1's `Ep1_WeaponLocker` pickup without hitching on `[E]` (**UNVERIFIED**).
pub fn roll_starter_pistol_slot(
    cooked: &Path,
    profile: &CampaignStartProfile,
    seed: u64,
) -> Option<LoadoutSlot> {
    if !cooked.exists() {
        return None;
    }
    let level = profile.level.clamp(1, 80);
    let balance = profile
        .starter_weapon_balances
        .first()
        .copied()
        .unwrap_or(BL2_STARTER_PISTOL_BALANCE);
    let mut session = WeaponRollSession::open(cooked);
    session
        .roll_balance_slot(balance, level, seed)
        .or_else(|_| session.roll_starter_pistol_slot(level, seed))
        .ok()
}

/// Standalone convenience entry point rolling a campaign-accurate starting weapon loadout for `profile` from
/// `cooked_or_install` (delegating to [`WeaponRollSession::roll_campaign_loadout_with_report`]; **UNVERIFIED**).
pub fn roll_campaign_loadout_with_report(
    cooked_or_install: &Path,
    profile: &CampaignStartProfile,
    seed: u64,
    weapon_override: Option<&WeaponSpec>,
) -> (PlayLoadout, Vec<String>) {
    let mut session = WeaponRollSession::open(cooked_or_install);
    session.roll_campaign_loadout_with_report(profile, seed, weapon_override)
}

/// Rolls a deterministic batch of `count` real Borderlands 2 weapons across weapon families (or from explicit
/// `preferred_balances` when non-empty) from the player's installed cooked packages in a single `Startup.upk` pass
/// (host stand-in for weapon chests and Marcus Munitions shelves; **UNVERIFIED** in game).
pub fn roll_weapon_pool(
    cooked_or_install: &Path,
    seed: u64,
    level: u32,
    count: usize,
    preferred_balances: &[String],
) -> Vec<LoadoutSlot> {
    if count == 0 {
        return Vec::new();
    }
    let mut session = WeaponRollSession::open(cooked_or_install);
    session.roll_pool(seed, level, count, preferred_balances)
}

// ---------------------------------------------------------------------------------------------------------------
// Base + DLC Weapon Registry Catalog, Arbitrary Balance Rolling & Coverage Census (W1-ALL-GUNS-REGISTRY)
// ---------------------------------------------------------------------------------------------------------------

fn collect_weapon_catalog_entries(
    reg: &Registry,
    data: &RollData,
    part_holders: &DetMap<String, (PathBuf, i32)>,
) -> Vec<WeaponCatalogEntry> {
    let mut entries = Vec::new();
    if let Pv::Map(balances) = reg.tree().at("balances") {
        for (path, record) in balances {
            if record.at("kind").as_str() != Some("weapon") {
                continue;
            }
            let def_path = record
                .at("inventory_definition")
                .as_str()
                .or_else(|| record.at("definitions").items().first().and_then(Pv::as_str));
            let family = WeaponFamily::classify(Some(data), Some(path), def_path);
            let source_package = lookup_holder(part_holders, path)
                .map(|(file, _)| file.clone())
                .unwrap_or_default();
            entries.push(WeaponCatalogEntry {
                balance_path: path.clone(),
                family,
                source_package,
            });
        }
    }
    entries.sort_by(|a, b| a.balance_path.cmp(&b.balance_path));
    entries
}

/// Resolves a user/caller balance query against sorted `catalog` entries:
/// 1. Exact case-sensitive `balance_path` match.
/// 2. Exact case-insensitive `balance_path` match.
/// 3. Exact case-insensitive short-name (last `.` segment) match (deterministic first match in sorted order).
/// 4. Case-insensitive substring match against `balance_path` (unique match, else deterministic first match in sorted
///    order).
///
/// Returns `Err` when `query` is empty or matches zero balances (host query helper, **UNVERIFIED**).
fn resolve_balance_query<'a>(
    catalog: &'a [WeaponCatalogEntry],
    query: &str,
) -> Result<&'a WeaponCatalogEntry, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("weapon balance query is empty".to_string());
    }
    if catalog.is_empty() {
        return Err(format!("no weapon balances discovered; cannot match query {trimmed:?}"));
    }

    if let Some(exact) = catalog.iter().find(|e| e.balance_path == trimmed) {
        return Ok(exact);
    }
    if let Some(exact_ci) = catalog
        .iter()
        .find(|e| e.balance_path.eq_ignore_ascii_case(trimmed))
    {
        return Ok(exact_ci);
    }
    if let Some(short_ci) = catalog
        .iter()
        .find(|e| short_name(&e.balance_path).eq_ignore_ascii_case(trimmed))
    {
        return Ok(short_ci);
    }

    let needle = trimmed.to_ascii_lowercase();
    let matches: Vec<&WeaponCatalogEntry> = catalog
        .iter()
        .filter(|e| e.balance_path.to_ascii_lowercase().contains(&needle))
        .collect();
    match matches.as_slice() {
        [] => Err(format!(
            "no weapon balance matched query {trimmed:?} (searched {} balances)",
            catalog.len()
        )),
        [single] => Ok(*single),
        many => Ok(many[0]),
    }
}

/// Lists all discovered weapon balances (with classified 6-family [`WeaponFamily`] and owning `.upk` package path)
/// under `cooked` for `scope` (host catalog helper, **UNVERIFIED**; package census reference:
/// `docs/verification/WEAPON_PARTS_CATALOG.md`).
pub fn list_weapon_balances(
    cooked: &Path,
    scope: WeaponRegistryScope,
) -> Result<Vec<WeaponCatalogEntry>, String> {
    if !cooked.exists() {
        return Err(format!("cooked/install path does not exist: {}", cooked.display()));
    }
    let (census_input, _packages, _notes) = build_weapon_census_with_packages(cooked, scope);
    if census_input.paths.is_empty() {
        return Ok(Vec::new());
    }
    let part_holders = build_holder_index(&census_input);
    let data = RollData::new(&census_input)
        .map_err(|e| format!("failed to initialize RollData for weapon catalog: {e}"))?;
    let root_text = python_path_text(&census_input.root.to_string_lossy());
    let reg = build_from_census(census_input, &root_text);
    Ok(collect_weapon_catalog_entries(&reg, &data, &part_holders))
}

/// Selects the root passed to [`WeaponEvaluator::open`] (`DefStore::open`) for `scope` (**UNVERIFIED**).
///
/// For `BaseStartupOnly`, `DefStore` scans only `WillowGame/CookedPCConsole`. For `BaseAndDlc`, `DefStore` opens the
/// content root so DLC packages are visible; note that `ow_package::PackageStore::scan` walks subdirectories in
/// lexicographical order (`DLC/` before `WillowGame/CookedPCConsole/`), and `roll_weapon_balance` opens a fresh store
/// per call (one-shot / CLI helper; batch callers should prefer `roll_all_weapon_balances_census`).
fn evaluator_root_for_scope(cooked_or_install: &Path, scope: WeaponRegistryScope) -> PathBuf {
    let (cooked, content_root) = resolve_cooked_and_content_root(cooked_or_install);
    match scope {
        WeaponRegistryScope::BaseStartupOnly => cooked,
        WeaponRegistryScope::BaseAndDlc => content_root,
    }
}

/// Rolls any single weapon balance matching `balance_query` (exact balance path or case-insensitive
/// unique/deterministic substring match) at `level` (`1..=80`) and `seed` from the packages discovered for `scope`.
///
/// Extracts full [`GestaltParts`] (`gestalt_def_path`, `gestalt_fragments`, `nongestalt_meshes`,
/// `skin_material_path`, `part_vector_overrides`), evaluated [`WeaponStats`], and full [`WeaponCard`] metadata
/// (host rolling API, **UNVERIFIED** in the running game). Note: for `BaseAndDlc`, this one-shot helper scans the
/// install root via `DefStore::open` (`DLC/` visited before `WillowGame/` lexicographically) on each call.
pub fn roll_weapon_balance(
    cooked: &Path,
    scope: WeaponRegistryScope,
    balance_query: &str,
    level: u32,
    seed: u64,
) -> Result<LoadoutSlot, String> {
    if balance_query.trim().is_empty() {
        return Err("weapon balance query is empty".to_string());
    }
    if !cooked.exists() {
        return Err(format!("cooked/install path does not exist: {}", cooked.display()));
    }
    let (census_input, mut loaded_packages, _notes) = build_weapon_census_with_packages(cooked, scope);
    if census_input.paths.is_empty() {
        return Err(format!("no .upk weapon exports found under {}", cooked.display()));
    }
    let part_holders = build_holder_index(&census_input);
    let data = RollData::new(&census_input)
        .map_err(|e| format!("failed to initialize RollData: {e}"))?;
    let root_text = python_path_text(&census_input.root.to_string_lossy());
    let reg = build_from_census(census_input, &root_text);
    let catalog = collect_weapon_catalog_entries(&reg, &data, &part_holders);
    let entry = resolve_balance_query(&catalog, balance_query)?;

    let level_i32 = i32::try_from(level.clamp(1, 80)).unwrap_or(DEFAULT_LOADOUT_LEVEL as i32);
    let snap = balance_snapshot(level_i32)
        .map_err(|e| format!("invalid balance snapshot for level {level_i32}: {e}"))?;
    let sys = AttributeSystem::standard()
        .map_err(|e| format!("could not initialize AttributeSystem: {e}"))?;
    let mut attr_world = RollAttrWorld::new();
    let obj_path = ObjectPath::parse(&entry.balance_path)
        .map_err(|e| format!("invalid balance object path {}: {e}", entry.balance_path))?;

    let seed_u32 = slot_seed(seed, 0, 0);
    let mut rng = CrtRand::new(seed_u32);
    let mut rw = RollWorld::new(&mut attr_world, &mut rng, false);
    let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
    let rolled = match roll(&reg, &obj_path, &mut cx) {
        Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
        Ok(RollResult::Item(item)) => {
            return Err(format!(
                "balance {} rolled non-weapon kind {:?}",
                entry.balance_path, item.kind
            ));
        }
        Ok(RollResult::NotRollable(nr)) => {
            return Err(format!(
                "balance {} is not rollable at level {level_i32}: {} ({})",
                entry.balance_path, nr.reason, nr.detail
            ));
        }
        Ok(other) => {
            return Err(format!("balance {} returned unsupported roll outcome: {other:?}", entry.balance_path));
        }
        Err(e) => {
            return Err(format!("rolling balance {} failed: {e}", entry.balance_path));
        }
    };

    let eval_root = evaluator_root_for_scope(cooked, scope);
    let mut evaluator = WeaponEvaluator::open(&eval_root).ok();
    build_rolled_slot(rolled, &data, &mut evaluator, &part_holders, &mut loaded_packages)
}

/// Rolls every discovered weapon balance once in a single shared [`Registry`] + [`WeaponEvaluator`] pass, recording
/// per-family balance counts, successful roll counts, gestalt/non-gestalt mesh coverage, skin material coverage, and
/// bounded failure summaries (host diagnostic census, **UNVERIFIED**; package census reference:
/// `docs/verification/WEAPON_PARTS_CATALOG.md`).
pub fn roll_all_weapon_balances_census(
    cooked: &Path,
    scope: WeaponRegistryScope,
    level: u32,
    seed: u64,
) -> Result<WeaponCensusReport, String> {
    if !cooked.exists() {
        return Err(format!("cooked/install path does not exist: {}", cooked.display()));
    }
    let (census_input, mut loaded_packages, _notes) = build_weapon_census_with_packages(cooked, scope);
    let packages_scanned = census_input.files.len();
    let mut per_family_counts: DetMap<WeaponFamily, usize> = DetMap::new();
    let mut per_family_rolled_ok: DetMap<WeaponFamily, usize> = DetMap::new();
    for fam in WeaponFamily::ALL {
        per_family_counts.insert(fam, 0);
        per_family_rolled_ok.insert(fam, 0);
    }

    if census_input.paths.is_empty() {
        return Ok(WeaponCensusReport {
            scope,
            packages_scanned,
            total_balances: 0,
            rolled_ok: 0,
            with_gestalt_or_mesh: 0,
            with_material: 0,
            per_family_counts,
            per_family_rolled_ok,
            failures: Vec::new(),
            total_failures: 0,
        });
    }

    let part_holders = build_holder_index(&census_input);
    let data = RollData::new(&census_input)
        .map_err(|e| format!("failed to initialize RollData: {e}"))?;
    let root_text = python_path_text(&census_input.root.to_string_lossy());
    let reg = build_from_census(census_input, &root_text);
    let catalog = collect_weapon_catalog_entries(&reg, &data, &part_holders);

    let level_i32 = i32::try_from(level.clamp(1, 80)).unwrap_or(DEFAULT_LOADOUT_LEVEL as i32);
    let snap = balance_snapshot(level_i32)
        .map_err(|e| format!("invalid balance snapshot for level {level_i32}: {e}"))?;
    let sys = AttributeSystem::standard()
        .map_err(|e| format!("could not initialize AttributeSystem: {e}"))?;
    let mut attr_world = RollAttrWorld::new();
    let eval_root = evaluator_root_for_scope(cooked, scope);
    let mut evaluator = WeaponEvaluator::open(&eval_root).ok();

    let mut rolled_ok = 0usize;
    let mut with_gestalt_or_mesh = 0usize;
    let mut with_material = 0usize;
    let mut failures = Vec::new();
    let mut total_failures = 0usize;

    for (idx, entry) in catalog.iter().enumerate() {
        *per_family_counts.entry(entry.family).or_insert(0) += 1;

        let record_failure = |failures: &mut Vec<WeaponCensusFailure>,
                              total_failures: &mut usize,
                              reason: String| {
            *total_failures += 1;
            if failures.len() < MAX_CENSUS_FAILURE_SUMMARIES {
                failures.push(WeaponCensusFailure {
                    balance_path: entry.balance_path.clone(),
                    family: entry.family,
                    reason,
                });
            }
        };

        let obj_path = match ObjectPath::parse(&entry.balance_path) {
            Ok(p) => p,
            Err(e) => {
                record_failure(&mut failures, &mut total_failures, format!("invalid path: {e}"));
                continue;
            }
        };

        let seed_u32 = slot_seed(seed, idx, 0);
        let mut rng = CrtRand::new(seed_u32);
        let mut rw = RollWorld::new(&mut attr_world, &mut rng, false);
        let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
        let rolled = match roll(&reg, &obj_path, &mut cx) {
            Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
            Ok(RollResult::Item(item)) => {
                record_failure(
                    &mut failures,
                    &mut total_failures,
                    format!("unexpected kind {:?}", item.kind),
                );
                continue;
            }
            Ok(RollResult::NotRollable(nr)) => {
                record_failure(
                    &mut failures,
                    &mut total_failures,
                    format!("not_rollable({}): {}", nr.reason, nr.detail),
                );
                continue;
            }
            Ok(other) => {
                record_failure(&mut failures, &mut total_failures, format!("unsupported roll outcome: {other:?}"));
                continue;
            }
            Err(e) => {
                record_failure(&mut failures, &mut total_failures, format!("roll error: {e}"));
                continue;
            }
        };

        match build_rolled_slot(rolled, &data, &mut evaluator, &part_holders, &mut loaded_packages) {
            Ok(slot) => {
                rolled_ok += 1;
                *per_family_rolled_ok.entry(entry.family).or_insert(0) += 1;
                if slot.gestalt_def_path.is_some()
                    || !slot.gestalt_fragments.is_empty()
                    || !slot.nongestalt_meshes.is_empty()
                {
                    with_gestalt_or_mesh += 1;
                }
                if slot.skin_material_path.is_some() {
                    with_material += 1;
                }
            }
            Err(reason) => {
                record_failure(&mut failures, &mut total_failures, reason);
            }
        }
    }

    Ok(WeaponCensusReport {
        scope,
        packages_scanned,
        total_balances: catalog.len(),
        rolled_ok,
        with_gestalt_or_mesh,
        with_material,
        per_family_counts,
        per_family_rolled_ok,
        failures,
        total_failures,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// First-person WeaponFeel (deterministic damped springs, walk bob, equip dip, reload offset)
// ---------------------------------------------------------------------------------------------------------------

/// Critically-damped 1D spring with exact closed-form decay (unconditionally stable for any finite `dt >= 0`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Spring1D {
    pos: f64,
    vel: f64,
}

impl Spring1D {
    const REST_EPS: f64 = 1e-6;

    fn step(&mut self, dt: f64, omega: f64) {
        if !(dt.is_finite() && dt > 0.0 && omega.is_finite() && omega > 0.0) {
            return;
        }
        if !(self.pos.is_finite() && self.vel.is_finite()) {
            self.pos = 0.0;
            self.vel = 0.0;
            return;
        }
        let decay = exp_f64(-omega * dt);
        let c = self.vel + omega * self.pos;
        let next_pos = decay * (self.pos + c * dt);
        let next_vel = decay * (self.vel - omega * c * dt);
        if next_pos.is_finite() && next_vel.is_finite() {
            if next_pos.abs() < Self::REST_EPS && next_vel.abs() < Self::REST_EPS {
                self.pos = 0.0;
                self.vel = 0.0;
            } else {
                self.pos = next_pos;
                self.vel = next_vel;
            }
        } else {
            self.pos = 0.0;
            self.vel = 0.0;
        }
    }
}

/// First-person weapon feel controller powered by Borderlands 2's verified `ow_combat::firing::{AccuracyPool, Kick,
/// KickData}` recoil model (`182.0444` ru/deg scale, `WeaponKickSpeed = 8.0`, `WeaponKickRecoveryTime = 0.30..0.50 s`,
/// `ZoomedRecoilAnimScale = 0.1` default / `0.9` Maliwan), [`FiringGlowImpulse`] (`p_EmissiveScale`), equip-raise dip,
/// grounded walk bob, and reload tilt (`docs/verification/WEAPON_PROJECTILES.md` section 10,
/// `docs/verification/NATIVE_WEAPON_TRIGGER_AMMO.md` sections 4-5; host viewmodel coupling is **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponFeel {
    /// Player accuracy pool (`min 2°`, `max 12°`, `0.2 s` hold, `-8°/s` decay).
    accuracy_pool: AccuracyPool,
    /// Native view kick state (`ow_combat::firing::Kick`: linear target decay + first-order `WeaponKickSpeed` chase).
    view_kick: Kick,
    /// Active weapon kick tuning (`ow_combat::firing::KickData`).
    kick_data: KickData,
    /// Per-weapon `ZoomedRecoilAnimScale` (`0.1` default, `0.9` Maliwan; scales viewmodel recoil animation in ADS).
    zoomed_recoil_anim_scale: f64,
    /// Current ADS `ZoomEffect` in `0.0..=1.0`.
    zoom_effect: f64,
    /// Current controller FOV angle in degrees for `AddWeaponKick` `fov_ratio = tan(cur/2) / tan(def/2)`.
    current_fov_deg: f64,
    /// Reference `DefaultFOV` angle in degrees for `AddWeaponKick` (`BL2_GLOBAL_DEFAULT_FOV_DEG = 70.0`).
    default_fov_deg: f64,
    /// Per-shot emissive glow impulse (`+0.25`, cap `5.0`, `0.2 s` hold, `3.5 / s` decay).
    glow_impulse: FiringGlowImpulse,
    equip_dip: Spring1D,
    shot_counter: u64,
    bob_phase: f64,
    bob_amp: f64,
    /// Current grounded walk-bob translation offset `[x, y, z]` in uu (host stand-in, UNVERIFIED).
    pub bob_offset: [f32; 3],
    /// Optional active reload progress (`0.0..=1.0`) folded into [`WeaponFeel::local_offset`].
    reload_progress: Option<f32>,
    /// When `true`, Maya's native cooked `Reload_*` and `Draw` clips are active, so procedural
    /// `reload_offset` and `equip_dip` are zeroed out to avoid shoving the native rig off-screen.
    native_arms_active: bool,
    /// When `true`, active manufacturer is Hyperion: `accuracy_pool` starts wide and tightens on consecutive shots,
    /// and sustained shots dampen per-shot view kick (`UNVERIFIED` host curve).
    is_hyperion: bool,
    /// Consecutive Hyperion shots contributing to kick stabilization (`0..=HYPERION_MAX_SUSTAINED_SHOTS`; UNVERIFIED).
    hyperion_sustained_shots: u32,
    /// Idle elapsed time since the last Hyperion shot, seconds (UNVERIFIED).
    hyperion_idle_s: f64,
    /// Active weapon family used by [`Self::ads_sway_offsets_rad`] (UNVERIFIED).
    weapon_family: WeaponFamily,
    /// Continuous monotonic clock wrapped at [`ADS_SWAY_TIME_WRAP_S`] driving smooth ADS breathing sway (UNVERIFIED).
    sway_time_s: f64,
    /// Cached crouch blend (`0.0` standing, `1.0` crouched) for [`Self::ads_sway_offsets_rad`] (UNVERIFIED).
    crouch_factor: f32,
}

impl Default for WeaponFeel {
    fn default() -> Self {
        Self::new()
    }
}

/// Maximum clamped translation component returned by [`WeaponFeel::local_offset`], uu.
const MAX_FEEL_POS_UU: f64 = 25.0;
/// Maximum clamped rotation component returned by [`WeaponFeel::local_offset`], radians.
const MAX_FEEL_ROT_RAD: f64 = 0.85;
/// Reference Maya base walk speed used to normalize walk bob amplitude, uu/s (host stand-in).
const BOB_REF_SPEED_UU: f64 = 440.0;
/// Rest snap threshold for `ow_combat::firing::Kick` current pitch/yaw in rotator units
/// (`0.01 ru` = `0.000055°`, 100x finer than a single UE3 rotator unit).
const KICK_REST_EPS_RU: f64 = 1e-2;
/// Conversion factor from UE3 rotator units (`65536` per turn) to radians.
const ROTATOR_TO_RAD: f64 = std::f64::consts::PI / 32768.0;

/// Returns Borderlands 2 `(per_shot_accuracy_impulse_deg, KickData)` for `weapon_type`:
/// - `WeaponFamily::Pistol`: exact `Startup.upk` cooked values (`COOKED_DAHL_PISTOL_IMPULSE_DEG = 2.5`,
///   `COOKED_PISTOL_KICK_DATA`: `up = 1.0`, `down = 0.1`, `left = 1.0`, `right = 1.0`,
///   `min_vertical = 0.4`, `min_horizontal = 0.0`, `speed = 15.0`, `recovery_time = 0.30`,
///   `zoom_multiplier = 1.4`).
/// - Other weapon families: host stand-in table (**UNVERIFIED**).
pub fn default_kick_profile_for_family(weapon_type: WeaponFamily) -> (f64, KickData) {
    if weapon_type == WeaponFamily::Pistol {
        return (
            crate::weapon::COOKED_DAHL_PISTOL_IMPULSE_DEG,
            crate::weapon::COOKED_PISTOL_KICK_DATA,
        );
    }
    let (impulse_deg, recovery_time) = match weapon_type {
        WeaponFamily::Smg => (1.2, 0.30),
        WeaponFamily::AssaultRifle => (2.2, 0.35),
        WeaponFamily::Pistol => {
            return (
                crate::weapon::COOKED_DAHL_PISTOL_IMPULSE_DEG,
                crate::weapon::COOKED_PISTOL_KICK_DATA,
            );
        }
        WeaponFamily::SniperRifle => (5.0, 0.45),
        WeaponFamily::Shotgun => (5.5, 0.35),
        WeaponFamily::Launcher => (6.5, 0.50),
    };
    let data = KickData {
        up: 1.0,
        down: 0.0,
        left: 0.5,
        right: 0.5,
        min_vertical: 0.65,
        min_horizontal: 0.0,
        speed: 8.0,
        recovery_time,
        zoom_multiplier: 1.0,
    };
    (impulse_deg, data)
}

/// Returns Borderlands 2's cooked `ZoomedRecoilAnimScale` for `manufacturer`:
/// `0.9` for Maliwan (live-confirmed in `WEAPON_VISUALS.md` section 23), `DEFAULT_ZOOMED_RECOIL_ANIM_SCALE`
/// (`0.1`) otherwise.
pub fn zoomed_recoil_anim_scale_for_manufacturer(manufacturer: Option<&str>) -> f64 {
    match manufacturer {
        Some(m) if m.trim().eq_ignore_ascii_case("Maliwan") => 0.9,
        _ => f64::from(DEFAULT_ZOOMED_RECOIL_ANIM_SCALE),
    }
}

impl WeaponFeel {
    pub fn new() -> Self {
        let (_, kick_data) = default_kick_profile_for_family(WeaponFamily::Pistol);
        let mut accuracy_pool = AccuracyPool::default();
        accuracy_pool.reset(false);
        Self {
            accuracy_pool,
            view_kick: Kick::default(),
            kick_data,
            zoomed_recoil_anim_scale: f64::from(DEFAULT_ZOOMED_RECOIL_ANIM_SCALE),
            zoom_effect: 0.0,
            current_fov_deg: f64::from(crate::weapon::BL2_GLOBAL_DEFAULT_FOV_DEG),
            default_fov_deg: f64::from(crate::weapon::BL2_GLOBAL_DEFAULT_FOV_DEG),
            glow_impulse: FiringGlowImpulse::default(),
            equip_dip: Spring1D::default(),
            shot_counter: 0,
            bob_phase: 0.0,
            bob_amp: 0.0,
            bob_offset: [0.0; 3],
            reload_progress: None,
            native_arms_active: false,
            is_hyperion: false,
            hyperion_sustained_shots: 0,
            hyperion_idle_s: 0.0,
            weapon_family: WeaponFamily::Pistol,
            sway_time_s: 0.0,
            crouch_factor: 0.0,
        }
    }

    /// Read-only access to the live [`AccuracyPool`] (`min 2°`, `max 12°`, `0.2 s` hold, `-8°/s` decay).
    pub fn accuracy_pool(&self) -> &AccuracyPool {
        &self.accuracy_pool
    }

    /// Mutable access to the live [`AccuracyPool`] for applying weapon-type external accuracy slot scales.
    pub fn accuracy_pool_mut(&mut self) -> &mut AccuracyPool {
        &mut self.accuracy_pool
    }

    /// Read-only access to the live [`Kick`] state (`ow_combat::firing::Kick`).
    pub fn view_kick(&self) -> &Kick {
        &self.view_kick
    }

    /// Active [`KickData`] (`WeaponKickSpeed`, `WeaponKickRecoveryTime`, directional weights).
    pub fn kick_data(&self) -> &KickData {
        &self.kick_data
    }

    /// Configures per-weapon [`KickData`] parameters.
    pub fn set_kick_data(&mut self, data: KickData) {
        self.kick_data = data;
    }

    /// Sets `ZoomedRecoilAnimScale` (`0.1` default, `0.9` Maliwan; `NATIVE_WEAPON_TRIGGER_AMMO.md` section 5).
    pub fn set_zoomed_recoil_anim_scale(&mut self, scale: f64) {
        if scale.is_finite() && scale >= 0.0 {
            self.zoomed_recoil_anim_scale = scale.clamp(0.0, 2.0);
        }
    }

    /// Active `ZoomedRecoilAnimScale` (`0.1` default, `0.9` Maliwan).
    pub fn zoomed_recoil_anim_scale(&self) -> f64 {
        self.zoomed_recoil_anim_scale
    }

    /// Applies manufacturer-specific `ZoomedRecoilAnimScale` (`0.9` for Maliwan, `0.1` default;
    /// `WEAPON_VISUALS.md` section 23 / `NATIVE_WEAPON_TRIGGER_AMMO.md` section 5) and switches Hyperion
    /// reverse-recoil accuracy-pool mode (idempotent when the Hyperion state has not changed; UNVERIFIED).
    pub fn set_manufacturer(&mut self, manufacturer: Option<&str>) {
        self.set_zoomed_recoil_anim_scale(zoomed_recoil_anim_scale_for_manufacturer(manufacturer));
        let next_hyperion = manufacturer.is_some_and(is_hyperion_manufacturer);
        if next_hyperion != self.is_hyperion {
            self.is_hyperion = next_hyperion;
            self.hyperion_sustained_shots = 0;
            self.hyperion_idle_s = 0.0;
            self.accuracy_pool = if next_hyperion {
                hyperion_reverse_accuracy_pool()
            } else {
                standard_accuracy_pool()
            };
        }
    }

    /// True when Hyperion reverse recoil / stabilizing accuracy is active on this [`WeaponFeel`] (UNVERIFIED).
    pub const fn is_hyperion_reverse_recoil(&self) -> bool {
        self.is_hyperion
    }

    /// Hyperion stabilization progress in `0.0..=1.0` (`0.0` unstabilized / non-Hyperion, `1.0` fully stabilized;
    /// UNVERIFIED).
    pub fn hyperion_stabilization(&self) -> f64 {
        if !self.is_hyperion {
            return 0.0;
        }
        (f64::from(self.hyperion_sustained_shots) / f64::from(HYPERION_MAX_SUSTAINED_SHOTS)).clamp(0.0, 1.0)
    }

    /// Current dynamic bloom in degrees above `accuracy_pool.min_value` (`(value - min_value).max(0.0)`).
    pub fn bloom_degrees(&self) -> f64 {
        let val = if self.accuracy_pool.value.is_finite() {
            self.accuracy_pool.value
        } else {
            self.accuracy_pool.min_value
        };
        let min = if self.accuracy_pool.min_value.is_finite() {
            self.accuracy_pool.min_value
        } else {
            0.0
        };
        (val - min).max(0.0)
    }

    /// Active [`WeaponFamily`] used to scale [`Self::ads_sway_offsets_rad`] (UNVERIFIED).
    pub const fn weapon_family(&self) -> WeaponFamily {
        self.weapon_family
    }

    /// Sets the active [`WeaponFamily`] for [`Self::ads_sway_offsets_rad`] (UNVERIFIED).
    pub fn set_weapon_family(&mut self, family: WeaponFamily) {
        self.weapon_family = family;
    }

    /// Sets the crouch damping factor in `0.0..=1.0` (`0.0` standing, `1.0` crouched) for
    /// [`Self::ads_sway_offsets_rad`] (UNVERIFIED).
    pub fn set_crouch_factor(&mut self, crouch_factor: f32) {
        self.crouch_factor = if crouch_factor.is_finite() {
            crouch_factor.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Convenience setter for boolean crouched state (`true` -> `1.0`, `false` -> `0.0`; UNVERIFIED).
    pub fn set_crouched(&mut self, crouched: bool) {
        self.crouch_factor = if crouched { 1.0 } else { 0.0 };
    }

    /// Smooth deterministic ADS breathing sway `(yaw_rad, pitch_rad)` scaled by `self.zoom_effect` and
    /// `self.crouch_factor` (`(0.0, 0.0)` at hipfire; UNVERIFIED host feel).
    pub fn ads_sway_offsets_rad(&self) -> (f32, f32) {
        self.ads_sway_offsets_rad_with_crouch(self.crouch_factor)
    }

    /// Smooth deterministic ADS breathing sway `(yaw_rad, pitch_rad)` for an explicit `crouch_factor` in `0.0..=1.0`
    /// (`(0.0, 0.0)` at hipfire; UNVERIFIED host feel).
    pub fn ads_sway_offsets_rad_with_crouch(&self, crouch_factor: f32) -> (f32, f32) {
        let blend = if self.zoom_effect.is_finite() {
            self.zoom_effect.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        evaluate_ads_sway_rad(self.weapon_family, blend, self.sway_time_s, crouch_factor)
    }

    /// Gates procedural `reload_offset` and `equip_dip` OFF when `active` is `true` so Maya's native cooked
    /// `Reload_*` and `Draw` clips play on-screen without being shoved below the viewport.
    pub fn set_native_arms_active(&mut self, active: bool) {
        self.native_arms_active = active;
    }

    /// Alias for [`WeaponFeel::set_native_arms_active`]: suppresses procedural `reload_offset` and `equip_dip`
    /// while native cooked first-person arms clips drive reload and draw animations.
    pub fn set_suppress_procedural_reload_equip(&mut self, suppress: bool) {
        self.native_arms_active = suppress;
    }

    /// Whether procedural `reload_offset` and `equip_dip` are suppressed for native cooked arms clips.
    pub fn native_arms_active(&self) -> bool {
        self.native_arms_active
    }

    /// Updates continuous ADS `ZoomEffect` in `0.0..=1.0`.
    pub fn set_zoom_effect(&mut self, zoom_effect: f64) {
        if zoom_effect.is_finite() {
            self.zoom_effect = zoom_effect.clamp(0.0, 1.0);
        }
    }

    /// Current ADS `ZoomEffect` in `0.0..=1.0`.
    pub fn zoom_effect(&self) -> f64 {
        self.zoom_effect
    }

    /// Updates `(current_fov_deg, default_fov_deg)` used to compute `AddWeaponKick`'s exact
    /// `fov_ratio = tan(current_fov_rad * 0.5) / tan(default_fov_rad * 0.5)` (`NATIVE_WEAPON_FIRING.md` section 1.6).
    pub fn set_fov_deg(&mut self, current_fov_deg: f64, default_fov_deg: f64) {
        if current_fov_deg.is_finite() && current_fov_deg > 1.0 && current_fov_deg < 179.0 {
            self.current_fov_deg = current_fov_deg;
        }
        if default_fov_deg.is_finite() && default_fov_deg > 1.0 && default_fov_deg < 179.0 {
            self.default_fov_deg = default_fov_deg;
        }
    }

    /// Current `AddWeaponKick` FOV scale `tan(current_fov_rad * 0.5) / tan(default_fov_rad * 0.5)`.
    pub fn fov_ratio(&self) -> f64 {
        crate::weapon::kick_fov_ratio(self.current_fov_deg, self.default_fov_deg)
    }

    /// Current recoil animation scale `1.0 + (ZoomedRecoilAnimScale - 1.0) * ZoomEffect`
    /// (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 5).
    pub fn current_recoil_anim_scale(&self) -> f64 {
        let z = if self.zoom_effect.is_finite() {
            self.zoom_effect.clamp(0.0, 1.0)
        } else {
            0.0
        };
        1.0 + (self.zoomed_recoil_anim_scale - 1.0) * z
    }

    /// Current camera view kick `(pitch_rad, yaw_rad)` directly from `ow_combat::firing::Kick`.
    pub fn view_kick_rad(&self) -> (f32, f32) {
        (
            clamp_finite(self.view_kick.current_pitch * ROTATOR_TO_RAD, MAX_FEEL_ROT_RAD),
            clamp_finite(self.view_kick.current_yaw * ROTATOR_TO_RAD, MAX_FEEL_ROT_RAD),
        )
    }

    /// Read-only access to the weapon's [`FiringGlowImpulse`] (`p_EmissiveScale`).
    pub fn glow_impulse(&self) -> &FiringGlowImpulse {
        &self.glow_impulse
    }

    /// Current `p_EmissiveScale` multiplier (`BaseGlowScale * (1.0 + GlowImpulseScale)`).
    pub fn emissive_scale(&self) -> f32 {
        self.glow_impulse.emissive_scale()
    }

    /// Sets or clears the current reload progress (`0.0..=1.0`) so [`WeaponFeel::local_offset`] includes reload tilt.
    pub fn set_reload_progress(&mut self, progress: Option<f32>) {
        self.reload_progress = progress.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0));
    }

    /// Applies one shot's fire recoil through `ow_combat::firing::{AccuracyPool, Kick}` with explicit cooked
    /// `impulse_deg`, `kick_data`, `fov_ratio`, `zoom_effect`, and random split draws `(r1, r2)` in `[0, 1)`.
    pub fn kick_fire_with_data(
        &mut self,
        impulse_deg: f64,
        kick_data: KickData,
        fov_ratio: f64,
        zoom_effect: f64,
        r1: f64,
        r2: f64,
    ) {
        self.kick_data = kick_data;
        if zoom_effect.is_finite() {
            self.zoom_effect = zoom_effect.clamp(0.0, 1.0);
        }
        let safe_impulse = if impulse_deg.is_finite() { impulse_deg } else { 0.0 };
        let safe_fov = if fov_ratio.is_finite() && fov_ratio > 0.0 {
            fov_ratio.clamp(0.05, 4.0)
        } else {
            1.0
        };
        let safe_r1 = if r1.is_finite() { r1.clamp(0.0, 1.0) } else { 0.5 };
        let safe_r2 = if r2.is_finite() { r2.clamp(0.0, 1.0) } else { 0.5 };
        let effective_kick_impulse = if self.is_hyperion {
            let t = (f64::from(self.hyperion_sustained_shots) / f64::from(HYPERION_MAX_SUSTAINED_SHOTS))
                .clamp(0.0, 1.0);
            let kick_scale = HYPERION_INITIAL_KICK_SCALE
                + (HYPERION_STABILIZED_KICK_SCALE - HYPERION_INITIAL_KICK_SCALE) * t;
            self.accuracy_pool.impulse(-safe_impulse.abs());
            self.hyperion_sustained_shots = self
                .hyperion_sustained_shots
                .saturating_add(1)
                .min(HYPERION_MAX_SUSTAINED_SHOTS);
            self.hyperion_idle_s = 0.0;
            safe_impulse.abs() * kick_scale
        } else {
            self.accuracy_pool.impulse(safe_impulse);
            safe_impulse
        };
        let kick_ru = Kick::amount(effective_kick_impulse, self.zoom_effect, self.kick_data.zoom_multiplier);
        self.view_kick.add(kick_ru, &self.kick_data, safe_fov, safe_r1, safe_r2);
        // Prime one half-frame chase step so immediate frame-0 viewmodel/camera reads reflect the kick impulse.
        self.view_kick.tick(1.0 / 120.0, &self.kick_data);
        self.glow_impulse.on_shot();
    }

    /// Applies a deterministic fire kick through `ow_combat::firing::{AccuracyPool, Kick}` tuned to `weapon_type`
    /// (`182.0444` scale, exact cooked Pistol `KickData` with `WeaponKickSpeed = 15.0`,
    /// `WeaponKickRecoveryTime = 0.30 s`, `WeaponKickZoomMultiplier = 1.4`, exact `fov_ratio`, and alternating
    /// horizontal roll/yaw split) and fires [`FiringGlowImpulse::on_shot`].
    pub fn kick_fire(&mut self, weapon_type: WeaponFamily) {
        let r2 = if self.shot_counter.is_multiple_of(2) {
            0.90
        } else {
            0.10
        };
        self.shot_counter = self.shot_counter.wrapping_add(1);
        let (impulse_deg, data) = default_kick_profile_for_family(weapon_type);
        let fov_ratio = self.fov_ratio();
        self.kick_fire_with_data(impulse_deg, data, fov_ratio, self.zoom_effect, 0.85, r2);
    }

    /// Starts a smooth weapon-raise dip when switching slots (`1`-`4`), clearing previous recoil impulses and glow
    /// impulse (**UNVERIFIED** host stand-in).
    pub fn kick_equip(&mut self) {
        self.view_kick = Kick::default();
        self.glow_impulse.reset();
        self.reload_progress = None;
        self.equip_dip.pos = -1.0;
        self.equip_dip.vel = 0.0;
        self.hyperion_sustained_shots = 0;
        self.hyperion_idle_s = 0.0;
        self.accuracy_pool.reset(self.is_hyperion);
    }

    /// Computes a smooth subtle reload translation and rotation offset `(pos_uu, [pitch, yaw, roll]_rad)` for a
    /// normalized `reload_progress` in `0.0..=1.0` (**UNVERIFIED** host stand-in).
    pub fn reload_offset(reload_progress: f32) -> ([f32; 3], [f32; 3]) {
        if !reload_progress.is_finite() || reload_progress <= 0.0 || reload_progress >= 1.0 {
            return ([0.0; 3], [0.0; 3]);
        }
        let p = f64::from(reload_progress.clamp(0.0, 1.0));
        let env = sin_f64(std::f64::consts::PI * p).clamp(0.0, 1.0);
        let pos = [(-1.8 * env) as f32, (-1.2 * env) as f32, (-5.5 * env) as f32];
        let rot = [(-0.22 * env) as f32, (0.14 * env) as f32, (0.34 * env) as f32];
        (pos, rot)
    }

    /// Advances `AccuracyPool`, `Kick`, `FiringGlowImpulse`, equip dip, and grounded walk bob by `dt` seconds.
    ///
    /// Non-finite or non-positive `dt` is ignored safely; non-finite `move_speed` is treated as `0.0`.
    pub fn step(&mut self, dt: f32, move_speed: f32, grounded: bool, aiming: bool) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let dt_f = f64::from(dt);
        let cur_sway = if self.sway_time_s.is_finite() {
            self.sway_time_s.rem_euclid(ADS_SWAY_TIME_WRAP_S)
        } else {
            0.0
        };
        self.sway_time_s = (cur_sway + dt_f.rem_euclid(ADS_SWAY_TIME_WRAP_S)).rem_euclid(ADS_SWAY_TIME_WRAP_S);
        if self.is_hyperion && self.hyperion_sustained_shots > 0 {
            if !self.hyperion_idle_s.is_finite() || self.hyperion_idle_s < 0.0 {
                self.hyperion_idle_s = 0.0;
            }
            self.hyperion_idle_s += dt_f;
            while self.hyperion_sustained_shots > 0
                && self.hyperion_idle_s >= 0.20 + HYPERION_DECAY_STEP_S
            {
                self.hyperion_sustained_shots -= 1;
                self.hyperion_idle_s -= HYPERION_DECAY_STEP_S;
            }
            if self.hyperion_sustained_shots == 0 || !self.hyperion_idle_s.is_finite() {
                self.hyperion_idle_s = 0.0;
            }
        }
        // BL2 linear ADS ZoomEffect ramp: ±dt / ZoomTime (`ZoomTime = 0.2 s`, live-confirmed).
        const ZOOM_TIME_SEC: f64 = 0.20;
        let zoom_delta = dt_f / ZOOM_TIME_SEC;
        self.zoom_effect = if aiming {
            (self.zoom_effect + zoom_delta).min(1.0)
        } else {
            (self.zoom_effect - zoom_delta).max(0.0)
        };

        self.accuracy_pool.tick(dt_f);
        self.view_kick.tick(dt_f, &self.kick_data);
        if self.view_kick.recover_left <= 0.0
            && self.view_kick.target_pitch == 0.0
            && self.view_kick.target_yaw == 0.0
        {
            if self.view_kick.current_pitch.abs() < KICK_REST_EPS_RU
                || !self.view_kick.current_pitch.is_finite()
            {
                self.view_kick.current_pitch = 0.0;
            }
            if self.view_kick.current_yaw.abs() < KICK_REST_EPS_RU
                || !self.view_kick.current_yaw.is_finite()
            {
                self.view_kick.current_yaw = 0.0;
            }
        }
        let _ = self.glow_impulse.tick(dt);
        self.equip_dip.step(dt_f, 11.0);

        let speed = if move_speed.is_finite() && move_speed > 0.0 {
            f64::from(move_speed)
        } else {
            0.0
        };
        let speed_norm = (speed / BOB_REF_SPEED_UU).clamp(0.0, 1.5);
        // Zero procedural horizontal/vertical walk-bob in ADS (`aiming` / `zoom_effect > 0.5`) because native
        // `Sight_Walk_F` already drives subtle ADS walk motion (eliminating double bob/skew while strafing in ADS;
        // UNVERIFIED host calibration).
        let in_ads = aiming || self.zoom_effect > 0.5;
        let target_amp = if grounded && speed_norm > 0.02 && !in_ads {
            speed_norm
        } else {
            0.0
        };
        let raw_exp = exp_f64(-10.0 * dt_f.min(10.0));
        let blend = if raw_exp.is_finite() { (1.0 - raw_exp).clamp(0.0, 1.0) } else { 1.0 };
        self.bob_amp += (target_amp - self.bob_amp) * blend;
        if !self.bob_amp.is_finite() || self.bob_amp < 1e-4 || (aiming && self.zoom_effect > 0.5) {
            self.bob_amp = 0.0;
            self.bob_offset = [0.0; 3];
            return;
        }

        let phase_dt = dt_f.min(0.25);
        let freq = 9.5 * speed_norm.clamp(0.5, 1.4);
        self.bob_phase = (self.bob_phase + phase_dt * freq) % (2.0 * std::f64::consts::PI);
        let sway_y = if in_ads {
            0.0
        } else {
            cos_f64(self.bob_phase) * 1.10 * self.bob_amp
        };
        let sway_z = sin_f64(2.0 * self.bob_phase) * 0.85 * self.bob_amp;
        self.bob_offset = [
            0.0,
            clamp_finite(sway_y, MAX_FEEL_POS_UU),
            clamp_finite(sway_z, MAX_FEEL_POS_UU),
        ];
    }

    /// Returns the combined local first-person weapon transform offset: `(position_uu, [pitch, yaw, roll]_rad)` with
    /// strict finite-float clamping, respecting [`WeaponFeel::native_arms_active`].
    pub fn local_offset(&self) -> ([f32; 3], [f32; 3]) {
        self.local_offset_for_arms(self.native_arms_active)
    }

    /// Returns the combined local first-person weapon transform offset `(position_uu, [pitch, yaw, roll]_rad)` with
    /// explicit `native_arms` gating: when `native_arms` is `true`, procedural `reload_offset` and `equip_dip` are
    /// zeroed so native cooked `Reload_*` and `Draw` clips play cleanly on screen.
    pub fn local_offset_for_arms(&self, native_arms: bool) -> ([f32; 3], [f32; 3]) {
        let equip = if native_arms { 0.0 } else { self.equip_dip.pos }; // -1.0 at start -> 0.0 at rest
        let (rel_pos, rel_rot) = if native_arms {
            ([0.0; 3], [0.0; 3])
        } else {
            match self.reload_progress {
                Some(p) => Self::reload_offset(p),
                None => ([0.0; 3], [0.0; 3]),
            }
        };

        let anim_scale = self.current_recoil_anim_scale();
        let kick_pitch = self.view_kick.current_pitch * ROTATOR_TO_RAD * anim_scale;
        let kick_yaw = self.view_kick.current_yaw * ROTATOR_TO_RAD * anim_scale;
        let kick_back_uu = (-kick_pitch * 42.0).clamp(-10.0, 10.0);
        // Reduce procedural roll sway amplitude by ~65% (1.4 -> 0.49, clamp 0.20 -> 0.07) so running and firing
        // stay level without crooked cant (UNVERIFIED host feel calibration).
        let kick_roll = (kick_yaw * 0.49).clamp(-0.07, 0.07);

        let px = kick_back_uu + f64::from(self.bob_offset[0]) + f64::from(rel_pos[0]) + equip * 2.5;
        let py = f64::from(self.bob_offset[1]) + f64::from(rel_pos[1]);
        let pz = f64::from(self.bob_offset[2]) + f64::from(rel_pos[2]) + equip * 10.0;

        let pitch = kick_pitch + f64::from(rel_rot[0]) + equip * 0.35;
        let yaw = -kick_yaw + f64::from(rel_rot[1]);
        let roll = kick_roll + f64::from(rel_rot[2]) - equip * 0.12;

        (
            [
                clamp_finite(px, MAX_FEEL_POS_UU),
                clamp_finite(py, MAX_FEEL_POS_UU),
                clamp_finite(pz, MAX_FEEL_POS_UU),
            ],
            [
                clamp_finite(pitch, MAX_FEEL_ROT_RAD),
                clamp_finite(yaw, MAX_FEEL_ROT_RAD),
                clamp_finite(roll, MAX_FEEL_ROT_RAD),
            ],
        )
    }

    /// True when kick, equip dip, and walk bob have converged to rest.
    pub fn is_at_rest(&self) -> bool {
        let (p, r) = self.local_offset();
        p == [0.0; 3] && r == [0.0; 3]
    }
}

fn clamp_finite(value: f64, limit: f64) -> f32 {
    if value.is_finite() {
        value.clamp(-limit, limit) as f32
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------------------------------------------
// PhaselockPlayState (host-side F Action Skill play controller)
// ---------------------------------------------------------------------------------------------------------------

/// One targetable pawn candidate passed to [`PhaselockPlayState::try_cast`] (host stand-in, **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockTargetCandidate {
    /// World position of the target pawn's centre (uu, Z-up).
    pub position: [f32; 3],
    /// Collision/auto-aim radius (uu).
    pub radius: f32,
    /// Only alive targets may be locked.
    pub alive: bool,
    /// Only hostile enemies (`PawnRole::Enemy`) may be locked; friendly NPCs and non-enemies are strictly refused.
    pub hostile: bool,
    /// Whether an unobstructed line-of-sight trace from the viewer's eye to this target passed.
    pub line_of_sight: bool,
    /// Vertical offset from `position[2]` to the target's aim point (e.g. chest point, uu; default `0.0`).
    pub aim_z_offset: f32,
}

impl PhaselockTargetCandidate {
    /// Creates a hostile candidate with clear line-of-sight (`hostile: true`, `line_of_sight: true`).
    pub const fn new(position: [f32; 3], radius: f32, alive: bool) -> Self {
        Self { position, radius, alive, hostile: true, line_of_sight: true, aim_z_offset: 0.0 }
    }

    /// Creates a hostile enemy candidate with explicit `alive` and `line_of_sight` flags.
    pub const fn enemy(position: [f32; 3], radius: f32, alive: bool, line_of_sight: bool) -> Self {
        Self { position, radius, alive, hostile: true, line_of_sight, aim_z_offset: 0.0 }
    }

    /// Creates a non-hostile / friendly NPC candidate (`hostile: false`), which Phaselock must never lock.
    pub const fn friendly(position: [f32; 3], radius: f32, alive: bool) -> Self {
        Self { position, radius, alive, hostile: false, line_of_sight: true, aim_z_offset: 0.0 }
    }

    pub const fn with_hostile(mut self, hostile: bool) -> Self {
        self.hostile = hostile;
        self
    }

    pub const fn with_line_of_sight(mut self, line_of_sight: bool) -> Self {
        self.line_of_sight = line_of_sight;
        self
    }

    pub const fn with_aim_z_offset(mut self, aim_z_offset: f32) -> Self {
        self.aim_z_offset = aim_z_offset;
        self
    }
}

/// Outcome returned by [`PhaselockPlayState::try_cast`] and [`PhaselockPlayState::try_cast_with_view`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PhaselockCastResult {
    /// Locked onto hostile enemy `targets[target_index]` and suspended the glowing orb at `orb_position`.
    LockedEnemy { target_index: usize, orb_position: [f32; 3] },
    /// No valid unobstructed hostile enemy was in range and within the targeting cone: enters BL2's `FizzleOut`
    /// (`ReleaseBufferTime = 1.0 s`) with no orb spawned, cooldown pool draining from `13.0 s` at `1.0 /s`, and
    /// immediate snap back to `0.0` (ready) at `t >= 1.0 s` (`EndSkill`).
    NoTarget,
    /// Phaselock is already active.
    AlreadyActive,
    /// Phaselock is on cooldown (`remaining` seconds left).
    OnCooldown { remaining: f32 },
    /// Phaselock is currently in its `1.0 s` `ReleaseBufferTime` fizzle window (`remaining` seconds left);
    /// re-casting is blocked until `EndSkill` snaps the cooldown pool back to `0.0`.
    Fizzling { remaining: f32 },
    /// Non-finite eye, view basis, FOV, or zero/non-finite forward direction was refused.
    InvalidInput,
}

/// Host-side play controller for Maya's `F` Action Skill (Phaselock).
///
/// Targets strictly hostile, alive, unobstructed enemies within range and Borderlands 2's logarithmic screen-space
/// magnetism cone (`ow_skills::phaselock`, `docs/verification/NATIVE_PHASELOCK_TARGETING.md` sections 2-3). When no
/// valid hostile enemy is targeted, returns [`PhaselockCastResult::NoTarget`] and enters BL2's `FizzleOut`
/// `ReleaseBufferTime` (`1.0 s`, confirmed live in `docs/verification/ACTION_SKILL_HUD.md` line 49): no orb is
/// spawned, re-casting is blocked for `1.0 s`, and the cooldown pool starts at `cooldown` (`13.0 s`) and drains at
/// `1.0 /s` before snapping immediately back to `0.0` at `t >= 1.0 s` (`EndSkill`). Host controller timings outside
/// the live-confirmed `ReleaseBufferTime` remain **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PhaselockPlayState {
    pub duration: f32,
    pub cooldown: f32,
    pub range: f32,
    pub active_remaining: f32,
    pub cooldown_remaining: f32,
    pub fizzle_remaining: f32,
    pub orb_position: Option<[f32; 3]>,
    pub locked_target_index: Option<usize>,
}

impl Default for PhaselockPlayState {
    fn default() -> Self {
        Self::new()
    }
}

fn vec3_finite(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn vec3_f64_finite(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize3_f64(v: [f64; 3]) -> Option<[f64; 3]> {
    if !vec3_f64_finite(v) {
        return None;
    }
    let len = sqrt_f64(dot3(v, v));
    if !(len.is_finite() && len > 1e-6) {
        return None;
    }
    Some([v[0] / len, v[1] / len, v[2] / len])
}

fn normalize3(v: [f32; 3]) -> Option<[f64; 3]> {
    if !vec3_finite(v) {
        return None;
    }
    normalize3_f64([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])])
}

/// Builds a UE3 left-handed orthonormal camera basis `[forward, right, up]` from `forward` with zero roll
/// (`+X` forward, `+Y` right, `+Z` up).
fn basis_from_forward(forward: [f32; 3]) -> Option<[[f64; 3]; 3]> {
    let fwd = normalize3(forward)?;
    let world_up = if fwd[2].abs() < 0.999 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let right = normalize3_f64(cross3(world_up, fwd))?;
    let up = normalize3_f64(cross3(fwd, right))?;
    Some([fwd, right, up])
}

impl PhaselockPlayState {
    /// Creates a ready Phaselock controller with default host stand-in tuning (`5.0 s` active, `13.0 s` cooldown,
    /// `2500.0 uu` range; **UNVERIFIED**).
    pub fn new() -> Self {
        Self {
            duration: PHASELOCK_DURATION_SECONDS,
            cooldown: PHASELOCK_COOLDOWN_SECONDS,
            range: PHASELOCK_RANGE_UU,
            active_remaining: 0.0,
            cooldown_remaining: 0.0,
            fizzle_remaining: 0.0,
            orb_position: None,
            locked_target_index: None,
        }
    }

    /// Creates a Phaselock controller with custom positive finite tuning parameters (falls back to defaults for any
    /// invalid parameter).
    pub fn with_tuning(duration: f32, cooldown: f32, range: f32) -> Self {
        Self {
            duration: if duration.is_finite() && duration > 0.0 { duration } else { PHASELOCK_DURATION_SECONDS },
            cooldown: if cooldown.is_finite() && cooldown >= 0.0 { cooldown } else { PHASELOCK_COOLDOWN_SECONDS },
            range: if range.is_finite() && range > 0.0 { range } else { PHASELOCK_RANGE_UU },
            active_remaining: 0.0,
            cooldown_remaining: 0.0,
            fizzle_remaining: 0.0,
            orb_position: None,
            locked_target_index: None,
        }
    }

    /// Updates Phaselock active `duration` and `cooldown` from live Maya skill modifiers (e.g. Suspension / Quicken)
    /// without disrupting an active lock or resetting ongoing cooldown progress (**UNVERIFIED** host skill tuning).
    ///
    /// Non-finite or non-positive `duration`, and non-finite or negative `cooldown`, are ignored safely.
    pub fn apply_skill_tuning(&mut self, duration: f32, cooldown: f32) {
        if duration.is_finite() && duration > 0.0 {
            self.duration = duration;
            if self.active_remaining > self.duration {
                self.active_remaining = self.duration;
            }
        }
        if cooldown.is_finite() && cooldown >= 0.0 {
            self.cooldown = cooldown;
            if !self.is_fizzling() && self.cooldown_remaining > self.cooldown {
                self.cooldown_remaining = self.cooldown;
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active_remaining > 0.0
    }

    pub fn is_on_cooldown(&self) -> bool {
        !self.is_active() && self.cooldown_remaining > 0.0
    }

    pub fn is_ready(&self) -> bool {
        !self.is_active() && !self.is_fizzling() && self.cooldown_remaining <= 0.0
    }

    /// True while BL2's `1.0 s` `ReleaseBufferTime` fizzle window (`FizzleOut`) is active after a miss.
    pub fn is_fizzling(&self) -> bool {
        !self.is_active() && self.fizzle_remaining > 0.0
    }

    /// Attempts to cast Phaselock along `(eye, forward)` using an orthonormal zero-roll basis and the interactive
    /// default vertical FOV (`vertical_fov_deg_for(PLAY_DEFAULT_FOV_DEG)`):
    /// 1. Refuses non-finite inputs, active Phaselock, active fizzle (`ReleaseBufferTime`), or active cooldown.
    /// 2. Locks onto the highest-scoring alive, hostile, unobstructed enemy within `range` and BL2's logarithmic
    ///    auto-aim magnetism cone (`ow_skills::phaselock::pick_target`).
    /// 3. When no valid hostile enemy is found, returns [`PhaselockCastResult::NoTarget`] and enters BL2's `1.0 s`
    ///    `FizzleOut` window (no orb, cooldown pool starts at `cooldown` and drains at `1.0 /s` before snapping back
    ///    to `0.0` at `t >= 1.0 s`).
    pub fn try_cast(
        &mut self,
        eye: [f32; 3],
        forward: [f32; 3],
        world_hit_point: Option<[f32; 3]>,
        targets: &[PhaselockTargetCandidate],
    ) -> PhaselockCastResult {
        let Some(axes) = basis_from_forward(forward) else {
            return PhaselockCastResult::InvalidInput;
        };
        let vfov = crate::play::vertical_fov_deg_for(crate::play::PLAY_DEFAULT_FOV_DEG);
        self.try_cast_with_view(eye, axes, vfov, world_hit_point, targets)
    }

    /// Like [`Self::try_cast`], using an explicit camera basis `[forward, right, up]` (from `rotator_axes`) and
    /// vertical field of view in degrees (`vertical_fov_deg_for(world_fov_deg)`).
    pub fn try_cast_with_view(
        &mut self,
        eye: [f32; 3],
        axes: [[f64; 3]; 3],
        vertical_fov_deg: f64,
        world_hit_point: Option<[f32; 3]>,
        targets: &[PhaselockTargetCandidate],
    ) -> PhaselockCastResult {
        if !vec3_finite(eye)
            || !vertical_fov_deg.is_finite()
            || vertical_fov_deg <= 0.0
            || vertical_fov_deg >= 180.0
        {
            return PhaselockCastResult::InvalidInput;
        }
        let (Some(fwd), Some(right), Some(up)) = (
            normalize3_f64(axes[0]),
            normalize3_f64(axes[1]),
            normalize3_f64(axes[2]),
        ) else {
            return PhaselockCastResult::InvalidInput;
        };
        let tan_half_fov = tan_f64((vertical_fov_deg * 0.5).to_radians());
        if !(tan_half_fov.is_finite() && tan_half_fov > 0.0) {
            return PhaselockCastResult::InvalidInput;
        }
        if self.is_active() {
            return PhaselockCastResult::AlreadyActive;
        }
        if self.fizzle_remaining > 0.0 {
            return PhaselockCastResult::Fizzling { remaining: self.fizzle_remaining };
        }
        if self.cooldown_remaining > 0.0 {
            return PhaselockCastResult::OnCooldown { remaining: self.cooldown_remaining };
        }

        let range = f64::from(self.range);
        let eye_d = [f64::from(eye[0]), f64::from(eye[1]), f64::from(eye[2])];
        let wall_dist = world_hit_point.filter(|p| vec3_finite(*p)).map(|hit| {
            let dx = f64::from(hit[0]) - eye_d[0];
            let dy = f64::from(hit[1]) - eye_d[1];
            let dz = f64::from(hit[2]) - eye_d[2];
            sqrt_f64(dx * dx + dy * dy + dz * dz)
        });

        let auto_aim = phaselock_auto_aim();
        let mut projected: Vec<PhaselockAimCandidate> = Vec::with_capacity(targets.len());
        let mut candidate_meta: Vec<(usize, [f32; 3])> = Vec::with_capacity(targets.len());

        for (idx, target) in targets.iter().enumerate() {
            if !target.alive || !target.hostile || !target.line_of_sight || !vec3_finite(target.position) {
                continue;
            }
            let radius = if target.radius.is_finite() && target.radius > 0.0 {
                f64::from(target.radius)
            } else {
                0.0
            };
            let aim_z_off = if target.aim_z_offset.is_finite() {
                f64::from(target.aim_z_offset)
            } else {
                0.0
            };
            let to = [
                f64::from(target.position[0]) - eye_d[0],
                f64::from(target.position[1]) - eye_d[1],
                f64::from(target.position[2]) + aim_z_off - eye_d[2],
            ];
            let dist = sqrt_f64(dot3(to, to));
            if !(dist.is_finite() && dist > 1e-3 && dist <= range) {
                continue;
            }
            if let Some(wd) = wall_dist
                && dist > wd + radius.max(32.0)
            {
                continue;
            }
            let depth = dot3(to, fwd);
            if !(depth.is_finite() && depth > 0.0) {
                continue;
            }
            let denom = depth * tan_half_fov;
            if !(denom.is_finite() && denom > 1e-6) {
                continue;
            }
            let x = dot3(to, right) / denom;
            let y = dot3(to, up) / denom;
            projected.push(PhaselockAimCandidate::new(true, x, y, depth, radius, true));
            candidate_meta.push((idx, target.position));
        }

        if let Some(best_i) = phaselock::pick_target(&auto_aim, &projected, tan_half_fov) {
            let (target_index, pos) = candidate_meta[best_i];
            let orb_position = [pos[0], pos[1], pos[2] + PHASELOCK_LIFT_HEIGHT_UU];
            self.active_remaining = self.duration;
            self.cooldown_remaining = 0.0;
            self.fizzle_remaining = 0.0;
            self.orb_position = Some(orb_position);
            self.locked_target_index = Some(target_index);
            return PhaselockCastResult::LockedEnemy { target_index, orb_position };
        }

        // No valid unobstructed hostile enemy in view: authentic BL2 `FizzleOut` (`ReleaseBufferTime = 1.0 s`).
        // No orb spawned; cooldown pool starts at full `cooldown` (13.0 s), drains at 1.0 /s for 1.0 s, then snaps
        // immediately back to 0.0 (`EndSkill`).
        self.active_remaining = 0.0;
        self.orb_position = None;
        self.locked_target_index = None;
        self.fizzle_remaining = PHASELOCK_RELEASE_BUFFER_SECONDS;
        self.cooldown_remaining = self.cooldown;
        PhaselockCastResult::NoTarget
    }

    /// Advances active Phaselock duration, `FizzleOut` (`ReleaseBufferTime`), and cooldown timers by `dt` s.
    pub fn step(&mut self, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        if self.active_remaining > 0.0 {
            self.active_remaining -= dt;
            if self.active_remaining <= 0.0 {
                let overflow = -self.active_remaining;
                self.active_remaining = 0.0;
                self.orb_position = None;
                self.locked_target_index = None;
                self.cooldown_remaining = (self.cooldown - overflow).max(0.0);
            }
        } else if self.fizzle_remaining > 0.0 {
            self.fizzle_remaining -= dt;
            if self.fizzle_remaining <= 1e-5 {
                self.fizzle_remaining = 0.0;
                self.cooldown_remaining = 0.0;
            } else {
                self.cooldown_remaining = (self.cooldown_remaining - dt).max(0.0);
            }
        } else if self.cooldown_remaining > 0.0 {
            self.cooldown_remaining = (self.cooldown_remaining - dt).max(0.0);
        }
    }

    /// Cancels an active Phaselock early and starts its cooldown immediately (e.g. on player down/respawn).
    pub fn cancel(&mut self) {
        if self.is_active() {
            self.active_remaining = 0.0;
            self.orb_position = None;
            self.locked_target_index = None;
            self.fizzle_remaining = 0.0;
            self.cooldown_remaining = self.cooldown;
        }
    }

    /// Compact HUD label for fallback non-Scaleform overlay (`"Phaselock READY"`, `"Phaselock ACTIVE (4.2s)"`,
    /// or `"Phaselock CD (12.5s)"` — never `"NO TARGET"`).
    pub fn hud_label(&self) -> String {
        if self.is_active() {
            format!("Phaselock ACTIVE ({}s)", fmt_f(f64::from(self.active_remaining), 1))
        } else if self.cooldown_remaining > 0.0 {
            format!("Phaselock CD ({}s)", fmt_f(f64::from(self.cooldown_remaining), 1))
        } else {
            "Phaselock READY".to_string()
        }
    }

    /// Converts current controller state into [`PhaselockHudState`] for [`crate::sim::HudSnapshot`].
    pub fn to_hud_state(&self) -> PhaselockHudState {
        let mut hud = PhaselockHudState::default();
        hud.active_target = self
            .locked_target_index
            .map(|idx| format!("target#{idx}"));
        hud.state_name = Some(if self.is_active() {
            "Active".to_string()
        } else if self.is_fizzling() {
            "Fizzled".to_string()
        } else if self.is_on_cooldown() {
            "Cooldown".to_string()
        } else {
            "Ready".to_string()
        });
        hud.lifted = self.is_active();
        hud.on_cooldown = self.is_on_cooldown();
        hud.duration_seconds = if self.is_active() { Some(self.active_remaining) } else { None };
        hud.cooldown_remaining = if self.is_on_cooldown() { Some(self.cooldown_remaining) } else { None };
        hud.cooldown_max = Some(self.cooldown);
        hud
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Equipped Non-Weapon Gear Combat Stats, Shield Special Helpers & Badass Rank Profile (Lane WD6; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Default blast radius (UU) when an equipped grenade card omits a radius row or no grenade mod is equipped
/// (host stand-in, **UNVERIFIED** in the running game).
pub const DEFAULT_GRENADE_BLAST_RADIUS_UU: f32 = 450.0;

/// Default grenade fuse time (seconds) when an equipped grenade card omits a fuse row or no grenade mod is equipped
/// (host stand-in, **UNVERIFIED** in the running game).
pub const DEFAULT_GRENADE_FUSE_TIME_S: f32 = 1.6;

/// Default Nova shield blast radius (UU) when a Nova shield omits an explicit radius row
/// (host stand-in, **UNVERIFIED** in the running game).
pub const DEFAULT_SHIELD_NOVA_RADIUS_UU: f32 = 550.0;

/// Diminishing-returns exponent used by [`BadassRankProfile::spend_token`] (`percent_gain = (tokens as f32).powf(0.75)`;
/// host stand-in curve, **UNVERIFIED** in the running game).
pub const BADASS_DIMINISHING_RETURNS_EXPONENT: f64 = 0.75;

/// Finite clamping guardrails for aggregated gear and Badass Rank stats (**UNVERIFIED** host guardrails).
const MAX_SHIELD_CAPACITY: f32 = 100_000_000.0;
const MAX_SHIELD_RECHARGE_RATE: f32 = 100_000_000.0;
const MAX_SHIELD_RECHARGE_DELAY_S: f32 = 60.0;
const MAX_GEAR_DAMAGE: f32 = 100_000_000.0;
const MAX_BLAST_RADIUS_UU: f32 = 5_000.0;
const MIN_BLAST_RADIUS_UU: f32 = 50.0;
const MAX_GRENADE_FUSE_TIME_S: f32 = 15.0;
const MAX_ABSORB_CHANCE: f32 = 0.95;
/// Default Booster shield drop chance on shield hit (host stand-in, **UNVERIFIED** in the running game).
pub const DEFAULT_BOOSTER_DROP_CHANCE: f32 = 0.25;
/// Default Booster shield restore fraction of capacity (~20%; host stand-in, **UNVERIFIED** in the running game).
pub const DEFAULT_BOOSTER_RESTORE_FRACTION: f32 = 0.20;
/// Default Booster shield drop throttle cooldown in seconds so bullet hoses never flood pickups
/// (host stand-in, **UNVERIFIED** in the running game).
pub const DEFAULT_BOOSTER_COOLDOWN_S: f32 = 1.5;
const MAX_BOOSTER_DROP_CHANCE: f32 = 0.95;
const MAX_BOOSTER_RESTORE_FRACTION: f32 = 1.0;
const MAX_BOOSTER_COOLDOWN_S: f32 = 30.0;
const MIN_GEAR_BONUS_FRACTION: f32 = -0.95;
const MAX_GEAR_BONUS_FRACTION: f32 = 10.0;
const MAX_FLAT_HEALTH_BONUS: f32 = 10_000_000.0;
const MAX_BADASS_STAT_PCT: f32 = 500.0;
const MAX_BADASS_BONUS_FRACTION: f32 = MAX_BADASS_STAT_PCT / 100.0;
const AMP_FULL_SHIELD_EPS: f32 = 1e-4;

fn sanitize_non_neg_f32(value: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, max)
    } else {
        0.0
    }
}

fn sanitize_signed_f32(value: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        0.0
    }
}

/// Normalizes a raw element tag or card keyword into a display element name (`"Incendiary"`, `"Shock"`,
/// `"Corrosive"`, `"Slag"`, `"Explosive"`).
fn pretty_gear_element_name(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "none" || lower == "non" || lower == "normal" {
        return None;
    }
    if lower.contains("shock") || lower.contains("electric") || lower.contains("electrocute") || lower.contains("tesla")
    {
        Some("Shock")
    } else if lower.contains("fire")
        || lower.contains("incind")
        || lower.contains("incend")
        || lower.contains("burn")
        || lower.contains("flame")
        || lower.contains("inflammable")
    {
        Some("Incendiary")
    } else if lower.contains("corros") || lower.contains("acid") || lower.contains("alkaline") {
        Some("Corrosive")
    } else if lower.contains("slag") {
        Some("Slag")
    } else if lower.contains("explos") || lower.contains("blast") {
        Some("Explosive")
    } else {
        None
    }
}

/// Special shield archetype triggered at runtime (Nova on break, Spike on melee hit, Amp on full-shield shot,
/// Roid melee bonus while depleted, Absorb bullet chance; host stand-in, **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ShieldSpecialKind {
    #[default]
    None,
    Nova {
        damage: f32,
        radius_uu: f32,
        element_name: String,
    },
    Spike {
        damage: f32,
        element_name: String,
    },
    Amp {
        amp_damage: f32,
        amp_drain: f32,
    },
    Roid {
        melee_bonus: f32,
    },
    Absorb {
        absorb_chance: f32,
    },
    Booster {
        drop_chance: f32,
        restore_fraction: f32,
        cooldown_s: f32,
    },
}

impl ShieldSpecialKind {
    /// Returns a finite, bounds-clamped copy of this shield special.
    pub fn sanitized(&self) -> Self {
        match self {
            ShieldSpecialKind::None => ShieldSpecialKind::None,
            ShieldSpecialKind::Nova { damage, radius_uu, element_name } => ShieldSpecialKind::Nova {
                damage: sanitize_non_neg_f32(*damage, MAX_GEAR_DAMAGE),
                radius_uu: sanitize_non_neg_f32(*radius_uu, MAX_BLAST_RADIUS_UU),
                element_name: element_name.trim().to_string(),
            },
            ShieldSpecialKind::Spike { damage, element_name } => ShieldSpecialKind::Spike {
                damage: sanitize_non_neg_f32(*damage, MAX_GEAR_DAMAGE),
                element_name: element_name.trim().to_string(),
            },
            ShieldSpecialKind::Amp { amp_damage, amp_drain } => ShieldSpecialKind::Amp {
                amp_damage: sanitize_non_neg_f32(*amp_damage, MAX_GEAR_DAMAGE),
                amp_drain: sanitize_non_neg_f32(*amp_drain, MAX_SHIELD_CAPACITY),
            },
            ShieldSpecialKind::Roid { melee_bonus } => ShieldSpecialKind::Roid {
                melee_bonus: sanitize_non_neg_f32(*melee_bonus, MAX_GEAR_DAMAGE),
            },
            ShieldSpecialKind::Absorb { absorb_chance } => ShieldSpecialKind::Absorb {
                absorb_chance: sanitize_non_neg_f32(*absorb_chance, MAX_ABSORB_CHANCE),
            },
            ShieldSpecialKind::Booster {
                drop_chance,
                restore_fraction,
                cooldown_s,
            } => ShieldSpecialKind::Booster {
                drop_chance: sanitize_non_neg_f32(*drop_chance, MAX_BOOSTER_DROP_CHANCE),
                restore_fraction: sanitize_non_neg_f32(*restore_fraction, MAX_BOOSTER_RESTORE_FRACTION),
                cooldown_s: sanitize_non_neg_f32(*cooldown_s, MAX_BOOSTER_COOLDOWN_S),
            },
        }
    }
}

/// Live combat stats extracted from the player's equipped Shield card (empty shield -> `capacity = 0.0`;
/// host stand-in, **UNVERIFIED** in the running game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EquippedShieldStats {
    pub capacity: f32,
    pub recharge_rate: f32,
    pub recharge_delay_s: f32,
    pub elemental_resist_name: Option<String>,
    pub special: ShieldSpecialKind,
}

impl EquippedShieldStats {
    /// Returns a finite, bounds-clamped copy of these shield stats.
    pub fn sanitized(&self) -> Self {
        Self {
            capacity: sanitize_non_neg_f32(self.capacity, MAX_SHIELD_CAPACITY),
            recharge_rate: sanitize_non_neg_f32(self.recharge_rate, MAX_SHIELD_RECHARGE_RATE),
            recharge_delay_s: sanitize_non_neg_f32(self.recharge_delay_s, MAX_SHIELD_RECHARGE_DELAY_S),
            elemental_resist_name: self
                .elemental_resist_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            special: self.special.sanitized(),
        }
    }

    /// Projects this shield's [`ShieldSpecialKind`] into a finite-safe [`crate::stats::ShieldArchetype`]
    /// (**UNVERIFIED** host stand-in; `armed` initializes the Nova arm state).
    pub fn to_shield_archetype(&self, armed: bool) -> crate::stats::ShieldArchetype {
        let parse_elem = |name: &str| {
            let lower = name.trim().to_ascii_lowercase();
            if lower.contains("fire") || lower.contains("incend") {
                crate::stats::StatElement::Fire
            } else if lower.contains("shock") || lower.contains("elect") {
                crate::stats::StatElement::Shock
            } else if lower.contains("corros") || lower.contains("acid") {
                crate::stats::StatElement::Corrosive
            } else if lower.contains("slag") {
                crate::stats::StatElement::Slag
            } else if lower.contains("explos") || lower.contains("blast") {
                crate::stats::StatElement::Explosive
            } else {
                crate::stats::StatElement::Kinetic
            }
        };
        match &self.special {
            ShieldSpecialKind::Amp { amp_damage, amp_drain } => {
                crate::stats::ShieldArchetype::Amp {
                    amp_damage: *amp_damage,
                    amp_drain: *amp_drain,
                }
            }
            ShieldSpecialKind::Nova {
                damage,
                radius_uu,
                element_name,
            } => crate::stats::ShieldArchetype::Nova {
                element: parse_elem(element_name),
                nova_damage: *damage,
                nova_radius_uu: *radius_uu,
                armed,
            },
            ShieldSpecialKind::Spike {
                damage,
                element_name,
            } => crate::stats::ShieldArchetype::Spike {
                element: parse_elem(element_name),
                spike_damage: *damage,
            },
            ShieldSpecialKind::Booster {
                drop_chance,
                restore_fraction,
                ..
            } => crate::stats::ShieldArchetype::Booster {
                drop_chance: *drop_chance,
                restore_frac: *restore_fraction,
            },
            ShieldSpecialKind::None
            | ShieldSpecialKind::Roid { .. }
            | ShieldSpecialKind::Absorb { .. } => crate::stats::ShieldArchetype::Standard,
        }
        .sanitized()
    }
}

/// Live combat stats extracted from the player's equipped Grenade Mod card (host stand-in,
/// **UNVERIFIED** in the running game).
#[derive(Debug, Clone, PartialEq)]
pub struct EquippedGrenadeStats {
    pub damage: f32,
    pub blast_radius_uu: f32,
    pub fuse_time_s: f32,
    pub element_name: String,
    pub delivery_tag: String,
    pub max_grenades_bonus: u8,
}

impl Default for EquippedGrenadeStats {
    fn default() -> Self {
        Self {
            damage: 0.0,
            blast_radius_uu: DEFAULT_GRENADE_BLAST_RADIUS_UU,
            fuse_time_s: DEFAULT_GRENADE_FUSE_TIME_S,
            element_name: "Explosive".to_string(),
            delivery_tag: "Lobbed".to_string(),
            max_grenades_bonus: 0,
        }
    }
}

impl EquippedGrenadeStats {
    /// Returns a finite, bounds-clamped copy of these grenade stats.
    pub fn sanitized(&self) -> Self {
        let radius = if self.blast_radius_uu.is_finite() && self.blast_radius_uu > 0.0 {
            self.blast_radius_uu.clamp(MIN_BLAST_RADIUS_UU, MAX_BLAST_RADIUS_UU)
        } else {
            DEFAULT_GRENADE_BLAST_RADIUS_UU
        };
        let fuse = if self.fuse_time_s.is_finite() && self.fuse_time_s >= 0.0 {
            self.fuse_time_s.clamp(0.0, MAX_GRENADE_FUSE_TIME_S)
        } else {
            DEFAULT_GRENADE_FUSE_TIME_S
        };
        let element_name = if self.element_name.trim().is_empty() {
            "Explosive".to_string()
        } else {
            self.element_name.trim().to_string()
        };
        let delivery_tag = if self.delivery_tag.trim().is_empty() {
            "Lobbed".to_string()
        } else {
            self.delivery_tag.trim().to_string()
        };
        Self {
            damage: sanitize_non_neg_f32(self.damage, MAX_GEAR_DAMAGE),
            blast_radius_uu: radius,
            fuse_time_s: fuse,
            element_name,
            delivery_tag,
            max_grenades_bonus: self.max_grenades_bonus,
        }
    }
}

/// Live aggregated combat stats across all 4 non-weapon gear slots (Shield, Grenade Mod, Class Mod, Relic),
/// optionally combined with a [`BadassRankProfile`] via [`Self::with_badass_rank`]
/// (host stand-in aggregation, **UNVERIFIED** in the running game).
///
/// All `*_bonus` fields are additive fractional bonuses (e.g. `0.18` = `+18%`, neutral = `0.0`), except
/// `max_health_flat_bonus` which captures flat HP modifiers from Adaptive/Turtle shields (`+45`, `-60`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EquippedGearCombatStats {
    pub shield: EquippedShieldStats,
    pub grenade: EquippedGrenadeStats,
    pub gun_damage_bonus: f32,
    pub fire_rate_bonus: f32,
    pub reload_speed_bonus: f32,
    pub cooldown_rate_bonus: f32,
    pub max_health_bonus: f32,
    pub max_health_flat_bonus: f32,
    pub melee_damage_bonus: f32,
    pub elemental_damage_bonus: f32,
    pub elemental_effect_chance_bonus: f32,
    pub critical_damage_bonus: f32,
    pub ammo_pool_bonus: f32,
    pub class_mod_skill_bonuses: Vec<(String, u8)>,
}

/// Borrowed view over either [`GearItem`] or [`InventoryItemCardView`] so both live inventory items and snapshot
/// overlay cards share one deterministic parser.
struct GearCardRowRef<'a> {
    key: &'a str,
    label: &'a str,
    value: f32,
    display: &'a str,
}

struct GearCardRef<'a> {
    title: &'a str,
    manufacturer: &'a str,
    element: Option<&'a str>,
    flavor: Option<&'a str>,
    fun_stats_markup: Option<&'a str>,
    stats: Vec<GearCardRowRef<'a>>,
}

impl<'a> GearCardRef<'a> {
    fn from_gear_item(item: &'a GearItem) -> Self {
        Self {
            title: item.title.as_str(),
            manufacturer: item.manufacturer.as_str(),
            element: item.element.as_deref(),
            flavor: item.flavor.as_deref(),
            fun_stats_markup: item.fun_stats_markup.as_deref(),
            stats: item
                .stats
                .iter()
                .map(|r| GearCardRowRef {
                    key: r.key.as_str(),
                    label: r.label.as_str(),
                    value: r.value,
                    display: r.display.as_str(),
                })
                .collect(),
        }
    }

    fn from_card_view(view: &'a InventoryItemCardView) -> Self {
        Self {
            title: view.title.as_str(),
            manufacturer: view.manufacturer.as_str(),
            element: view.element.as_deref(),
            flavor: view.flavor.as_deref(),
            fun_stats_markup: view.fun_stats_markup.as_deref(),
            stats: view
                .stats
                .iter()
                .map(|r| GearCardRowRef {
                    key: r.key.as_str(),
                    label: r.label.as_str(),
                    value: r.value,
                    display: r.display.as_str(),
                })
                .collect(),
        }
    }
}

fn parse_percent_row_fraction(value: f32, display: &str) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let frac = if display.contains('%') || value.abs() > 2.0 {
        value / 100.0
    } else {
        value
    };
    sanitize_signed_f32(frac, MIN_GEAR_BONUS_FRACTION, MAX_GEAR_BONUS_FRACTION)
}

fn parse_positive_u8_bonus(display: &str, value: f32) -> u8 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let cleaned = display.trim().trim_start_matches('+').trim();
    if !cleaned.contains('%')
        && let Ok(parsed) = cleaned.parse::<u8>()
        && parsed > 0
    {
        return parsed;
    }
    if value >= 0.5 {
        (value.round() as i64).clamp(1, i64::from(u8::MAX)) as u8
    } else {
        0
    }
}

fn parse_class_mod_skill_name(label: &str) -> Option<&str> {
    let trimmed = label.trim();
    const SUFFIX: &str = " skill";
    if trimmed.len() <= SUFFIX.len() {
        return None;
    }
    let split = trimmed.len() - SUFFIX.len();
    if !trimmed.is_char_boundary(split) {
        return None;
    }
    if trimmed[split..].eq_ignore_ascii_case(SUFFIX) {
        let name = trimmed[..split].trim();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn detect_grenade_delivery_tag(card: &GearCardRef<'_>) -> String {
    let combined = format!(
        "{} {} {}",
        card.title,
        card.flavor.unwrap_or(""),
        card.fun_stats_markup.unwrap_or("")
    )
    .to_ascii_lowercase();
    if combined.contains("longbow") {
        "Longbow".to_string()
    } else if combined.contains("homing") {
        "Homing".to_string()
    } else if combined.contains("rubberized") {
        "Rubberized".to_string()
    } else if combined.contains("sticky") {
        "Sticky".to_string()
    } else {
        "Lobbed".to_string()
    }
}

fn detect_grenade_element_name(card: &GearCardRef<'_>) -> String {
    if let Some(elem) = card.element.and_then(pretty_gear_element_name) {
        return elem.to_string();
    }
    if let Some(elem) = pretty_gear_element_name(card.title) {
        return elem.to_string();
    }
    if let Some(elem) = card.flavor.and_then(pretty_gear_element_name) {
        return elem.to_string();
    }
    if card.manufacturer.trim().eq_ignore_ascii_case("Maliwan") {
        "Shock".to_string()
    } else {
        "Explosive".to_string()
    }
}

fn detect_shield_resist_name(card: &GearCardRef<'_>, special_is_elemental: bool) -> Option<String> {
    let combined = format!("{} {}", card.title, card.flavor.unwrap_or("")).to_ascii_lowercase();
    if combined.contains("adaptive")
        || (card.manufacturer.trim().eq_ignore_ascii_case("Anshin") && combined.contains("elemental resistance"))
    {
        return Some("Adaptive".to_string());
    }
    if combined.contains("grounded") {
        return Some("Shock".to_string());
    }
    if combined.contains("inflammable") {
        return Some("Incendiary".to_string());
    }
    if combined.contains("alkaline") {
        return Some("Corrosive".to_string());
    }
    if combined.contains("blast proof") || combined.contains("blastproof") {
        return Some("Explosive".to_string());
    }
    let has_resist_cue = combined.contains("resist") || combined.contains("immun");
    if has_resist_cue {
        if let Some(elem) = card
            .element
            .and_then(pretty_gear_element_name)
            .or_else(|| pretty_gear_element_name(&combined))
        {
            return Some(elem.to_string());
        }
    }
    if !special_is_elemental
        && let Some(elem) = card.element.and_then(pretty_gear_element_name)
    {
        return Some(elem.to_string());
    }
    None
}

fn parse_shield_card(card: &GearCardRef<'_>, out: &mut EquippedGearCombatStats) {
    let mut capacity = 0.0_f32;
    let mut recharge_rate = 0.0_f32;
    let mut recharge_delay_s = 0.0_f32;

    let mut amp_damage: Option<f32> = None;
    let mut amp_drain: Option<f32> = None;
    let mut nova_damage: Option<f32> = None;
    let mut nova_radius: Option<f32> = None;
    let mut spike_damage: Option<f32> = None;
    let mut roid_melee: Option<f32> = None;
    let mut absorb_chance: Option<f32> = None;
    let mut booster_chance: Option<f32> = None;

    for row in &card.stats {
        let key = row.key.trim().to_ascii_lowercase();
        let label = row.label.trim().to_ascii_lowercase();
        if key == "capacity" || key == "shieldcapacity" || label == "capacity" || label == "shield capacity" {
            capacity = sanitize_non_neg_f32(row.value, MAX_SHIELD_CAPACITY);
        } else if key == "rechargerate" || label == "recharge rate" {
            recharge_rate = sanitize_non_neg_f32(row.value, MAX_SHIELD_RECHARGE_RATE);
        } else if key == "rechargedelay" || label == "recharge delay" {
            recharge_delay_s = sanitize_non_neg_f32(row.value, MAX_SHIELD_RECHARGE_DELAY_S);
        } else if key.contains("maxhealth") || label.contains("max health") {
            if row.display.contains('%') {
                out.max_health_bonus = sanitize_signed_f32(
                    out.max_health_bonus + parse_percent_row_fraction(row.value, row.display),
                    MIN_GEAR_BONUS_FRACTION,
                    MAX_GEAR_BONUS_FRACTION,
                );
            } else {
                out.max_health_flat_bonus = sanitize_signed_f32(
                    out.max_health_flat_bonus
                        + sanitize_signed_f32(
                            row.value,
                            -MAX_FLAT_HEALTH_BONUS,
                            MAX_FLAT_HEALTH_BONUS,
                        ),
                    -MAX_FLAT_HEALTH_BONUS,
                    MAX_FLAT_HEALTH_BONUS,
                );
            }
        } else if key.contains("ampdrain") || label.contains("amp shot drain") || label.contains("amp drain") {
            amp_drain = Some(sanitize_non_neg_f32(row.value, MAX_SHIELD_CAPACITY));
        } else if key.contains("ampdamage") || label.contains("amp shot damage") || label.contains("amp damage") {
            amp_damage = Some(sanitize_non_neg_f32(row.value, MAX_GEAR_DAMAGE));
        } else if key.contains("novaradius") || label.contains("nova radius") {
            nova_radius = Some(sanitize_non_neg_f32(row.value, MAX_BLAST_RADIUS_UU));
        } else if key.contains("novadamage") || label.contains("nova damage") {
            nova_damage = Some(sanitize_non_neg_f32(row.value, MAX_GEAR_DAMAGE));
        } else if key.contains("spikedamage") || label.contains("spike damage") {
            spike_damage = Some(sanitize_non_neg_f32(row.value, MAX_GEAR_DAMAGE));
        } else if key.contains("roiddamage")
            || label.contains("roid damage")
            || key.contains("meleedamage")
            || label.contains("melee damage")
        {
            roid_melee = Some(sanitize_non_neg_f32(row.value, MAX_GEAR_DAMAGE));
        } else if key.contains("absorbchance") || label.contains("absorb chance") {
            let frac = if !row.value.is_finite() {
                0.0
            } else if row.display.contains('%') || row.value > 1.0 {
                row.value / 100.0
            } else {
                row.value
            };
            absorb_chance = Some(sanitize_non_neg_f32(frac, MAX_ABSORB_CHANCE));
        } else if key.contains("boosterchance")
            || key.contains("shieldbooster")
            || label.contains("booster chance")
            || label.contains("shield booster")
        {
            let frac = if !row.value.is_finite() {
                0.0
            } else if row.display.contains('%') || row.value > 1.0 {
                row.value / 100.0
            } else {
                row.value
            };
            booster_chance = Some(sanitize_non_neg_f32(frac, MAX_BOOSTER_DROP_CHANCE));
        }
    }

    let combined = format!(
        "{} {} {}",
        card.title,
        card.flavor.unwrap_or(""),
        card.fun_stats_markup.unwrap_or("")
    )
    .to_ascii_lowercase();
    let card_elem = card
        .element
        .and_then(pretty_gear_element_name)
        .or_else(|| pretty_gear_element_name(&combined));

    let special = if let Some(dmg) = amp_damage.filter(|&d| d > 0.0) {
        ShieldSpecialKind::Amp {
            amp_damage: dmg,
            amp_drain: amp_drain.unwrap_or(0.0),
        }
    } else if let Some(dmg) = nova_damage.filter(|&d| d > 0.0) {
        let radius_uu = nova_radius
            .filter(|&r| r >= MIN_BLAST_RADIUS_UU)
            .unwrap_or(DEFAULT_SHIELD_NOVA_RADIUS_UU);
        ShieldSpecialKind::Nova {
            damage: dmg,
            radius_uu,
            element_name: card_elem.unwrap_or("Shock").to_string(),
        }
    } else if let Some(dmg) = spike_damage.filter(|&d| d > 0.0) {
        ShieldSpecialKind::Spike {
            damage: dmg,
            element_name: card_elem.unwrap_or("Corrosive").to_string(),
        }
    } else if let Some(bonus) = roid_melee.filter(|&b| b > 0.0) {
        ShieldSpecialKind::Roid { melee_bonus: bonus }
    } else if let Some(chance) = absorb_chance.filter(|&c| c > 0.0) {
        ShieldSpecialKind::Absorb { absorb_chance: chance }
    } else if let Some(chance) = booster_chance.filter(|&c| c > 0.0) {
        ShieldSpecialKind::Booster {
            drop_chance: chance,
            restore_fraction: DEFAULT_BOOSTER_RESTORE_FRACTION,
            cooldown_s: DEFAULT_BOOSTER_COOLDOWN_S,
        }
    } else if combined.contains("nova") {
        ShieldSpecialKind::Nova {
            damage: sanitize_non_neg_f32(capacity * 0.75, MAX_GEAR_DAMAGE),
            radius_uu: DEFAULT_SHIELD_NOVA_RADIUS_UU,
            element_name: card_elem.unwrap_or("Shock").to_string(),
        }
    } else if combined.contains("spike") {
        ShieldSpecialKind::Spike {
            damage: sanitize_non_neg_f32(capacity * 0.35, MAX_GEAR_DAMAGE),
            element_name: card_elem.unwrap_or("Corrosive").to_string(),
        }
    } else if combined.contains("amp") {
        ShieldSpecialKind::Amp {
            amp_damage: sanitize_non_neg_f32(capacity * 0.40, MAX_GEAR_DAMAGE),
            amp_drain: sanitize_non_neg_f32(capacity * 0.20, MAX_SHIELD_CAPACITY),
        }
    } else if combined.contains("roid") || combined.contains("maylay") {
        ShieldSpecialKind::Roid {
            melee_bonus: sanitize_non_neg_f32(capacity * 0.50, MAX_GEAR_DAMAGE),
        }
    } else if combined.contains("absorb") {
        ShieldSpecialKind::Absorb { absorb_chance: 0.20 }
    } else if combined.contains("booster") {
        ShieldSpecialKind::Booster {
            drop_chance: DEFAULT_BOOSTER_DROP_CHANCE,
            restore_fraction: DEFAULT_BOOSTER_RESTORE_FRACTION,
            cooldown_s: DEFAULT_BOOSTER_COOLDOWN_S,
        }
    } else {
        ShieldSpecialKind::None
    };

    let special_is_elemental = matches!(
        special,
        ShieldSpecialKind::Nova { .. } | ShieldSpecialKind::Spike { .. }
    );
    let elemental_resist_name = detect_shield_resist_name(card, special_is_elemental);

    out.shield = EquippedShieldStats {
        capacity,
        recharge_rate,
        recharge_delay_s,
        elemental_resist_name,
        special,
    }
    .sanitized();
}

fn parse_grenade_card(card: &GearCardRef<'_>, out: &mut EquippedGearCombatStats) {
    let mut damage = 0.0_f32;
    let mut blast_radius_uu = DEFAULT_GRENADE_BLAST_RADIUS_UU;
    let mut fuse_time_s = DEFAULT_GRENADE_FUSE_TIME_S;
    let mut max_grenades_bonus = 0u8;

    for row in &card.stats {
        let key = row.key.trim().to_ascii_lowercase();
        let label = row.label.trim().to_ascii_lowercase();
        if key == "damage" || key == "grenadedamage" || label == "grenade damage" || label == "damage" {
            damage = sanitize_non_neg_f32(row.value, MAX_GEAR_DAMAGE);
        } else if key == "blastradius" || label.contains("blast radius") {
            if row.value.is_finite() && row.value > 0.0 {
                blast_radius_uu = row.value.clamp(MIN_BLAST_RADIUS_UU, MAX_BLAST_RADIUS_UU);
            }
        } else if key == "fusetime" || label.contains("fuse time") {
            if row.value.is_finite() && row.value >= 0.0 {
                fuse_time_s = row.value.clamp(0.0, MAX_GRENADE_FUSE_TIME_S);
            }
        } else if (key.contains("grenade") || label.contains("grenade"))
            && (key.contains("max")
                || key.contains("cap")
                || label.contains("max")
                || label.contains("capacity")
                || label.contains("count"))
            && !row.display.contains('%')
        {
            max_grenades_bonus = max_grenades_bonus.saturating_add(parse_positive_u8_bonus(row.display, row.value));
        }
    }

    out.grenade = EquippedGrenadeStats {
        damage,
        blast_radius_uu,
        fuse_time_s,
        element_name: detect_grenade_element_name(card),
        delivery_tag: detect_grenade_delivery_tag(card),
        max_grenades_bonus,
    }
    .sanitized();
}

fn accumulate_passive_gear_rows(card: &GearCardRef<'_>, is_class_mod: bool, out: &mut EquippedGearCombatStats) {
    for row in &card.stats {
        let key = row.key.trim().to_ascii_lowercase();
        let label = row.label.trim().to_ascii_lowercase();

        // 1. Class Mod skill rank bonuses (`"<SkillName> Skill"`, non-percent positive integer).
        if is_class_mod && !row.display.contains('%') {
            if let Some(skill_name) = parse_class_mod_skill_name(row.label) {
                let bonus = parse_positive_u8_bonus(row.display, row.value);
                if bonus > 0 {
                    if let Some((_, existing)) = out
                        .class_mod_skill_bonuses
                        .iter_mut()
                        .find(|(name, _)| name.eq_ignore_ascii_case(skill_name))
                    {
                        *existing = existing.saturating_add(bonus);
                    } else {
                        out.class_mod_skill_bonuses.push((skill_name.to_string(), bonus));
                    }
                }
                continue;
            }
        }

        // 2. Max Grenades capacity bonus (e.g. Stockpile Relic or Grenadier Class Mod).
        if (key.contains("grenade") || label.contains("grenade"))
            && (key.contains("max")
                || key.contains("cap")
                || label.contains("max")
                || label.contains("capacity")
                || label.contains("count"))
            && !row.display.contains('%')
        {
            out.grenade.max_grenades_bonus = out
                .grenade
                .max_grenades_bonus
                .saturating_add(parse_positive_u8_bonus(row.display, row.value));
            continue;
        }

        // 3. Passive percentage/flat stat bonuses (clamped after each accumulation to prevent INF - INF = NaN).
        if key.contains("cooldown") || label.contains("cooldown") || key.contains("actionskill") {
            out.cooldown_rate_bonus = sanitize_signed_f32(
                out.cooldown_rate_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key.contains("firerate") || label.contains("fire rate") || key.contains("fireinterval") {
            out.fire_rate_bonus = sanitize_signed_f32(
                out.fire_rate_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key.contains("reload") || label.contains("reload") {
            out.reload_speed_bonus = sanitize_signed_f32(
                out.reload_speed_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key.contains("crit") || label.contains("crit") {
            out.critical_damage_bonus = sanitize_signed_f32(
                out.critical_damage_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key.contains("melee") || label.contains("melee") {
            out.melee_damage_bonus = sanitize_signed_f32(
                out.melee_damage_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key.contains("maxhealth") || label.contains("max health") || key.contains("healthmax") {
            if row.display.contains('%') {
                out.max_health_bonus = sanitize_signed_f32(
                    out.max_health_bonus + parse_percent_row_fraction(row.value, row.display),
                    MIN_GEAR_BONUS_FRACTION,
                    MAX_GEAR_BONUS_FRACTION,
                );
            } else {
                out.max_health_flat_bonus = sanitize_signed_f32(
                    out.max_health_flat_bonus
                        + sanitize_signed_f32(
                            row.value,
                            -MAX_FLAT_HEALTH_BONUS,
                            MAX_FLAT_HEALTH_BONUS,
                        ),
                    -MAX_FLAT_HEALTH_BONUS,
                    MAX_FLAT_HEALTH_BONUS,
                );
            }
        } else if (key.contains("ammo") || label.contains("ammo") || label.contains("stockpile"))
            && !label.contains("grenade")
        {
            out.ammo_pool_bonus = sanitize_signed_f32(
                out.ammo_pool_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key == "elemental"
            || key.contains("elementalchance")
            || label.contains("elemental chance")
            || label.contains("elemental effect")
            || label.contains("status effect")
        {
            out.elemental_effect_chance_bonus = sanitize_signed_f32(
                out.elemental_effect_chance_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if (key.contains("elemental")
            || key.contains("firedamage")
            || key.contains("shockdamage")
            || key.contains("corrosivedamage")
            || key.contains("explosivedamage")
            || key.contains("slagdamage")
            || label.contains("elemental damage")
            || label.contains("incendiary")
            || label.contains("shock bonus")
            || label.contains("corrosive bonus")
            || label.contains("explosive bonus")
            || label.contains("slag bonus"))
            && !label.contains("resist")
        {
            out.elemental_damage_bonus = sanitize_signed_f32(
                out.elemental_damage_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if key.contains("grenadedamage") || label.contains("grenade damage") {
            let frac = parse_percent_row_fraction(row.value, row.display);
            if out.grenade.damage > 0.0 {
                let mult = (1.0 + frac).clamp(0.05, 1.0 + MAX_GEAR_BONUS_FRACTION);
                out.grenade.damage = sanitize_non_neg_f32(out.grenade.damage * mult, MAX_GEAR_DAMAGE);
            }
        } else if key.contains("weapondamage")
            || key.contains("gundamage")
            || label.contains("gun damage")
            || label.contains("weapon damage")
            || (label.contains("damage")
                && (label.contains("smg")
                    || label.contains("pistol")
                    || label.contains("shotgun")
                    || label.contains("rifle")
                    || label.contains("sniper")
                    || label.contains("launcher")))
        {
            out.gun_damage_bonus = sanitize_signed_f32(
                out.gun_damage_bonus + parse_percent_row_fraction(row.value, row.display),
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            );
        } else if (key == "capacity" || key == "shieldcapacity" || label.contains("shield capacity"))
            && out.shield.capacity > 0.0
        {
            let frac = parse_percent_row_fraction(row.value, row.display);
            let mult = (1.0 + frac).clamp(0.05, 1.0 + MAX_GEAR_BONUS_FRACTION);
            out.shield.capacity = sanitize_non_neg_f32(out.shield.capacity * mult, MAX_SHIELD_CAPACITY);
        } else if (key == "rechargerate" || label.contains("recharge rate")) && out.shield.recharge_rate > 0.0 {
            let frac = parse_percent_row_fraction(row.value, row.display);
            let mult = (1.0 + frac).clamp(0.05, 1.0 + MAX_GEAR_BONUS_FRACTION);
            out.shield.recharge_rate =
                sanitize_non_neg_f32(out.shield.recharge_rate * mult, MAX_SHIELD_RECHARGE_RATE);
        } else if (key == "rechargedelay" || label.contains("recharge delay")) && out.shield.recharge_delay_s > 0.0 {
            let frac = parse_percent_row_fraction(row.value, row.display);
            let mult = (1.0 + frac).clamp(0.1, 4.0);
            out.shield.recharge_delay_s =
                sanitize_non_neg_f32(out.shield.recharge_delay_s * mult, MAX_SHIELD_RECHARGE_DELAY_S);
        }
    }
}

impl EquippedGearCombatStats {
    fn from_card_refs(
        shield: Option<GearCardRef<'_>>,
        grenade: Option<GearCardRef<'_>>,
        class_mod: Option<GearCardRef<'_>>,
        relic: Option<GearCardRef<'_>>,
    ) -> Self {
        let mut out = Self::default();
        if let Some(card) = shield {
            parse_shield_card(&card, &mut out);
        }
        if let Some(card) = grenade {
            parse_grenade_card(&card, &mut out);
        }
        if let Some(card) = class_mod {
            accumulate_passive_gear_rows(&card, true, &mut out);
        }
        if let Some(card) = relic {
            accumulate_passive_gear_rows(&card, false, &mut out);
        }
        out.sanitized()
    }

    /// Deterministically parses live combat stats from the player's 4 equipped non-weapon gear slots
    /// (`[Shield, GrenadeMod, ClassMod, Relic]`, matching [`crate::inventory::InventoryState::equipped_gear`]).
    ///
    /// Empty slots resolve to safe finite defaults (e.g. empty shield -> `capacity = 0.0`; empty grenade slot ->
    /// Lobbed `fuse_time_s = 1.6`, `blast_radius_uu = 450.0`; starter Maliwan grenade cards without explicit
    /// radius/fuse/element default to Lobbed Shock `1.6 s` / `450 UU`). Host stand-in (**UNVERIFIED** in game).
    pub fn from_equipped_cards(equipped_gear: &[Option<GearItem>; 4]) -> Self {
        Self::from_equipped_slots(
            equipped_gear[GearSlotKind::Shield.index()].as_ref(),
            equipped_gear[GearSlotKind::GrenadeMod.index()].as_ref(),
            equipped_gear[GearSlotKind::ClassMod.index()].as_ref(),
            equipped_gear[GearSlotKind::Relic.index()].as_ref(),
        )
    }

    /// Deterministically parses live combat stats from individual equipped slot references (`Shield`, `GrenadeMod`,
    /// `ClassMod`, `Relic`; host stand-in, **UNVERIFIED** in game).
    pub fn from_equipped_slots(
        shield: Option<&GearItem>,
        grenade: Option<&GearItem>,
        class_mod: Option<&GearItem>,
        relic: Option<&GearItem>,
    ) -> Self {
        Self::from_card_refs(
            shield.map(GearCardRef::from_gear_item),
            grenade.map(GearCardRef::from_gear_item),
            class_mod.map(GearCardRef::from_gear_item),
            relic.map(GearCardRef::from_gear_item),
        )
    }

    /// Deterministically parses live combat stats from [`crate::inventory::InventoryOverlayView::equipped_gear`]
    /// card views (`[Shield, GrenadeMod, ClassMod, Relic]`; host stand-in, **UNVERIFIED** in game).
    pub fn from_equipped_card_views(equipped_gear: &[Option<InventoryItemCardView>; 4]) -> Self {
        Self::from_card_refs(
            equipped_gear[GearSlotKind::Shield.index()]
                .as_ref()
                .map(GearCardRef::from_card_view),
            equipped_gear[GearSlotKind::GrenadeMod.index()]
                .as_ref()
                .map(GearCardRef::from_card_view),
            equipped_gear[GearSlotKind::ClassMod.index()]
                .as_ref()
                .map(GearCardRef::from_card_view),
            equipped_gear[GearSlotKind::Relic.index()]
                .as_ref()
                .map(GearCardRef::from_card_view),
        )
    }

    /// Returns a finite, bounds-clamped copy of these aggregated gear combat stats.
    pub fn sanitized(&self) -> Self {
        Self {
            shield: self.shield.sanitized(),
            grenade: self.grenade.sanitized(),
            gun_damage_bonus: sanitize_signed_f32(
                self.gun_damage_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            fire_rate_bonus: sanitize_signed_f32(
                self.fire_rate_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            reload_speed_bonus: sanitize_signed_f32(
                self.reload_speed_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            cooldown_rate_bonus: sanitize_signed_f32(
                self.cooldown_rate_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            max_health_bonus: sanitize_signed_f32(
                self.max_health_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            max_health_flat_bonus: sanitize_signed_f32(
                self.max_health_flat_bonus,
                -MAX_FLAT_HEALTH_BONUS,
                MAX_FLAT_HEALTH_BONUS,
            ),
            melee_damage_bonus: sanitize_signed_f32(
                self.melee_damage_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            elemental_damage_bonus: sanitize_signed_f32(
                self.elemental_damage_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            elemental_effect_chance_bonus: sanitize_signed_f32(
                self.elemental_effect_chance_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            critical_damage_bonus: sanitize_signed_f32(
                self.critical_damage_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            ammo_pool_bonus: sanitize_signed_f32(
                self.ammo_pool_bonus,
                MIN_GEAR_BONUS_FRACTION,
                MAX_GEAR_BONUS_FRACTION,
            ),
            class_mod_skill_bonuses: self.class_mod_skill_bonuses.clone(),
        }
    }

    /// Combines these equipped gear combat stats with a [`BadassRankProfile`] (`0.0` bonus across all 14 stats
    /// whenever `!bar.enabled`; host stand-in, **UNVERIFIED** in the running game).
    pub fn with_badass_rank(&self, bar: &BadassRankProfile) -> EquippedGearCombatStats {
        let mut out = self.sanitized();
        if !bar.enabled {
            return out;
        }
        out.gun_damage_bonus += bar.effective_bonus_fraction(BadassStat::GunDamage);
        out.fire_rate_bonus += bar.effective_bonus_fraction(BadassStat::FireRate);
        out.reload_speed_bonus += bar.effective_bonus_fraction(BadassStat::ReloadSpeed);
        out.max_health_bonus += bar.effective_bonus_fraction(BadassStat::MaxHealth);
        out.elemental_effect_chance_bonus += bar.effective_bonus_fraction(BadassStat::ElementalEffectChance);
        out.elemental_damage_bonus += bar.effective_bonus_fraction(BadassStat::ElementalEffectDamage);
        out.melee_damage_bonus += bar.effective_bonus_fraction(BadassStat::MeleeDamage);
        out.critical_damage_bonus += bar.effective_bonus_fraction(BadassStat::CriticalDamage);

        let shield_cap_mult = 1.0 + bar.effective_bonus_fraction(BadassStat::ShieldCapacity);
        out.shield.capacity = sanitize_non_neg_f32(out.shield.capacity * shield_cap_mult, MAX_SHIELD_CAPACITY);

        let shield_rate_mult = 1.0 + bar.effective_bonus_fraction(BadassStat::ShieldRechargeRate);
        out.shield.recharge_rate =
            sanitize_non_neg_f32(out.shield.recharge_rate * shield_rate_mult, MAX_SHIELD_RECHARGE_RATE);

        let shield_delay_mult = bar.shield_recharge_delay_multiplier();
        out.shield.recharge_delay_s =
            sanitize_non_neg_f32(out.shield.recharge_delay_s * shield_delay_mult, MAX_SHIELD_RECHARGE_DELAY_S);

        let grenade_dmg_mult = 1.0 + bar.effective_bonus_fraction(BadassStat::GrenadeDamage);
        out.grenade.damage = sanitize_non_neg_f32(out.grenade.damage * grenade_dmg_mult, MAX_GEAR_DAMAGE);

        out.sanitized()
    }

    /// Computes effective max health from `base_max_health` applying fractional `max_health_bonus` plus flat
    /// `max_health_flat_bonus` (`>= 1.0`; host stand-in formula, **UNVERIFIED** in the running game).
    pub fn effective_max_health(&self, base_max_health: f32) -> f32 {
        let base = if base_max_health.is_finite() && base_max_health > 0.0 {
            base_max_health.min(MAX_FLAT_HEALTH_BONUS)
        } else {
            1.0
        };
        let pct = sanitize_signed_f32(
            self.max_health_bonus,
            MIN_GEAR_BONUS_FRACTION,
            MAX_GEAR_BONUS_FRACTION,
        );
        let flat = sanitize_signed_f32(
            self.max_health_flat_bonus,
            -MAX_FLAT_HEALTH_BONUS,
            MAX_FLAT_HEALTH_BONUS,
        );
        (base * (1.0 + pct) + flat).clamp(1.0, MAX_FLAT_HEALTH_BONUS)
    }

    /// Returns `true` when every scalar combat stat field (including shield and grenade fields)
    /// is finite (`!NaN && !Inf`).
    pub fn is_finite(&self) -> bool {
        let special_ok = match &self.shield.special {
            ShieldSpecialKind::None => true,
            ShieldSpecialKind::Nova {
                damage, radius_uu, ..
            } => damage.is_finite() && radius_uu.is_finite(),
            ShieldSpecialKind::Spike { damage, .. } => damage.is_finite(),
            ShieldSpecialKind::Amp {
                amp_damage,
                amp_drain,
            } => amp_damage.is_finite() && amp_drain.is_finite(),
            ShieldSpecialKind::Roid { melee_bonus } => melee_bonus.is_finite(),
            ShieldSpecialKind::Absorb { absorb_chance } => absorb_chance.is_finite(),
            ShieldSpecialKind::Booster {
                drop_chance,
                restore_fraction,
                cooldown_s,
            } => drop_chance.is_finite() && restore_fraction.is_finite() && cooldown_s.is_finite(),
        };
        special_ok
            && self.shield.capacity.is_finite()
            && self.shield.recharge_rate.is_finite()
            && self.shield.recharge_delay_s.is_finite()
            && self.grenade.damage.is_finite()
            && self.grenade.blast_radius_uu.is_finite()
            && self.grenade.fuse_time_s.is_finite()
            && self.gun_damage_bonus.is_finite()
            && self.fire_rate_bonus.is_finite()
            && self.reload_speed_bonus.is_finite()
            && self.cooldown_rate_bonus.is_finite()
            && self.max_health_bonus.is_finite()
            && self.max_health_flat_bonus.is_finite()
            && self.melee_damage_bonus.is_finite()
            && self.elemental_damage_bonus.is_finite()
            && self.elemental_effect_chance_bonus.is_finite()
            && self.critical_damage_bonus.is_finite()
            && self.ammo_pool_bonus.is_finite()
    }
}

/// All 14 Borderlands 2 Badass Rank stats modeled by [`BadassRankProfile`]
/// (host stand-in curve, **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BadassStat {
    GunDamage,
    FireRate,
    ReloadSpeed,
    ShieldCapacity,
    ShieldRechargeRate,
    MaxHealth,
    ElementalEffectChance,
    MeleeDamage,
    GrenadeDamage,
    CriticalDamage,
    ShieldRechargeDelay,
    GunAccuracy,
    RecoilReduction,
    ElementalEffectDamage,
}

impl BadassStat {
    /// All 14 Badass Rank stats in canonical profile order (first 10 match `ow_save::BADASS_STAT_COUNT`).
    pub const ALL: [BadassStat; 14] = [
        BadassStat::GunDamage,
        BadassStat::FireRate,
        BadassStat::ReloadSpeed,
        BadassStat::ShieldCapacity,
        BadassStat::ShieldRechargeRate,
        BadassStat::MaxHealth,
        BadassStat::ElementalEffectChance,
        BadassStat::MeleeDamage,
        BadassStat::GrenadeDamage,
        BadassStat::CriticalDamage,
        BadassStat::ShieldRechargeDelay,
        BadassStat::GunAccuracy,
        BadassStat::RecoilReduction,
        BadassStat::ElementalEffectDamage,
    ];

    /// Legacy 10-stat subset matching `ow_save::model::BADASS_STAT_COUNT` wire order.
    pub const LEGACY_ALL: [BadassStat; 10] = [
        BadassStat::GunDamage,
        BadassStat::FireRate,
        BadassStat::ReloadSpeed,
        BadassStat::ShieldCapacity,
        BadassStat::ShieldRechargeRate,
        BadassStat::MaxHealth,
        BadassStat::ElementalEffectChance,
        BadassStat::MeleeDamage,
        BadassStat::GrenadeDamage,
        BadassStat::CriticalDamage,
    ];

    /// Human-readable Badass Rank bonus stat label.
    pub const fn label(self) -> &'static str {
        match self {
            BadassStat::GunDamage => "Gun Damage",
            BadassStat::FireRate => "Fire Rate",
            BadassStat::ReloadSpeed => "Reload Speed",
            BadassStat::ShieldCapacity => "Shield Capacity",
            BadassStat::ShieldRechargeRate => "Shield Recharge Rate",
            BadassStat::MaxHealth => "Maximum Health",
            BadassStat::ElementalEffectChance => "Elemental Effect Chance",
            BadassStat::MeleeDamage => "Melee Damage",
            BadassStat::GrenadeDamage => "Grenade Damage",
            BadassStat::CriticalDamage => "Critical Hit Damage",
            BadassStat::ShieldRechargeDelay => "Shield Recharge Delay",
            BadassStat::GunAccuracy => "Gun Accuracy",
            BadassStat::RecoilReduction => "Recoil Reduction",
            BadassStat::ElementalEffectDamage => "Elemental Effect Damage",
        }
    }
}

/// Cumulative percentage bonuses (`0.0..=500.0`, where `1.0` means `+1.0%`) accrued across all 14
/// Borderlands 2 Badass Rank stats via [`BadassRankProfile::spend_token`]
/// (host stand-in curve, **UNVERIFIED** in the running game).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BadassStatTokens {
    pub gun_damage_pct: f32,
    pub fire_rate_pct: f32,
    pub reload_speed_pct: f32,
    pub shield_capacity_pct: f32,
    pub shield_recharge_rate_pct: f32,
    pub max_health_pct: f32,
    pub elemental_effect_chance_pct: f32,
    pub melee_damage_pct: f32,
    pub grenade_damage_pct: f32,
    pub critical_damage_pct: f32,
    pub shield_recharge_delay_pct: f32,
    pub gun_accuracy_pct: f32,
    pub recoil_reduction_pct: f32,
    pub elemental_effect_damage_pct: f32,
}

impl BadassStatTokens {
    /// Reads the raw stored percentage value for `stat`.
    pub fn get_pct(&self, stat: BadassStat) -> f32 {
        match stat {
            BadassStat::GunDamage => self.gun_damage_pct,
            BadassStat::FireRate => self.fire_rate_pct,
            BadassStat::ReloadSpeed => self.reload_speed_pct,
            BadassStat::ShieldCapacity => self.shield_capacity_pct,
            BadassStat::ShieldRechargeRate => self.shield_recharge_rate_pct,
            BadassStat::MaxHealth => self.max_health_pct,
            BadassStat::ElementalEffectChance => self.elemental_effect_chance_pct,
            BadassStat::MeleeDamage => self.melee_damage_pct,
            BadassStat::GrenadeDamage => self.grenade_damage_pct,
            BadassStat::CriticalDamage => self.critical_damage_pct,
            BadassStat::ShieldRechargeDelay => self.shield_recharge_delay_pct,
            BadassStat::GunAccuracy => self.gun_accuracy_pct,
            BadassStat::RecoilReduction => self.recoil_reduction_pct,
            BadassStat::ElementalEffectDamage => self.elemental_effect_damage_pct,
        }
    }

    /// Returns a mutable reference to the stored percentage value for `stat`.
    pub fn get_pct_mut(&mut self, stat: BadassStat) -> &mut f32 {
        match stat {
            BadassStat::GunDamage => &mut self.gun_damage_pct,
            BadassStat::FireRate => &mut self.fire_rate_pct,
            BadassStat::ReloadSpeed => &mut self.reload_speed_pct,
            BadassStat::ShieldCapacity => &mut self.shield_capacity_pct,
            BadassStat::ShieldRechargeRate => &mut self.shield_recharge_rate_pct,
            BadassStat::MaxHealth => &mut self.max_health_pct,
            BadassStat::ElementalEffectChance => &mut self.elemental_effect_chance_pct,
            BadassStat::MeleeDamage => &mut self.melee_damage_pct,
            BadassStat::GrenadeDamage => &mut self.grenade_damage_pct,
            BadassStat::CriticalDamage => &mut self.critical_damage_pct,
            BadassStat::ShieldRechargeDelay => &mut self.shield_recharge_delay_pct,
            BadassStat::GunAccuracy => &mut self.gun_accuracy_pct,
            BadassStat::RecoilReduction => &mut self.recoil_reduction_pct,
            BadassStat::ElementalEffectDamage => &mut self.elemental_effect_damage_pct,
        }
    }
}

/// Toggleable account-wide Badass Rank combat profile (host stand-in, **UNVERIFIED** in the running game).
#[derive(Debug, Clone, PartialEq)]
pub struct BadassRankProfile {
    pub enabled: bool,
    pub rank: u32,
    pub tokens_spent: BadassStatTokens,
}

impl Default for BadassRankProfile {
    fn default() -> Self {
        Self {
            enabled: true,
            rank: 0,
            tokens_spent: BadassStatTokens::default(),
        }
    }
}

impl BadassRankProfile {
    /// Creates a [`BadassRankProfile`] with explicit toggle, rank, and stat percentages.
    pub fn new(enabled: bool, rank: u32, tokens_spent: BadassStatTokens) -> Self {
        Self { enabled, rank, tokens_spent }
    }

    /// Evaluates the **UNVERIFIED** stand-in BL2 diminishing-returns curve
    /// `percent_gain = (tokens as f32).powf(0.75)` clamped to `0.0..=500.0` percent.
    pub fn total_bonus_percent_for_tokens(tokens: u32) -> f32 {
        if tokens == 0 {
            return 0.0;
        }
        let pct = pow_f64(f64::from(tokens), BADASS_DIMINISHING_RETURNS_EXPONENT) as f32;
        sanitize_non_neg_f32(pct, MAX_BADASS_STAT_PCT)
    }

    /// Recovers the approximate integer token count invested in `stat` from its stored percentage.
    pub fn tokens_invested(&self, stat: BadassStat) -> u32 {
        let pct = sanitize_non_neg_f32(self.tokens_spent.get_pct(stat), MAX_BADASS_STAT_PCT);
        if pct <= 0.0 {
            return 0;
        }
        let inv = pow_f64(f64::from(pct), 1.0 / BADASS_DIMINISHING_RETURNS_EXPONENT);
        if inv.is_finite() && inv >= 0.0 {
            inv.round().clamp(0.0, f64::from(u32::MAX)) as u32
        } else {
            0
        }
    }

    /// Returns the effective fractional bonus for `stat` (`0.0` when `!self.enabled`; finite clamped fraction in
    /// `0.0..=5.0` when enabled, e.g. `1.0%` -> `0.01`).
    pub fn effective_bonus_fraction(&self, stat: BadassStat) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let pct = sanitize_non_neg_f32(self.tokens_spent.get_pct(stat), MAX_BADASS_STAT_PCT);
        sanitize_non_neg_f32(pct / 100.0, MAX_BADASS_BONUS_FRACTION)
    }

    /// Spends one Badass Token into `stat` using BL2's diminishing-returns stand-in curve
    /// `percent_gain = (tokens as f32).powf(0.75)` (**UNVERIFIED** in the running game), updating
    /// `self.tokens_spent` and returning the updated cumulative percentage bonus for `stat`.
    pub fn spend_token(&mut self, stat: BadassStat) -> f32 {
        let next_tokens = self.tokens_invested(stat).saturating_add(1);
        let next_pct = Self::total_bonus_percent_for_tokens(next_tokens);
        *self.tokens_spent.get_pct_mut(stat) = next_pct;
        next_pct
    }

    /// Finite, clamped multiplier applied to shield recharge delay (`1.0 / (1.0 + frac)`,
    /// clamped to `0.1..=1.0`, neutral `1.0` when disabled; host-tuned diminishing-returns curve,
    /// **UNVERIFIED** in the running game).
    pub fn shield_recharge_delay_multiplier(&self) -> f32 {
        let frac = self.effective_bonus_fraction(BadassStat::ShieldRechargeDelay);
        let mult = 1.0 / (1.0 + frac);
        if mult.is_finite() {
            mult.clamp(0.1, 1.0)
        } else {
            1.0
        }
    }

    /// Finite, clamped spread multiplier applied to weapon accuracy (`1.0 / (1.0 + frac)`,
    /// smaller = tighter cone, clamped to `0.1..=1.0`, neutral `1.0` when disabled; host-tuned
    /// diminishing-returns curve, **UNVERIFIED** in the running game).
    pub fn gun_accuracy_multiplier(&self) -> f32 {
        let frac = self.effective_bonus_fraction(BadassStat::GunAccuracy);
        let mult = 1.0 / (1.0 + frac);
        if mult.is_finite() {
            mult.clamp(0.1, 1.0)
        } else {
            1.0
        }
    }

    /// Finite, clamped multiplier applied to weapon recoil kick (`1.0 / (1.0 + frac)`,
    /// smaller = less kick, clamped to `0.1..=1.0`, neutral `1.0` when disabled; host-tuned
    /// diminishing-returns curve, **UNVERIFIED** in the running game).
    pub fn recoil_reduction_multiplier(&self) -> f32 {
        let frac = self.effective_bonus_fraction(BadassStat::RecoilReduction);
        let mult = 1.0 / (1.0 + frac);
        if mult.is_finite() {
            mult.clamp(0.1, 1.0)
        } else {
            1.0
        }
    }

    /// Finite, clamped multiplier applied to elemental status-effect DoT damage (`1.0 + frac`,
    /// clamped to `1.0..=6.0`, neutral `1.0` when disabled; host-tuned diminishing-returns curve,
    /// **UNVERIFIED** in the running game).
    pub fn elemental_effect_damage_multiplier(&self) -> f32 {
        let frac = self.effective_bonus_fraction(BadassStat::ElementalEffectDamage);
        let mult = 1.0 + frac;
        if mult.is_finite() {
            mult.clamp(1.0, 1.0 + MAX_BADASS_BONUS_FRACTION)
        } else {
            1.0
        }
    }
}

/// Evaluates whether firing a weapon triggers an Amp Shield bonus shot.
///
/// If `shield.special` is [`ShieldSpecialKind::Amp`] and `current_shield` is full (`>= max_shield` within
/// floating-point epsilon) with finite positive `max_shield`, returns `(amp_damage, amp_drain)`; otherwise
/// returns `(0.0, 0.0)` (host stand-in, **UNVERIFIED** in the running game).
pub fn eval_amp_shot(current_shield: f32, max_shield: f32, shield: &EquippedShieldStats) -> (f32, f32) {
    if !current_shield.is_finite() || !max_shield.is_finite() || max_shield <= 0.0 {
        return (0.0, 0.0);
    }
    if current_shield + AMP_FULL_SHIELD_EPS < max_shield {
        return (0.0, 0.0);
    }
    match &shield.special {
        ShieldSpecialKind::Amp { amp_damage, amp_drain } => {
            let dmg = sanitize_non_neg_f32(*amp_damage, MAX_GEAR_DAMAGE);
            if dmg <= 0.0 {
                return (0.0, 0.0);
            }
            let drain = sanitize_non_neg_f32(*amp_drain, MAX_SHIELD_CAPACITY);
            (dmg, drain)
        }
        _ => (0.0, 0.0),
    }
}

/// Splits an Amp Shield's flat `total_amp_damage` evenly across `listed_pellet_count` pellets following Borderlands 2's
/// verified per-pellet flat-addition split rule (`WEAPON_PROJECTILES.md` section 3 row "Per-pellet damage";
/// `ow_combat::firing::multi_projectile_damage`).
///
/// Single-pellet weapons (`listed_pellet_count <= 1`) receive 100% of `total_amp_damage`; multi-pellet weapons
/// (`listed_pellet_count > 1`, e.g., `x6`/`x8`/`x12` shotguns, `x2` double-accessory pistols) receive
/// `total_amp_damage / listed_pellet_count` per pellet so the sum across all listed pellets equals `1x` Amp bonus.
pub fn split_amp_bonus_per_pellet(total_amp_damage: f32, listed_pellet_count: u32) -> f32 {
    let total = sanitize_non_neg_f32(total_amp_damage, MAX_GEAR_DAMAGE);
    if total <= 0.0 {
        return 0.0;
    }
    let per_pellet = amp_bonus_per_pellet(f64::from(total), listed_pellet_count.max(1) as usize) as f32;
    if per_pellet.is_finite() && per_pellet > 0.0 {
        per_pellet
    } else {
        0.0
    }
}

/// Evaluates an Amp Shield bonus shot and splits the flat Amp damage across `listed_pellet_count` pellets
/// (`per_pellet_amp_damage = total_amp_damage / listed_pellet_count.max(1)`), while returning the **per-shot**
/// `amp_drain` (applied once per trigger pull, never multiplied by pellet count).
///
/// Returns `(per_pellet_amp_damage, amp_drain)`. When the shield is not full or is not an Amp shield, returns
/// `(0.0, 0.0)`. The per-pellet split follows BL2's verified `multi_projectile_damage` rule (`WEAPON_PROJECTILES.md`
/// section 3); the full-shield threshold epsilon remains **UNVERIFIED**.
pub fn eval_amp_shot_for_pellets(
    current_shield: f32,
    max_shield: f32,
    shield: &EquippedShieldStats,
    listed_pellet_count: u32,
) -> (f32, f32) {
    let (total_amp, drain) = eval_amp_shot(current_shield, max_shield, shield);
    if total_amp <= 0.0 {
        return (0.0, 0.0);
    }
    (split_amp_bonus_per_pellet(total_amp, listed_pellet_count), drain)
}

/// Convenience wrapper around [`eval_amp_shot_for_pellets`] that reads `stats.listed_pellet_count()` from
/// [`WeaponStats`], returning `(per_pellet_amp_damage, amp_drain)`.
pub fn eval_amp_shot_for_weapon(
    current_shield: f32,
    max_shield: f32,
    shield: &EquippedShieldStats,
    stats: &WeaponStats,
) -> (f32, f32) {
    let pellets = u32::try_from(stats.listed_pellet_count()).unwrap_or(u32::MAX);
    eval_amp_shot_for_pellets(current_shield, max_shield, shield, pellets)
}

/// Applies one Amp shot's `amp_drain` cleanly to `current_shield`, clamping to `0.0..=MAX_SHIELD_CAPACITY` and
/// guarding against non-finite or negative inputs.
pub fn apply_amp_shield_drain(current_shield: f32, amp_drain: f32) -> f32 {
    let cur = sanitize_non_neg_f32(current_shield, MAX_SHIELD_CAPACITY);
    let drain = sanitize_non_neg_f32(amp_drain, MAX_SHIELD_CAPACITY);
    (cur - drain).clamp(0.0, MAX_SHIELD_CAPACITY)
}

/// Evaluates whether a shield damage transition triggers a Nova Shield detonation.
///
/// Fires **once** on the break edge (`prev_shield > 0.0 && new_shield <= 0.0`) when `shield.special` is
/// [`ShieldSpecialKind::Nova`] with finite positive damage and radius, returning
/// `Some((damage, radius_uu, element_name))` (host stand-in, **UNVERIFIED** in the running game).
pub fn eval_shield_break_nova<'a>(
    prev_shield: f32,
    new_shield: f32,
    shield: &'a EquippedShieldStats,
) -> Option<(f32, f32, &'a str)> {
    if !prev_shield.is_finite() || !new_shield.is_finite() {
        return None;
    }
    if !(prev_shield > 0.0 && new_shield <= 0.0) {
        return None;
    }
    match &shield.special {
        ShieldSpecialKind::Nova { damage, radius_uu, element_name } => {
            let dmg = sanitize_non_neg_f32(*damage, MAX_GEAR_DAMAGE);
            let rad = sanitize_non_neg_f32(*radius_uu, MAX_BLAST_RADIUS_UU);
            if dmg <= 0.0 || rad <= 0.0 {
                return None;
            }
            Some((dmg, rad, element_name.as_str()))
        }
        _ => None,
    }
}

/// Evaluates the flat Roid melee bonus granted when a Roid/Maylay shield is depleted (`current_shield <= 0.0`).
///
/// Returns `0.0` when `current_shield` is non-finite or `> 0.0`, or when `shield.special` is not
/// [`ShieldSpecialKind::Roid`] (host stand-in, **UNVERIFIED** in the running game).
pub fn eval_roid_melee_bonus(current_shield: f32, shield: &EquippedShieldStats) -> f32 {
    if !current_shield.is_finite() || current_shield > 0.0 {
        return 0.0;
    }
    match &shield.special {
        ShieldSpecialKind::Roid { melee_bonus } => sanitize_non_neg_f32(*melee_bonus, MAX_GEAR_DAMAGE),
        _ => 0.0,
    }
}

/// Outcome of evaluating an Absorb Shield against an incoming hit (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbsorbBulletResult {
    pub absorbed: bool,
    pub ammo_added: i32,
    pub weapon_family: Option<WeaponFamily>,
}

/// Evaluates whether an Absorb Shield negates an incoming bullet hit and grants `+1` reserve ammo
/// to the matching `weapon_family` pool (**UNVERIFIED** host stand-in).
///
/// Returns `absorbed = false` when `current_shield` is non-finite or depleted (`<= 0.0`), when the
/// incoming hit is not bullet-class, when `roll_01` is non-finite or out of `[0.0, chance)`, or when
/// `shield.special` is not [`ShieldSpecialKind::Absorb`].
pub fn eval_absorb_incoming_bullet(
    shield: &EquippedShieldStats,
    current_shield: f32,
    is_bullet_damage: bool,
    weapon_family: WeaponFamily,
    roll_01: f32,
) -> AbsorbBulletResult {
    let miss = AbsorbBulletResult {
        absorbed: false,
        ammo_added: 0,
        weapon_family: None,
    };
    if !is_bullet_damage
        || !current_shield.is_finite()
        || current_shield <= 0.0
        || !roll_01.is_finite()
        || roll_01 < 0.0
    {
        return miss;
    }
    match &shield.special {
        ShieldSpecialKind::Absorb { absorb_chance } => {
            let chance = sanitize_non_neg_f32(*absorb_chance, MAX_ABSORB_CHANCE);
            if chance > 0.0 && roll_01 < chance {
                AbsorbBulletResult {
                    absorbed: true,
                    ammo_added: 1,
                    weapon_family: Some(weapon_family),
                }
            } else {
                miss
            }
        }
        _ => miss,
    }
}

/// Non-recursive Spike Shield melee return damage descriptor (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpikeMeleeReturn<'a> {
    pub damage: f32,
    pub element_name: &'a str,
    pub non_recursive: bool,
}

/// Evaluates Spike Shield return damage when hit by a melee attack while `current_shield > 0.0`
/// (**UNVERIFIED** host stand-in). Returned damage is always marked `non_recursive = true` so
/// reflected melee hits never re-trigger shield spikes.
pub fn eval_spike_melee_return<'a>(
    current_shield: f32,
    shield: &'a EquippedShieldStats,
) -> Option<SpikeMeleeReturn<'a>> {
    if !current_shield.is_finite() || current_shield <= 0.0 {
        return None;
    }
    match &shield.special {
        ShieldSpecialKind::Spike { damage, element_name } => {
            let dmg = sanitize_non_neg_f32(*damage, MAX_GEAR_DAMAGE);
            if dmg <= 0.0 {
                return None;
            }
            Some(SpikeMeleeReturn {
                damage: dmg,
                element_name: element_name.as_str(),
                non_recursive: true,
            })
        }
        _ => None,
    }
}

/// Bounded Booster Shield drop / instant-pickup-ready restore descriptor (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoosterDropDescriptor {
    pub restore_amount: f32,
    pub restore_fraction: f32,
    pub cooldown_s: f32,
}

/// Evaluates whether taking shield damage triggers a cooldown-throttled Booster Shield pickup/restore
/// (~20% of shield capacity by default, **UNVERIFIED** host stand-in).
///
/// Pass a negative `last_drop_time_s` (e.g. `-1.0`) when no booster has dropped yet.
pub fn eval_booster_shield_drop(
    current_shield: f32,
    shield: &EquippedShieldStats,
    roll_01: f32,
    last_drop_time_s: f64,
    now_s: f64,
) -> Option<BoosterDropDescriptor> {
    if !current_shield.is_finite()
        || current_shield <= 0.0
        || !roll_01.is_finite()
        || roll_01 < 0.0
        || !now_s.is_finite()
    {
        return None;
    }
    let ShieldSpecialKind::Booster {
        drop_chance,
        restore_fraction,
        cooldown_s,
    } = &shield.special
    else {
        return None;
    };
    let chance = sanitize_non_neg_f32(*drop_chance, MAX_BOOSTER_DROP_CHANCE);
    let frac = sanitize_non_neg_f32(*restore_fraction, MAX_BOOSTER_RESTORE_FRACTION);
    let cd = sanitize_non_neg_f32(*cooldown_s, MAX_BOOSTER_COOLDOWN_S);
    if chance <= 0.0 || frac <= 0.0 || roll_01 >= chance {
        return None;
    }
    if last_drop_time_s.is_finite() && last_drop_time_s >= 0.0 && (now_s - last_drop_time_s) < f64::from(cd) {
        return None;
    }
    let cap = sanitize_non_neg_f32(shield.capacity, MAX_SHIELD_CAPACITY);
    let restore_amount = sanitize_non_neg_f32(cap * frac, MAX_SHIELD_CAPACITY);
    if restore_amount <= 0.0 {
        return None;
    }
    Some(BoosterDropDescriptor {
        restore_amount,
        restore_fraction: frac,
        cooldown_s: cd,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Eridium Wallet, Black-Market SDU Capacity Modifiers, Level-Scaled Maya Loadouts & Firing-Range Elemental Weapons
// (UNVERIFIED host stand-in; zero verbatim game item names or payloads)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum Eridium balance held in the player's wallet (**UNVERIFIED** host stand-in).
pub const MAX_ERIDIUM_WALLET: u32 = 500;

/// Maximum Black Market SDU upgrade rank per category (**UNVERIFIED** host stand-in).
pub const MAX_SDU_RANK: u8 = 7;

/// Base backpack inventory slot capacity before SDU upgrades (**UNVERIFIED** host stand-in).
pub const BASE_BACKPACK_SLOTS: usize = 12;

/// Additional backpack slots granted per Backpack SDU rank (**UNVERIFIED** host stand-in).
pub const BACKPACK_SLOTS_PER_SDU: usize = 3;

/// Base Sanctuary bank slot capacity before SDU upgrades (**UNVERIFIED** host stand-in).
pub const BASE_BANK_SLOTS: usize = 6;

/// Additional bank slots granted per Bank SDU rank (**UNVERIFIED** host stand-in).
pub const BANK_SLOTS_PER_SDU: usize = 2;

/// Base grenade carry cap before Grenade SDU upgrades (**UNVERIFIED** host stand-in).
pub const BASE_GRENADE_CAPACITY: u32 = 3;

/// Additional grenades granted per Grenade SDU rank (**UNVERIFIED** host stand-in).
pub const GRENADES_PER_SDU: u32 = 1;

/// Base per-ammo-family reserve caps in [`WeaponFamily::ALL`] order (`Pistol`, `SMG`, `AssaultRifle`,
/// `Shotgun`, `SniperRifle`, `Launcher`; **UNVERIFIED** host stand-in).
pub const BASE_AMMO_CAPS: [i32; 6] = [200, 360, 280, 80, 48, 12];

/// Per-rank ammo reserve cap increase in [`WeaponFamily::ALL`] order (**UNVERIFIED** host stand-in).
pub const AMMO_CAP_STEP_PER_SDU: [i32; 6] = [100, 180, 140, 20, 12, 3];

/// Eridium cost for each successive SDU rank `1..=MAX_SDU_RANK` (**UNVERIFIED** host stand-in).
pub const SDU_UPGRADE_COSTS: [u32; 7] = [4, 8, 12, 16, 20, 50, 100];

const fn weapon_family_sdu_index(family: WeaponFamily) -> usize {
    match family {
        WeaponFamily::Pistol => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::AssaultRifle => 2,
        WeaponFamily::Shotgun => 3,
        WeaponFamily::SniperRifle => 4,
        WeaponFamily::Launcher => 5,
    }
}

/// Crazy Earl Black Market SDU upgrade category (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SduUpgradeKind {
    Backpack,
    Bank,
    Ammo(WeaponFamily),
    Grenade,
}

/// Failure reason returned by [`EridiumSduState::purchase_sdu`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SduPurchaseError {
    MaxRankReached,
    InsufficientEridium { required: u32, available: u32 },
}

/// Player Eridium wallet & Black Market SDU capacity state with strict clamping and overflow guards
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EridiumSduState {
    eridium: u32,
    backpack_sdu_rank: u8,
    bank_sdu_rank: u8,
    grenade_sdu_rank: u8,
    ammo_sdu_ranks: [u8; 6],
}

impl EridiumSduState {
    /// Creates an Eridium wallet & SDU state initialized with `starting_eridium` (clamped to
    /// [`MAX_ERIDIUM_WALLET`]) and all SDU ranks at `0`.
    pub fn new(starting_eridium: u32) -> Self {
        Self {
            eridium: starting_eridium.min(MAX_ERIDIUM_WALLET),
            backpack_sdu_rank: 0,
            bank_sdu_rank: 0,
            grenade_sdu_rank: 0,
            ammo_sdu_ranks: [0; 6],
        }
    }

    /// Initializes the Eridium wallet from a [`CampaignStartProfile`].
    pub fn from_campaign_profile(profile: &CampaignStartProfile) -> Self {
        Self::new(profile.starting_eridium)
    }

    /// Current Eridium balance (`0..=`[`MAX_ERIDIUM_WALLET`]).
    pub const fn eridium(&self) -> u32 {
        self.eridium
    }

    /// Adds `amount` Eridium with saturating clamping to [`MAX_ERIDIUM_WALLET`], returning the
    /// exact Eridium delta credited.
    pub fn add_eridium(&mut self, amount: u32) -> u32 {
        let before = self.eridium.min(MAX_ERIDIUM_WALLET);
        let after = before.saturating_add(amount).min(MAX_ERIDIUM_WALLET);
        self.eridium = after;
        after.saturating_sub(before)
    }

    /// Attempts to spend `cost` Eridium, returning `true` if the wallet covered `cost` (never underflows).
    pub fn spend_eridium(&mut self, cost: u32) -> bool {
        if self.eridium < cost {
            return false;
        }
        self.eridium -= cost;
        true
    }

    /// Current SDU upgrade rank (`0..=`[`MAX_SDU_RANK`]) for `kind`.
    pub const fn sdu_rank(&self, kind: SduUpgradeKind) -> u8 {
        match kind {
            SduUpgradeKind::Backpack => self.backpack_sdu_rank,
            SduUpgradeKind::Bank => self.bank_sdu_rank,
            SduUpgradeKind::Grenade => self.grenade_sdu_rank,
            SduUpgradeKind::Ammo(fam) => self.ammo_sdu_ranks[weapon_family_sdu_index(fam)],
        }
    }

    /// Directly sets the SDU upgrade rank for `kind`, clamped to `0..=`[`MAX_SDU_RANK`].
    pub fn set_sdu_rank(&mut self, kind: SduUpgradeKind, rank: u8) {
        let clamped = rank.min(MAX_SDU_RANK);
        match kind {
            SduUpgradeKind::Backpack => self.backpack_sdu_rank = clamped,
            SduUpgradeKind::Bank => self.bank_sdu_rank = clamped,
            SduUpgradeKind::Grenade => self.grenade_sdu_rank = clamped,
            SduUpgradeKind::Ammo(fam) => self.ammo_sdu_ranks[weapon_family_sdu_index(fam)] = clamped,
        }
    }

    /// Eridium cost of the next SDU upgrade for `kind`, or `None` when already at [`MAX_SDU_RANK`].
    pub const fn next_upgrade_cost(&self, kind: SduUpgradeKind) -> Option<u32> {
        let rank = self.sdu_rank(kind) as usize;
        if rank >= SDU_UPGRADE_COSTS.len() {
            None
        } else {
            Some(SDU_UPGRADE_COSTS[rank])
        }
    }

    /// Atomically purchases the next SDU rank for `kind`, deducting Eridium and returning the new rank.
    pub fn purchase_sdu(&mut self, kind: SduUpgradeKind) -> Result<u8, SduPurchaseError> {
        let Some(cost) = self.next_upgrade_cost(kind) else {
            return Err(SduPurchaseError::MaxRankReached);
        };
        if self.eridium < cost {
            return Err(SduPurchaseError::InsufficientEridium {
                required: cost,
                available: self.eridium,
            });
        }
        self.eridium -= cost;
        let next_rank = self.sdu_rank(kind).saturating_add(1).min(MAX_SDU_RANK);
        self.set_sdu_rank(kind, next_rank);
        Ok(next_rank)
    }

    /// Effective backpack capacity (`BASE_BACKPACK_SLOTS + rank * BACKPACK_SLOTS_PER_SDU`, overflow-safe).
    pub const fn backpack_capacity(&self) -> usize {
        let rank = if self.backpack_sdu_rank > MAX_SDU_RANK {
            MAX_SDU_RANK
        } else {
            self.backpack_sdu_rank
        };
        BASE_BACKPACK_SLOTS.saturating_add((rank as usize).saturating_mul(BACKPACK_SLOTS_PER_SDU))
    }

    /// Effective Sanctuary bank capacity (`BASE_BANK_SLOTS + rank * BANK_SLOTS_PER_SDU`, overflow-safe).
    pub const fn bank_capacity(&self) -> usize {
        let rank = if self.bank_sdu_rank > MAX_SDU_RANK {
            MAX_SDU_RANK
        } else {
            self.bank_sdu_rank
        };
        BASE_BANK_SLOTS.saturating_add((rank as usize).saturating_mul(BANK_SLOTS_PER_SDU))
    }

    /// Effective grenade carry capacity (`BASE_GRENADE_CAPACITY + rank * GRENADES_PER_SDU`, overflow-safe).
    pub const fn max_grenades(&self) -> u32 {
        let rank = if self.grenade_sdu_rank > MAX_SDU_RANK {
            MAX_SDU_RANK
        } else {
            self.grenade_sdu_rank
        };
        BASE_GRENADE_CAPACITY.saturating_add((rank as u32).saturating_mul(GRENADES_PER_SDU))
    }

    /// Effective reserve ammo cap for weapon family `family` (overflow-safe).
    pub const fn max_ammo_reserve(&self, family: WeaponFamily) -> i32 {
        let idx = weapon_family_sdu_index(family);
        let rank = if self.ammo_sdu_ranks[idx] > MAX_SDU_RANK {
            MAX_SDU_RANK
        } else {
            self.ammo_sdu_ranks[idx]
        };
        BASE_AMMO_CAPS[idx].saturating_add((rank as i32).saturating_mul(AMMO_CAP_STEP_PER_SDU[idx]))
    }

    /// Effective reserve ammo caps for all 6 weapon families in [`WeaponFamily::ALL`] order.
    pub const fn all_ammo_caps(&self) -> [i32; 6] {
        [
            self.max_ammo_reserve(WeaponFamily::Pistol),
            self.max_ammo_reserve(WeaponFamily::Smg),
            self.max_ammo_reserve(WeaponFamily::AssaultRifle),
            self.max_ammo_reserve(WeaponFamily::Shotgun),
            self.max_ammo_reserve(WeaponFamily::SniperRifle),
            self.max_ammo_reserve(WeaponFamily::Launcher),
        ]
    }

    /// Clamps a reserve ammo count cleanly into `0..=`[`Self::max_ammo_reserve`].
    pub fn clamp_ammo_reserve(&self, family: WeaponFamily, current: i32) -> i32 {
        current.clamp(0, self.max_ammo_reserve(family))
    }
}

/// Campaign progression tier for clean-room level-scaled Maya loadout builders (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MayaCampaignTier {
    /// Level 1 Windshear Waste starter tier (`Glacial_P` / `GlacialIntro_P`).
    WindshearWaste,
    /// Level 2–3 Liar's Berg early Southern Shelf tier (`SouthernShelf_P`).
    LiarsBerg,
    /// Level 7–9 Sanctuary arrival tier (`Sanctuary_P`).
    Sanctuary,
}

impl MayaCampaignTier {
    /// Default level for this campaign tier (`1`, `3`, or `8`; **UNVERIFIED**).
    pub const fn default_level(self) -> u32 {
        match self {
            MayaCampaignTier::WindshearWaste => 1,
            MayaCampaignTier::LiarsBerg => 3,
            MayaCampaignTier::Sanctuary => DEFAULT_LOADOUT_LEVEL,
        }
    }

    /// Clamps `level` into the campaign tier's intended band (`1`, `2..=3`, or `7..=9`).
    pub const fn clamp_level(self, level: u32) -> u32 {
        match self {
            MayaCampaignTier::WindshearWaste => 1,
            MayaCampaignTier::LiarsBerg => {
                if level < 2 {
                    2
                } else if level > 3 {
                    3
                } else {
                    level
                }
            }
            MayaCampaignTier::Sanctuary => {
                if level < 7 {
                    7
                } else if level > 9 {
                    9
                } else {
                    level
                }
            }
        }
    }
}

/// Complete level-scaled Maya campaign loadout bundle (weapons, equipped gear, aggregated gear combat
/// stats, health cap, unlocked slot count, and Eridium/SDU state; **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MayaCampaignLoadoutBundle {
    pub tier: MayaCampaignTier,
    pub level: u32,
    pub max_health: f32,
    pub unlocked_weapon_slots: usize,
    pub loadout: PlayLoadout,
    /// Equipped non-weapon gear in [`GearSlotKind::ALL`] order (`[Shield, GrenadeMod, ClassMod, Relic]`).
    pub equipped_gear: [Option<GearItem>; 4],
    pub gear_combat_stats: EquippedGearCombatStats,
    pub eridium_sdu: EridiumSduState,
}

impl MayaCampaignLoadoutBundle {
    /// Monotonically advances `unlocked_weapon_slots` along `2 -> 3 -> 4` (clamped to
    /// `2..=MAX_LOADOUT_SLOTS`; never downgrades below the current unlocked count; `UNVERIFIED`).
    pub fn unlock_weapon_slots(&mut self, target_slots: usize) -> usize {
        let current = self.unlocked_weapon_slots.clamp(2, MAX_LOADOUT_SLOTS);
        let requested = target_slots.clamp(2, MAX_LOADOUT_SLOTS);
        self.unlocked_weapon_slots = current.max(requested);
        self.loadout.validate_active();
        self.unlocked_weapon_slots
    }

    /// True when zero-based `slot_index` is unlocked within `2..=MAX_LOADOUT_SLOTS` (`UNVERIFIED`).
    pub fn can_equip_weapon_slot(&self, slot_index: usize) -> bool {
        slot_index < self.unlocked_weapon_slots.clamp(2, MAX_LOADOUT_SLOTS)
    }

    /// Recomputes and sanitizes [`Self::gear_combat_stats`] from [`Self::equipped_gear`].
    pub fn refresh_gear_combat_stats(&mut self) -> &EquippedGearCombatStats {
        self.gear_combat_stats = EquippedGearCombatStats::from_equipped_cards(&self.equipped_gear);
        &self.gear_combat_stats
    }
}

/// The four elemental damage trials featured in the Sanctuary Firing Range (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FiringRangeElement {
    Fire,
    Shock,
    Corrosive,
    Slag,
}

impl FiringRangeElement {
    /// All four Firing Range elemental trials in canonical sequence.
    pub const ALL: [FiringRangeElement; 4] = [
        FiringRangeElement::Fire,
        FiringRangeElement::Shock,
        FiringRangeElement::Corrosive,
        FiringRangeElement::Slag,
    ];

    /// Normalized BL2 Scaleform SWF element tag matching [`normalize_card_element`].
    pub const fn card_element_tag(self) -> &'static str {
        match self {
            FiringRangeElement::Fire => "fire",
            FiringRangeElement::Shock => "shock",
            FiringRangeElement::Corrosive => "corrosive",
            FiringRangeElement::Slag => "slag",
        }
    }

    /// Human-readable elemental label.
    pub const fn display_name(self) -> &'static str {
        match self {
            FiringRangeElement::Fire => "Incendiary",
            FiringRangeElement::Shock => "Shock",
            FiringRangeElement::Corrosive => "Corrosive",
            FiringRangeElement::Slag => "Slag",
        }
    }

    /// Zero-based trial order index (`0..=3`).
    pub const fn trial_index(self) -> usize {
        match self {
            FiringRangeElement::Fire => 0,
            FiringRangeElement::Shock => 1,
            FiringRangeElement::Corrosive => 2,
            FiringRangeElement::Slag => 3,
        }
    }

    /// Linear RGBA emissive tint stand-in for `p_EmissiveColor` (**UNVERIFIED**).
    pub const fn emissive_rgba(self) -> [f32; 4] {
        match self {
            FiringRangeElement::Fire => [1.0, 0.32, 0.06, 1.0],
            FiringRangeElement::Shock => [0.18, 0.56, 1.0, 1.0],
            FiringRangeElement::Corrosive => [0.22, 0.94, 0.18, 1.0],
            FiringRangeElement::Slag => [0.68, 0.16, 0.96, 1.0],
        }
    }
}

fn standin_level_scale(level: u32) -> f64 {
    pow_f64(1.13, f64::from(level.clamp(1, 80) - 1))
}

#[allow(clippy::too_many_arguments)]
fn build_scaled_maya_weapon(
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
    let scale = standin_level_scale(lvl);
    let mut stats = WeaponStats::new(
        (base_damage * scale).max(1.0).round(),
        fire_interval.clamp(0.05, 3.0),
        Some(pellets.max(1.0)),
        Some(4800.0),
    );
    stats.clip_size = Some(clip_size.max(1));
    stats.reload_time = Some(reload_time.clamp(0.6, 5.0));
    let mut slot = LoadoutSlot::new(
        display_name,
        manufacturer,
        family,
        rarity_name,
        lvl,
        stats,
        GestaltParts::default(),
    );
    if let Some(elem) = element {
        slot.card_element = Some(elem.to_string());
        if matches!(elem, "fire" | "shock" | "corrosive") {
            slot.card_status_dps = Some(((base_damage * 0.48 * scale) as f32).max(1.0).round());
            slot.card_status_chance = Some(20.0);
        } else if elem == "slag" {
            slot.card_status_dps = Some(0.0);
            slot.card_status_chance = Some(32.0);
        }
    }
    slot
}

fn build_scaled_maya_shield(id: u64, title: &str, rarity: &str, level: u32, base_cap: f64) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = standin_level_scale(lvl);
    let cap = ((base_cap * scale).max(20.0).round()) as f32;
    let rate = ((base_cap * 0.24 * scale).max(5.0).round()) as f32;
    let delay = 2.6_f32;
    let value = ((35.0 * scale).round() as i32).max(10);
    GearItem::new(
        id,
        GearSlotKind::Shield,
        title,
        "Anshin",
        rarity,
        lvl,
        value,
        vec![
            GearStatRow::new("capacity", "Capacity", cap, format!("{}", cap as i32), 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", rate, format!("{}", rate as i32), 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", delay, fmt_f(f64::from(delay), 1), 1, Some(false)),
        ],
        None,
    )
}

fn build_scaled_maya_grenade(id: u64, title: &str, rarity: &str, level: u32) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = standin_level_scale(lvl);
    let dmg = ((82.0 * scale).max(25.0).round()) as f32;
    let value = ((32.0 * scale).round() as i32).max(10);
    GearItem::new(
        id,
        GearSlotKind::GrenadeMod,
        title,
        "Maliwan",
        rarity,
        lvl,
        value,
        vec![
            GearStatRow::new("damage", "Grenade Damage", dmg, format!("{}", dmg as i32), 0, Some(true)),
            GearStatRow::new("blastradius", "Blast Radius", 450.0, "450", 0, Some(true)),
            GearStatRow::new("fusetime", "Fuse Time", 1.6, "1.6", 1, Some(false)),
        ],
        None,
    )
    .with_element(Some("shock".to_string()))
}

fn build_scaled_maya_class_mod(id: u64, title: &str, rarity: &str, level: u32) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = standin_level_scale(lvl);
    let cd_pct = (10.0 + f32::from((lvl.min(50) / 4) as u8) * 1.5).min(35.0);
    let elem_pct = (8.0 + f32::from((lvl.min(50) / 5) as u8) * 1.5).min(30.0);
    let value = ((45.0 * scale).round() as i32).max(15);
    GearItem::new(
        id,
        GearSlotKind::ClassMod,
        title,
        "Maliwan",
        rarity,
        lvl,
        value,
        vec![
            GearStatRow::new(
                "cooldownrate",
                "Action Skill Cooldown Rate",
                cd_pct,
                format!("+{}%", fmt_f(f64::from(cd_pct), 0)),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "elementaldamage",
                "Elemental Damage",
                elem_pct,
                format!("+{}%", fmt_f(f64::from(elem_pct), 0)),
                0,
                Some(true),
            ),
        ],
        None,
    )
}

fn build_scaled_maya_relic(id: u64, title: &str, rarity: &str, level: u32) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = standin_level_scale(lvl);
    let cd_pct = (9.0 + f32::from((lvl.min(50) / 5) as u8) * 1.2).min(28.0);
    let value = ((42.0 * scale).round() as i32).max(15);
    GearItem::new(
        id,
        GearSlotKind::Relic,
        title,
        "Eridian",
        rarity,
        lvl,
        value,
        vec![GearStatRow::new(
            "cooldownrate",
            "Action Skill Cooldown",
            cd_pct,
            format!("+{}%", fmt_f(f64::from(cd_pct), 1)),
            1,
            Some(true),
        )],
        None,
    )
}

/// Builds a clean-room level-scaled Maya campaign loadout bundle for `tier` (`WindshearWaste` Lv1,
/// `LiarsBerg` Lv2–3, or `Sanctuary` Lv7–9; **UNVERIFIED** host stand-in, zero verbatim game names).
pub fn build_maya_campaign_loadout(
    tier: MayaCampaignTier,
    level_override: Option<u32>,
) -> MayaCampaignLoadoutBundle {
    let level = level_override
        .map(|l| tier.clamp_level(l))
        .unwrap_or_else(|| tier.default_level());
    let max_health = bl2_player_max_health_for_level(level);

    match tier {
        MayaCampaignTier::WindshearWaste => {
            let pistol = build_scaled_maya_weapon(
                "Windshear Starter Repeater",
                "Dahl",
                WeaponFamily::Pistol,
                "Common",
                level,
                16.0,
                0.22,
                1.0,
                12,
                1.9,
                None,
            );
            let equipped_gear: [Option<GearItem>; 4] = [None, None, None, None];
            let gear_combat_stats = EquippedGearCombatStats::from_equipped_cards(&equipped_gear);
            MayaCampaignLoadoutBundle {
                tier,
                level,
                max_health,
                unlocked_weapon_slots: 2,
                loadout: PlayLoadout::new(vec![pistol]),
                equipped_gear,
                gear_combat_stats,
                eridium_sdu: EridiumSduState::new(0),
            }
        }
        MayaCampaignTier::LiarsBerg => {
            let pistol = build_scaled_maya_weapon(
                "Berg Starter Repeater",
                "Dahl",
                WeaponFamily::Pistol,
                "Common",
                level,
                18.0,
                0.20,
                1.0,
                14,
                1.85,
                None,
            );
            let smg = build_scaled_maya_weapon(
                "Berg Patrol SMG",
                "Maliwan",
                WeaponFamily::Smg,
                "Uncommon",
                level,
                15.0,
                0.13,
                1.0,
                26,
                2.0,
                Some("fire"),
            );
            let shield = build_scaled_maya_shield(1001, "Berg Patrol Shield", "Common", level, 58.0);
            let equipped_gear = [Some(shield), None, None, None];
            let gear_combat_stats = EquippedGearCombatStats::from_equipped_cards(&equipped_gear);
            MayaCampaignLoadoutBundle {
                tier,
                level,
                max_health,
                unlocked_weapon_slots: 2,
                loadout: PlayLoadout::new(vec![pistol, smg]),
                equipped_gear,
                gear_combat_stats,
                eridium_sdu: EridiumSduState::new(0),
            }
        }
        MayaCampaignTier::Sanctuary => {
            let pistol = build_scaled_maya_weapon(
                "Sanctuary Service Pistol",
                "Vladof",
                WeaponFamily::Pistol,
                "Uncommon",
                level,
                22.0,
                0.17,
                1.0,
                16,
                1.8,
                None,
            );
            let smg = build_scaled_maya_weapon(
                "Sanctuary Tactical SMG",
                "Maliwan",
                WeaponFamily::Smg,
                "Rare",
                level,
                19.0,
                0.12,
                1.0,
                30,
                1.9,
                Some("fire"),
            );
            let ar = build_scaled_maya_weapon(
                "Sanctuary Service Carbine",
                "Dahl",
                WeaponFamily::AssaultRifle,
                "Uncommon",
                level,
                24.0,
                0.14,
                1.0,
                26,
                2.1,
                None,
            );
            let shotgun = build_scaled_maya_weapon(
                "Sanctuary Trench Shotgun",
                "Hyperion",
                WeaponFamily::Shotgun,
                "Uncommon",
                level,
                16.0,
                0.62,
                6.0,
                7,
                2.3,
                None,
            );
            let shield = build_scaled_maya_shield(2001, "Sanctuary Ward Shield", "Uncommon", level, 72.0);
            let grenade = build_scaled_maya_grenade(2002, "Sanctuary Shock Burst", "Uncommon", level);
            let com = build_scaled_maya_class_mod(2003, "Sanctuary Siren Focus Mod", "Uncommon", level);
            let relic = build_scaled_maya_relic(2004, "Sanctuary Proficiency Relic", "Uncommon", level);
            let equipped_gear = [Some(shield), Some(grenade), Some(com), Some(relic)];
            let gear_combat_stats = EquippedGearCombatStats::from_equipped_cards(&equipped_gear);
            MayaCampaignLoadoutBundle {
                tier,
                level,
                max_health,
                unlocked_weapon_slots: MAX_LOADOUT_SLOTS,
                loadout: PlayLoadout::new(vec![pistol, smg, ar, shotgun]),
                equipped_gear,
                gear_combat_stats,
                eridium_sdu: EridiumSduState::new(8),
            }
        }
    }
}

/// Convenience builder for Maya's Level 1 Windshear Waste starter loadout (**UNVERIFIED**).
pub fn build_maya_windshear_loadout() -> MayaCampaignLoadoutBundle {
    build_maya_campaign_loadout(MayaCampaignTier::WindshearWaste, Some(1))
}

/// Convenience builder for Maya's Level 2–3 Liar's Berg loadout (**UNVERIFIED**).
pub fn build_maya_liars_berg_loadout(level: u32) -> MayaCampaignLoadoutBundle {
    build_maya_campaign_loadout(MayaCampaignTier::LiarsBerg, Some(level))
}

/// Convenience builder for Maya's Level 7–9 Sanctuary loadout (**UNVERIFIED**).
pub fn build_maya_sanctuary_loadout(level: u32) -> MayaCampaignLoadoutBundle {
    build_maya_campaign_loadout(MayaCampaignTier::Sanctuary, Some(level))
}

/// Builds a clean-room elemental test weapon matching one of the four Sanctuary Firing Range
/// elemental trials (`Fire`, `Shock`, `Corrosive`, `Slag`) scaled to `level` (`1..=80`;
/// **UNVERIFIED** host stand-in, zero verbatim game payloads).
pub fn build_firing_range_elemental_weapon(element: FiringRangeElement, level: u32) -> LoadoutSlot {
    let lvl = level.clamp(1, 80);
    let title = match element {
        FiringRangeElement::Fire => "Range Trial Incendiary Pistol",
        FiringRangeElement::Shock => "Range Trial Shock Pistol",
        FiringRangeElement::Corrosive => "Range Trial Corrosive Pistol",
        FiringRangeElement::Slag => "Range Trial Slag Pistol",
    };
    let mut slot = build_scaled_maya_weapon(
        title,
        "Maliwan",
        WeaponFamily::Pistol,
        "Rare",
        lvl,
        24.0,
        0.22,
        1.0,
        14,
        1.75,
        Some(element.card_element_tag()),
    );
    slot.mission_weapon = true;
    slot.part_vector_overrides
        .push(("p_EmissiveColor".to_string(), element.emissive_rgba()));
    slot
}

/// Builds a 4-slot [`PlayLoadout`] containing all four Sanctuary Firing Range elemental trial weapons
/// in canonical order (`[Fire, Shock, Corrosive, Slag]`), scaled to `level` (**UNVERIFIED**).
pub fn build_firing_range_elemental_loadout(level: u32) -> PlayLoadout {
    let slots = FiringRangeElement::ALL
        .into_iter()
        .map(|elem| build_firing_range_elemental_weapon(elem, level))
        .collect();
    PlayLoadout::new(slots)
}

// ------------------------------------------------------------------------------------------------
// Wave 15B: Maya Siren Class Mod & First-Hour Relic Archetype Generators (UNVERIFIED host stand-ins)
// ------------------------------------------------------------------------------------------------

/// Clean-room Maya Siren Class Mod archetypes (**UNVERIFIED** host stand-ins; zero verbatim red-text
/// quotes or extracted tables). Generated items carry `"<SkillName> Skill"` integer rows that wire
/// directly into [`EquippedGearCombatStats::class_mod_skill_bonuses`] and `#1368`'s `<= 11/5` cap.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MayaClassModArchetype {
    Nurse,
    Cat,
    Binder,
    Witch,
    Banshee,
    Matriarch,
}

impl MayaClassModArchetype {
    pub const ALL: [Self; 6] = [
        Self::Nurse,
        Self::Cat,
        Self::Binder,
        Self::Witch,
        Self::Banshee,
        Self::Matriarch,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Nurse => "Nurse",
            Self::Cat => "Cat",
            Self::Binder => "Binder",
            Self::Witch => "Witch",
            Self::Banshee => "Banshee",
            Self::Matriarch => "Matriarch",
        }
    }

    pub const fn manufacturer(self) -> &'static str {
        match self {
            Self::Nurse => "Anshin",
            Self::Cat => "Maliwan",
            Self::Binder => "Hyperion",
            Self::Witch => "Maliwan",
            Self::Banshee => "Pangolin",
            Self::Matriarch => "Vladof",
        }
    }

    /// Canonical Maya tree skill names boosted by this archetype (all recognized by
    /// `skill_effects::MayaSkillId::from_node_id_or_name`; **UNVERIFIED**).
    pub const fn skill_pool(self) -> [&'static str; 3] {
        match self {
            Self::Nurse => ["Sweet Release", "Elated", "Restoration"],
            Self::Cat => ["Wreck", "Accelerate", "Minds Eye"],
            Self::Binder => ["Suspension", "Wreck", "Sweet Release"],
            Self::Witch => ["Flicker", "Helios", "Cloud Kill"],
            Self::Banshee => ["Backdraft", "Fleet", "Immolate"],
            Self::Matriarch => ["Elated", "Foresight", "Sustenance"],
        }
    }

    pub const fn id_salt(self) -> u64 {
        match self {
            Self::Nurse => 0x6100_0001,
            Self::Cat => 0x6100_0002,
            Self::Binder => 0x6100_0003,
            Self::Witch => 0x6100_0004,
            Self::Banshee => 0x6100_0005,
            Self::Matriarch => 0x6100_0006,
        }
    }
}

/// First-hour clean-room Relic archetypes (**UNVERIFIED** host stand-ins).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FirstHourRelicArchetype {
    Vitality,
    Stockpile,
    Proficiency,
    Aggression,
    Elemental,
}

impl FirstHourRelicArchetype {
    pub const ALL: [Self; 5] = [
        Self::Vitality,
        Self::Stockpile,
        Self::Proficiency,
        Self::Aggression,
        Self::Elemental,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Vitality => "Vitality",
            Self::Stockpile => "Stockpile",
            Self::Proficiency => "Proficiency",
            Self::Aggression => "Aggression",
            Self::Elemental => "Elemental",
        }
    }

    pub const fn id_salt(self) -> u64 {
        match self {
            Self::Vitality => 0x6200_0001,
            Self::Stockpile => 0x6200_0002,
            Self::Proficiency => 0x6200_0003,
            Self::Aggression => 0x6200_0004,
            Self::Elemental => 0x6200_0005,
        }
    }
}

/// Clean-room rarity bonus rank helper for Maya Class Mods: returns `+1..=+5` bounded by rarity
/// and level (**UNVERIFIED** host curve).
pub fn maya_class_mod_skill_rank_bonus(rarity: &str, level: u32) -> u8 {
    let lvl = level.clamp(1, 80);
    let tier_base: u8 = match rarity.trim().to_ascii_lowercase().as_str() {
        "common" | "white" => 1,
        "uncommon" | "green" => 2,
        "rare" | "blue" => 3,
        "epic" | "very rare" | "purple" => 4,
        "legendary" | "orange" => 5,
        _ => 2,
    };
    let lvl_step: u8 = if lvl >= 50 { 1 } else { 0 };
    tier_base.saturating_add(lvl_step).clamp(1, 5)
}

/// Generates a clean-room Maya Siren Class Mod [`GearItem`] wired to `#1368`'s `+Skill` boost
/// vector (`skill_name`, `+1..=+5`) and passive stat rows (**UNVERIFIED** host stand-in).
pub fn build_maya_class_mod_archetype(
    archetype: MayaClassModArchetype,
    rarity: &str,
    level: u32,
    seed: u64,
) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = standin_level_scale(lvl);
    let norm_rarity = match rarity.trim().to_ascii_lowercase().as_str() {
        "common" | "white" => "Common",
        "uncommon" | "green" => "Uncommon",
        "rare" | "blue" => "Rare",
        "epic" | "very rare" | "purple" => "Epic",
        "legendary" | "orange" => "Legendary",
        _ => "Uncommon",
    };
    let rarity_mult = match norm_rarity {
        "Common" => 0.85_f32,
        "Uncommon" => 1.0_f32,
        "Rare" => 1.2_f32,
        "Epic" => 1.38_f32,
        "Legendary" => 1.55_f32,
        _ => 1.0_f32,
    };
    let primary_bonus = maya_class_mod_skill_rank_bonus(norm_rarity, lvl);
    let secondary_bonus = primary_bonus.saturating_sub(1).max(1);
    let skill_count: usize = match norm_rarity {
        "Common" => 1,
        "Uncommon" => 2,
        _ => 3,
    };

    let (passive_key, passive_label, passive_base) = match archetype {
        MayaClassModArchetype::Nurse => ("maxhealth", "Max Health", 16.0_f32),
        MayaClassModArchetype::Cat => ("gundamage", "Gun Damage", 18.0_f32),
        MayaClassModArchetype::Binder => ("cooldownrate", "Action Skill Cooldown Rate", 15.0_f32),
        MayaClassModArchetype::Witch => ("elementaldamage", "Elemental Damage", 18.0_f32),
        MayaClassModArchetype::Banshee => ("maxhealth", "Max Health", 14.0_f32),
        MayaClassModArchetype::Matriarch => ("reloadspeed", "Reload Speed", 16.0_f32),
    };
    let passive_pct = (passive_base * rarity_mult * (1.0 + (lvl.min(50) as f32) * 0.01)).clamp(5.0, 60.0);
    let mut rows = vec![GearStatRow::new(
        passive_key,
        passive_label,
        passive_pct,
        format!("+{}%", fmt_f(f64::from(passive_pct), 0)),
        0,
        Some(true),
    )];

    let skills = archetype.skill_pool();
    let start = (mix_u64(seed ^ archetype.id_salt()) as usize) % skills.len();
    for i in 0..skill_count {
        let skill_name = skills[(start + i) % skills.len()];
        let bonus = if i == 0 { primary_bonus } else { secondary_bonus };
        rows.push(GearStatRow::new(
            format!("skill_{}", i + 1),
            format!("{skill_name} Skill"),
            f32::from(bonus),
            format!("+{bonus}"),
            0,
            Some(true),
        ));
    }

    let value = ((52.0 * scale * f64::from(rarity_mult)).round() as i32).max(15);
    let id = (mix_u64(seed ^ archetype.id_salt() ^ u64::from(lvl)) & 0x0FFF_FFFF) | 0x6100_0000;
    GearItem::new(
        id,
        GearSlotKind::ClassMod,
        format!("{} Siren Mod", archetype.label()),
        archetype.manufacturer(),
        norm_rarity,
        lvl,
        value,
        rows,
        Some("Boosts trained Siren skills when equipped.".to_string()),
    )
}

/// Generates a clean-room first-hour Relic [`GearItem`] (`Vitality`, `Stockpile`, `Proficiency`,
/// `Aggression`, `Elemental`; **UNVERIFIED** host stand-in).
pub fn build_first_hour_relic_archetype(
    archetype: FirstHourRelicArchetype,
    rarity: &str,
    level: u32,
    seed: u64,
) -> GearItem {
    let lvl = level.clamp(1, 80);
    let scale = standin_level_scale(lvl);
    let norm_rarity = match rarity.trim().to_ascii_lowercase().as_str() {
        "common" | "white" => "Common",
        "uncommon" | "green" => "Uncommon",
        "rare" | "blue" => "Rare",
        "epic" | "very rare" | "purple" => "Epic",
        "legendary" | "orange" => "Legendary",
        _ => "Uncommon",
    };
    let rarity_mult = match norm_rarity {
        "Common" => 0.85_f32,
        "Uncommon" => 1.0_f32,
        "Rare" => 1.22_f32,
        "Epic" => 1.40_f32,
        "Legendary" => 1.55_f32,
        _ => 1.0_f32,
    };
    let lvl_bonus = (lvl.min(50) as f32) * 0.25;
    let rows = match archetype {
        FirstHourRelicArchetype::Vitality => {
            let pct = ((18.0 + lvl_bonus) * rarity_mult).clamp(8.0, 55.0);
            vec![GearStatRow::new(
                "maxhealth",
                "Max Health",
                pct,
                format!("+{}%", fmt_f(f64::from(pct), 1)),
                1,
                Some(true),
            )]
        }
        FirstHourRelicArchetype::Stockpile => {
            let ammo_pct = ((18.0 + lvl_bonus * 0.8) * rarity_mult).clamp(10.0, 70.0);
            let gren_bonus = if lvl >= 40 || matches!(norm_rarity, "Epic" | "Legendary") { 3_u8 } else if matches!(norm_rarity, "Rare") { 2_u8 } else { 1_u8 };
            vec![
                GearStatRow::new(
                    "ammopool",
                    "Max Ammo",
                    ammo_pct,
                    format!("+{}%", fmt_f(f64::from(ammo_pct), 0)),
                    0,
                    Some(true),
                ),
                GearStatRow::new(
                    "maxgrenades",
                    "Max Grenades",
                    f32::from(gren_bonus),
                    format!("+{gren_bonus}"),
                    0,
                    Some(true),
                ),
            ]
        }
        FirstHourRelicArchetype::Proficiency => {
            let pct = ((14.0 + lvl_bonus * 0.7) * rarity_mult).clamp(8.0, 40.0);
            vec![GearStatRow::new(
                "cooldownrate",
                "Action Skill Cooldown",
                pct,
                format!("+{}%", fmt_f(f64::from(pct), 1)),
                1,
                Some(true),
            )]
        }
        FirstHourRelicArchetype::Aggression => {
            let pct = ((12.0 + lvl_bonus * 0.6) * rarity_mult).clamp(6.0, 35.0);
            vec![GearStatRow::new(
                "gundamage",
                "Gun Damage",
                pct,
                format!("+{}%", fmt_f(f64::from(pct), 1)),
                1,
                Some(true),
            )]
        }
        FirstHourRelicArchetype::Elemental => {
            let pct = ((14.0 + lvl_bonus * 0.7) * rarity_mult).clamp(6.0, 38.0);
            vec![GearStatRow::new(
                "elementaldamage",
                "Elemental Damage",
                pct,
                format!("+{}%", fmt_f(f64::from(pct), 1)),
                1,
                Some(true),
            )]
        }
    };

    let value = ((46.0 * scale * f64::from(rarity_mult)).round() as i32).max(15);
    let id = (mix_u64(seed ^ archetype.id_salt() ^ u64::from(lvl)) & 0x0FFF_FFFF) | 0x6200_0000;
    GearItem::new(
        id,
        GearSlotKind::Relic,
        format!("{} Eridian Relic", archetype.label()),
        "Eridian",
        norm_rarity,
        lvl,
        value,
        rows,
        Some("Passive combat relic scaled to player level.".to_string()),
    )
}

// Compile-time Send guarantees so Wave 2 (G4) can carry loadout/feel/Phaselock/gear/BAR/SDU state across Snapshot/thread boundaries.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<GestaltParts>();
    is_send::<LoadoutSlot>();
    is_send::<PlayLoadout>();
    is_send::<WeaponFeel>();
    is_send::<PhaselockPlayState>();
    is_send::<ShieldSpecialKind>();
    is_send::<EquippedShieldStats>();
    is_send::<EquippedGrenadeStats>();
    is_send::<EquippedGearCombatStats>();
    is_send::<BadassStat>();
    is_send::<BadassStatTokens>();
    is_send::<BadassRankProfile>();
    is_send::<SduUpgradeKind>();
    is_send::<SduPurchaseError>();
    is_send::<EridiumSduState>();
    is_send::<MayaCampaignTier>();
    is_send::<MayaCampaignLoadoutBundle>();
    is_send::<MayaClassModArchetype>();
    is_send::<FirstHourRelicArchetype>();
    is_send::<FiringRangeElement>();
};

#[cfg(test)]
mod skill_tuning_tests {
    use super::*;

    #[test]
    fn phaselock_apply_skill_tuning_updates_duration_and_cooldown_without_disrupting_active_state() {
        let mut pl = PhaselockPlayState::new();
        assert!((pl.duration - PHASELOCK_DURATION_SECONDS).abs() < 1e-6);
        assert!((pl.cooldown - PHASELOCK_COOLDOWN_SECONDS).abs() < 1e-6);

        // Apply Suspension (+2.5 s) + Quicken (~10.0 s cooldown) while ready.
        pl.apply_skill_tuning(7.5, 10.0);
        assert!((pl.duration - 7.5).abs() < 1e-6);
        assert!((pl.cooldown - 10.0).abs() < 1e-6);
        assert!(pl.is_ready());

        // Lock a hostile enemy -> uses updated 7.5 s duration.
        let targets = [PhaselockTargetCandidate::enemy([600.0, 0.0, 70.0], 42.0, true, true)];
        assert!(matches!(
            pl.try_cast([0.0, 0.0, 70.0], [1.0, 0.0, 0.0], None, &targets),
            PhaselockCastResult::LockedEnemy { .. }
        ));
        assert!((pl.active_remaining - 7.5).abs() < 1e-5);

        // Advance 2.0 s -> 5.5 s remaining. Tuning mid-lock does NOT reset or cancel active lock,
        // and invalid NaN/Inf/negative values are safely ignored.
        pl.step(2.0);
        assert!((pl.active_remaining - 5.5).abs() < 1e-4);
        pl.apply_skill_tuning(f32::NAN, f32::NEG_INFINITY);
        assert!((pl.duration - 7.5).abs() < 1e-6);
        assert!((pl.cooldown - 10.0).abs() < 1e-6);
        assert!(pl.is_active());
        assert!((pl.active_remaining - 5.5).abs() < 1e-4);

        // Respec back to base 5.0 s / 13.0 s while active clamps active_remaining cleanly to 5.0 s.
        pl.apply_skill_tuning(PHASELOCK_DURATION_SECONDS, PHASELOCK_COOLDOWN_SECONDS);
        assert!(pl.is_active());
        assert!((pl.active_remaining - PHASELOCK_DURATION_SECONDS).abs() < 1e-4);

        // Finish lock -> enters 13.0 s cooldown; reducing cooldown mid-cooldown preserves progress without reset.
        pl.step(6.0); // 1.0 s into cooldown -> 12.0 s remaining
        assert!(pl.is_on_cooldown());
        assert!((pl.cooldown_remaining - 12.0).abs() < 1e-4);
        pl.apply_skill_tuning(6.0, 9.5);
        assert!(pl.is_on_cooldown());
        assert!((pl.cooldown_remaining - 9.5).abs() < 1e-4);
    }
}

#[cfg(test)]
mod equipped_gear_and_badass_rank_tests {
    use super::*;
    use crate::inventory::{GearStatRow, InventoryStatRowView, ItemMark};

    fn synthetic_gear(
        id: u64,
        slot: GearSlotKind,
        title: &str,
        manufacturer: &str,
        stats: Vec<GearStatRow>,
        flavor: Option<&str>,
        element: Option<&str>,
    ) -> GearItem {
        GearItem::new(
            id,
            slot,
            title,
            manufacturer,
            "Rare",
            12,
            250,
            stats,
            flavor.map(str::to_string),
        )
        .with_element(element.map(str::to_string))
    }

    #[test]
    fn empty_gear_defaults_are_finite_and_safe() {
        let empty: [Option<GearItem>; 4] = [None, None, None, None];
        let stats = EquippedGearCombatStats::from_equipped_cards(&empty);

        assert_eq!(stats.shield.capacity, 0.0);
        assert_eq!(stats.shield.recharge_rate, 0.0);
        assert_eq!(stats.shield.recharge_delay_s, 0.0);
        assert_eq!(stats.shield.elemental_resist_name, None);
        assert_eq!(stats.shield.special, ShieldSpecialKind::None);

        assert_eq!(stats.grenade.damage, 0.0);
        assert!((stats.grenade.blast_radius_uu - 450.0).abs() < 1e-6);
        assert!((stats.grenade.fuse_time_s - 1.6).abs() < 1e-6);
        assert_eq!(stats.grenade.delivery_tag, "Lobbed");
        assert_eq!(stats.grenade.max_grenades_bonus, 0);

        assert_eq!(stats.gun_damage_bonus, 0.0);
        assert_eq!(stats.fire_rate_bonus, 0.0);
        assert_eq!(stats.reload_speed_bonus, 0.0);
        assert_eq!(stats.cooldown_rate_bonus, 0.0);
        assert_eq!(stats.max_health_bonus, 0.0);
        assert_eq!(stats.max_health_flat_bonus, 0.0);
        assert_eq!(stats.melee_damage_bonus, 0.0);
        assert_eq!(stats.elemental_damage_bonus, 0.0);
        assert_eq!(stats.elemental_effect_chance_bonus, 0.0);
        assert_eq!(stats.critical_damage_bonus, 0.0);
        assert_eq!(stats.ammo_pool_bonus, 0.0);
        assert!(stats.class_mod_skill_bonuses.is_empty());
    }

    #[test]
    fn starter_maliwan_grenade_defaults_to_lobbed_shock_1_6s_450_uu() {
        let maliwan_grenade = synthetic_gear(
            10,
            GearSlotKind::GrenadeMod,
            "Toy Maliwan Grenade",
            "Maliwan",
            vec![GearStatRow::new("damage", "Grenade Damage", 220.0, "220", 0, Some(true))],
            None,
            None,
        );
        let stats = EquippedGearCombatStats::from_equipped_slots(None, Some(&maliwan_grenade), None, None);
        assert!((stats.grenade.damage - 220.0).abs() < 1e-5);
        assert_eq!(stats.grenade.delivery_tag, "Lobbed");
        assert_eq!(stats.grenade.element_name, "Shock");
        assert!((stats.grenade.fuse_time_s - 1.6).abs() < 1e-5);
        assert!((stats.grenade.blast_radius_uu - 450.0).abs() < 1e-5);
    }

    #[test]
    fn full_four_slot_gear_aggregation_reads_all_stats_and_class_mod_skills() {
        let shield = synthetic_gear(
            101,
            GearSlotKind::Shield,
            "Toy Grounded Amp Shield",
            "Hyperion",
            vec![
                GearStatRow::new("capacity", "Capacity", 640.0, "640", 0, Some(true)),
                GearStatRow::new("rechargerate", "Recharge Rate", 120.0, "120", 0, Some(true)),
                GearStatRow::new("rechargedelay", "Recharge Delay", 2.6, "2.6", 1, Some(false)),
                GearStatRow::new("ampdamage", "Amp Shot Damage", 185.0, "185", 0, Some(true)),
                GearStatRow::new("ampdrain", "Amp Shot Drain", 60.0, "60", 0, Some(false)),
                GearStatRow::new("maxhealth", "Max Health", 55.0, "+55", 0, Some(true)),
            ],
            Some("Grants Shock immunity."),
            Some("shock"),
        );
        let grenade = synthetic_gear(
            102,
            GearSlotKind::GrenadeMod,
            "Toy Longbow Corrosive Burst",
            "Maliwan",
            vec![
                GearStatRow::new("damage", "Grenade Damage", 350.0, "350", 0, Some(true)),
                GearStatRow::new("blastradius", "Blast Radius", 480.0, "480", 0, Some(true)),
                GearStatRow::new("fusetime", "Fuse Time", 0.9, "0.9", 1, Some(false)),
            ],
            None,
            Some("corrosive"),
        );
        let class_mod = synthetic_gear(
            103,
            GearSlotKind::ClassMod,
            "Toy Tactician Mod",
            "Maliwan",
            vec![
                GearStatRow::new("cooldownrate", "Team Cooldown Rate", 18.0, "+18%", 0, Some(true)),
                GearStatRow::new("weapondamage", "Gun Damage", 12.0, "+12%", 0, Some(true)),
                GearStatRow::new("firerate", "Fire Rate", 9.0, "+9%", 0, Some(true)),
                GearStatRow::new("reloadspeed", "Reload Speed", 15.0, "+15%", 0, Some(true)),
                GearStatRow::new("critdamage", "Critical Damage", 20.0, "+20%", 0, Some(true)),
                GearStatRow::new("alpha", "ToyAlpha Skill", 3.0, "+3", 0, Some(true)),
                GearStatRow::new("beta", "ToyBeta Skill", 2.0, "+2", 0, Some(true)),
            ],
            None,
            None,
        );
        let relic = synthetic_gear(
            104,
            GearSlotKind::Relic,
            "Toy Multi-Stat Relic",
            "Eridian",
            vec![
                GearStatRow::new("cooldownrate", "Action Skill Cooldown", 14.5, "+14.5%", 1, Some(true)),
                GearStatRow::new("maxhealth", "Max Health", 25.0, "+25%", 0, Some(true)),
                GearStatRow::new("meleedamage", "Melee Damage", 16.0, "+16%", 0, Some(true)),
                GearStatRow::new("firedamage", "Incendiary Bonus", 22.0, "+22%", 0, Some(true)),
                GearStatRow::new("maxammo", "Max Ammo", 35.0, "+35%", 0, Some(true)),
                GearStatRow::new("maxgrenades", "Max Grenades", 2.0, "+2", 0, Some(true)),
            ],
            None,
            None,
        );

        let equipped = [Some(shield), Some(grenade), Some(class_mod), Some(relic)];
        let stats = EquippedGearCombatStats::from_equipped_cards(&equipped);

        assert!((stats.shield.capacity - 640.0).abs() < 1e-4);
        assert!((stats.shield.recharge_rate - 120.0).abs() < 1e-4);
        assert!((stats.shield.recharge_delay_s - 2.6).abs() < 1e-4);
        assert_eq!(stats.shield.elemental_resist_name.as_deref(), Some("Shock"));
        assert_eq!(
            stats.shield.special,
            ShieldSpecialKind::Amp { amp_damage: 185.0, amp_drain: 60.0 }
        );

        assert!((stats.grenade.damage - 350.0).abs() < 1e-4);
        assert!((stats.grenade.blast_radius_uu - 480.0).abs() < 1e-4);
        assert!((stats.grenade.fuse_time_s - 0.9).abs() < 1e-4);
        assert_eq!(stats.grenade.element_name, "Corrosive");
        assert_eq!(stats.grenade.delivery_tag, "Longbow");
        assert_eq!(stats.grenade.max_grenades_bonus, 2);

        assert!((stats.gun_damage_bonus - 0.12).abs() < 1e-5);
        assert!((stats.fire_rate_bonus - 0.09).abs() < 1e-5);
        assert!((stats.reload_speed_bonus - 0.15).abs() < 1e-5);
        assert!((stats.cooldown_rate_bonus - 0.325).abs() < 1e-5);
        assert!((stats.max_health_bonus - 0.25).abs() < 1e-5);
        assert!((stats.max_health_flat_bonus - 55.0).abs() < 1e-5);
        assert!((stats.melee_damage_bonus - 0.16).abs() < 1e-5);
        assert!((stats.elemental_damage_bonus - 0.22).abs() < 1e-5);
        assert!((stats.critical_damage_bonus - 0.20).abs() < 1e-5);
        assert!((stats.ammo_pool_bonus - 0.35).abs() < 1e-5);
        assert_eq!(
            stats.class_mod_skill_bonuses,
            vec![("ToyAlpha".to_string(), 3), ("ToyBeta".to_string(), 2)]
        );
        // Effective health combines base * (1 + 25%) + 55 flat.
        assert!((stats.effective_max_health(200.0) - 305.0).abs() < 1e-4);

        // Verify InventoryItemCardView parity via from_equipped_card_views.
        let card_views: [Option<InventoryItemCardView>; 4] = equipped.map(|opt| {
            opt.map(|g| InventoryItemCardView {
                id: g.id,
                is_weapon: false,
                gear_slot: Some(g.slot),
                weapon_family: None,
                title: g.title,
                manufacturer: g.manufacturer,
                item_type_label: g.slot.label().to_string(),
                movie_type_icon: g.slot.movie_type_icon().to_string(),
                category_header: None,
                rarity_name: g.rarity_name,
                rarity_color: g.rarity_color,
                level: g.level,
                monetary_value: g.monetary_value,
                mark: ItemMark::None,
                equipped: true,
                active_weapon: false,
                stats: g
                    .stats
                    .into_iter()
                    .map(|r| InventoryStatRowView {
                        key: r.key,
                        label: r.label,
                        display: r.display,
                        value: r.value,
                        pellets: None,
                        decimals: r.decimals,
                        higher_is_better: r.higher_is_better,
                        icon: String::new(),
                        compare: crate::inventory::CompareArrow::None,
                    })
                    .collect(),
                flavor: g.flavor,
                element: g.element,
                fun_stats_markup: g.fun_stats_markup,
            })
        });
        assert_eq!(EquippedGearCombatStats::from_equipped_card_views(&card_views), stats);
    }

    #[test]
    fn shield_special_amp_triggers_only_at_full_shield() {
        let amp_shield = EquippedShieldStats {
            capacity: 500.0,
            recharge_rate: 80.0,
            recharge_delay_s: 3.0,
            elemental_resist_name: None,
            special: ShieldSpecialKind::Amp { amp_damage: 210.0, amp_drain: 65.0 },
        };

        assert_eq!(eval_amp_shot(500.0, 500.0, &amp_shield), (210.0, 65.0));
        assert_eq!(eval_amp_shot(510.0, 500.0, &amp_shield), (210.0, 65.0));
        // Even slight damage prevents Amp activation.
        assert_eq!(eval_amp_shot(499.0, 500.0, &amp_shield), (0.0, 0.0));
        assert_eq!(eval_amp_shot(0.0, 500.0, &amp_shield), (0.0, 0.0));
        assert_eq!(eval_amp_shot(0.0, 0.0, &amp_shield), (0.0, 0.0));

        // Zero-drain Amp shield (0.0 drain) still triggers its Amp damage cleanly.
        let zero_drain = EquippedShieldStats {
            special: ShieldSpecialKind::Amp { amp_damage: 320.0, amp_drain: 0.0 },
            ..amp_shield.clone()
        };
        assert_eq!(eval_amp_shot(500.0, 500.0, &zero_drain), (320.0, 0.0));

        // Non-Amp shield never triggers Amp.
        let plain = EquippedShieldStats::default();
        assert_eq!(eval_amp_shot(500.0, 500.0, &plain), (0.0, 0.0));
    }

    #[test]
    fn shield_special_nova_fires_once_on_break_edge() {
        let nova_shield = EquippedShieldStats {
            capacity: 400.0,
            recharge_rate: 60.0,
            recharge_delay_s: 3.5,
            elemental_resist_name: None,
            special: ShieldSpecialKind::Nova {
                damage: 480.0,
                radius_uu: 620.0,
                element_name: "Incendiary".to_string(),
            },
        };

        // Crossing > 0 -> 0 triggers once.
        assert_eq!(
            eval_shield_break_nova(40.0, 0.0, &nova_shield),
            Some((480.0, 620.0, "Incendiary"))
        );
        // Crossing > 0 -> negative overkill also triggers once.
        assert_eq!(
            eval_shield_break_nova(12.0, -25.0, &nova_shield),
            Some((480.0, 620.0, "Incendiary"))
        );
        // Subsequent hits while already depleted MUST NOT re-fire.
        assert_eq!(eval_shield_break_nova(0.0, 0.0, &nova_shield), None);
        assert_eq!(eval_shield_break_nova(0.0, -10.0, &nova_shield), None);
        assert_eq!(eval_shield_break_nova(-5.0, -20.0, &nova_shield), None);
        // Partial damage or recharging MUST NOT fire.
        assert_eq!(eval_shield_break_nova(400.0, 120.0, &nova_shield), None);
        assert_eq!(eval_shield_break_nova(0.0, 80.0, &nova_shield), None);

        // Non-Nova shield never fires Nova.
        let plain = EquippedShieldStats { capacity: 400.0, ..EquippedShieldStats::default() };
        assert_eq!(eval_shield_break_nova(50.0, 0.0, &plain), None);
    }

    #[test]
    fn shield_special_roid_grants_melee_bonus_only_when_depleted() {
        let roid_shield = EquippedShieldStats {
            capacity: 300.0,
            recharge_rate: 40.0,
            recharge_delay_s: 5.0,
            elemental_resist_name: None,
            special: ShieldSpecialKind::Roid { melee_bonus: 275.0 },
        };

        assert_eq!(eval_roid_melee_bonus(0.0, &roid_shield), 275.0);
        assert_eq!(eval_roid_melee_bonus(-1.0, &roid_shield), 275.0);
        assert_eq!(eval_roid_melee_bonus(0.1, &roid_shield), 0.0);
        assert_eq!(eval_roid_melee_bonus(300.0, &roid_shield), 0.0);

        let plain = EquippedShieldStats::default();
        assert_eq!(eval_roid_melee_bonus(0.0, &plain), 0.0);
    }

    #[test]
    fn shield_card_parser_detects_nova_spike_roid_absorb_and_adaptive_variants() {
        let nova = synthetic_gear(
            301,
            GearSlotKind::Shield,
            "Toy Fire Nova Shield",
            "Maliwan",
            vec![
                GearStatRow::new("capacity", "Capacity", 300.0, "300", 0, Some(true)),
                GearStatRow::new("novadamage", "Nova Damage", 420.0, "420", 0, Some(true)),
                GearStatRow::new("novaradius", "Nova Radius", 610.0, "610", 0, Some(true)),
            ],
            None,
            Some("fire"),
        );
        let spike = synthetic_gear(
            302,
            GearSlotKind::Shield,
            "Toy Corrosive Spike Shield",
            "Maliwan",
            vec![
                GearStatRow::new("capacity", "Capacity", 280.0, "280", 0, Some(true)),
                GearStatRow::new("spikedamage", "Spike Damage", 115.0, "115", 0, Some(true)),
            ],
            None,
            Some("corrosive"),
        );
        let roid = synthetic_gear(
            303,
            GearSlotKind::Shield,
            "Toy Maylay Shield",
            "Bandit",
            vec![
                GearStatRow::new("capacity", "Capacity", 260.0, "260", 0, Some(true)),
                GearStatRow::new("roiddamage", "Roid Damage", 190.0, "190", 0, Some(true)),
            ],
            None,
            None,
        );
        let absorb = synthetic_gear(
            304,
            GearSlotKind::Shield,
            "Toy Absorb Shield",
            "Vladof",
            vec![
                GearStatRow::new("capacity", "Capacity", 310.0, "310", 0, Some(true)),
                GearStatRow::new("absorbchance", "Absorb Chance", 32.0, "32%", 0, Some(true)),
            ],
            None,
            None,
        );
        let adaptive = synthetic_gear(
            305,
            GearSlotKind::Shield,
            "Toy Adaptive Shield",
            "Anshin",
            vec![GearStatRow::new("capacity", "Capacity", 340.0, "340", 0, Some(true))],
            Some("Grants elemental resistance to the last damage type taken."),
            None,
        );

        let nova_s = EquippedGearCombatStats::from_equipped_slots(Some(&nova), None, None, None).shield;
        assert_eq!(
            nova_s.special,
            ShieldSpecialKind::Nova {
                damage: 420.0,
                radius_uu: 610.0,
                element_name: "Incendiary".to_string(),
            }
        );
        let spike_s = EquippedGearCombatStats::from_equipped_slots(Some(&spike), None, None, None).shield;
        assert_eq!(
            spike_s.special,
            ShieldSpecialKind::Spike { damage: 115.0, element_name: "Corrosive".to_string() }
        );
        let roid_s = EquippedGearCombatStats::from_equipped_slots(Some(&roid), None, None, None).shield;
        assert_eq!(roid_s.special, ShieldSpecialKind::Roid { melee_bonus: 190.0 });
        let absorb_s = EquippedGearCombatStats::from_equipped_slots(Some(&absorb), None, None, None).shield;
        assert_eq!(absorb_s.special, ShieldSpecialKind::Absorb { absorb_chance: 0.32 });
        let adaptive_s = EquippedGearCombatStats::from_equipped_slots(Some(&adaptive), None, None, None).shield;
        assert_eq!(adaptive_s.elemental_resist_name.as_deref(), Some("Adaptive"));
        assert_eq!(adaptive_s.special, ShieldSpecialKind::None);
    }

    #[test]
    fn badass_rank_toggle_and_diminishing_returns_curve_and_gear_combination() {
        let mut bar = BadassRankProfile::default();
        assert!(bar.enabled);
        assert_eq!(bar.effective_bonus_fraction(BadassStat::GunDamage), 0.0);

        // Verify strict monotonic growth with strictly diminishing marginal gains per token.
        let mut prev_total = 0.0_f32;
        let mut prev_delta = f32::INFINITY;
        for step in 1..=12u32 {
            let total = bar.spend_token(BadassStat::GunDamage);
            let expected = pow_f64(f64::from(step), BADASS_DIMINISHING_RETURNS_EXPONENT) as f32;
            assert!(
                (total - expected).abs() < 1e-4,
                "token {step}: got {total}, expected {expected}"
            );
            let delta = total - prev_total;
            assert!(total > prev_total, "total must grow monotonically at token {step}");
            assert!(delta > 0.0 && delta < prev_delta, "marginal gain must diminish at token {step}");
            prev_total = total;
            prev_delta = delta;
        }
        assert_eq!(bar.tokens_invested(BadassStat::GunDamage), 12);

        // Spend tokens into the remaining 9 stats too.
        for stat in BadassStat::ALL {
            if stat != BadassStat::GunDamage {
                let pct = bar.spend_token(stat);
                assert!((pct - 1.0).abs() < 1e-5, "{stat:?} first token should yield 1.0%");
                assert!((bar.effective_bonus_fraction(stat) - 0.01).abs() < 1e-6);
            }
        }

        let base_gear = EquippedGearCombatStats {
            shield: EquippedShieldStats {
                capacity: 500.0,
                recharge_rate: 100.0,
                recharge_delay_s: 3.0,
                elemental_resist_name: None,
                special: ShieldSpecialKind::None,
            },
            grenade: EquippedGrenadeStats {
                damage: 200.0,
                ..EquippedGrenadeStats::default()
            },
            gun_damage_bonus: 0.10,
            fire_rate_bonus: 0.05,
            reload_speed_bonus: 0.08,
            max_health_bonus: 0.15,
            melee_damage_bonus: 0.12,
            elemental_effect_chance_bonus: 0.04,
            critical_damage_bonus: 0.20,
            ..EquippedGearCombatStats::default()
        };

        let boosted = base_gear.with_badass_rank(&bar);
        let gun_bar_frac = bar.effective_bonus_fraction(BadassStat::GunDamage);
        assert!((boosted.gun_damage_bonus - (0.10 + gun_bar_frac)).abs() < 1e-5);
        assert!((boosted.fire_rate_bonus - 0.06).abs() < 1e-5);
        assert!((boosted.reload_speed_bonus - 0.09).abs() < 1e-5);
        assert!((boosted.max_health_bonus - 0.16).abs() < 1e-5);
        assert!((boosted.melee_damage_bonus - 0.13).abs() < 1e-5);
        assert!((boosted.elemental_effect_chance_bonus - 0.05).abs() < 1e-5);
        assert!((boosted.critical_damage_bonus - 0.21).abs() < 1e-5);
        assert!((boosted.shield.capacity - 505.0).abs() < 1e-3);
        assert!((boosted.shield.recharge_rate - 101.0).abs() < 1e-3);
        assert!((boosted.grenade.damage - 202.0).abs() < 1e-3);

        // Disabling Badass Rank zeros every effective bonus fraction and returns unboosted gear stats.
        bar.enabled = false;
        for stat in BadassStat::ALL {
            assert_eq!(bar.effective_bonus_fraction(stat), 0.0);
        }
        assert_eq!(base_gear.with_badass_rank(&bar), base_gear);
    }

    #[test]
    fn nan_inf_and_negative_inputs_are_sanitized_everywhere() {
        let bad_shield = synthetic_gear(
            201,
            GearSlotKind::Shield,
            "Toy Broken Shield",
            "Hyperion",
            vec![
                GearStatRow::new("capacity", "Capacity", f32::NAN, "NaN", 0, Some(true)),
                GearStatRow::new("rechargerate", "Recharge Rate", f32::INFINITY, "Inf", 0, Some(true)),
                GearStatRow::new("rechargedelay", "Recharge Delay", f32::NEG_INFINITY, "-Inf", 1, Some(false)),
                GearStatRow::new("ampdamage", "Amp Shot Damage", f32::NAN, "NaN", 0, Some(true)),
                GearStatRow::new("ampdrain", "Amp Shot Drain", f32::INFINITY, "Inf", 0, Some(false)),
                GearStatRow::new("maxhealth", "Max Health", f32::NAN, "NaN", 0, Some(true)),
            ],
            None,
            None,
        );
        let bad_grenade = synthetic_gear(
            202,
            GearSlotKind::GrenadeMod,
            "Toy Broken Grenade",
            "Torgue",
            vec![
                GearStatRow::new("damage", "Grenade Damage", f32::INFINITY, "Inf", 0, Some(true)),
                GearStatRow::new("blastradius", "Blast Radius", f32::NAN, "NaN", 0, Some(true)),
                GearStatRow::new("fusetime", "Fuse Time", f32::NEG_INFINITY, "-Inf", 1, Some(false)),
            ],
            None,
            None,
        );
        let bad_mod = synthetic_gear(
            203,
            GearSlotKind::ClassMod,
            "Toy Broken Mod",
            "Bandit",
            vec![
                GearStatRow::new("weapondamage", "Gun Damage", f32::NAN, "+NaN%", 0, Some(true)),
                GearStatRow::new("firerate", "Fire Rate", f32::INFINITY, "+Inf%", 0, Some(true)),
                GearStatRow::new("cooldownrate", "Cooldown Rate", -9999.0, "-9999%", 0, Some(true)),
                GearStatRow::new("badskill", "BadSkill Skill", f32::NAN, "NaN", 0, Some(true)),
            ],
            None,
            None,
        );

        let parsed = EquippedGearCombatStats::from_equipped_slots(
            Some(&bad_shield),
            Some(&bad_grenade),
            Some(&bad_mod),
            None,
        );
        assert!(parsed.shield.capacity.is_finite() && parsed.shield.capacity == 0.0);
        assert!(parsed.shield.recharge_rate.is_finite() && parsed.shield.recharge_rate == 0.0);
        assert!(parsed.shield.recharge_delay_s.is_finite() && parsed.shield.recharge_delay_s == 0.0);
        assert!(parsed.grenade.damage.is_finite() && parsed.grenade.damage == 0.0);
        assert!(parsed.grenade.blast_radius_uu.is_finite() && (parsed.grenade.blast_radius_uu - 450.0).abs() < 1e-6);
        assert!(parsed.grenade.fuse_time_s.is_finite() && (parsed.grenade.fuse_time_s - 1.6).abs() < 1e-6);
        assert!(parsed.gun_damage_bonus.is_finite() && parsed.gun_damage_bonus == 0.0);
        assert!(parsed.fire_rate_bonus.is_finite() && parsed.fire_rate_bonus == 0.0);
        assert!(parsed.cooldown_rate_bonus.is_finite() && parsed.cooldown_rate_bonus >= MIN_GEAR_BONUS_FRACTION);
        assert!(parsed.max_health_flat_bonus.is_finite() && parsed.max_health_flat_bonus == 0.0);
        assert!(parsed.class_mod_skill_bonuses.is_empty());

        // BadassRankProfile with NaN/Inf/negative values sanitizes cleanly.
        let mut bad_bar = BadassRankProfile {
            enabled: true,
            rank: 42,
            tokens_spent: BadassStatTokens {
                gun_damage_pct: f32::NAN,
                fire_rate_pct: f32::INFINITY,
                reload_speed_pct: f32::NEG_INFINITY,
                shield_capacity_pct: -25.0,
                shield_recharge_rate_pct: 99_999.0,
                max_health_pct: f32::NAN,
                elemental_effect_chance_pct: f32::INFINITY,
                melee_damage_pct: -10.0,
                grenade_damage_pct: f32::NAN,
                critical_damage_pct: 50_000.0,
                shield_recharge_delay_pct: f32::NAN,
                gun_accuracy_pct: f32::INFINITY,
                recoil_reduction_pct: -5.0,
                elemental_effect_damage_pct: 99_999.0,
            },
        };
        assert_eq!(bad_bar.effective_bonus_fraction(BadassStat::GunDamage), 0.0);
        assert_eq!(bad_bar.effective_bonus_fraction(BadassStat::FireRate), 0.0);
        assert_eq!(bad_bar.effective_bonus_fraction(BadassStat::ReloadSpeed), 0.0);
        assert_eq!(bad_bar.effective_bonus_fraction(BadassStat::ShieldCapacity), 0.0);
        assert_eq!(
            bad_bar.effective_bonus_fraction(BadassStat::ShieldRechargeRate),
            MAX_BADASS_BONUS_FRACTION
        );
        assert_eq!(
            bad_bar.effective_bonus_fraction(BadassStat::CriticalDamage),
            MAX_BADASS_BONUS_FRACTION
        );
        // Spending a token on a previously NaN stat recovers cleanly to token 1 (1.0%).
        assert!((bad_bar.spend_token(BadassStat::GunDamage) - 1.0).abs() < 1e-5);

        let combined = parsed.with_badass_rank(&bad_bar);
        assert!(combined.gun_damage_bonus.is_finite());
        assert!(combined.critical_damage_bonus.is_finite());
        assert!(combined.effective_max_health(f32::NAN).is_finite());

        // Runtime helpers reject NaN / Inf cleanly.
        let nan_amp = EquippedShieldStats {
            capacity: 100.0,
            special: ShieldSpecialKind::Amp { amp_damage: f32::NAN, amp_drain: f32::INFINITY },
            ..EquippedShieldStats::default()
        };
        assert_eq!(eval_amp_shot(f32::NAN, 100.0, &nan_amp), (0.0, 0.0));
        assert_eq!(eval_amp_shot(100.0, f32::INFINITY, &nan_amp), (0.0, 0.0));
        assert_eq!(eval_amp_shot(100.0, 100.0, &nan_amp), (0.0, 0.0));

        let nan_nova = EquippedShieldStats {
            capacity: 100.0,
            special: ShieldSpecialKind::Nova {
                damage: f32::INFINITY,
                radius_uu: f32::NAN,
                element_name: "Shock".to_string(),
            },
            ..EquippedShieldStats::default()
        };
        assert_eq!(eval_shield_break_nova(f32::NAN, 0.0, &nan_nova), None);
        assert_eq!(eval_shield_break_nova(10.0, f32::NEG_INFINITY, &nan_nova), None);
        assert_eq!(eval_shield_break_nova(10.0, 0.0, &nan_nova), None);

        let nan_roid = EquippedShieldStats {
            capacity: 100.0,
            special: ShieldSpecialKind::Roid { melee_bonus: f32::INFINITY },
            ..EquippedShieldStats::default()
        };
        assert_eq!(eval_roid_melee_bonus(f32::NAN, &nan_roid), 0.0);
        assert_eq!(eval_roid_melee_bonus(0.0, &nan_roid), 0.0);
    }

    #[test]
    fn weapon_roll_session_and_roll_starter_and_pool_handle_empty_dir_consistently() {
        let dir = std::env::temp_dir().join(format!(
            "ow_loadout_session_empty_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let cfg = LoadoutConfig::default();
        let (sep_lo, sep_notes) = roll_starter_loadout_with_report(&dir, &cfg, None);
        let sep_pool = roll_weapon_pool(&dir, 0x1234, 8, 4, &[]);
        let (comb_lo, comb_notes, comb_pool) = roll_starter_and_pool(&dir, &cfg, None, 0x1234, 8, 4, &[]);
        assert_eq!(comb_lo.slots.len(), sep_lo.slots.len());
        assert_eq!(comb_notes, sep_notes);
        assert_eq!(comb_pool.len(), sep_pool.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p3_weapon_feel_wires_accuracy_pool_kick_recoil_anim_scale_and_glow_impulse() {
        let mut feel = WeaponFeel::new();
        feel.accuracy_pool_mut().reset(false);
        assert_eq!(feel.accuracy_pool().min_value, 2.0);
        assert_eq!(feel.accuracy_pool().max_value, 12.0);
        assert_eq!(feel.accuracy_pool().idle_delay, 0.2);
        assert_eq!(feel.accuracy_pool().idle_rate, -8.0);
        assert!((feel.emissive_scale() - 1.0).abs() < 1e-6);

        // Fire one Pistol shot: accuracy pool rises by 2.5 deg, Kick activates, glow impulse rises to 1.25.
        feel.kick_fire(WeaponFamily::Pistol);
        assert!((feel.accuracy_pool().value - 4.5).abs() < 1e-6);
        assert!(feel.view_kick().target_pitch > 0.0);
        assert!(feel.view_kick().current_pitch > 0.0);
        assert!((feel.emissive_scale() - 1.25).abs() < 1e-6);

        // ADS scales viewmodel recoil animation by ZoomedRecoilAnimScale (0.1 default vs 0.9 Maliwan).
        feel.set_zoom_effect(1.0);
        let (_, ads_default_rot) = feel.local_offset();
        feel.set_zoomed_recoil_anim_scale(0.9);
        let (_, ads_maliwan_rot) = feel.local_offset();
        assert!(
            ads_maliwan_rot[0] > ads_default_rot[0] * 5.0,
            "Maliwan 0.9 ZoomedRecoilAnimScale ({}) must greatly exceed default 0.1 ({})",
            ads_maliwan_rot[0],
            ads_default_rot[0]
        );

        // Hold 0.15 s (< 0.2 s delay): accuracy pool & glow impulse hold, then decay cleanly.
        feel.step(0.15, 0.0, true, false);
        assert!((feel.accuracy_pool().value - 4.5).abs() < 1e-6);
        assert!((feel.emissive_scale() - 1.25).abs() < 1e-6);
        feel.step(0.50, 0.0, true, false);
        assert!((feel.accuracy_pool().value - 2.0).abs() < 1e-6);
        assert!((feel.emissive_scale() - 1.0).abs() < 1e-6);

        // Equip clears kick and glow impulse.
        feel.kick_fire(WeaponFamily::Shotgun);
        assert!((feel.emissive_scale() - 1.25).abs() < 1e-6);
        feel.kick_equip();
        assert!((feel.emissive_scale() - 1.0).abs() < 1e-6);
        assert_eq!(feel.view_kick().target_pitch, 0.0);
    }

    #[test]
    fn cooked_pistol_kick_linear_ads_ramp_and_fov_ratio_scaling() {
        let (impulse, kd) = default_kick_profile_for_family(WeaponFamily::Pistol);
        assert_eq!(impulse, 2.5);
        assert_eq!(kd.up, 1.0);
        assert_eq!(kd.down, 0.1);
        assert_eq!(kd.left, 1.0);
        assert_eq!(kd.right, 1.0);
        assert_eq!(kd.min_vertical, 0.4);
        assert_eq!(kd.min_horizontal, 0.0);
        assert_eq!(kd.speed, 15.0);
        assert_eq!(kd.recovery_time, 0.30);
        assert_eq!(kd.zoom_multiplier, 1.4);

        // Linear ADS ramp: ±dt / 0.20 reaches 0.50 at 0.10 s and exact 1.0 at 0.20 s.
        let mut feel = WeaponFeel::new();
        feel.step(0.10, 0.0, true, true);
        assert!((feel.zoom_effect() - 0.5).abs() < 1e-6);
        feel.step(0.10, 0.0, true, true);
        assert!((feel.zoom_effect() - 1.0).abs() < 1e-6);
        feel.step(0.10, 0.0, true, false);
        assert!((feel.zoom_effect() - 0.5).abs() < 1e-6);
        feel.step(0.10, 0.0, true, false);
        assert_eq!(feel.zoom_effect(), 0.0);

        // Compare hip kick (fov_ratio=1.0, zoom=0.0) vs ADS kick (fov=50/70, zoom=1.0, zoom_mult=1.4).
        let mut hip = WeaponFeel::new();
        hip.set_fov_deg(70.0, 70.0);
        hip.kick_fire(WeaponFamily::Pistol);

        let mut ads = WeaponFeel::new();
        ads.set_zoom_effect(1.0);
        ads.set_fov_deg(50.0, 70.0);
        ads.kick_fire(WeaponFamily::Pistol);

        let expected_fov_ratio = tan_f64(25.0_f64.to_radians()) / tan_f64(35.0_f64.to_radians());
        let expected_scale = expected_fov_ratio * 1.4;
        let actual_scale = ads.view_kick().target_pitch / hip.view_kick().target_pitch;
        assert!(
            (actual_scale - expected_scale).abs() < 1e-5,
            "ADS/hip kick ratio must equal fov_ratio * 1.4 ({expected_scale}), got {actual_scale}"
        );

        // Kick recovers cleanly to exact 0 after 0.30 s recovery + chase settle.
        for _ in 0..55 {
            hip.step(1.0 / 60.0, 0.0, true, false);
        }
        assert_eq!(hip.view_kick_rad(), (0.0, 0.0));
    }
}

#[cfg(test)]
mod w2_maya_campaign_elemental_and_sdu_tests {
    use super::*;

    #[test]
    fn maya_campaign_loadout_builders_scale_across_windshear_liars_berg_and_sanctuary() {
        let windshear = build_maya_windshear_loadout();
        assert_eq!(windshear.tier, MayaCampaignTier::WindshearWaste);
        assert_eq!(windshear.level, 1);
        assert_eq!(windshear.max_health, bl2_player_max_health_for_level(1));
        assert_eq!(windshear.unlocked_weapon_slots, 2);
        assert_eq!(windshear.loadout.len(), 1);
        assert!(windshear.equipped_gear.iter().all(Option::is_none));
        assert_eq!(windshear.eridium_sdu.eridium(), 0);

        let berg_lo = build_maya_liars_berg_loadout(1); // clamps up to 2
        let berg_hi = build_maya_liars_berg_loadout(99); // clamps down to 3
        assert_eq!(berg_lo.level, 2);
        assert_eq!(berg_hi.level, 3);
        assert_eq!(berg_hi.unlocked_weapon_slots, 2);
        assert_eq!(berg_hi.loadout.len(), 2);
        assert!(berg_hi.equipped_gear[GearSlotKind::Shield.index()].is_some());
        assert!(berg_hi.equipped_gear[GearSlotKind::GrenadeMod.index()].is_none());
        assert!(berg_hi.gear_combat_stats.shield.capacity > 0.0);
        assert!(
            berg_hi.loadout.slots[0].stats.damage > windshear.loadout.slots[0].stats.damage,
            "Liar's Berg Lv3 pistol damage must exceed Windshear Lv1"
        );

        let sanc_7 = build_maya_sanctuary_loadout(2); // clamps up to 7
        let sanc_9 = build_maya_sanctuary_loadout(50); // clamps down to 9
        assert_eq!(sanc_7.level, 7);
        assert_eq!(sanc_9.level, 9);
        assert_eq!(sanc_9.unlocked_weapon_slots, MAX_LOADOUT_SLOTS);
        assert_eq!(sanc_9.loadout.len(), 4);
        assert!(sanc_9.equipped_gear.iter().all(Option::is_some));
        assert!(sanc_9.gear_combat_stats.shield.capacity > berg_hi.gear_combat_stats.shield.capacity);
        assert!(sanc_9.gear_combat_stats.grenade.damage > 0.0);
        assert!(sanc_9.gear_combat_stats.cooldown_rate_bonus > 0.0);
        assert!(sanc_9.loadout.slots[0].stats.damage > sanc_7.loadout.slots[0].stats.damage);
        assert_eq!(sanc_9.eridium_sdu.eridium(), 8);
    }

    #[test]
    fn firing_range_elemental_loadout_covers_all_four_trials_and_scales_cleanly() {
        let low = build_firing_range_elemental_loadout(8);
        let high = build_firing_range_elemental_loadout(20);
        assert_eq!(low.len(), 4);
        assert_eq!(high.len(), 4);

        let expected_tags = ["fire", "shock", "corrosive", "slag"];
        for (idx, &tag) in expected_tags.iter().enumerate() {
            let s_lo = &low.slots[idx];
            let s_hi = &high.slots[idx];
            assert_eq!(s_lo.card_element.as_deref(), Some(tag));
            assert_eq!(normalize_card_element(tag).as_deref(), Some(tag));
            assert!(s_lo.mission_weapon);
            assert_eq!(s_lo.level, 8);
            assert_eq!(s_hi.level, 20);
            assert!(s_hi.stats.damage > s_lo.stats.damage * 2.0);
            assert!(s_lo.card_status_chance.is_some_and(|c| c > 0.0 && c.is_finite()));
            if tag == "slag" {
                assert_eq!(s_lo.card_status_dps, Some(0.0));
            } else {
                assert!(s_lo.card_status_dps.is_some_and(|d| d > 0.0 && d.is_finite()));
            }
            assert!(s_lo.part_vector_overrides.iter().any(|(k, _)| k == "p_EmissiveColor"));
        }
    }

    #[test]
    fn eridium_wallet_and_sdu_capacity_modifiers_clamp_and_guard_overflow() {
        let mut sdu = EridiumSduState::new(u32::MAX);
        assert_eq!(sdu.eridium(), MAX_ERIDIUM_WALLET);
        assert_eq!(sdu.add_eridium(100), 0);
        assert_eq!(sdu.backpack_capacity(), BASE_BACKPACK_SLOTS);
        assert_eq!(sdu.bank_capacity(), BASE_BANK_SLOTS);
        assert_eq!(sdu.max_grenades(), BASE_GRENADE_CAPACITY);
        assert_eq!(sdu.all_ammo_caps(), BASE_AMMO_CAPS);

        // Purchase Backpack & Bank & Pistol & Grenade SDUs with Eridium deductions.
        assert_eq!(sdu.purchase_sdu(SduUpgradeKind::Backpack), Ok(1));
        assert_eq!(sdu.eridium(), MAX_ERIDIUM_WALLET - SDU_UPGRADE_COSTS[0]);
        assert_eq!(sdu.backpack_capacity(), BASE_BACKPACK_SLOTS + BACKPACK_SLOTS_PER_SDU);

        assert_eq!(sdu.purchase_sdu(SduUpgradeKind::Bank), Ok(1));
        assert_eq!(sdu.bank_capacity(), BASE_BANK_SLOTS + BANK_SLOTS_PER_SDU);

        assert_eq!(sdu.purchase_sdu(SduUpgradeKind::Grenade), Ok(1));
        assert_eq!(sdu.max_grenades(), BASE_GRENADE_CAPACITY + GRENADES_PER_SDU);

        assert_eq!(sdu.purchase_sdu(SduUpgradeKind::Ammo(WeaponFamily::Pistol)), Ok(1));
        assert_eq!(
            sdu.max_ammo_reserve(WeaponFamily::Pistol),
            BASE_AMMO_CAPS[0] + AMMO_CAP_STEP_PER_SDU[0]
        );

        // PlayLoadout::slot_ammo_caps_with_sdu reflects updated SDU caps cleanly.
        let loadout = build_maya_sanctuary_loadout(8).loadout;
        let caps = loadout.slot_ammo_caps_with_sdu(&sdu);
        assert_eq!(caps.len(), 4);
        assert_eq!(caps[0], BASE_AMMO_CAPS[0] + AMMO_CAP_STEP_PER_SDU[0]);
        assert_eq!(caps[1], BASE_AMMO_CAPS[1]);

        // Clamping reserve ammo rejects negative values and caps above SDU max.
        assert_eq!(sdu.clamp_ammo_reserve(WeaponFamily::Pistol, -50), 0);
        assert_eq!(
            sdu.clamp_ammo_reserve(WeaponFamily::Pistol, i32::MAX),
            BASE_AMMO_CAPS[0] + AMMO_CAP_STEP_PER_SDU[0]
        );

        // Exceeding MAX_SDU_RANK clamps cleanly and rejects further purchases.
        sdu.set_sdu_rank(SduUpgradeKind::Ammo(WeaponFamily::Launcher), u8::MAX);
        assert_eq!(sdu.sdu_rank(SduUpgradeKind::Ammo(WeaponFamily::Launcher)), MAX_SDU_RANK);
        assert_eq!(sdu.next_upgrade_cost(SduUpgradeKind::Ammo(WeaponFamily::Launcher)), None);
        assert_eq!(
            sdu.purchase_sdu(SduUpgradeKind::Ammo(WeaponFamily::Launcher)),
            Err(SduPurchaseError::MaxRankReached)
        );

        // Insufficient Eridium fails without mutating balance or rank; spend never underflows.
        let mut broke = EridiumSduState::new(2);
        assert!(!broke.spend_eridium(5));
        assert_eq!(broke.eridium(), 2);
        assert_eq!(
            broke.purchase_sdu(SduUpgradeKind::Backpack),
            Err(SduPurchaseError::InsufficientEridium {
                required: 4,
                available: 2,
            })
        );
        assert_eq!(broke.eridium(), 2);
        assert_eq!(broke.sdu_rank(SduUpgradeKind::Backpack), 0);
        assert_eq!(broke.add_eridium(5), 5);
        assert_eq!(broke.eridium(), 7);
        assert!(broke.spend_eridium(7));
        assert_eq!(broke.eridium(), 0);
    }

    #[test]
    fn weapon_feel_native_arms_gate_maliwan_scale_and_range_reload_percent_helpers() {
        let mut feel = WeaponFeel::new();
        assert!(!feel.native_arms_active());

        // Procedural mode (default): equip_dip and reload_offset shift weapon down/rolled.
        feel.kick_equip();
        feel.set_reload_progress(Some(0.5));
        let (proc_pos, proc_rot) = feel.local_offset();
        assert!(proc_pos[2] < -10.0, "procedural reload+equip should drop Z, got {proc_pos:?}");
        assert!(proc_rot[2] > 0.2, "procedural reload should roll weapon, got {proc_rot:?}");

        // Native arms mode: procedural reload_offset and equip_dip are zeroed cleanly.
        feel.set_native_arms_active(true);
        assert!(feel.native_arms_active());
        let (nat_pos, nat_rot) = feel.local_offset();
        assert_eq!(nat_pos, [0.0; 3]);
        assert_eq!(nat_rot, [0.0; 3]);
        assert_eq!(feel.local_offset_for_arms(true), ([0.0; 3], [0.0; 3]));
        assert_eq!(feel.local_offset_for_arms(false), (proc_pos, proc_rot));

        // Alias setter works identically.
        feel.set_suppress_procedural_reload_equip(false);
        assert!(!feel.native_arms_active());

        // Manufacturer helper sets 0.9 for Maliwan and 0.1 default otherwise.
        feel.set_manufacturer(Some("Maliwan"));
        assert!((feel.zoomed_recoil_anim_scale() - 0.9).abs() < 1e-6);
        feel.set_manufacturer(Some("Dahl"));
        assert!((feel.zoomed_recoil_anim_scale() - f64::from(DEFAULT_ZOOMED_RECOIL_ANIM_SCALE)).abs() < 1e-6);
        assert!((zoomed_recoil_anim_scale_for_manufacturer(Some("MALIWAN")) - 0.9).abs() < 1e-6);
    }

    #[test]
    fn weapon_feel_zeros_walk_bob_in_ads_and_tames_hipfire_roll_sway() {
        let mut feel = WeaponFeel::new();
        // Walk in hipfire to build up walk bob.
        for _ in 0..30 {
            feel.step(1.0 / 60.0, 440.0, true, false);
        }
        let hip_mag = feel.bob_offset[1].abs() + feel.bob_offset[2].abs();
        assert!(
            hip_mag > 0.1,
            "hipfire grounded walk must still produce gentle bob, got {:?}",
            feel.bob_offset
        );

        // Transition into ADS while moving -> procedural horizontal/vertical bob zeroes out once zoom_effect > 0.5.
        for _ in 0..15 {
            feel.step(1.0 / 60.0, 440.0, true, true);
        }
        assert!(feel.zoom_effect() > 0.5);
        assert_eq!(
            feel.bob_offset,
            [0.0; 3],
            "ADS walk must zero procedural walk bob so Sight_Walk_F does not double-bob"
        );

        // Hipfire kick roll amplitude stays tightly bounded (<= 0.07 rad) even under rapid fire.
        let mut kick_feel = WeaponFeel::new();
        for _ in 0..16 {
            kick_feel.kick_fire(WeaponFamily::AssaultRifle);
            let (_, rot) = kick_feel.local_offset_for_arms(true);
            assert!(
                rot[2].abs() <= 0.07 + 1e-6,
                "hipfire procedural roll sway must stay <= 0.07 rad, got {:?}",
                rot[2]
            );
        }
    }
}
