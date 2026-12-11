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
//! - **Rarity display colours (`rarity_color_for_band`)**: host stand-in RGB palette (**UNVERIFIED**; the game's
//!   `GlobalsDefinition.RarityLevelColors` RGBA bytes are not shipped in the repository).
//! - **First-person weapon feel (`WeaponFeel`)**: deterministic critically-damped springs for fire kickback, equip
//!   dip, walk bob, and reload tilt with strict finite-float clamping (host stand-in, **UNVERIFIED**).
//! - **Phaselock play controller (`PhaselockPlayState`)**: host-side `F` Action Skill timer and targeting helper
//!   (`duration = 5.0 s`, `cooldown = 13.0 s`, `range = 2500.0 uu`, strictly hostile enemy-only targeting using
//!   BL2's `ow_skills::phaselock` auto-aim magnetism cone with BL2's `1.0 s` `ReleaseBufferTime` `FizzleOut`
//!   cooldown-pool drain/snap lifecycle and no fake mid-air orb; host stand-in, **UNVERIFIED**).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_core::fmt::fmt_f;
use ow_core::num::{cos_f64, exp_f64, sin_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::rand::{CrtRand, CrtStream, Rand15};
use ow_core::{DetMap, DetSet, NotYet, ObjectPath, ParityMode};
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
use ow_object::ids::{ObjRef, PropId};
use ow_package::package::Package;
use ow_package::props::{self, PropValue};
use ow_package::schema::SchemaTyper;
use ow_skills::phaselock::{self, AutoAim, Candidate as PhaselockAimCandidate};

use crate::sim::PhaselockHudState;
use crate::weapon::{DEFAULT_RELOAD_COMPLETE_PERCENT, Gun, WeaponEvaluator, WeaponStats};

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

/// Default starter weapon families rolled across slots 1..4 (host choice, UNVERIFIED).
pub const STARTER_FAMILIES: [WeaponFamily; 4] = [
    WeaponFamily::Pistol,
    WeaponFamily::Smg,
    WeaponFamily::AssaultRifle,
    WeaponFamily::Shotgun,
];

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

/// Host stand-in display colour (`[r, g, b]` in `0.0..=1.0`) for a rarity tier (**UNVERIFIED** host display palette).
pub fn rarity_color_for_band(rarity_name: &str) -> [f32; 3] {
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
        let rarity_name = rarity_name.into();
        let rarity_color = rarity_color_for_band(&rarity_name);
        let gun = Gun::new(Ok(stats.clone()));
        let monetary_value = fallback_weapon_monetary_value(level, &rarity_name);
        Self {
            display_name: display_name.into(),
            manufacturer: manufacturer.into(),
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
    let range = data
        .get(&recipe.weapon_type)
        .and_then(|p| p.at("WeaponRange").number())
        .filter(|r| r.is_finite() && *r > 0.0);

    let mut ws = WeaponStats::new(damage, fire_interval, projectiles, range);
    ws.automatic_burst_count = automatic_burst_count;
    ws.burst_interval = burst_interval;
    ws.spread_degrees = spread_degrees;
    ws.clip_size = clip_size;
    ws.shot_cost = shot_cost;
    ws.reload_time = reload_time;
    ws.reload_complete_percent = DEFAULT_RELOAD_COMPLETE_PERCENT;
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
        // Fill any missing magazine/reload metadata from offline weapon_attributes if available.
        if (ws.clip_size.is_none() || ws.reload_time.is_none())
            && let (Some(d), Some(r)) = (data, recipe)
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
    let (cooked, _) = resolve_cooked_and_content_root(cooked_or_install);
    let (census_input, mut loaded_packages, mut notes) =
        build_weapon_census_with_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly);
    let part_holders = build_holder_index(&census_input);
    let max_slots = config.max_slots.clamp(1, MAX_LOADOUT_SLOTS);
    let level_i32 = i32::try_from(config.level).unwrap_or(DEFAULT_LOADOUT_LEVEL as i32).clamp(1, 80);

    let roll_data = RollData::new(&census_input).ok();
    // Share a single DefStore/Vm/World evaluator across all starter slots to avoid re-scanning cooked packages per slot.
    let mut evaluator = WeaponEvaluator::open(&cooked).ok();
    let mut slots: Vec<LoadoutSlot> = Vec::with_capacity(max_slots);
    let mut used_families: DetSet<WeaponFamily> = DetSet::new();

    // Optional --weapon FILE override occupies slot 0.
    if let Some(override_spec) = weapon_override {
        match build_override_slot(
            &mut evaluator,
            override_spec,
            roll_data.as_ref(),
            &part_holders,
            &mut loaded_packages,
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

    let Some(data) = roll_data else {
        notes.push("could not initialize RollData from cooked packages".to_string());
        return (PlayLoadout::new(slots), notes);
    };

    if census_input.paths.is_empty() {
        notes.push(format!("no .upk weapon exports found under {}", cooked.display()));
        return (PlayLoadout::new(slots), notes);
    }

    let reg = build_from_census(census_input, &python_path_text(&cooked.to_string_lossy()));
    let by_family = weapon_balances_by_family(&reg, Some(&data));
    let Ok(snap) = balance_snapshot(level_i32) else {
        notes.push(format!("invalid balance snapshot for level {level_i32}"));
        return (PlayLoadout::new(slots), notes);
    };
    let Ok(sys) = AttributeSystem::standard() else {
        notes.push("could not initialize AttributeSystem".to_string());
        return (PlayLoadout::new(slots), notes);
    };
    let mut attr_world = RollAttrWorld::new();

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
        let Some(candidates) = by_family.get(&family) else {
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
            let mut rw = RollWorld::new(&mut attr_world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
            let rolled = match roll(&reg, &obj_path, &mut cx) {
                Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
                _ => continue,
            };

            let Ok(mut slot) = build_rolled_slot(rolled, &data, &mut evaluator, &part_holders, &mut loaded_packages)
            else {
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
    let (cooked, _) = resolve_cooked_and_content_root(cooked_or_install);
    let (census_input, mut loaded_packages, _) =
        build_weapon_census_with_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly);
    if census_input.paths.is_empty() {
        return Vec::new();
    }
    let part_holders = build_holder_index(&census_input);
    let Ok(data) = RollData::new(&census_input) else {
        return Vec::new();
    };
    let mut evaluator = WeaponEvaluator::open(&cooked).ok();
    let reg = build_from_census(census_input, &python_path_text(&cooked.to_string_lossy()));
    let by_family = weapon_balances_by_family(&reg, Some(&data));
    let level_i32 = i32::try_from(level.clamp(1, 80)).unwrap_or(DEFAULT_LOADOUT_LEVEL as i32);
    let Ok(snap) = balance_snapshot(level_i32) else {
        return Vec::new();
    };
    let Ok(sys) = AttributeSystem::standard() else {
        return Vec::new();
    };
    let mut attr_world = RollAttrWorld::new();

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
            match by_family.get(&fam) {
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
            let mut rw = RollWorld::new(&mut attr_world, &mut rng, false);
            let mut cx = RollCx::new(&snap, EvalCx::new(&mut rw), &sys, &data, ParityMode::Reference);
            let rolled = match roll(&reg, &obj_path, &mut cx) {
                Ok(RollResult::Item(item)) if item.kind == "weapon" => *item,
                _ => continue,
            };
            if let Ok(slot) = build_rolled_slot(rolled, &data, &mut evaluator, &part_holders, &mut loaded_packages) {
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

    fn kick(&mut self, pos_delta: f64, vel_delta: f64, limit: f64) {
        if pos_delta.is_finite() {
            self.pos = (self.pos + pos_delta).clamp(-limit, limit);
        }
        if vel_delta.is_finite() {
            let v_limit = limit * 24.0;
            self.vel = (self.vel + vel_delta).clamp(-v_limit, v_limit);
        }
    }

    fn reset(&mut self) {
        self.pos = 0.0;
        self.vel = 0.0;
    }
}

/// Deterministic first-person weapon feel controller: fire recoil kick, equip-raise dip, grounded walk bob, and
/// reload tilt (**UNVERIFIED** host stand-in; game camera/weapon springs are not read).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponFeel {
    recoil_back: Spring1D,
    recoil_pitch: Spring1D,
    recoil_yaw: Spring1D,
    recoil_roll: Spring1D,
    equip_dip: Spring1D,
    shot_counter: u64,
    bob_phase: f64,
    bob_amp: f64,
    /// Current grounded walk-bob translation offset `[x, y, z]` in uu (host stand-in, UNVERIFIED).
    pub bob_offset: [f32; 3],
    /// Optional active reload progress (`0.0..=1.0`) folded into [`WeaponFeel::local_offset`].
    reload_progress: Option<f32>,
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

impl WeaponFeel {
    pub fn new() -> Self {
        Self {
            recoil_back: Spring1D::default(),
            recoil_pitch: Spring1D::default(),
            recoil_yaw: Spring1D::default(),
            recoil_roll: Spring1D::default(),
            equip_dip: Spring1D::default(),
            shot_counter: 0,
            bob_phase: 0.0,
            bob_amp: 0.0,
            bob_offset: [0.0; 3],
            reload_progress: None,
        }
    }

    /// Sets or clears the current reload progress (`0.0..=1.0`) so [`WeaponFeel::local_offset`] includes reload tilt.
    pub fn set_reload_progress(&mut self, progress: Option<f32>) {
        self.reload_progress = progress.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0));
    }

    /// Applies a deterministic fire kick (kickback translation + pitch kick + alternating micro roll/yaw) tuned to
    /// `weapon_type` (**UNVERIFIED** host stand-in recoil profile).
    pub fn kick_fire(&mut self, weapon_type: WeaponFamily) {
        let sign = if self.shot_counter.is_multiple_of(2) { 1.0 } else { -1.0 };
        self.shot_counter = self.shot_counter.wrapping_add(1);
        let (back_uu, pitch_rad, roll_rad, yaw_rad) = match weapon_type {
            WeaponFamily::Pistol => (-2.2, 0.055, 0.020, 0.008),
            WeaponFamily::Smg => (-1.1, 0.025, 0.012, 0.006),
            WeaponFamily::AssaultRifle => (-2.0, 0.042, 0.016, 0.007),
            WeaponFamily::Shotgun => (-5.2, 0.120, 0.038, 0.012),
            WeaponFamily::SniperRifle => (-4.6, 0.110, 0.026, 0.009),
            WeaponFamily::Launcher => (-6.5, 0.145, 0.032, 0.010),
        };
        self.recoil_back.kick(back_uu * 0.45, back_uu * 7.5, 10.0);
        self.recoil_pitch.kick(pitch_rad * 0.45, pitch_rad * 7.5, 0.35);
        self.recoil_roll.kick(sign * roll_rad * 0.4, sign * roll_rad * 6.0, 0.20);
        self.recoil_yaw.kick(-sign * yaw_rad * 0.4, -sign * yaw_rad * 5.0, 0.12);
    }

    /// Starts a smooth weapon-raise dip when switching slots (`1`-`4`), clearing previous recoil impulses
    /// (**UNVERIFIED** host stand-in).
    pub fn kick_equip(&mut self) {
        self.recoil_back.reset();
        self.recoil_pitch.reset();
        self.recoil_yaw.reset();
        self.recoil_roll.reset();
        self.reload_progress = None;
        self.equip_dip.pos = -1.0;
        self.equip_dip.vel = 0.0;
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

    /// Advances recoil springs, equip dip, and grounded walk bob by `dt` seconds.
    ///
    /// Non-finite or non-positive `dt` is ignored safely; non-finite `move_speed` is treated as `0.0`.
    pub fn step(&mut self, dt: f32, move_speed: f32, grounded: bool, aiming: bool) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let dt_f = f64::from(dt);
        self.recoil_back.step(dt_f, 18.0);
        self.recoil_pitch.step(dt_f, 16.0);
        self.recoil_yaw.step(dt_f, 15.0);
        self.recoil_roll.step(dt_f, 15.0);
        self.equip_dip.step(dt_f, 11.0);

        let speed = if move_speed.is_finite() && move_speed > 0.0 {
            f64::from(move_speed)
        } else {
            0.0
        };
        let speed_norm = (speed / BOB_REF_SPEED_UU).clamp(0.0, 1.5);
        let target_amp = if grounded && speed_norm > 0.02 {
            speed_norm * if aiming { 0.30 } else { 1.0 }
        } else {
            0.0
        };
        let blend = 1.0 - exp_f64(-10.0 * dt_f);
        self.bob_amp += (target_amp - self.bob_amp) * blend;
        if !self.bob_amp.is_finite() || self.bob_amp < 1e-4 {
            self.bob_amp = 0.0;
            self.bob_offset = [0.0; 3];
            return;
        }

        let phase_dt = dt_f.min(0.25);
        let freq = 9.5 * speed_norm.clamp(0.5, 1.4);
        self.bob_phase = (self.bob_phase + phase_dt * freq) % (2.0 * std::f64::consts::PI);
        let sway_y = cos_f64(self.bob_phase) * 1.10 * self.bob_amp;
        let sway_z = sin_f64(2.0 * self.bob_phase) * 0.85 * self.bob_amp;
        self.bob_offset = [
            0.0,
            clamp_finite(sway_y, MAX_FEEL_POS_UU),
            clamp_finite(sway_z, MAX_FEEL_POS_UU),
        ];
    }

    /// Returns the combined local first-person weapon transform offset: `(position_uu, [pitch, yaw, roll]_rad)` with
    /// strict finite-float clamping.
    pub fn local_offset(&self) -> ([f32; 3], [f32; 3]) {
        let equip = self.equip_dip.pos; // -1.0 at start -> 0.0 at rest
        let (rel_pos, rel_rot) = match self.reload_progress {
            Some(p) => Self::reload_offset(p),
            None => ([0.0; 3], [0.0; 3]),
        };

        let px = self.recoil_back.pos + f64::from(self.bob_offset[0]) + f64::from(rel_pos[0]) + equip * 2.5;
        let py = f64::from(self.bob_offset[1]) + f64::from(rel_pos[1]);
        let pz = f64::from(self.bob_offset[2]) + f64::from(rel_pos[2]) + equip * 10.0;

        let pitch = self.recoil_pitch.pos + f64::from(rel_rot[0]) + equip * 0.35;
        let yaw = self.recoil_yaw.pos + f64::from(rel_rot[1]);
        let roll = self.recoil_roll.pos + f64::from(rel_rot[2]) - equip * 0.12;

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

    /// True when all springs and walk bob have converged to rest.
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

// Compile-time Send guarantees so Wave 2 (G4) can carry loadout/feel/Phaselock state across Snapshot/thread boundaries.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<GestaltParts>();
    is_send::<LoadoutSlot>();
    is_send::<PlayLoadout>();
    is_send::<WeaponFeel>();
    is_send::<PhaselockPlayState>();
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
