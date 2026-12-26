//! Owner: lanes SK1-SIREN-SKILL-TREE-ASSETS & WC1-MULTI-VAULT-HUNTER-SKILL-TREES. Pure-Rust
//! extraction of Borderlands 2 playable class skill trees (`SkillTreeDefinition`,
//! `SkillTreeBranchDefinition`, `SkillDefinition`, `AttributePresentationDefinition`, per-grade
//! attribute math, UTF-16 `.int` localization, PC key-alias expansion, and icon/portrait
//! `GFxUI.SwfMovie` conversion) for all 6 playable Vault Hunter classes.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room pure-Rust port of the project's
//! `tools/prepare_skill_tree.py`, `tools/skill_stats.py`, and `tools/weapon_recipe.py`
//! (`attribute_value` / `formula_value`), generalized to all 6 playable Vault Hunter classes.
//! Reads the player's own installed Borderlands 2 packages at runtime; no game-derived strings,
//! tables, or colour palettes are embedded in this module (`AGENTS.md` rule 1).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Tier column placement (`1 -> [1]`, `2 -> [0, 2]`, `3 -> [0, 1, 2]`), branch child order,
//!   `BONUS_GRADES = 7`, `[skill]...[-skill]` HTML rewrite with host default gold `#FFD100`,
//!   fallback key-alias defaults (`Action.ActionSkill -> "F"`, `Action.Melee -> "V"`),
//!   `SkillEffectDefinitions` / `SkillEffectPresentations` matching, `format_number` rounding and
//!   sign rules, `AttributeInitializationData` evaluation, and the [`VaultHunterId`] 6-class
//!   descriptor table / DLC package discovery stand-ins are **UNVERIFIED** in the running game
//!   (observations from installed packages, local UI traces, and native evaluator notes, not
//!   Gearbox source).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_core::fmt::fmt_f;
use ow_core::install;
use ow_core::num::{RoundingMode, f32r, pow_f64, round_half_even, round_mode};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

use crate::swf_movie::{
    MovieConvertSummary, SwfMovieError, convert_package_movie, decode_int_text,
    resolve_virtual_asset,
};

/// Standard UE3 property stream byte offset (`NetIndex` word) for skill and attribute exports.
pub const SKILL_PROPERTY_OFFSET: usize = 4;

/// Extra grades computed past `MaxGrade` so Class Mod bonuses display accurate numbers
/// (`tools/prepare_skill_tree.py`; UNVERIFIED).
pub const BONUS_GRADES: u8 = 7;

/// Host default gold hex colour for `[skill]...[-skill]` inline tags (`UNVERIFIED`; no
/// game-derived colour table is embedded in tracked code).
pub const DEFAULT_SKILL_TAG_COLOR: &str = "#FFD100";

/// Maximum recursion depth for `AttributeInitializationData` formulas and range restrictions.
const MAX_INIT_DEPTH: usize = 16;

/// Maximum file byte length hashed with FNV-1a 64-bit inside cache keys so synthetic same-size
/// in-place rewrites within one filesystem `mtime` tick never collide (`UNVERIFIED` host cache
/// tuning constant).
const SMALL_FILE_FINGERPRINT_LIMIT: u64 = 256 * 1024;

/// Maximum number of extracted [`SkillTreeBundle`] entries retained in the process-wide bounded
/// cache (`UNVERIFIED` host cache capacity constant).
const SKILL_TREE_BUNDLE_CACHE_MAX_ENTRIES: usize = 16;

/// Maximum number of parsed `.int` localization directories retained in the process-wide bounded
/// cache (`UNVERIFIED` host cache capacity constant).
const SKILL_TREE_LOC_CACHE_MAX_ENTRIES: usize = 16;

/// Maximum number of per-package single-pass export indices retained in the process-wide bounded
/// cache across character switches (`UNVERIFIED` host cache capacity constant).
const SKILL_TREE_INDEX_CACHE_MAX_ENTRIES: usize = 16;

// ------------------------------------------------------------------------------------------------ Public data types

/// One formatted stat line in a skill's info box (`before` + `number` + `after`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillStatLine {
    pub before: String,
    pub number: String,
    pub after: String,
}

/// Localized UI strings used by the StatusMenu Skills screen (`WillowGame.int`
/// `[SkillTreeGFxObject]`).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillTreeStrings {
    pub next_level: String,
    pub spend_point: String,
    pub overview: String,
    pub close: String,
    pub class_mod_bonus: String,
    pub class_mod_untrained: String,
    pub point_singular: String,
    pub point_plural: String,
}

/// One extracted skill node (either the class Action Skill or a tree tier skill).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillTreeAssetNode {
    pub id: String,
    pub name: String,
    pub description_html: String,
    pub max_grade: u8,
    pub kill_skill: bool,
    pub icon_url: String,
    /// Column index (`0..=2`), derived from tier skill count (`UNVERIFIED`).
    pub cell: u8,
    /// Per-grade stat lines indexed by grade `0..=(max_grade + BONUS_GRADES)`.
    pub stats_by_grade: Vec<Vec<SkillStatLine>>,
}

/// One horizontal tier inside a skill branch.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillTreeAssetTier {
    pub points_to_unlock_next: u32,
    pub skills: Vec<SkillTreeAssetNode>,
}

/// One vertical branch of a class's skill tree.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillTreeAssetBranch {
    pub id: String,
    pub name: String,
    pub tiers: Vec<SkillTreeAssetTier>,
}

/// Complete extracted skill tree asset bundle (definitions, localized text, per-grade stat lines,
/// and converted uncompressed `FWS` icon/portrait SWF movies).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillTreeBundle {
    pub class_name: String,
    pub points_title: String,
    pub portrait_url: String,
    pub action_skill: SkillTreeAssetNode,
    pub action_skill_points: u32,
    pub branches: Vec<SkillTreeAssetBranch>,
    pub strings: SkillTreeStrings,
    /// Virtual relative path (e.g. `"SharedSkillIcons_Siren/<Icon>.swf"`,
    /// `"UI_CharacterPortraits/Siren.swf"`) -> uncompressed `FWS` bytes.
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion reports in conversion order.
    pub movies: Vec<MovieConvertSummary>,
    /// Unresolved attributes, missing presentations, or missing localization keys encountered
    /// without failing extraction.
    pub unresolved_notes: Vec<String>,
}

impl SkillTreeBundle {
    /// Resolves a virtual asset path or Scaleform `"/ package/<Owner>/<Name>"` movie URL against
    /// `self.virtual_assets`, rejecting `..` traversal segments after `"/ package/"`.
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        let normalized = url.replace('\\', "/");
        if normalized
            .as_bytes()
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"/ package/"))
        {
            let trimmed = normalized.get(10..)?.trim_start_matches('/');
            if trimmed.is_empty() || trimmed.split('/').any(|seg| seg == "..") {
                return None;
            }
            if let Some(bytes) = resolve_virtual_asset(&self.virtual_assets, trimmed) {
                return Some(bytes);
            }
            if !trimmed.to_ascii_lowercase().ends_with(".swf") {
                let with_ext = format!("{trimmed}.swf");
                if let Some(bytes) = resolve_virtual_asset(&self.virtual_assets, &with_ext) {
                    return Some(bytes);
                }
            }
            return None;
        }
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

/// Export paths and localization identifiers for one playable class's skill tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillTreeSpec<'a> {
    /// Full export path of the `SkillTreeDefinition` (e.g. `"GD_Siren_Streaming.SkillTree.SkillTree_Siren"`).
    pub tree_path: &'a str,
    /// Full export path of the character portrait `SwfMovie` (e.g. `"UI_CharacterPortraits.Siren"`).
    pub portrait_path: &'a str,
    /// `.int` file stem localizing the class's skills (e.g. `"GD_Siren_Skills"`).
    pub skills_loc_stem: &'a str,
    /// `[SkillTreeMovie]` key in `WillowGame.int` for the class name (e.g. `"SkillsSirenClassString"`).
    pub class_string_key: &'a str,
    /// Source package filename recorded in `MovieConvertSummary` for skill icon movies.
    pub skill_package_label: &'a str,
    /// Source package filename recorded in `MovieConvertSummary` for the portrait movie.
    pub portrait_package_label: &'a str,
}

/// Default [`SkillTreeSpec`] for Maya (Siren) in Borderlands 2.
pub const SIREN_SKILL_TREE_SPEC: SkillTreeSpec<'static> = VaultHunterId::Siren.skill_tree_spec();

/// Playable Borderlands 2 Vault Hunter class identifier (`UNVERIFIED` host stand-in for Phase 6
/// multi-class skill-tree extraction).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VaultHunterId {
    Siren,
    Commando,
    Gunzerker,
    Assassin,
    Mechromancer,
    Psycho,
}

struct VaultHunterDescriptor {
    class_key: &'static str,
    character_class_path: &'static str,
    streaming_package_hints: &'static [&'static str],
    portrait_package_hints: &'static [&'static str],
    dlc_loc_subpath: Option<&'static str>,
    spec: SkillTreeSpec<'static>,
}

const SIREN_DESC: VaultHunterDescriptor = VaultHunterDescriptor {
    class_key: "siren",
    character_class_path: "GD_Siren.Character.CharClass_Siren",
    streaming_package_hints: &["GD_Siren_Streaming_SF.upk"],
    portrait_package_hints: &["Startup.upk"],
    dlc_loc_subpath: None,
    spec: SkillTreeSpec {
        tree_path: "GD_Siren_Streaming.SkillTree.SkillTree_Siren",
        portrait_path: "UI_CharacterPortraits.Siren",
        skills_loc_stem: "GD_Siren_Skills",
        class_string_key: "SkillsSirenClassString",
        skill_package_label: "GD_Siren_Streaming_SF.upk",
        portrait_package_label: "Startup.upk",
    },
};

const COMMANDO_DESC: VaultHunterDescriptor = VaultHunterDescriptor {
    class_key: "soldier",
    character_class_path: "GD_Soldier.Character.CharClass_Soldier",
    streaming_package_hints: &["GD_Soldier_Streaming_SF.upk"],
    portrait_package_hints: &["Startup.upk"],
    dlc_loc_subpath: None,
    spec: SkillTreeSpec {
        tree_path: "GD_Soldier_Streaming.SkillTree.SkillTree_Soldier",
        portrait_path: "UI_CharacterPortraits.Soldier",
        skills_loc_stem: "GD_Soldier_Skills",
        class_string_key: "SkillsSoldierClassString",
        skill_package_label: "GD_Soldier_Streaming_SF.upk",
        portrait_package_label: "Startup.upk",
    },
};

const GUNZERKER_DESC: VaultHunterDescriptor = VaultHunterDescriptor {
    class_key: "mercenary",
    character_class_path: "GD_Mercenary.Character.CharClass_Mercenary",
    streaming_package_hints: &["GD_Mercenary_Streaming_SF.upk"],
    portrait_package_hints: &["Startup.upk"],
    dlc_loc_subpath: None,
    spec: SkillTreeSpec {
        tree_path: "GD_Mercenary_Streaming.SkillTree.SkillTree_Mercenary",
        portrait_path: "UI_CharacterPortraits.Gunzerker",
        skills_loc_stem: "GD_Mercenary_Skills",
        class_string_key: "SkillsHeavyClassString",
        skill_package_label: "GD_Mercenary_Streaming_SF.upk",
        portrait_package_label: "Startup.upk",
    },
};

const ASSASSIN_DESC: VaultHunterDescriptor = VaultHunterDescriptor {
    class_key: "assassin",
    character_class_path: "GD_Assassin.Character.CharClass_Assassin",
    streaming_package_hints: &["GD_Assassin_Streaming_SF.upk"],
    portrait_package_hints: &["Startup.upk"],
    dlc_loc_subpath: None,
    spec: SkillTreeSpec {
        tree_path: "GD_Assassin_Streaming.SkillTree.SkillTree_Assassin",
        portrait_path: "UI_CharacterPortraits.Assassin",
        skills_loc_stem: "GD_Assassin_Skills",
        class_string_key: "SkillsHunterClassString",
        skill_package_label: "GD_Assassin_Streaming_SF.upk",
        portrait_package_label: "Startup.upk",
    },
};

const MECHROMANCER_DESC: VaultHunterDescriptor = VaultHunterDescriptor {
    class_key: "mechromancer",
    character_class_path: "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer",
    streaming_package_hints: &[
        "GD_Tulip_Mechro_Streaming_SF.upk",
        "DLC/Tulip/Compat/Content/GD_Tulip_Mechro_Streaming_SF.upk",
    ],
    portrait_package_hints: &[
        "Tulip_Startup_SF.upk",
        "DLC/Tulip/Compat/Content/Tulip_Startup_SF.upk",
    ],
    dlc_loc_subpath: Some("DLC/Tulip/Compat/Localization/INT"),
    spec: SkillTreeSpec {
        tree_path: "GD_Tulip_Mechro_Streaming.SkillTree.SkillTree_Mechromancer",
        portrait_path: "UI_Tulip_CharacterPortraits.Mechromancer",
        skills_loc_stem: "GD_Tulip_Mechromancer_Skills",
        class_string_key: "SkillsMechromancerClassString",
        skill_package_label: "GD_Tulip_Mechro_Streaming_SF.upk",
        portrait_package_label: "Tulip_Startup_SF.upk",
    },
};

const PSYCHO_DESC: VaultHunterDescriptor = VaultHunterDescriptor {
    class_key: "psycho",
    character_class_path: "GD_Lilac_PlayerClass.Character.CharClass_LilacPlayerClass",
    streaming_package_hints: &[
        "GD_Lilac_Psycho_Streaming_SF.upk",
        "DLC/Lilac/Compat/Content/GD_Lilac_Psycho_Streaming_SF.upk",
    ],
    portrait_package_hints: &[
        "Lilac_Startup_SF.upk",
        "DLC/Lilac/Compat/Content/Lilac_Startup_SF.upk",
    ],
    dlc_loc_subpath: Some("DLC/Lilac/Compat/Localization/INT"),
    spec: SkillTreeSpec {
        tree_path: "GD_Lilac_Psycho_Streaming.SkillTree.SkillTree_LilacPlayerClass",
        portrait_path: "UI_Lilac_CharacterPortraits.Psycho",
        skills_loc_stem: "GD_Lilac_SkillsBase",
        class_string_key: "SkillsPsychoClassString",
        skill_package_label: "GD_Lilac_Psycho_Streaming_SF.upk",
        portrait_package_label: "Lilac_Startup_SF.upk",
    },
};

impl VaultHunterId {
    /// All 6 playable Borderlands 2 Vault Hunters in canonical deterministic order.
    pub const ALL: &'static [VaultHunterId] = &[
        Self::Siren,
        Self::Commando,
        Self::Gunzerker,
        Self::Assassin,
        Self::Mechromancer,
        Self::Psycho,
    ];

    const fn descriptor(self) -> &'static VaultHunterDescriptor {
        match self {
            Self::Siren => &SIREN_DESC,
            Self::Commando => &COMMANDO_DESC,
            Self::Gunzerker => &GUNZERKER_DESC,
            Self::Assassin => &ASSASSIN_DESC,
            Self::Mechromancer => &MECHROMANCER_DESC,
            Self::Psycho => &PSYCHO_DESC,
        }
    }

    /// Lowercase internal UE3 class key (`"siren"`, `"soldier"`, `"mercenary"`, `"assassin"`,
    /// `"mechromancer"`, `"psycho"`).
    pub const fn class_key(self) -> &'static str {
        self.descriptor().class_key
    }

    /// UE3 `WillowGame.PlayerClassDefinition` export path (`UNVERIFIED` in the running game;
    /// observed in `Startup.upk`, `Tulip_Startup_SF.upk`, and `Lilac_Startup_SF.upk`).
    pub const fn character_class_path(self) -> &'static str {
        self.descriptor().character_class_path
    }

    /// UE3 `WillowGame.SkillTreeDefinition` export path (`UNVERIFIED` in the running game;
    /// observed in each class's streaming `.upk`).
    pub const fn skill_tree_def_path(self) -> &'static str {
        self.descriptor().spec.tree_path
    }

    /// Streaming `.upk` filename / relative DLC package hints searched under `cooked_dir` and
    /// discovered DLC content roots (`UNVERIFIED` host stand-in).
    pub const fn streaming_package_hints(self) -> &'static [&'static str] {
        self.descriptor().streaming_package_hints
    }

    /// Complete [`SkillTreeSpec`] for this Vault Hunter (`UNVERIFIED` host stand-in).
    pub const fn skill_tree_spec(self) -> SkillTreeSpec<'static> {
        let s = &self.descriptor().spec;
        SkillTreeSpec {
            tree_path: s.tree_path,
            portrait_path: s.portrait_path,
            skills_loc_stem: s.skills_loc_stem,
            class_string_key: s.class_string_key,
            skill_package_label: s.skill_package_label,
            portrait_package_label: s.portrait_package_label,
        }
    }

    /// Whether this class ships in an optional DLC package rather than base `CookedPCConsole`.
    pub const fn is_dlc(self) -> bool {
        self.descriptor().dlc_loc_subpath.is_some()
    }

    /// Resolves a character name, class title, internal class key, or full UE3 class/tree path
    /// case-insensitively (`UNVERIFIED` host stand-in).
    pub fn from_class_hint(hint: &str) -> Option<Self> {
        let key = hint.trim().to_ascii_lowercase();
        match key.as_str() {
            "maya"
            | "siren"
            | "gd_siren.character.charclass_siren"
            | "gd_siren_streaming.skilltree.skilltree_siren" => Some(Self::Siren),
            "axton"
            | "soldier"
            | "commando"
            | "gd_soldier.character.charclass_soldier"
            | "gd_soldier_streaming.skilltree.skilltree_soldier" => Some(Self::Commando),
            "salvador"
            | "mercenary"
            | "gunzerker"
            | "gd_mercenary.character.charclass_mercenary"
            | "gd_mercenary_streaming.skilltree.skilltree_mercenary" => Some(Self::Gunzerker),
            "zer0"
            | "zero"
            | "assassin"
            | "gd_assassin.character.charclass_assassin"
            | "gd_assassin_streaming.skilltree.skilltree_assassin" => Some(Self::Assassin),
            "gaige"
            | "mechromancer"
            | "mechro"
            | "gd_tulip_mechromancer.character.charclass_mechromancer"
            | "gd_tulip_mechro_streaming.skilltree.skilltree_mechromancer" => {
                Some(Self::Mechromancer)
            }
            "krieg"
            | "psycho"
            | "gd_lilac_playerclass.character.charclass_lilacplayerclass"
            | "gd_lilac_psycho_streaming.skilltree.skilltree_lilacplayerclass" => {
                Some(Self::Psycho)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------------------------------------ Property decoding & schema

struct SkillTreeArrayTyper;

impl ArrayTyper for SkillTreeArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "Children" | "Skills" | "SkillEffectPresentations" | "ValueResolverChain" => {
                Some(ElementType::Object)
            }
            "Tiers" => Some(ElementType::Struct("SkillTreeTier".to_string())),
            "SkillEffectDefinitions" => Some(ElementType::Struct("SkillEffectData".to_string())),
            "BonusUpgradeList" => Some(ElementType::Struct("SkillBonusUpgrade".to_string())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
enum PlainValue {
    Int(i32),
    Float(f32),
    Bool(bool),
    Byte(u8),
    Enum(String),
    Name(String),
    Str(String),
    ObjectPath(String),
    Struct(PropMap),
    Array(Vec<PlainValue>),
}

#[derive(Debug, Clone, Default)]
struct PropMap {
    fields: BTreeMap<String, PlainValue>,
}

impl PropMap {
    fn get_i32(&self, key: &str) -> Option<i32> {
        match self.fields.get(key) {
            Some(PlainValue::Int(v)) => Some(*v),
            Some(PlainValue::Byte(b)) => Some(i32::from(*b)),
            _ => None,
        }
    }

    fn get_f64(&self, key: &str) -> Option<f64> {
        match self.fields.get(key) {
            Some(PlainValue::Float(v)) => Some(f64::from(*v)),
            Some(PlainValue::Int(v)) => Some(f64::from(*v)),
            _ => None,
        }
    }

    fn get_bool(&self, key: &str) -> Option<bool> {
        match self.fields.get(key) {
            Some(PlainValue::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    fn get_str(&self, key: &str) -> Option<&str> {
        match self.fields.get(key) {
            Some(PlainValue::Str(s)) | Some(PlainValue::Enum(s)) | Some(PlainValue::Name(s)) => {
                Some(s.as_str())
            }
            _ => None,
        }
    }

    fn get_object_path(&self, key: &str) -> Option<&str> {
        match self.fields.get(key) {
            Some(PlainValue::ObjectPath(s)) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        }
    }

    fn get_struct(&self, key: &str) -> Option<&PropMap> {
        match self.fields.get(key) {
            Some(PlainValue::Struct(m)) => Some(m),
            _ => None,
        }
    }

    fn get_array(&self, key: &str) -> &[PlainValue] {
        match self.fields.get(key) {
            Some(PlainValue::Array(items)) => items.as_slice(),
            _ => &[],
        }
    }
}

fn plain_from_value(package: &Package, value: PropValue) -> Result<Option<PlainValue>, SwfMovieError> {
    Ok(match value {
        PropValue::Int(v) => Some(PlainValue::Int(v)),
        PropValue::Float(v) => Some(PlainValue::Float(v)),
        PropValue::Bool(v) => Some(PlainValue::Bool(v)),
        PropValue::Byte(v) => Some(PlainValue::Byte(v)),
        PropValue::Enum(v) => Some(PlainValue::Enum(v)),
        PropValue::Name(v) => Some(PlainValue::Name(v)),
        PropValue::Str(v) => Some(PlainValue::Str(v)),
        PropValue::Object(obj_ref) => {
            if obj_ref == 0 {
                Some(PlainValue::ObjectPath(String::new()))
            } else {
                Some(PlainValue::ObjectPath(package.path_of(obj_ref)?))
            }
        }
        PropValue::Struct { fields, .. } => {
            Some(PlainValue::Struct(plain_from_entries(package, fields)?))
        }
        PropValue::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                if let Some(v) = plain_from_value(package, item)? {
                    out.push(v);
                }
            }
            Some(PlainValue::Array(out))
        }
        PropValue::Raw(_) | PropValue::Delegate { .. } => None,
        _ => None,
    })
}

fn plain_from_entries(package: &Package, entries: Vec<PropEntry>) -> Result<PropMap, SwfMovieError> {
    let mut fields = BTreeMap::new();
    for entry in entries {
        if let Some(val) = plain_from_value(package, entry.value)? {
            fields.insert(entry.name, val);
        }
    }
    Ok(PropMap { fields })
}

struct PackageExportIndex {
    /// Export full path -> `(export_index, class_name_id)` (last export wins on duplicate paths).
    index: BTreeMap<String, (i32, usize)>,
    /// Deduplicated class path strings indexed by `class_name_id`.
    class_names: Vec<String>,
}

impl PackageExportIndex {
    fn build(package: &Package) -> Result<Self, SwfMovieError> {
        let mut index = BTreeMap::new();
        let mut class_names: Vec<String> = Vec::new();
        let mut class_ref_to_id: BTreeMap<i32, usize> = BTreeMap::new();

        for raw_idx in 1..=package.exports.len() {
            let idx = raw_idx as i32;
            let obj = package.object(idx)?;
            let path = package.path_of(idx)?;
            let class_id = if let Some(&id) = class_ref_to_id.get(&obj.class) {
                id
            } else {
                let class_path = if obj.class == 0 {
                    "Class".to_string()
                } else {
                    package.path_of(obj.class)?
                };
                let id = class_names.len();
                class_names.push(class_path);
                class_ref_to_id.insert(obj.class, id);
                id
            };
            index.insert(path, (idx, class_id));
        }

        Ok(Self { index, class_names })
    }

    fn export_index(&self, path: &str) -> Option<i32> {
        self.index.get(path).map(|&(idx, _)| idx)
    }

    fn class_of_path(&self, path: &str) -> Option<&str> {
        self.index
            .get(path)
            .and_then(|&(_, class_id)| self.class_names.get(class_id).map(String::as_str))
    }

    /// Returns the lexicographically first export path starting with `prefix` in `O(log E)` time.
    fn find_first_with_prefix(&self, prefix: &str) -> Option<&str> {
        self.index
            .range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
            .next()
            .filter(|(k, _)| k.starts_with(prefix))
            .map(|(k, _)| k.as_str())
    }
}

struct IndexedPackage<'a> {
    package: &'a Package,
    exports: Arc<PackageExportIndex>,
    cache: BTreeMap<i32, PropMap>,
}

impl<'a> IndexedPackage<'a> {
    fn new(package: &'a Package) -> Result<Self, SwfMovieError> {
        Ok(Self::with_index(
            package,
            Arc::new(PackageExportIndex::build(package)?),
        ))
    }

    fn with_index(package: &'a Package, exports: Arc<PackageExportIndex>) -> Self {
        Self {
            package,
            exports,
            cache: BTreeMap::new(),
        }
    }

    fn props_by_path(&mut self, path: &str) -> Result<Option<&PropMap>, SwfMovieError> {
        let Some(idx) = self.exports.export_index(path) else {
            return Ok(None);
        };
        if !self.cache.contains_key(&idx) {
            let walked = props::read_tagged(
                self.package,
                idx,
                SKILL_PROPERTY_OFFSET,
                &SkillTreeArrayTyper,
            )?;
            let decoded = plain_from_entries(self.package, walked.entries)?;
            self.cache.insert(idx, decoded);
        }
        Ok(self.cache.get(&idx))
    }
}

// ------------------------------------------------------------------------------------------------ Bounded thread-safe caches

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FileFingerprint {
    path: PathBuf,
    file_len: u64,
    modified_nanos: i128,
    content_hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DirIntFingerprint {
    dir: PathBuf,
    files: Vec<FileFingerprint>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SkillTreeBundleCacheKey {
    cooked_dir: PathBuf,
    hunter: VaultHunterId,
    skill_pkg: FileFingerprint,
    portrait_pkg: FileFingerprint,
    base_startup_pkg: Option<FileFingerprint>,
    loc_dir: Option<DirIntFingerprint>,
    dlc_loc_dir: Option<DirIntFingerprint>,
}

struct CachedSkillTreeBundle {
    last_used: AtomicU64,
    bundle: Arc<SkillTreeBundle>,
}

struct CachedSkillLocDir {
    last_used: AtomicU64,
    ints: Arc<IntTable>,
    swf_loc: Arc<BTreeMap<String, String>>,
}

struct CachedPackageIndex {
    last_used: AtomicU64,
    exports: Arc<PackageExportIndex>,
}

static SKILL_TREE_BUNDLE_CACHE: OnceLock<
    RwLock<BTreeMap<SkillTreeBundleCacheKey, CachedSkillTreeBundle>>,
> = OnceLock::new();
static SKILL_TREE_LOC_CACHE: OnceLock<RwLock<BTreeMap<DirIntFingerprint, CachedSkillLocDir>>> =
    OnceLock::new();
static SKILL_TREE_INDEX_CACHE: OnceLock<RwLock<BTreeMap<FileFingerprint, CachedPackageIndex>>> =
    OnceLock::new();
static SKILL_TREE_CACHE_SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(test)]
static SKILL_TREE_BUNDLE_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static SKILL_TREE_LOC_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static SKILL_TREE_INDEX_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

fn bundle_cache() -> &'static RwLock<BTreeMap<SkillTreeBundleCacheKey, CachedSkillTreeBundle>> {
    SKILL_TREE_BUNDLE_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn loc_cache() -> &'static RwLock<BTreeMap<DirIntFingerprint, CachedSkillLocDir>> {
    SKILL_TREE_LOC_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn index_cache() -> &'static RwLock<BTreeMap<FileFingerprint, CachedPackageIndex>> {
    SKILL_TREE_INDEX_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn next_cache_seq() -> u64 {
    SKILL_TREE_CACHE_SEQ.fetch_add(1, AtomicOrdering::Relaxed)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3_u64);
    }
    hash
}

fn system_time_to_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => i128::try_from(dur.as_nanos()).unwrap_or(i128::MAX),
        Err(err) => {
            let neg = i128::try_from(err.duration().as_nanos()).unwrap_or(i128::MAX);
            -neg
        }
    }
}

fn normalize_cache_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn fingerprint_file(path: &Path) -> Option<FileFingerprint> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    let modified = meta.modified().ok()?;
    let content_hash = if file_len <= SMALL_FILE_FINGERPRINT_LIMIT {
        let raw = std::fs::read(path).ok()?;
        if raw.len() as u64 != file_len {
            return None;
        }
        fnv1a_64(&raw)
    } else {
        0
    };
    Some(FileFingerprint {
        path: normalize_cache_path(path),
        file_len,
        modified_nanos: system_time_to_nanos(modified),
        content_hash,
    })
}

fn collect_sorted_int_files(dir: &Path) -> Result<Vec<PathBuf>, SwfMovieError> {
    let entries = std::fs::read_dir(dir).map_err(|e| SwfMovieError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| SwfMovieError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("int"))
        {
            files.push(path);
        }
    }
    // Apply base files first, `Patched*` overrides second (deterministic ASCII order within each group).
    files.sort_by(|a, b| {
        let an = a
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let bn = b
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ap = an.starts_with("patched");
        let bp = bn.starts_with("patched");
        ap.cmp(&bp).then_with(|| an.cmp(&bn))
    });
    Ok(files)
}

fn fingerprint_sorted_int_files(dir: &Path, files: &[PathBuf]) -> Option<DirIntFingerprint> {
    let mut fps = Vec::with_capacity(files.len());
    for path in files {
        fps.push(fingerprint_file(path)?);
    }
    Some(DirIntFingerprint {
        dir: normalize_cache_path(dir),
        files: fps,
    })
}

fn try_fingerprint_int_dir(dir: &Path) -> Option<DirIntFingerprint> {
    let files = collect_sorted_int_files(dir).ok()?;
    fingerprint_sorted_int_files(dir, &files)
}

fn strip_patched_prefix(raw_stem: &str) -> &str {
    if raw_stem
        .as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"patched"))
    {
        &raw_stem[7..]
    } else {
        raw_stem
    }
}

type CachedSkillLocPair = (Arc<IntTable>, Arc<BTreeMap<String, String>>);

/// Loads all `*.int` files in `dir` in a single read/UTF-16-decode pass, populating both
/// [`IntTable`] (for skill-tree metadata) and the flat lowercase `"file.section.key"` map (for
/// SWF localization), backed by the bounded thread-safe [`SKILL_TREE_LOC_CACHE`].
fn load_cached_loc_dir(dir: &Path) -> Result<CachedSkillLocPair, SwfMovieError> {
    let files = collect_sorted_int_files(dir)?;
    let fp = fingerprint_sorted_int_files(dir, &files);
    if let Some(ref key) = fp {
        let hit = {
            let guard = loc_cache().read().unwrap_or_else(|e| e.into_inner());
            guard.get(key).map(|entry| {
                entry
                    .last_used
                    .store(next_cache_seq(), AtomicOrdering::Relaxed);
                #[cfg(test)]
                SKILL_TREE_LOC_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
                (Arc::clone(&entry.ints), Arc::clone(&entry.swf_loc))
            })
        };
        if let Some(pair) = hit {
            return Ok(pair);
        }
    }

    let mut ints = IntTable::default();
    let mut swf_loc: BTreeMap<String, String> = BTreeMap::new();
    for path in &files {
        let raw = std::fs::read(path).map_err(|e| SwfMovieError::Io {
            path: path.display().to_string(),
            message: e.to_string(),
        })?;
        let raw_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let stem = strip_patched_prefix(raw_stem).to_ascii_lowercase();
        let text = decode_int_text(&raw);
        let mut int_section: Option<String> = None;
        let mut raw_section: Option<String> = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
                let inner = &trimmed[1..trimmed.len() - 1];
                raw_section = Some(inner.to_string());
                let clean_sec = inner.rsplit_once(' ').map_or(inner, |(head, _)| head);
                int_section = Some(clean_sec.to_ascii_lowercase());
            } else if !trimmed.starts_with(';')
                && let Some((key, val)) = trimmed.split_once('=')
            {
                let key_trimmed = key.trim();
                let val_trimmed = val.trim();
                if let Some(sec) = int_section.as_deref() {
                    ints.entries.insert(
                        (
                            stem.clone(),
                            sec.to_string(),
                            key_trimmed.to_ascii_lowercase(),
                        ),
                        unquote(val_trimmed).to_string(),
                    );
                }
                if let Some(sec) = raw_section.as_deref() {
                    let full_key = format!("{stem}.{sec}.{key_trimmed}").to_ascii_lowercase();
                    let cleaned = val_trimmed.trim_matches('"').to_string();
                    swf_loc.insert(full_key, cleaned);
                }
            }
        }
    }

    let ints_arc = Arc::new(ints);
    let swf_loc_arc = Arc::new(swf_loc);
    if let Some(key) = fp {
        let mut guard = loc_cache().write().unwrap_or_else(|e| e.into_inner());
        while guard.len() >= SKILL_TREE_LOC_CACHE_MAX_ENTRIES && !guard.contains_key(&key) {
            let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.last_used.load(AtomicOrdering::Relaxed))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            guard.remove(&oldest_key);
        }
        guard.insert(
            key,
            CachedSkillLocDir {
                last_used: AtomicU64::new(next_cache_seq()),
                ints: Arc::clone(&ints_arc),
                swf_loc: Arc::clone(&swf_loc_arc),
            },
        );
    }
    Ok((ints_arc, swf_loc_arc))
}

fn cached_package_export_index(
    package: &Package,
    fp: Option<&FileFingerprint>,
) -> Result<Arc<PackageExportIndex>, SwfMovieError> {
    if let Some(key) = fp {
        let hit = {
            let guard = index_cache().read().unwrap_or_else(|e| e.into_inner());
            guard.get(key).map(|entry| {
                entry
                    .last_used
                    .store(next_cache_seq(), AtomicOrdering::Relaxed);
                #[cfg(test)]
                SKILL_TREE_INDEX_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
                Arc::clone(&entry.exports)
            })
        };
        if let Some(found) = hit {
            return Ok(found);
        }
    }
    let built = Arc::new(PackageExportIndex::build(package)?);
    if let Some(key) = fp {
        let mut guard = index_cache().write().unwrap_or_else(|e| e.into_inner());
        while guard.len() >= SKILL_TREE_INDEX_CACHE_MAX_ENTRIES && !guard.contains_key(key) {
            let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.last_used.load(AtomicOrdering::Relaxed))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            guard.remove(&oldest_key);
        }
        guard.insert(
            key.clone(),
            CachedPackageIndex {
                last_used: AtomicU64::new(next_cache_seq()),
                exports: Arc::clone(&built),
            },
        );
    }
    Ok(built)
}

fn cache_get_skill_tree_bundle(key: &SkillTreeBundleCacheKey) -> Option<Arc<SkillTreeBundle>> {
    let guard = bundle_cache().read().unwrap_or_else(|e| e.into_inner());
    let entry = guard.get(key)?;
    entry
        .last_used
        .store(next_cache_seq(), AtomicOrdering::Relaxed);
    #[cfg(test)]
    SKILL_TREE_BUNDLE_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Some(Arc::clone(&entry.bundle))
}

fn cache_insert_skill_tree_bundle(key: SkillTreeBundleCacheKey, bundle: Arc<SkillTreeBundle>) {
    let mut guard = bundle_cache().write().unwrap_or_else(|e| e.into_inner());
    while guard.len() >= SKILL_TREE_BUNDLE_CACHE_MAX_ENTRIES && !guard.contains_key(&key) {
        let Some(oldest_key) = guard
            .iter()
            .min_by_key(|(_, entry)| entry.last_used.load(AtomicOrdering::Relaxed))
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        guard.remove(&oldest_key);
    }
    guard.insert(
        key,
        CachedSkillTreeBundle {
            last_used: AtomicU64::new(next_cache_seq()),
            bundle,
        },
    );
}

/// Clears all process-wide bounded caches used by [`extract_vault_hunter_skill_tree_bundle`],
/// [`extract_vault_hunter_skill_tree`], and [`extract_siren_skill_tree_bundle`] (extracted bundle
/// cache, `.int` localization cache, and per-package export index cache).
pub fn clear_skill_tree_cache() {
    if let Some(lock) = SKILL_TREE_BUNDLE_CACHE.get() {
        lock.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
    if let Some(lock) = SKILL_TREE_LOC_CACHE.get() {
        lock.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
    if let Some(lock) = SKILL_TREE_INDEX_CACHE.get() {
        lock.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
    #[cfg(test)]
    {
        SKILL_TREE_BUNDLE_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        SKILL_TREE_LOC_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        SKILL_TREE_INDEX_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
    }
}

// ------------------------------------------------------------------------------------------------ Localization & aliases

/// Parsed UE3 `.int` localization table indexed by `(file_stem_lower, section_lower, key_lower)`.
///
/// Section headers strip any trailing ` <ClassName>` suffix (`[Path.Obj ClassName]` -> `Path.Obj`),
/// matching `tools/skill_stats.py:read_localization`, and a single matching pair of outer `"` quotes
/// around values is removed.
#[derive(Debug, Clone, Default)]
struct IntTable {
    entries: BTreeMap<(String, String, String), String>,
}

impl IntTable {
    fn merge_table(&mut self, other: &IntTable) {
        for (k, v) in &other.entries {
            self.entries.insert(k.clone(), v.clone());
        }
    }

    #[cfg(test)]
    fn insert_bytes(&mut self, raw_stem: &str, raw: &[u8]) {
        let stem = strip_patched_prefix(raw_stem).to_ascii_lowercase();
        let text = decode_int_text(raw);
        let mut section: Option<String> = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
                let inner = &trimmed[1..trimmed.len() - 1];
                let clean_sec = inner.rsplit_once(' ').map_or(inner, |(head, _)| head);
                section = Some(clean_sec.to_ascii_lowercase());
            } else if let Some(sec) = section.as_deref()
                && !trimmed.starts_with(';')
                && let Some((key, val)) = trimmed.split_once('=')
            {
                let value = unquote(val.trim()).to_string();
                self.entries.insert(
                    (stem.clone(), sec.to_string(), key.trim().to_ascii_lowercase()),
                    value,
                );
            }
        }
    }

    fn get(&self, file_stem: &str, section: &str, key: &str) -> Option<&str> {
        self.entries
            .get(&(
                file_stem.to_ascii_lowercase(),
                section.to_ascii_lowercase(),
                key.to_ascii_lowercase(),
            ))
            .map(String::as_str)
    }
}

fn unquote(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(text)
}

fn localization_key_with<F>(path: &str, mut is_package: F) -> String
where
    F: FnMut(&str) -> bool,
{
    let parts: Vec<&str> = path.split('.').collect();
    if parts.len() <= 1 {
        return path.to_string();
    }
    let mut key = parts[1].to_string();
    let mut joined = false;
    for i in 2..parts.len() {
        let outer = parts[..i].join(".");
        let sep = if !joined && !is_package(&outer) {
            ':'
        } else {
            '.'
        };
        if sep == ':' {
            joined = true;
        }
        key.push(sep);
        key.push_str(parts[i]);
    }
    key
}

/// Converts a UE3 object path into its `.int` section name: drops the leading package name and
/// joins the first subobject inside a non-`Core.Package` outer with `:` (`tools/skill_stats.py`).
pub fn localization_key(path: &str, classes: &BTreeMap<String, String>) -> String {
    localization_key_with(path, |outer| {
        classes
            .get(outer)
            .map(|c| c == "Core.Package")
            .unwrap_or(true)
    })
}

fn localization_key_for_index(path: &str, exports: &PackageExportIndex) -> String {
    localization_key_with(path, |outer| {
        exports
            .class_of_path(outer)
            .map(|c| c == "Core.Package")
            .unwrap_or(true)
    })
}

/// Builds the `<StringAliasMap:...>` lookup table from host PC action/menu defaults (`UNVERIFIED`)
/// plus optional caller-supplied `MenuInputMapArray` (`Set="PC"`) text (without reading any config
/// file on disk, preserving `ow_cli`'s `off_url_and_config_have_no_readers_in_source` invariant),
/// resolving nested aliases and `<Strings:File.Section.Key>` tokens across 3 passes.
fn build_key_aliases(extra_key_map: Option<&str>, ints: &IntTable) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::new();
    // Host PC key defaults (UNVERIFIED; profile-driven in the running game).
    for (k, v) in [
        ("Action.ActionSkill", "F"),
        ("Action.Melee", "V"),
        ("Menu.Accept", "[Enter]"),
        ("Menu.Select", "[Enter]"),
        ("Menu.Cancel", "[Escape]"),
        ("Menu.Back", "[Escape]"),
        ("Menu.Special1", "[Q]"),
        ("Menu.Special2", "[R]"),
    ] {
        aliases.insert(k.to_string(), v.to_string());
    }

    if let Some(map_text) = extra_key_map {
        let mut cursor = map_text;
        let marker = "MenuInputMapArray=(FieldName=\"";
        while let Some(pos) = cursor.find(marker) {
            cursor = &cursor[pos + marker.len()..];
            let Some(field_end) = cursor.find('"') else {
                break;
            };
            let field = &cursor[..field_end];
            cursor = &cursor[field_end + 1..];
            let Some(after_set) = cursor.strip_prefix(",Set=\"PC\",") else {
                continue;
            };
            let trimmed = after_set.trim_start_matches(|c: char| c.is_ascii_whitespace());
            let Some(after_mapped) = trimmed.strip_prefix("MappedText=\"") else {
                continue;
            };
            let Some(val_end) = after_mapped.find('"') else {
                break;
            };
            let mapped = &after_mapped[..val_end];
            let rest = &after_mapped[val_end + 1..];
            if rest.starts_with(')') {
                aliases
                    .entry(field.to_string())
                    .or_insert_with(|| mapped.to_string());
                cursor = &rest[1..];
            }
        }
    }

    for _ in 0..3 {
        let next: BTreeMap<String, String> = aliases
            .iter()
            .map(|(k, v)| {
                let expanded_alias = expand_alias_tokens(v, &aliases);
                let expanded_strings = expand_strings_tokens(&expanded_alias, ints);
                (k.clone(), expanded_strings)
            })
            .collect();
        aliases = next;
    }
    aliases
}

fn expand_alias_tokens(input: &str, aliases: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<StringAliasMap:") {
        out.push_str(&rest[..start]);
        let after_prefix = &rest[start + "<StringAliasMap:".len()..];
        if let Some(end) = after_prefix.find('>') {
            let name = &after_prefix[..end];
            if let Some(replacement) = aliases.get(name) {
                out.push_str(replacement);
            } else {
                out.push_str(&rest[start..start + "<StringAliasMap:".len() + end + 1]);
            }
            rest = &after_prefix[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn expand_strings_tokens(input: &str, ints: &IntTable) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<Strings:") {
        out.push_str(&rest[..start]);
        let after_prefix = &rest[start + "<Strings:".len()..];
        if let Some(end) = after_prefix.find('>') {
            let inner = &after_prefix[..end];
            let mut segs = inner.split('.');
            let valid = match (segs.next(), segs.next(), segs.next(), segs.next()) {
                (Some(file), Some(sec), Some(key), None)
                    if !file.is_empty()
                        && !sec.is_empty()
                        && !key.is_empty()
                        && file.bytes().all(is_word_char)
                        && sec.bytes().all(is_word_char)
                        && key.bytes().all(is_word_char) =>
                {
                    Some((file, sec, key))
                }
                _ => None,
            };
            if let Some((file, sec, key)) = valid {
                if let Some(value) = ints.get(file, sec, key) {
                    out.push_str(value);
                } else {
                    out.push_str(&rest[start..start + "<Strings:".len() + end + 1]);
                }
                rest = &after_prefix[end + 1..];
            } else {
                // Malformed `<Strings:` prefix (e.g. followed by another `<Strings:...>`):
                // emit the prefix verbatim and continue scanning immediately after it.
                out.push_str("<Strings:");
                rest = after_prefix;
            }
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Expands `<StringAliasMap:...>` tokens and `[skill]...[-skill]` inline tags into Scaleform HTML
/// using [`DEFAULT_SKILL_TAG_COLOR`] (`UNVERIFIED`).
pub fn format_description_html(text: &str, aliases: &BTreeMap<String, String>) -> String {
    let aliased = expand_alias_tokens(text, aliases);
    let mut out = String::with_capacity(aliased.len());
    let mut rest = aliased.as_str();
    while let Some(open) = rest.find("[skill]") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + "[skill]".len()..];
        if let Some(close) = after_open.find("[-skill]") {
            out.push_str("<font color=\"");
            out.push_str(DEFAULT_SKILL_TAG_COLOR);
            out.push_str("\"><i>");
            out.push_str(&after_open[..close]);
            out.push_str("</i></font>");
            rest = &after_open[close + "[-skill]".len()..];
        } else {
            out.push_str(&rest[open..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------------------------------------------ Attribute & stat math

struct Resolver<'a> {
    packages: Vec<IndexedPackage<'a>>,
    known: BTreeMap<String, f64>,
    in_progress: BTreeSet<String>,
    unresolved: BTreeSet<String>,
}

impl<'a> Resolver<'a> {
    fn new(packages: Vec<IndexedPackage<'a>>) -> Self {
        Self {
            packages,
            known: BTreeMap::new(),
            in_progress: BTreeSet::new(),
            unresolved: BTreeSet::new(),
        }
    }

    fn props_in_any(&mut self, preferred_pkg: usize, path: &str) -> Result<Option<(usize, PropMap)>, SwfMovieError> {
        if preferred_pkg < self.packages.len()
            && let Some(props) = self.packages[preferred_pkg].props_by_path(path)?
        {
            return Ok(Some((preferred_pkg, props.clone())));
        }
        for idx in 0..self.packages.len() {
            if idx == preferred_pkg {
                continue;
            }
            if let Some(props) = self.packages[idx].props_by_path(path)? {
                return Ok(Some((idx, props.clone())));
            }
        }
        Ok(None)
    }

    fn resolve_attribute(&mut self, path: &str) -> Result<Option<f64>, SwfMovieError> {
        if let Some(&cached) = self.known.get(path) {
            return Ok(Some(cached));
        }
        if !self.in_progress.insert(path.to_string()) {
            self.unresolved.insert(path.to_string());
            return Ok(None);
        }

        let prefix = format!("{path}.ConstantAttributeValueResolver_");
        let mut resolved: Option<f64> = None;

        for pkg_idx in 0..self.packages.len() {
            let is_designer = self.packages[pkg_idx]
                .exports
                .class_of_path(path)
                .is_some_and(|c| c == "WillowGame.DesignerAttributeDefinition");
            if is_designer {
                let base_val = self.packages[pkg_idx]
                    .props_by_path(path)?
                    .and_then(|p| p.get_struct("BaseValue").cloned());
                resolved = self.eval_init(pkg_idx, base_val.as_ref(), 0)?;
                break;
            }
            let candidate = self.packages[pkg_idx]
                .exports
                .find_first_with_prefix(&prefix)
                .map(str::to_string);
            if let Some(cand_path) = candidate {
                resolved = self.packages[pkg_idx]
                    .props_by_path(&cand_path)?
                    .and_then(|p| p.get_f64("ConstantValue"));
                if resolved.is_some() {
                    break;
                }
            }
        }

        self.in_progress.remove(path);

        match resolved {
            Some(v) => {
                self.known.insert(path.to_string(), v);
                Ok(Some(v))
            }
            None => {
                self.unresolved.insert(path.to_string());
                Ok(None)
            }
        }
    }

    /// Evaluates an `AttributeInitializationData` struct in single precision, mirroring
    /// `tools/weapon_recipe.py:attribute_value` and `tools/skill_stats.py:Resolver.value`
    /// (`UNVERIFIED` in the running game).
    fn eval_init(
        &mut self,
        preferred_pkg: usize,
        init: Option<&PropMap>,
        depth: usize,
    ) -> Result<Option<f64>, SwfMovieError> {
        if depth > MAX_INIT_DEPTH {
            return Ok(None);
        }
        let empty = PropMap::default();
        let init = init.unwrap_or(&empty);

        let attribute = init.get_object_path("BaseValueAttribute");
        let mut base = if let Some(attr_path) = attribute {
            match self.resolve_attribute(attr_path)? {
                Some(v) => Some(f32r(v)),
                None => return Ok(None),
            }
        } else {
            Some(f32r(init.get_f64("BaseValueConstant").unwrap_or(0.0)))
        };

        let def_lookup = if let Some(def_path) = init.get_object_path("InitializationDefinition") {
            match self.props_in_any(preferred_pkg, def_path)? {
                Some(found) => Some(found),
                None => {
                    self.unresolved.insert(def_path.to_string());
                    return Ok(None);
                }
            }
        } else {
            None
        };

        if let Some((def_pkg, ref def_props)) = def_lookup {
            if def_props
                .get_struct("ConditionalInitialization")
                .and_then(|c| c.get_bool("bEnabled"))
                .unwrap_or(false)
            {
                return Ok(None);
            }
            if let Some(formula) = def_props.get_struct("ValueFormula")
                && formula.get_bool("bEnabled").unwrap_or(false)
            {
                let Some(multiplier) =
                    self.eval_init(def_pkg, formula.get_struct("Multiplier"), depth + 1)?
                else {
                    return Ok(None);
                };
                let Some(level) =
                    self.eval_init(def_pkg, formula.get_struct("Level"), depth + 1)?
                else {
                    return Ok(None);
                };
                let Some(power) =
                    self.eval_init(def_pkg, formula.get_struct("Power"), depth + 1)?
                else {
                    return Ok(None);
                };
                let Some(offset) =
                    self.eval_init(def_pkg, formula.get_struct("Offset"), depth + 1)?
                else {
                    return Ok(None);
                };
                let f = formula_value(multiplier, level, power, offset);
                let mode = def_props
                    .get_str("BaseValueMode")
                    .unwrap_or("BASEVALUE_InitializationDefSetsBaseValue");
                base = match (mode, base) {
                    ("BASEVALUE_InitializationDefSetsBaseValue", _) => Some(f32r(f)),
                    ("BASEVALUE_InitializationDefAddsToBaseValue", Some(b)) => Some(f32r(b + f)),
                    ("BASEVALUE_InitializationDefScalesBaseValue", Some(b)) => Some(f32r(b * f)),
                    ("BASEVALUE_InitializationDefOffsetByBaseValue", Some(b)) => Some(f32r(f - b)),
                    _ => return Ok(None),
                };
            }
        }

        let Some(base) = base else {
            return Ok(None);
        };
        if !base.is_finite() {
            return Ok(None);
        }
        let scale = init.get_f64("BaseValueScaleConstant").unwrap_or(1.0);
        if !scale.is_finite() {
            return Ok(None);
        }
        let mut value = f32r(base * scale);
        if !value.is_finite() {
            return Ok(None);
        }

        let Some((def_pkg, def_props)) = def_lookup else {
            return Ok(Some(value));
        };

        if let Some(clamp) = def_props.get_struct("RangeRestriction") {
            if clamp.get_bool("bEnableMinValueRestriction").unwrap_or(false)
                && let Some(min_init) = clamp.get_struct("MinValue")
                && let Some(low) = self.eval_init(def_pkg, Some(min_init), depth + 1)?
                && low > value
            {
                value = low;
            }
            if clamp.get_bool("bEnableMaxValueRestriction").unwrap_or(false)
                && let Some(max_init) = clamp.get_struct("MaxValue")
                && let Some(high) = self.eval_init(def_pkg, Some(max_init), depth + 1)?
                && high < value
            {
                value = high;
            }
        }

        let rounding = def_props
            .get_str("RoundingMode")
            .and_then(RoundingMode::from_name)
            .unwrap_or(RoundingMode::Float);
        let final_val = f64::from(round_mode(value as f32, rounding));
        if !final_val.is_finite() {
            return Ok(None);
        }
        Ok(Some(final_val))
    }
}

fn formula_value(multiplier: f64, level: f64, power: f64, offset: f64) -> f64 {
    let raised = if power == 1.0 {
        level
    } else {
        f32r(pow_f64(level, power))
    };
    f32r(multiplier * f32r(raised + offset))
}

fn effect_value(
    start: i32,
    interval: i32,
    grade: i32,
    base: Option<f64>,
    per: Option<f64>,
) -> Option<f64> {
    let base = base?;
    if !base.is_finite() || grade < start {
        return None;
    }
    let per_val = per.unwrap_or(0.0);
    if !per_val.is_finite() {
        return None;
    }
    let interval = i64::from(interval.max(1));
    let steps = (i64::from(grade) - i64::from(start)) / interval;
    let computed = base + per_val * (steps as f64);
    computed.is_finite().then_some(computed)
}

/// Formats one evaluated skill stat value according to an `AttributePresentationDefinition`'s
/// display flags (`tools/skill_stats.py:format_number`; UNVERIFIED). Returns `None` for non-finite values.
fn format_stat_number(value: f64, flags: &PropMap) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let percent = flags.get_bool("bDisplayAsPercentage").unwrap_or(true);
    let shown = value.abs() * if percent { 100.0 } else { 1.0 };
    if !shown.is_finite() {
        return None;
    }
    let keep_float = flags.get_str("RoundingMode") == Some("ATTRROUNDING_Float")
        || flags.get_bool("bDisplayPercentAsFloat").unwrap_or(false);

    let text = if keep_float {
        let formatted = fmt_f(shown, 1);
        if formatted.contains('.') {
            formatted
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        } else {
            formatted
        }
    } else {
        fmt_f(round_half_even(shown), 0)
    };

    let mut sign = match flags.get_str("SignStyle") {
        Some("SIGNSTYLE_Positive") => "+",
        Some("SIGNSTYLE_Negative") => "-",
        _ => {
            if value < 0.0 {
                "-"
            } else {
                "+"
            }
        }
    };
    if sign == "+" && flags.get_bool("bDontDisplayPlusSign").unwrap_or(false) {
        sign = "";
    }
    let suffix = if percent { "%" } else { "" };
    Some(format!("{sign}{text}{suffix}"))
}

fn compute_skill_lines(
    props: &PropMap,
    resolver: &mut Resolver<'_>,
    ints: &IntTable,
    skills_loc_stem: &str,
    max_grade_plus_bonus: usize,
    notes: &mut Vec<String>,
) -> Result<Vec<Vec<SkillStatLine>>, SwfMovieError> {
    let effect_values: Vec<(&PropMap, Option<f64>, Option<f64>)> = props
        .get_array("SkillEffectDefinitions")
        .iter()
        .filter_map(|v| match v {
            PlainValue::Struct(m) => Some(m),
            _ => None,
        })
        .map(|effect| -> Result<_, SwfMovieError> {
            let base = resolver.eval_init(0, effect.get_struct("BaseModifierValue"), 0)?;
            let per = resolver.eval_init(0, effect.get_struct("PerGradeUpgrade"), 0)?;
            Ok((effect, base, per))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let slot_count = max_grade_plus_bonus
        .checked_add(1)
        .ok_or(SwfMovieError::Asset(crate::texture::AssetError::ArrayPastPayload))?;
    let mut lines: Vec<Vec<SkillStatLine>> = Vec::new();
    lines
        .try_reserve_exact(slot_count)
        .map_err(|_| SwfMovieError::Asset(crate::texture::AssetError::ArrayPastPayload))?;
    lines.resize_with(slot_count, Vec::new);
    let mut used: BTreeSet<usize> = BTreeSet::new();

    for pres_val in props.get_array("SkillEffectPresentations") {
        let PlainValue::ObjectPath(pres_path) = pres_val else {
            continue;
        };
        if pres_path.is_empty() {
            continue;
        }
        let Some((pres_pkg, flags)) = resolver.props_in_any(0, pres_path)? else {
            notes.push(format!("{pres_path}: missing presentation export"));
            continue;
        };

        let key = localization_key_for_index(pres_path, &resolver.packages[pres_pkg].exports);
        let text = lookup_object_int(ints, skills_loc_stem, pres_path, &key, "Description")
            .or_else(|| flags.get_str("Description"))
            .unwrap_or("")
            .to_string();

        let pres_attr = flags.get_object_path("Attribute");
        let matched = effect_values
            .iter()
            .enumerate()
            .find(|(idx, (e, _, _))| !used.contains(idx) && e.get_object_path("AttributeToModify") == pres_attr)
            .map(|(idx, _)| idx);

        let Some(match_idx) = matched else {
            let attr_label = pres_attr.unwrap_or("None");
            notes.push(format!("{pres_path}: no effect on {attr_label}"));
            continue;
        };
        used.insert(match_idx);

        let (effect, base, per) = effect_values[match_idx];
        let start_grade = effect.get_i32("GradeToStartApplyingEffect").unwrap_or(1);
        let interval = effect.get_i32("PerGradeUpgradeInterval").unwrap_or(1).max(1);
        let dont_display_number = flags.get_bool("bDontDisplayNumber").unwrap_or(false);
        let custom_placement = flags.get_bool("bUseCustomNumberPlacement").unwrap_or(false);

        for (grade, grade_lines) in lines.iter_mut().enumerate() {
            let grade_i32 = grade as i32;
            if grade_i32 < start_grade {
                continue;
            }
            let mut number = if dont_display_number {
                String::new()
            } else {
                let Some(val) = effect_value(start_grade, interval, grade_i32, base, per) else {
                    continue;
                };
                let Some(formatted) = format_stat_number(val, &flags) else {
                    continue;
                };
                formatted
            };

            let (before, after) = if custom_placement {
                if let Some((b, a)) = text.split_once("$NUMBER$") {
                    (b.to_string(), a.to_string())
                } else {
                    number.clear();
                    (text.clone(), String::new())
                }
            } else {
                (String::new(), format!(" {text}"))
            };

            grade_lines.push(SkillStatLine {
                before,
                number,
                after,
            });
        }

        if base.is_none() {
            notes.push(format!("{pres_path}: unresolved value"));
        }
    }

    Ok(lines)
}

// ------------------------------------------------------------------------------------------------ Tree extraction

/// Converts a UE3 `SwfMovie` object path (`"<Owner>.<Name>"`) into its Scaleform runtime URL
/// (`"/ package/<Owner>/<Name>"`).
pub fn movie_url(export_path: &str) -> String {
    match export_path.split_once('.') {
        Some((owner, name)) => format!("/ package/{owner}/{name}"),
        None => format!("/ package/{export_path}"),
    }
}

/// Converts a UE3 `SwfMovie` object path (`"<Owner>.<Name>"`) into its canonical virtual asset
/// path (`"<Owner>/<Name>.swf"`).
pub fn movie_virtual_path(export_path: &str) -> String {
    match export_path.split_once('.') {
        Some((owner, name)) => format!("{owner}/{name}.swf"),
        None => format!("{export_path}.swf"),
    }
}

/// Column indices for a tier containing `count` skills (`tools/prepare_skill_tree.py:columns`;
/// UNVERIFIED against `bCellIsOccupied`).
fn tier_columns(count: usize) -> Vec<u8> {
    match count {
        0 => Vec::new(),
        1 => vec![1],
        2 => vec![0, 2],
        3 => vec![0, 1, 2],
        n => (0..n).map(|i| (i.min(2)) as u8).collect(),
    }
}

struct ExtractContext<'a> {
    tfc_root: &'a Path,
    ints: &'a IntTable,
    swf_loc: Option<&'a BTreeMap<String, String>>,
    aliases: &'a BTreeMap<String, String>,
    spec: &'a SkillTreeSpec<'a>,
    converted_icons: BTreeSet<String>,
    virtual_assets: BTreeMap<String, Vec<u8>>,
    movies: Vec<MovieConvertSummary>,
    notes: Vec<String>,
}

/// Looks up a localized field for `object_path` first in `primary_stem` (matching explicit
/// [`SkillTreeSpec::skills_loc_stem`]), then falling back to the object's own leading UE3 package
/// stem (supporting classes like Psycho whose branches live across multiple `.int` files).
fn lookup_object_int<'a>(
    ints: &'a IntTable,
    primary_stem: &str,
    object_path: &str,
    section: &str,
    key: &str,
) -> Option<&'a str> {
    if !primary_stem.is_empty()
        && let Some(val) = ints.get(primary_stem, section, key)
    {
        return Some(val);
    }
    if let Some((pkg_stem, _)) = object_path.split_once('.')
        && !pkg_stem.eq_ignore_ascii_case(primary_stem)
    {
        return ints.get(pkg_stem, section, key);
    }
    None
}

fn extract_skill_node(
    skill_path: &str,
    cell: u8,
    resolver: &mut Resolver<'_>,
    ctx: &mut ExtractContext<'_>,
) -> Result<SkillTreeAssetNode, SwfMovieError> {
    let props = resolver.packages[0]
        .props_by_path(skill_path)?
        .cloned()
        .ok_or_else(|| SwfMovieError::Io {
            path: skill_path.to_string(),
            message: format!("skill export not found in {}", resolver.packages[0].package.name),
        })?;

    let max_grade_raw = props.get_i32("MaxGrade").unwrap_or(1).clamp(0, 255) as u8;
    let total_grades = usize::from(max_grade_raw) + usize::from(BONUS_GRADES);

    let stats_by_grade = compute_skill_lines(
        &props,
        resolver,
        ctx.ints,
        ctx.spec.skills_loc_stem,
        total_grades,
        &mut ctx.notes,
    )?;

    let loc_key = localization_key_for_index(skill_path, &resolver.packages[0].exports);
    let name = lookup_object_int(
        ctx.ints,
        ctx.spec.skills_loc_stem,
        skill_path,
        &loc_key,
        "SkillName",
    )
    .or_else(|| props.get_str("SkillName"))
    .unwrap_or("")
    .to_string();
    let raw_desc = lookup_object_int(
        ctx.ints,
        ctx.spec.skills_loc_stem,
        skill_path,
        &loc_key,
        "SkillDescription",
    )
    .or_else(|| props.get_str("SkillDescription"))
    .unwrap_or("");
    let description_html = format_description_html(raw_desc, ctx.aliases);

    let kill_skill = props.get_str("SkillType") == Some("SKILL_TYPE_Kill");

    let icon_url = if let Some(icon_path) = props.get_object_path("SkillIcon") {
        if ctx.converted_icons.insert(icon_path.to_string()) {
            let converted = convert_package_movie(
                resolver.packages[0].package,
                icon_path,
                ctx.tfc_root,
                ctx.swf_loc,
                None,
            )?;
            let vpath = movie_virtual_path(icon_path);
            ctx.virtual_assets.insert(vpath.clone(), converted.bytes);
            ctx.movies.push(MovieConvertSummary {
                virtual_path: vpath,
                export_path: icon_path.to_string(),
                source_package: ctx.spec.skill_package_label.to_string(),
                report: converted.report,
            });
        }
        movie_url(icon_path)
    } else {
        String::new()
    };

    Ok(SkillTreeAssetNode {
        id: skill_path.to_string(),
        name,
        description_html,
        max_grade: max_grade_raw,
        kill_skill,
        icon_url,
        cell,
        stats_by_grade,
    })
}

/// Extracts a complete skill tree asset bundle from already-loaded packages, optional `.int`
/// localization directory, optional `MenuInputMapArray` alias text, and TFC texture directory.
///
/// Synthetic tests call this entry point with `Package::from_decoded` packages so every extraction,
/// localization, alias, stat-math, and SWF conversion rule is exercised without disk BL2 files.
pub fn extract_skill_tree_bundle_from_packages(
    skill_package: &Package,
    startup_package: &Package,
    tfc_root: &Path,
    loc_dir: Option<&Path>,
    extra_key_map: Option<&str>,
    spec: &SkillTreeSpec<'_>,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let (ints, swf_loc_map) = match loc_dir {
        Some(dir) if dir.is_dir() => load_cached_loc_dir(dir)?,
        _ => (Arc::new(IntTable::default()), Arc::new(BTreeMap::new())),
    };
    let indexed_packages = vec![
        IndexedPackage::new(skill_package)?,
        IndexedPackage::new(startup_package)?,
    ];
    extract_skill_tree_bundle_with_indexed(
        indexed_packages,
        Some(startup_package),
        tfc_root,
        &ints,
        (!swf_loc_map.is_empty()).then_some(swf_loc_map.as_ref()),
        extra_key_map,
        spec,
    )
}

/// Extracts a skill tree bundle from a single already-loaded [`Package`] at `tree_def_path`
/// without requiring a separate `Startup.upk` portrait package or on-disk localization files.
///
/// Useful for synthetic `PackageBuilder` unit tests and single-package inspection of any Vault
/// Hunter's `SkillTreeDefinition`.
pub fn extract_skill_tree_from_package(
    pkg: &Package,
    tree_def_path: &str,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let spec = SkillTreeSpec {
        tree_path: tree_def_path,
        portrait_path: "",
        skills_loc_stem: "",
        class_string_key: "",
        skill_package_label: &pkg.name,
        portrait_package_label: "",
    };
    let indexed_packages = vec![IndexedPackage::new(pkg)?];
    extract_skill_tree_bundle_with_indexed(
        indexed_packages,
        None,
        Path::new("."),
        &IntTable::default(),
        None,
        None,
        &spec,
    )
}

#[allow(clippy::too_many_arguments)]
fn extract_skill_tree_bundle_with_indexed(
    indexed_packages: Vec<IndexedPackage<'_>>,
    portrait_package: Option<&Package>,
    tfc_root: &Path,
    ints: &IntTable,
    swf_loc: Option<&BTreeMap<String, String>>,
    extra_key_map: Option<&str>,
    spec: &SkillTreeSpec<'_>,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let aliases = build_key_aliases(extra_key_map, ints);
    let skill_pkg_name = indexed_packages[0].package.name.clone();
    let mut resolver = Resolver::new(indexed_packages);

    let tree_props = resolver.packages[0]
        .props_by_path(spec.tree_path)?
        .cloned()
        .ok_or_else(|| SwfMovieError::Io {
            path: spec.tree_path.to_string(),
            message: format!("SkillTreeDefinition not found in {skill_pkg_name}"),
        })?;
    let root_path = tree_props
        .get_object_path("Root")
        .ok_or_else(|| SwfMovieError::Io {
            path: spec.tree_path.to_string(),
            message: "SkillTreeDefinition is missing Root".to_string(),
        })?
        .to_string();
    let root_props = resolver.packages[0]
        .props_by_path(&root_path)?
        .cloned()
        .ok_or_else(|| SwfMovieError::Io {
            path: root_path.clone(),
            message: format!("Root branch not found in {skill_pkg_name}"),
        })?;

    let root_tier0 = root_props
        .get_array("Tiers")
        .first()
        .and_then(|v| match v {
            PlainValue::Struct(m) => Some(m),
            _ => None,
        })
        .ok_or_else(|| SwfMovieError::Io {
            path: root_path.clone(),
            message: "Root branch has no Tiers[0]".to_string(),
        })?;
    let action_skill_path = root_tier0
        .get_array("Skills")
        .first()
        .and_then(|v| match v {
            PlainValue::ObjectPath(s) if !s.is_empty() => Some(s.as_str()),
            _ => None,
        })
        .ok_or_else(|| SwfMovieError::Io {
            path: root_path.clone(),
            message: "Root branch Tiers[0] has no Skills[0]".to_string(),
        })?
        .to_string();
    let action_skill_points = root_tier0
        .get_i32("PointsToUnlockNextTier")
        .unwrap_or(1)
        .max(0) as u32;

    let mut ctx = ExtractContext {
        tfc_root,
        ints,
        swf_loc,
        aliases: &aliases,
        spec,
        converted_icons: BTreeSet::new(),
        virtual_assets: BTreeMap::new(),
        movies: Vec::new(),
        notes: Vec::new(),
    };

    let action_skill = extract_skill_node(&action_skill_path, 0, &mut resolver, &mut ctx)?;

    let mut branches = Vec::new();
    for child_val in root_props.get_array("Children") {
        let PlainValue::ObjectPath(branch_path) = child_val else {
            continue;
        };
        if branch_path.is_empty() {
            continue;
        }
        let Some(branch_props) = resolver.packages[0].props_by_path(branch_path)?.cloned() else {
            ctx.notes.push(format!("{branch_path}: missing branch export"));
            continue;
        };
        let branch_loc_key =
            localization_key_for_index(branch_path, &resolver.packages[0].exports);
        let branch_name = lookup_object_int(
            ints,
            spec.skills_loc_stem,
            branch_path,
            &branch_loc_key,
            "BranchName",
        )
        .or_else(|| branch_props.get_str("BranchName"))
        .unwrap_or("")
        .to_string();

        let mut tiers = Vec::new();
        for tier_val in branch_props.get_array("Tiers") {
            let PlainValue::Struct(tier_props) = tier_val else {
                continue;
            };
            let points_to_unlock_next = tier_props
                .get_i32("PointsToUnlockNextTier")
                .unwrap_or(0)
                .max(0) as u32;
            let skill_paths: Vec<&str> = tier_props
                .get_array("Skills")
                .iter()
                .filter_map(|v| match v {
                    PlainValue::ObjectPath(s) if !s.is_empty() => Some(s.as_str()),
                    _ => None,
                })
                .collect();
            let cols = tier_columns(skill_paths.len());
            let mut skills = Vec::with_capacity(skill_paths.len());
            for (spath, col) in skill_paths.into_iter().zip(cols) {
                skills.push(extract_skill_node(spath, col, &mut resolver, &mut ctx)?);
            }
            tiers.push(SkillTreeAssetTier {
                points_to_unlock_next,
                skills,
            });
        }

        branches.push(SkillTreeAssetBranch {
            id: branch_path.clone(),
            name: branch_name,
            tiers,
        });
    }

    // Convert character portrait SwfMovie when a portrait package and export path are provided.
    let portrait_url = if let Some(port_pkg) = portrait_package
        && !spec.portrait_path.is_empty()
    {
        let portrait_swf = convert_package_movie(
            port_pkg,
            spec.portrait_path,
            tfc_root,
            swf_loc,
            None,
        )?;
        let portrait_vpath = movie_virtual_path(spec.portrait_path);
        ctx.virtual_assets
            .insert(portrait_vpath.clone(), portrait_swf.bytes);
        ctx.movies.push(MovieConvertSummary {
            virtual_path: portrait_vpath,
            export_path: spec.portrait_path.to_string(),
            source_package: spec.portrait_package_label.to_string(),
            report: portrait_swf.report,
        });
        movie_url(spec.portrait_path)
    } else {
        String::new()
    };

    // Gather localized UI strings from WillowGame.int without panicking if optional keys are absent.
    let read_willow = |section: &str, key: &str| -> String {
        if key.is_empty() {
            return String::new();
        }
        ints.get("WillowGame", section, key)
            .unwrap_or("")
            .to_string()
    };
    let read_tooltip = |key: &str| -> String {
        let raw = ints.get("WillowGame", "SkillTreeGFxObject", key).unwrap_or("");
        format_description_html(raw, &aliases)
    };

    let class_name = read_willow("SkillTreeMovie", spec.class_string_key);
    let points_title = read_willow("SkillTreeGFxObject", "SkillPointsRemainingString");
    let strings = SkillTreeStrings {
        next_level: read_willow("SkillTreeGFxObject", "SkillModifierNextLevel"),
        spend_point: read_tooltip("Tooltips_SpendPoints"),
        overview: read_tooltip("Tooltips_Overview"),
        close: read_tooltip("Tooltips_Cancel"),
        class_mod_bonus: read_willow("SkillTreeGFxObject", "ClassModBonusString"),
        class_mod_untrained: read_willow("SkillTreeGFxObject", "ClassModUntrainedString"),
        point_singular: read_willow("SkillTreeGFxObject", "SkillPoints_Sing"),
        point_plural: read_willow("SkillTreeGFxObject", "SkillPoints_Plur"),
    };

    let mut unresolved_set: BTreeSet<String> = ctx.notes.into_iter().collect();
    unresolved_set.extend(resolver.unresolved);
    let unresolved_notes: Vec<String> = unresolved_set.into_iter().collect();

    Ok(SkillTreeBundle {
        class_name,
        points_title,
        portrait_url,
        action_skill,
        action_skill_points,
        branches,
        strings,
        virtual_assets: ctx.virtual_assets,
        movies: ctx.movies,
        unresolved_notes,
    })
}

fn discover_install_subpath(cooked: &Path, rel: &str) -> Result<Option<PathBuf>, SwfMovieError> {
    if let Some(parent) = cooked.parent()
        && let Some(found) = install::resolve(parent, rel)?
    {
        return Ok(Some(found));
    }
    if let Some(grandparent) = cooked.parent().and_then(Path::parent)
        && let Some(found) = install::resolve(grandparent, rel)?
    {
        return Ok(Some(found));
    }
    Ok(None)
}

/// Resolves a class package (base streaming `.upk`, DLC streaming `.upk`, or startup `.upk`) by
/// checking:
/// 1. Each hint directly inside `cooked` (supports base classes and flat synthetic test dirs).
/// 2. Relative multi-component hints under `cooked`'s install ancestors (`WillowGame/` / install root).
/// 3. Each hint's filename inside [`install::dlc_content_roots`] (supports case-folded Linux DLCs).
fn resolve_vault_hunter_package(
    cooked: &Path,
    hints: &[&str],
) -> Result<Option<PathBuf>, SwfMovieError> {
    for hint in hints {
        if let Some(found) = install::resolve(cooked, hint)?
            && found.is_file()
        {
            return Ok(Some(found));
        }
    }
    for hint in hints {
        if hint.contains('/')
            && let Some(found) = discover_install_subpath(cooked, hint)?
            && found.is_file()
        {
            return Ok(Some(found));
        }
    }
    let dlc_roots = install::dlc_content_roots(cooked);
    for dlc_root in &dlc_roots {
        for hint in hints {
            let file_name = hint.rsplit('/').next().unwrap_or(hint);
            if let Some(found) = install::resolve_child(dlc_root, file_name)?
                && found.is_file()
            {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

/// Discovers which Borderlands 2 Vault Hunters have their skill-tree streaming package present
/// under `cooked_dir` (and adjacent DLC content roots), in deterministic [`VaultHunterId::ALL`]
/// order (`UNVERIFIED` host stand-in).
pub fn discover_installed_vault_hunters(cooked_dir: &Path) -> Vec<VaultHunterId> {
    VaultHunterId::ALL
        .iter()
        .copied()
        .filter(|hunter| {
            matches!(
                resolve_vault_hunter_package(cooked_dir, hunter.streaming_package_hints()),
                Ok(Some(_))
            )
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn try_build_skill_tree_bundle_cache_key(
    cooked: &Path,
    hunter: VaultHunterId,
    skill_fp: Option<&FileFingerprint>,
    portrait_fp: Option<&FileFingerprint>,
    portrait_path: &Path,
    loc_dir: Option<&Path>,
    dlc_loc_subpath: Option<&str>,
) -> Option<SkillTreeBundleCacheKey> {
    let skill_pkg = skill_fp?.clone();
    let portrait_pkg = portrait_fp?.clone();
    let base_startup_pkg = if hunter.is_dlc() {
        match install::resolve(cooked, "Startup.upk").ok()? {
            Some(path) if path.is_file() && path != portrait_path => Some(fingerprint_file(&path)?),
            _ => None,
        }
    } else {
        None
    };
    let effective_loc_dir = match loc_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => discover_install_subpath(cooked, "Localization/INT")
            .ok()?
            .filter(|p| p.is_dir()),
    };
    let loc_dir_fp = match effective_loc_dir.as_deref() {
        Some(dir) => Some(try_fingerprint_int_dir(dir)?),
        None => None,
    };
    let dlc_loc_dir_fp = if let Some(dlc_loc_rel) = dlc_loc_subpath {
        match discover_install_subpath(cooked, dlc_loc_rel)
            .ok()?
            .filter(|p| p.is_dir())
        {
            Some(dir) => Some(try_fingerprint_int_dir(&dir)?),
            None => None,
        }
    } else {
        None
    };
    Some(SkillTreeBundleCacheKey {
        cooked_dir: normalize_cache_path(cooked),
        hunter,
        skill_pkg,
        portrait_pkg,
        base_startup_pkg,
        loc_dir: loc_dir_fp,
        dlc_loc_dir: dlc_loc_dir_fp,
    })
}

/// Loads the streaming skill package, startup/portrait package, and `.int` localization for
/// `hunter` from the player's installed Borderlands 2 `CookedPCConsole` directory (plus DLC
/// content/localization roots for Mechromancer and Psycho) and extracts its complete skill tree
/// bundle. Reads no config files on disk.
///
/// If `loc_dir` is `None`, auto-discovers `<install>/WillowGame/Localization/INT` relative to
/// `cooked` (matching [`swf_movie::convert_status_menu_bundle_with_loc`]), and merges the DLC
/// class's `Localization/INT` folder when present.
///
/// Results, parsed `.int` localization tables, and per-package single-pass export indices are
/// cached in bounded thread-safe process-wide tables keyed by normalized paths, file lengths,
/// `mtime`s, and (for files `<= 256 KiB`) FNV-1a 64-bit content fingerprints. Errors are never
/// cached.
pub fn extract_vault_hunter_skill_tree_bundle(
    cooked: &Path,
    loc_dir: Option<&Path>,
    hunter: VaultHunterId,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let desc = hunter.descriptor();
    let spec = &desc.spec;

    let skill_path = match resolve_vault_hunter_package(cooked, desc.streaming_package_hints)? {
        Some(path) => path,
        None => install::resolve_or_join(cooked, spec.skill_package_label)?,
    };
    let portrait_path = match resolve_vault_hunter_package(cooked, desc.portrait_package_hints)? {
        Some(path) => path,
        None => install::resolve_or_join(cooked, spec.portrait_package_label)?,
    };

    let skill_fp = fingerprint_file(&skill_path);
    let portrait_fp = fingerprint_file(&portrait_path);
    let cache_key = try_build_skill_tree_bundle_cache_key(
        cooked,
        hunter,
        skill_fp.as_ref(),
        portrait_fp.as_ref(),
        &portrait_path,
        loc_dir,
        desc.dlc_loc_subpath,
    );
    if let Some(ref key) = cache_key
        && let Some(cached) = cache_get_skill_tree_bundle(key)
    {
        return Ok((*cached).clone());
    }

    let skill_pkg = Package::load(&skill_path)?;
    let portrait_pkg = Package::load(&portrait_path)?;

    // For DLC classes whose portrait lives in a DLC startup package, also load base `Startup.upk`
    // when present so shared base-game attribute definitions resolve cleanly.
    let (base_startup_pkg, base_startup_fp) = if hunter.is_dlc() {
        match install::resolve(cooked, "Startup.upk")? {
            Some(path) if path.is_file() && path != portrait_path => {
                let fp = fingerprint_file(&path);
                (Some(Package::load(&path)?), fp)
            }
            _ => (None, None),
        }
    } else {
        (None, None)
    };

    let effective_loc_dir = match loc_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => discover_install_subpath(cooked, "Localization/INT")?.filter(|p| p.is_dir()),
    };
    let (base_ints, swf_loc_map) = match effective_loc_dir.as_deref() {
        Some(dir) => load_cached_loc_dir(dir)?,
        None => (Arc::new(IntTable::default()), Arc::new(BTreeMap::new())),
    };
    let merged_ints: Option<IntTable> = if let Some(dlc_loc_rel) = desc.dlc_loc_subpath
        && let Some(dlc_loc_dir) =
            discover_install_subpath(cooked, dlc_loc_rel)?.filter(|p| p.is_dir())
    {
        let (dlc_ints, _) = load_cached_loc_dir(&dlc_loc_dir)?;
        let mut combined = (*base_ints).clone();
        combined.merge_table(&dlc_ints);
        Some(combined)
    } else {
        None
    };
    let ints_ref = merged_ints.as_ref().unwrap_or(base_ints.as_ref());

    let skill_index = cached_package_export_index(&skill_pkg, skill_fp.as_ref())?;
    let portrait_index = cached_package_export_index(&portrait_pkg, portrait_fp.as_ref())?;
    let mut indexed_packages = Vec::with_capacity(if base_startup_pkg.is_some() { 3 } else { 2 });
    indexed_packages.push(IndexedPackage::with_index(&skill_pkg, skill_index));
    indexed_packages.push(IndexedPackage::with_index(&portrait_pkg, portrait_index));
    if let Some(ref base_startup) = base_startup_pkg {
        let base_index = cached_package_export_index(base_startup, base_startup_fp.as_ref())?;
        indexed_packages.push(IndexedPackage::with_index(base_startup, base_index));
    }

    let bundle = extract_skill_tree_bundle_with_indexed(
        indexed_packages,
        Some(&portrait_pkg),
        cooked,
        ints_ref,
        (!swf_loc_map.is_empty()).then_some(swf_loc_map.as_ref()),
        None,
        spec,
    )?;

    if let Some(key) = cache_key {
        cache_insert_skill_tree_bundle(key, Arc::new(bundle.clone()));
    }

    Ok(bundle)
}

/// Convenience wrapper around [`extract_vault_hunter_skill_tree_bundle`] using auto-discovered
/// localization relative to `cooked_dir`.
pub fn extract_vault_hunter_skill_tree(
    cooked_dir: &Path,
    hunter: VaultHunterId,
) -> Result<SkillTreeBundle, SwfMovieError> {
    extract_vault_hunter_skill_tree_bundle(cooked_dir, None, hunter)
}

/// Loads `GD_Siren_Streaming_SF.upk`, `Startup.upk`, and `.int` localization from the player's
/// installed Borderlands 2 `CookedPCConsole` directory and extracts Maya's complete skill tree
/// bundle (tree structure, localized text, per-grade stat lines, icon SWFs, and character portrait
/// SWF). Reads no config files on disk.
///
/// If `loc_dir` is `None`, auto-discovers `<install>/WillowGame/Localization/INT` relative to
/// `cooked` (matching [`swf_movie::convert_status_menu_bundle_with_loc`]).
pub fn extract_siren_skill_tree_bundle(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<SkillTreeBundle, SwfMovieError> {
    extract_vault_hunter_skill_tree_bundle(cooked, loc_dir, VaultHunterId::Siren)
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swf_movie::{self, zlib_compress_stored};
    use ow_package::testkit::{Export, PackageBuilder, words};
    use std::path::PathBuf;

    fn make_minimal_gfx(magic: &[u8; 3]) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00); // empty 1-byte RECT
        body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24 fps
        body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
        body.extend_from_slice(&0u16.to_le_bytes()); // End tag (code 0, len 0)

        let total = (8 + body.len()) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(magic);
        out.push(9);
        out.extend_from_slice(&total.to_le_bytes());
        if magic == b"CFX" || magic == b"CWS" {
            out.extend_from_slice(&zlib_compress_stored(&body));
        } else {
            out.extend_from_slice(&body);
        }
        out
    }

    fn net_index_payload(tags: &[Vec<u8>], b: &mut PackageBuilder) -> Vec<u8> {
        let mut out = words(&[0]); // 4-byte NetIndex prefix
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn struct_body(tags: &[Vec<u8>], b: &mut PackageBuilder) -> Vec<u8> {
        let mut out = Vec::new();
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn object_array_body(refs: &[i32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(refs.len() * 4);
        for &r in refs {
            out.extend_from_slice(&r.to_le_bytes());
        }
        out
    }

    fn swf_movie_payload(raw_bytes: &[u8], b: &mut PackageBuilder) -> Vec<u8> {
        let raw_tag = b.array_tag("RawData", raw_bytes.len() as i32, raw_bytes);
        net_index_payload(&[raw_tag], b)
    }

    fn utf16le_bom(text: &str) -> Vec<u8> {
        let mut out = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ow_skill_tree_test_{label}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn synthetic_tree_layout_columns_localization_tags_and_swf_movies() {
        let mut skill_b = PackageBuilder::new_empty();
        let pkg_core = skill_b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = skill_b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = skill_b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_tree = skill_b.add_import("Core", "Class", pkg_game, "SkillTreeDefinition");
        let cls_branch = skill_b.add_import("Core", "Class", pkg_game, "SkillTreeBranchDefinition");
        let cls_skill = skill_b.add_import("Core", "Class", pkg_game, "SkillDefinition");
        let cls_pres =
            skill_b.add_import("Core", "Class", pkg_game, "AttributePresentationDefinition");
        let pkg_gfx = skill_b.add_import("Core", "Package", 0, "GFxUI");
        let cls_swf = skill_b.add_import("Core", "Class", pkg_gfx, "SwfMovie");

        // Outer package groups
        let grp_icons = skill_b.add_export(cls_pkg, "IconsHero", Vec::new());
        let grp_tree = skill_b.add_export(cls_pkg, "TreeRootPkg", Vec::new());
        let grp_skills = skill_b.add_export(cls_pkg, "HeroSkillsPkg", Vec::new());
        let grp_branch = skill_b.add_export_with(Export {
            outer: grp_skills,
            ..Export::new(cls_pkg, "AlphaGroup", Vec::new())
        });

        // Two SwfMovie icons (shared across skills to verify deduplication)
        let icon_a_payload = swf_movie_payload(&make_minimal_gfx(b"CFX"), &mut skill_b);
        let icon_a = skill_b.add_export_with(Export {
            outer: grp_icons,
            ..Export::new(cls_swf, "IconSpark", icon_a_payload)
        });
        let icon_b_payload = swf_movie_payload(&make_minimal_gfx(b"GFX"), &mut skill_b);
        let icon_b = skill_b.add_export_with(Export {
            outer: grp_icons,
            ..Export::new(cls_swf, "IconPulse", icon_b_payload)
        });

        // Build 7 skills: 1 action + 6 across 3 branches (tier sizes 1, 2, 3)
        let add_skill = |b: &mut PackageBuilder,
                             outer: i32,
                             export_name: &str,
                             display_name: &str,
                             desc: &str,
                             max_grade: i32,
                             kill: bool,
                             icon: i32,
                             with_pres: bool|
         -> i32 {
            let skill_idx = b.add_export_with(Export {
                outer,
                ..Export::new(cls_skill, export_name, Vec::new())
            });
            let mut tags = vec![
                b.str_tag("SkillName", display_name),
                b.str_tag("SkillDescription", desc),
                b.int_tag("MaxGrade", max_grade),
                b.object_tag("SkillIcon", icon),
            ];
            if kill {
                tags.push(b.enum_tag("SkillType", "ESkillType", "SKILL_TYPE_Kill"));
            }
            if with_pres {
                // Subobject presentation inside non-package outer (`:` separator in .int)
                let pres_tags = vec![b.str_tag("Description", "Fallback Label")];
                let pres_payload = net_index_payload(&pres_tags, b);
                let pres_idx = b.add_export_with(Export {
                    outer: skill_idx,
                    ..Export::new(cls_pres, "PresSub_0", pres_payload)
                });
                let base_struct = struct_body(&[b.float_tag("BaseValueConstant", 0.1)], b);
                let per_struct = struct_body(&[b.float_tag("BaseValueConstant", 0.05)], b);
                let eff_body = struct_body(
                    &[
                        b.struct_tag("BaseModifierValue", "AttributeInitializationData", &base_struct),
                        b.struct_tag("PerGradeUpgrade", "AttributeInitializationData", &per_struct),
                    ],
                    b,
                );
                tags.push(b.array_tag("SkillEffectDefinitions", 1, &eff_body));
                tags.push(b.array_tag(
                    "SkillEffectPresentations",
                    1,
                    &object_array_body(&[pres_idx]),
                ));
            }
            let payload = net_index_payload(&tags, b);
            b.set_payload(skill_idx, payload);
            skill_idx
        };

        let s_action = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillAction",
            "Spark Core",
            "Press <StringAliasMap:Action.ActionSkill> to unleash [skill]Spark[-skill] or <StringAliasMap:Menu.Confirm>.",
            1,
            false,
            icon_a,
            false,
        );
        let s_a1 = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillA1",
            "Alpha One",
            "Original desc",
            5,
            false,
            icon_a,
            true,
        );
        let s_b1 = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillB1",
            "Beta Left",
            "Kill trigger [skill]Rush[-skill].",
            5,
            true,
            icon_b,
            false,
        );
        let s_b2 = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillB2",
            "Beta Right",
            "Melee <StringAliasMap:Action.Melee>.",
            5,
            false,
            icon_b,
            false,
        );
        let s_c1 = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillC1",
            "Gamma Left",
            "Desc C1",
            1,
            false,
            icon_a,
            false,
        );
        let s_c2 = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillC2",
            "Gamma Mid",
            "Desc C2",
            1,
            false,
            icon_b,
            false,
        );
        let s_c3 = add_skill(
            &mut skill_b,
            grp_branch,
            "SkillC3",
            "Gamma Right",
            "Desc C3",
            1,
            false,
            icon_a,
            false,
        );

        let make_tier = |b: &mut PackageBuilder, unlock: i32, skills: &[i32]| -> Vec<u8> {
            let s_arr = b.array_tag("Skills", skills.len() as i32, &object_array_body(skills));
            let u_tag = b.int_tag("PointsToUnlockNextTier", unlock);
            struct_body(&[u_tag, s_arr], b)
        };

        let make_branch = |b: &mut PackageBuilder,
                           outer: i32,
                           export_name: &str,
                           branch_name: &str,
                           tiers: &[Vec<u8>],
                           children: &[i32]|
         -> i32 {
            let mut tier_bytes = Vec::new();
            for t in tiers {
                tier_bytes.extend_from_slice(t);
            }
            let mut tags = vec![
                b.str_tag("BranchName", branch_name),
                b.array_tag("Tiers", tiers.len() as i32, &tier_bytes),
            ];
            if !children.is_empty() {
                tags.push(b.array_tag(
                    "Children",
                    children.len() as i32,
                    &object_array_body(children),
                ));
            }
            let payload = net_index_payload(&tags, b);
            b.add_export_with(Export {
                outer,
                ..Export::new(cls_branch, export_name, payload)
            })
        };

        let t_alpha = make_tier(&mut skill_b, 5, &[s_a1]);
        let br_alpha = make_branch(&mut skill_b, grp_tree, "BranchAlpha", "Alpha", &[t_alpha], &[]);
        let t_beta = make_tier(&mut skill_b, 5, &[s_b1, s_b2]);
        let br_beta = make_branch(&mut skill_b, grp_tree, "BranchBeta", "Beta", &[t_beta], &[]);
        let t_gamma = make_tier(&mut skill_b, 0, &[s_c1, s_c2, s_c3]);
        let br_gamma = make_branch(&mut skill_b, grp_tree, "BranchGamma", "Gamma", &[t_gamma], &[]);

        let t_root = make_tier(&mut skill_b, 1, &[s_action]);
        let br_root = make_branch(
            &mut skill_b,
            grp_tree,
            "RootBranch",
            "Root",
            &[t_root],
            &[br_alpha, br_beta, br_gamma],
        );

        let root_ref = skill_b.object_tag("Root", br_root);
        let tree_payload = net_index_payload(&[root_ref], &mut skill_b);
        skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_tree, "SkillTreeHero", tree_payload)
        });

        let skill_pkg = Package::from_decoded(
            PathBuf::new(),
            "SynthSkillPkg".to_string(),
            skill_b.build(),
        )
        .expect("load synthetic skill package");

        // Startup package with portrait SwfMovie
        let mut startup_b = PackageBuilder::new_empty();
        let sp_core = startup_b.add_import("Core", "Package", 0, "Core");
        let sp_cls_pkg = startup_b.add_import("Core", "Class", sp_core, "Package");
        let sp_gfx = startup_b.add_import("Core", "Package", 0, "GFxUI");
        let sp_cls_swf = startup_b.add_import("Core", "Class", sp_gfx, "SwfMovie");
        let grp_portraits = startup_b.add_export(sp_cls_pkg, "PortraitsHero", Vec::new());
        let port_payload = swf_movie_payload(&make_minimal_gfx(b"CFX"), &mut startup_b);
        startup_b.add_export_with(Export {
            outer: grp_portraits,
            ..Export::new(sp_cls_swf, "HeroPortrait", port_payload)
        });
        let startup_pkg = Package::from_decoded(
            PathBuf::new(),
            "SynthStartup".to_string(),
            startup_b.build(),
        )
        .expect("load synthetic startup package");

        // Write UTF-16LE .int files in a temp directory
        let loc_dir = make_temp_dir("layout");
        let skills_int = format!(
            "[{} SkillDefinition]\r\nSkillDescription=\"Localized [skill]Surge[-skill] desc\"\r\n\
             [{}:PresSub_0 AttributePresentationDefinition]\r\nDescription=\"Localized Bonus\"\r\n",
            "AlphaGroup.SkillA1", "AlphaGroup.SkillA1"
        );
        std::fs::write(loc_dir.join("SynthHeroSkills.int"), utf16le_bom(&skills_int))
            .expect("write skills int");

        let willow_int = concat!(
            "[SkillTreeMovie]\r\n",
            "HeroClassKey=Vanguard\r\n",
            "[SkillTreeGFxObject]\r\n",
            "SkillPointsRemainingString=POINTS LEFT\r\n",
            "SkillModifierNextLevel=Next Rank\r\n",
            "Tooltips_SpendPoints=[skill]Spend[-skill] (<StringAliasMap:Menu.Confirm>)\r\n",
            "Tooltips_Overview=Overview\r\n",
            "Tooltips_Cancel=Close\r\n",
            "ClassModBonusString=\" +Mod\"\r\n",
            "ClassModUntrainedString=\" (Locked)\"\r\n",
            "SkillPoints_Sing=Point\r\n",
            "SkillPoints_Plur=Points\r\n",
            "[InputNames]\r\n",
            "EnterKey=ENTER\r\n",
        );
        std::fs::write(loc_dir.join("WillowGame.int"), utf16le_bom(willow_int))
            .expect("write willow int");

        let default_ini =
            "MenuInputMapArray=(FieldName=\"Menu.Confirm\",Set=\"PC\", MappedText=\"<Strings:WillowGame.InputNames.EnterKey>\")\n";

        let spec = SkillTreeSpec {
            tree_path: "TreeRootPkg.SkillTreeHero",
            portrait_path: "PortraitsHero.HeroPortrait",
            skills_loc_stem: "SynthHeroSkills",
            class_string_key: "HeroClassKey",
            skill_package_label: "SynthSkillPkg.upk",
            portrait_package_label: "SynthStartup.upk",
        };

        let bundle = extract_skill_tree_bundle_from_packages(
            &skill_pkg,
            &startup_pkg,
            &loc_dir,
            Some(&loc_dir),
            Some(default_ini),
            &spec,
        )
        .expect("extract synthetic bundle");

        let _ = std::fs::remove_dir_all(&loc_dir);

        assert_eq!(bundle.class_name, "Vanguard");
        assert_eq!(bundle.points_title, "POINTS LEFT");
        assert_eq!(bundle.portrait_url, "/ package/PortraitsHero/HeroPortrait");
        assert_eq!(bundle.action_skill_points, 1);
        assert_eq!(bundle.action_skill.cell, 0);
        assert_eq!(
            bundle.action_skill.description_html,
            "Press F to unleash <font color=\"#FFD100\"><i>Spark</i></font> or ENTER."
        );
        assert_eq!(bundle.strings.next_level, "Next Rank");
        assert_eq!(
            bundle.strings.spend_point,
            "<font color=\"#FFD100\"><i>Spend</i></font> (ENTER)"
        );
        assert_eq!(bundle.strings.class_mod_bonus, " +Mod");
        assert_eq!(bundle.strings.class_mod_untrained, " (Locked)");
        assert_eq!(bundle.strings.point_singular, "Point");
        assert_eq!(bundle.strings.point_plural, "Points");

        // 3 branches with column layouts [1], [0, 2], [0, 1, 2]
        assert_eq!(bundle.branches.len(), 3);
        assert_eq!(bundle.branches[0].name, "Alpha");
        assert_eq!(bundle.branches[0].tiers[0].points_to_unlock_next, 5);
        assert_eq!(bundle.branches[0].tiers[0].skills[0].cell, 1);
        assert_eq!(
            bundle.branches[0].tiers[0].skills[0].description_html,
            "Localized <font color=\"#FFD100\"><i>Surge</i></font> desc"
        );
        assert_eq!(
            bundle.branches[0].tiers[0].skills[0].stats_by_grade.len(),
            usize::from(5u8 + BONUS_GRADES) + 1
        );
        assert_eq!(
            bundle.branches[0].tiers[0].skills[0].stats_by_grade[1],
            vec![SkillStatLine {
                before: String::new(),
                number: "+10%".to_string(),
                after: " Localized Bonus".to_string(),
            }]
        );
        // Grade 12 (max_grade 5 + BONUS_GRADES 7): 0.1 + 11 * 0.05 = 0.65 -> +65%
        assert_eq!(
            bundle.branches[0].tiers[0].skills[0].stats_by_grade[12],
            vec![SkillStatLine {
                before: String::new(),
                number: "+65%".to_string(),
                after: " Localized Bonus".to_string(),
            }]
        );

        let beta_cells: Vec<u8> = bundle.branches[1].tiers[0]
            .skills
            .iter()
            .map(|s| s.cell)
            .collect();
        assert_eq!(beta_cells, vec![0, 2]);
        assert!(bundle.branches[1].tiers[0].skills[0].kill_skill);
        assert!(!bundle.branches[1].tiers[0].skills[1].kill_skill);
        assert_eq!(
            bundle.branches[1].tiers[0].skills[1].description_html,
            "Melee V."
        );

        let gamma_cells: Vec<u8> = bundle.branches[2].tiers[0]
            .skills
            .iter()
            .map(|s| s.cell)
            .collect();
        assert_eq!(gamma_cells, vec![0, 1, 2]);

        // Deduplicated SWF movies: 2 icons + 1 portrait = 3 entries, all valid FWS
        assert_eq!(bundle.virtual_assets.len(), 3);
        assert_eq!(bundle.movies.len(), 3);
        for (k, bytes) in &bundle.virtual_assets {
            assert_eq!(&bytes[0..3], b"FWS", "{k} must be uncompressed FWS");
        }
        assert!(bundle.resolve_asset("IconsHero/IconSpark.swf").is_some());
        assert!(bundle.resolve_asset("/ package/IconsHero/IconSpark").is_some());
        assert!(bundle.resolve_asset("/ package/PortraitsHero/HeroPortrait").is_some());
        assert!(bundle.unresolved_notes.is_empty(), "{:?}", bundle.unresolved_notes);
    }

    #[test]
    fn synthetic_stat_math_resolvers_formulas_and_formatting_flags() {
        // Startup package holds a ConstantAttributeValueResolver, a DesignerAttributeDefinition,
        // and an AttributeInitializationDefinition with ValueFormula + RangeRestriction.
        let mut startup_b = PackageBuilder::new_empty();
        let sp_core = startup_b.add_import("Core", "Package", 0, "Core");
        let sp_cls_pkg = startup_b.add_import("Core", "Class", sp_core, "Package");
        let sp_game = startup_b.add_import("Core", "Package", 0, "WillowGame");
        let sp_cls_attr = startup_b.add_import("Core", "Class", sp_game, "AttributeDefinition");
        let sp_cls_const =
            startup_b.add_import("Core", "Class", sp_game, "ConstantAttributeValueResolver");
        let sp_cls_designer =
            startup_b.add_import("Core", "Class", sp_game, "DesignerAttributeDefinition");
        let sp_cls_initdef =
            startup_b.add_import("Core", "Class", sp_game, "AttributeInitializationDefinition");
        let sp_gfx = startup_b.add_import("Core", "Package", 0, "GFxUI");
        let sp_cls_swf = startup_b.add_import("Core", "Class", sp_gfx, "SwfMovie");

        let grp_attr = startup_b.add_export(sp_cls_pkg, "AttrsGroup", Vec::new());

        // Attribute 1: ConstantAttributeValueResolver_0 with ConstantValue = 0.04
        let attr_const_payload = net_index_payload(&[], &mut startup_b);
        let attr_const = startup_b.add_export_with(Export {
            outer: grp_attr,
            ..Export::new(sp_cls_attr, "AttrConstRate", attr_const_payload)
        });
        let cv_tag = startup_b.float_tag("ConstantValue", 0.04);
        let cv_payload = net_index_payload(&[cv_tag], &mut startup_b);
        startup_b.add_export_with(Export {
            outer: attr_const,
            ..Export::new(sp_cls_const, "ConstantAttributeValueResolver_0", cv_payload)
        });

        // Attribute 2: DesignerAttributeDefinition with BaseValue = 2.5
        let designer_bv = struct_body(&[startup_b.float_tag("BaseValueConstant", 2.5)], &mut startup_b);
        let designer_tag = startup_b.struct_tag("BaseValue", "AttributeInitializationData", &designer_bv);
        let designer_payload = net_index_payload(&[designer_tag], &mut startup_b);
        startup_b.add_export_with(Export {
            outer: grp_attr,
            ..Export::new(sp_cls_designer, "AttrDesignerFlat", designer_payload)
        });

        // InitializationDefinition: ValueFormula = 1.5 * (2^2 + 1) = 7.5, AddsToBaseValue, clamped max 8.0, IntFloor
        let mult_s = struct_body(&[startup_b.float_tag("BaseValueConstant", 1.5)], &mut startup_b);
        let lvl_s = struct_body(&[startup_b.float_tag("BaseValueConstant", 2.0)], &mut startup_b);
        let pow_s = struct_body(&[startup_b.float_tag("BaseValueConstant", 2.0)], &mut startup_b);
        let off_s = struct_body(&[startup_b.float_tag("BaseValueConstant", 1.0)], &mut startup_b);
        let formula_s = struct_body(
            &[
                startup_b.bool_tag("bEnabled", true),
                startup_b.struct_tag("Multiplier", "AttributeInitializationData", &mult_s),
                startup_b.struct_tag("Level", "AttributeInitializationData", &lvl_s),
                startup_b.struct_tag("Power", "AttributeInitializationData", &pow_s),
                startup_b.struct_tag("Offset", "AttributeInitializationData", &off_s),
            ],
            &mut startup_b,
        );
        let max_v_s = struct_body(&[startup_b.float_tag("BaseValueConstant", 8.0)], &mut startup_b);
        let clamp_s = struct_body(
            &[
                startup_b.bool_tag("bEnableMaxValueRestriction", true),
                startup_b.struct_tag("MaxValue", "AttributeInitializationData", &max_v_s),
            ],
            &mut startup_b,
        );
        let initdef_payload = net_index_payload(
            &[
                startup_b.struct_tag("ValueFormula", "AttributeInitializationFormula", &formula_s),
                startup_b.enum_tag(
                    "BaseValueMode",
                    "EBaseValueMode",
                    "BASEVALUE_InitializationDefAddsToBaseValue",
                ),
                startup_b.struct_tag(
                    "RangeRestriction",
                    "AttributeInitializationRangeRestriction",
                    &clamp_s,
                ),
                startup_b.enum_tag(
                    "RoundingMode",
                    "EAttributeInitializationRounding",
                    "ATTRROUNDING_IntFloor",
                ),
            ],
            &mut startup_b,
        );
        startup_b.add_export_with(Export {
            outer: grp_attr,
            ..Export::new(sp_cls_initdef, "InitFormulaDef", initdef_payload)
        });

        // Portrait
        let grp_port = startup_b.add_export(sp_cls_pkg, "Portraits", Vec::new());
        let port_payload = swf_movie_payload(&make_minimal_gfx(b"FWS"), &mut startup_b);
        startup_b.add_export_with(Export {
            outer: grp_port,
            ..Export::new(sp_cls_swf, "Port", port_payload)
        });
        let startup_pkg = Package::from_decoded(
            PathBuf::new(),
            "SynthStartup".to_string(),
            startup_b.build(),
        )
        .expect("startup pkg");

        // Skill package imports those attributes + initdef from Startup
        let mut skill_b = PackageBuilder::new_empty();
        let pkg_core = skill_b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = skill_b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = skill_b.add_import("Core", "Package", 0, "WillowGame");
        let cls_tree = skill_b.add_import("Core", "Class", pkg_game, "SkillTreeDefinition");
        let cls_branch = skill_b.add_import("Core", "Class", pkg_game, "SkillTreeBranchDefinition");
        let cls_skill = skill_b.add_import("Core", "Class", pkg_game, "SkillDefinition");
        let cls_pres =
            skill_b.add_import("Core", "Class", pkg_game, "AttributePresentationDefinition");
        let imp_attrs = skill_b.add_import("Core", "Package", 0, "AttrsGroup");
        let imp_attr_const =
            skill_b.add_import("WillowGame", "AttributeDefinition", imp_attrs, "AttrConstRate");
        let imp_attr_designer = skill_b.add_import(
            "WillowGame",
            "DesignerAttributeDefinition",
            imp_attrs,
            "AttrDesignerFlat",
        );
        let imp_attr_unknown =
            skill_b.add_import("WillowGame", "AttributeDefinition", imp_attrs, "AttrRuntimeOnly");
        let imp_initdef = skill_b.add_import(
            "WillowGame",
            "AttributeInitializationDefinition",
            imp_attrs,
            "InitFormulaDef",
        );

        let grp_tree = skill_b.add_export(cls_pkg, "TreePkg", Vec::new());

        // Presentations covering every formatting rule:
        // P0: AttrConstRate (0.04 * scale 1.5 = 0.06 base, +0.025 per grade every 2 grades starting grade 2)
        //     bDisplayAsPercentage default true, bDisplayPercentAsFloat = true, SignStyle Positive
        let p0_payload = net_index_payload(
            &[
                skill_b.object_tag("Attribute", imp_attr_const),
                skill_b.str_tag("Description", "Shield Recharge"),
                skill_b.bool_tag("bDisplayPercentAsFloat", true),
                skill_b.enum_tag("SignStyle", "EAttributeSignStyle", "SIGNSTYLE_Positive"),
            ],
            &mut skill_b,
        );
        let p0 = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_pres, "PresRate", p0_payload)
        });

        // P1: AttrDesignerFlat (base 2.5 + InitFormulaDef 7.5 = 10 -> clamped 8.0, per = -1.25)
        //     bDisplayAsPercentage = false, RoundingMode = ATTRROUNDING_Float, bDontDisplayPlusSign = true,
        //     bUseCustomNumberPlacement = true with "$NUMBER$"
        let p1_payload = net_index_payload(
            &[
                skill_b.object_tag("Attribute", imp_attr_designer),
                skill_b.str_tag("Description", "Duration: $NUMBER$ sec"),
                skill_b.bool_tag("bDisplayAsPercentage", false),
                skill_b.enum_tag(
                    "RoundingMode",
                    "EAttributeInitializationRounding",
                    "ATTRROUNDING_Float",
                ),
                skill_b.bool_tag("bDontDisplayPlusSign", true),
                skill_b.bool_tag("bUseCustomNumberPlacement", true),
            ],
            &mut skill_b,
        );
        let p1 = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_pres, "PresDuration", p1_payload)
        });

        // P2: No attribute (None), bDontDisplayNumber = true (e.g. capstone text-only line)
        let p2_payload = net_index_payload(
            &[
                skill_b.str_tag("Description", "Elemental Nova"),
                skill_b.bool_tag("bDontDisplayNumber", true),
            ],
            &mut skill_b,
        );
        let p2 = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_pres, "PresNoNumber", p2_payload)
        });

        // P3: No attribute (2nd unmatched None effect), bUseCustomNumberPlacement = true WITHOUT $NUMBER$
        let p3_payload = net_index_payload(
            &[
                skill_b.str_tag("Description", "Pulls nearby targets"),
                skill_b.bool_tag("bUseCustomNumberPlacement", true),
            ],
            &mut skill_b,
        );
        let p3 = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_pres, "PresCustomNoToken", p3_payload)
        });

        // P4: SignStyle Negative with bDisplayAsPercentage = false
        let p4_payload = net_index_payload(
            &[
                skill_b.object_tag("Attribute", imp_attr_const),
                skill_b.str_tag("Description", "Cooldown"),
                skill_b.bool_tag("bDisplayAsPercentage", false),
                skill_b.enum_tag("SignStyle", "EAttributeSignStyle", "SIGNSTYLE_Negative"),
            ],
            &mut skill_b,
        );
        let p4 = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_pres, "PresNeg", p4_payload)
        });

        // P5: Unresolved runtime attribute -> recorded in unresolved_notes, no panic
        let p5_payload = net_index_payload(
            &[
                skill_b.object_tag("Attribute", imp_attr_unknown),
                skill_b.str_tag("Description", "Runtime Scaling"),
            ],
            &mut skill_b,
        );
        let p5 = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_pres, "PresUnresolved", p5_payload)
        });

        // Effects matching P0..P5
        let eff0 = {
            let b_init = struct_body(
                &[
                    skill_b.object_tag("BaseValueAttribute", imp_attr_const),
                    skill_b.float_tag("BaseValueScaleConstant", 1.5),
                ],
                &mut skill_b,
            );
            let p_init = struct_body(&[skill_b.float_tag("BaseValueConstant", 0.025)], &mut skill_b);
            struct_body(
                &[
                    skill_b.object_tag("AttributeToModify", imp_attr_const),
                    skill_b.int_tag("GradeToStartApplyingEffect", 2),
                    skill_b.int_tag("PerGradeUpgradeInterval", 2),
                    skill_b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_init),
                    skill_b.struct_tag("PerGradeUpgrade", "AttributeInitializationData", &p_init),
                ],
                &mut skill_b,
            )
        };
        let eff1 = {
            let b_init = struct_body(
                &[
                    skill_b.object_tag("BaseValueAttribute", imp_attr_designer),
                    skill_b.object_tag("InitializationDefinition", imp_initdef),
                ],
                &mut skill_b,
            );
            let p_init = struct_body(&[skill_b.float_tag("BaseValueConstant", -1.25)], &mut skill_b);
            struct_body(
                &[
                    skill_b.object_tag("AttributeToModify", imp_attr_designer),
                    skill_b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_init),
                    skill_b.struct_tag("PerGradeUpgrade", "AttributeInitializationData", &p_init),
                ],
                &mut skill_b,
            )
        };
        let eff2 = {
            let b_init = struct_body(&[skill_b.float_tag("BaseValueConstant", 1.0)], &mut skill_b);
            struct_body(
                &[skill_b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_init)],
                &mut skill_b,
            )
        };
        let eff3 = {
            let b_init = struct_body(&[skill_b.float_tag("BaseValueConstant", 1.0)], &mut skill_b);
            struct_body(
                &[skill_b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_init)],
                &mut skill_b,
            )
        };
        let eff4 = {
            let b_init = struct_body(&[skill_b.float_tag("BaseValueConstant", 3.0)], &mut skill_b);
            struct_body(
                &[
                    skill_b.object_tag("AttributeToModify", imp_attr_const),
                    skill_b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_init),
                ],
                &mut skill_b,
            )
        };
        let eff5 = {
            let b_init = struct_body(
                &[skill_b.object_tag("BaseValueAttribute", imp_attr_unknown)],
                &mut skill_b,
            );
            struct_body(
                &[
                    skill_b.object_tag("AttributeToModify", imp_attr_unknown),
                    skill_b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_init),
                ],
                &mut skill_b,
            )
        };

        let mut eff_bytes = Vec::new();
        for e in [&eff0, &eff1, &eff2, &eff3, &eff4, &eff5] {
            eff_bytes.extend_from_slice(e);
        }

        let skill_payload = net_index_payload(
            &[
                skill_b.str_tag("SkillName", "Formula Skill"),
                skill_b.str_tag("SkillDescription", "Test stats"),
                skill_b.int_tag("MaxGrade", 3),
                skill_b.array_tag("SkillEffectDefinitions", 6, &eff_bytes),
                skill_b.array_tag(
                    "SkillEffectPresentations",
                    6,
                    &object_array_body(&[p0, p1, p2, p3, p4, p5]),
                ),
            ],
            &mut skill_b,
        );
        let skill_idx = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_skill, "FormulaSkill", skill_payload)
        });

        let tier0 = struct_body(
            &[
                skill_b.int_tag("PointsToUnlockNextTier", 1),
                skill_b.array_tag("Skills", 1, &object_array_body(&[skill_idx])),
            ],
            &mut skill_b,
        );
        let root_payload = net_index_payload(
            &[skill_b.array_tag("Tiers", 1, &tier0)],
            &mut skill_b,
        );
        let root_idx = skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_branch, "RootBr", root_payload)
        });
        let tree_payload = net_index_payload(&[skill_b.object_tag("Root", root_idx)], &mut skill_b);
        skill_b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_tree, "TreeMain", tree_payload)
        });

        let skill_pkg = Package::from_decoded(
            PathBuf::new(),
            "SynthSkill".to_string(),
            skill_b.build(),
        )
        .expect("skill pkg");

        let spec = SkillTreeSpec {
            tree_path: "TreePkg.TreeMain",
            portrait_path: "Portraits.Port",
            skills_loc_stem: "MissingLoc",
            class_string_key: "MissingKey",
            skill_package_label: "SynthSkill.upk",
            portrait_package_label: "SynthStartup.upk",
        };

        let bundle = extract_skill_tree_bundle_from_packages(
            &skill_pkg,
            &startup_pkg,
            Path::new("."),
            None,
            None,
            &spec,
        )
        .expect("extract stat math bundle");

        let node = &bundle.action_skill;
        assert_eq!(node.stats_by_grade.len(), usize::from(3u8 + BONUS_GRADES) + 1);
        // Grade 0: no effects apply yet
        assert!(node.stats_by_grade[0].is_empty());

        // Grade 1: P0 starts at grade 2 so skipped; P1=8, P2="" + " Elemental Nova",
        // P3="Pulls nearby targets" + "" + "", P4="-3" + " Cooldown", P5 unresolved (omitted).
        assert_eq!(
            node.stats_by_grade[1],
            vec![
                SkillStatLine {
                    before: "Duration: ".to_string(),
                    number: "8".to_string(),
                    after: " sec".to_string(),
                },
                SkillStatLine {
                    before: String::new(),
                    number: String::new(),
                    after: " Elemental Nova".to_string(),
                },
                SkillStatLine {
                    before: "Pulls nearby targets".to_string(),
                    number: String::new(),
                    after: String::new(),
                },
                SkillStatLine {
                    before: String::new(),
                    number: "-3".to_string(),
                    after: " Cooldown".to_string(),
                },
            ]
        );

        // Grade 2: P0 applies (0.06 -> +6%), P1 = 8 - 1.25 = 6.75 -> 6.8
        assert_eq!(node.stats_by_grade[2][0].number, "+6%");
        assert_eq!(node.stats_by_grade[2][1].number, "6.8");

        // Grade 3: interval=2 -> floor((3-2)/2) = 0 -> still +6%; P1 = 8 - 2.5 = 5.5
        assert_eq!(node.stats_by_grade[3][0].number, "+6%");
        assert_eq!(node.stats_by_grade[3][1].number, "5.5");

        // Grade 4 (bonus grade): floor((4-2)/2) = 1 -> 0.06 + 0.025 = 0.085 -> +8.5%
        assert_eq!(node.stats_by_grade[4][0].number, "+8.5%");

        // Unresolved runtime attribute recorded cleanly
        assert!(
            bundle
                .unresolved_notes
                .iter()
                .any(|n| n.contains("AttrRuntimeOnly")),
            "expected unresolved attribute note, got {:?}",
            bundle.unresolved_notes
        );
    }

    #[test]
    fn synthetic_defensive_edge_cases_utf8_cycles_nan_overflow_and_traversal() {
        // 1. `Patched*.int` override precedence and non-ASCII `.int` filename safety (Medium #2).
        let mut ints = IntTable::default();
        ints.insert_bytes("SynthLoc", "[Sec]\nKey=BaseVal\n".as_bytes());
        ints.insert_bytes("PatchedSynthLoc", "[Sec]\nKey=PatchedVal\n".as_bytes());
        // Multi-byte UTF-8 character straddling byte index 7 must never panic.
        ints.insert_bytes("patché_loc", "[Sec]\nKey=Utf8Val\n".as_bytes());
        assert_eq!(ints.get("SynthLoc", "Sec", "Key"), Some("PatchedVal"));
        assert_eq!(ints.get("patché_loc", "Sec", "Key"), Some("Utf8Val"));

        // 2. Malformed `<Strings:` before valid `<Strings:...>` still expands the valid token (Low #4).
        ints.insert_bytes("WillowGame", "[InputNames]\nEnterKey=Enter\n".as_bytes());
        let expanded = expand_strings_tokens(
            "<Strings:bad <Strings:WillowGame.InputNames.EnterKey>",
            &ints,
        );
        assert_eq!(expanded, "<Strings:bad Enter");

        // 3. Cyclic `<StringAliasMap:...>` terminates, unclosed `[skill]` and non-ASCII stay intact.
        let mut aliases = BTreeMap::new();
        aliases.insert("A".to_string(), "<StringAliasMap:B>".to_string());
        aliases.insert("B".to_string(), "<StringAliasMap:A>".to_string());
        let desc = format_description_html("Café <StringAliasMap:A> [skill]Unclosed", &aliases);
        assert!(desc.contains("Café "));
        assert!(desc.contains("[skill]Unclosed"));

        // 4. `tier_columns` handles 0 and > 3 safely without panicking.
        assert_eq!(tier_columns(0), Vec::<u8>::new());
        assert_eq!(tier_columns(4), vec![0, 1, 2, 2]);

        // 5. `effect_value` handles `interval <= 0`, `i32::MIN` start without overflow, and rejects `NaN`/`Inf` (Medium #1 & #3).
        assert_eq!(effect_value(1, 0, 3, Some(0.1), Some(0.05)), Some(0.2));
        assert!(effect_value(i32::MIN, 1, 1, Some(1.0), Some(0.5)).is_some());
        assert_eq!(effect_value(1, 1, 1, Some(f64::NAN), Some(0.1)), None);
        assert_eq!(effect_value(1, 1, 1, Some(0.1), Some(f64::INFINITY)), None);
        assert_eq!(effect_value(1, 1, 2, Some(f64::MAX), Some(f64::MAX)), None);
        let empty_flags = PropMap::default();
        assert_eq!(format_stat_number(f64::NAN, &empty_flags), None);
        assert_eq!(format_stat_number(f64::INFINITY, &empty_flags), None);
        assert_eq!(format_stat_number(f64::MAX, &empty_flags), None);

        // 6. `SkillTreeBundle::resolve_asset` rejects `..` traversal after `"/ package/"` (Low #5).
        let mut virtual_assets = BTreeMap::new();
        virtual_assets.insert("IconsHero/IconSpark.swf".to_string(), b"FWS\x09\x08\0\0\0".to_vec());
        let bundle = SkillTreeBundle {
            class_name: String::new(),
            points_title: String::new(),
            portrait_url: String::new(),
            action_skill: SkillTreeAssetNode {
                id: String::new(),
                name: String::new(),
                description_html: String::new(),
                max_grade: 1,
                kill_skill: false,
                icon_url: String::new(),
                cell: 0,
                stats_by_grade: Vec::new(),
            },
            action_skill_points: 1,
            branches: Vec::new(),
            strings: SkillTreeStrings::default(),
            virtual_assets,
            movies: Vec::new(),
            unresolved_notes: Vec::new(),
        };
        assert!(bundle.resolve_asset("/ package/IconsHero/IconSpark").is_some());
        assert!(bundle.resolve_asset("/ PACKAGE/IconsHero/IconSpark").is_some());
        assert!(bundle.resolve_asset("/ package/../../IconsHero/IconSpark").is_none());
        assert!(bundle.resolve_asset("/ package/IconsHero/../IconsHero/IconSpark").is_none());

        // 7. Cyclic `DesignerAttributeDefinition` (A -> B -> A) terminates cleanly as unresolved (`None`).
        let mut p = PackageBuilder::new_empty();
        let imp_core = p.add_import("Core", "Package", 0, "Core");
        let imp_willow = p.add_import("Core", "Package", 0, "WillowGame");
        let cls_pkg = p.add_import("Core", "Class", imp_core, "Package");
        let cls_des = p.add_import("Core", "Class", imp_willow, "DesignerAttributeDefinition");
        let root_pkg = p.add_export(cls_pkg, "CyclicPkg", Vec::new());
        let attr_a_idx = 2i32;
        let attr_b_idx = 3i32;
        let init_a_tags = [p.object_tag("BaseValueAttribute", attr_b_idx)];
        let init_b_tags = [p.object_tag("BaseValueAttribute", attr_a_idx)];
        let init_a = struct_body(&init_a_tags, &mut p);
        let init_b = struct_body(&init_b_tags, &mut p);
        let payload_a = net_index_payload(
            &[p.struct_tag("BaseValue", "AttributeInitializationData", &init_a)],
            &mut p,
        );
        let payload_b = net_index_payload(
            &[p.struct_tag("BaseValue", "AttributeInitializationData", &init_b)],
            &mut p,
        );
        let got_a = p.add_export_with(Export {
            outer: root_pkg,
            ..Export::new(cls_des, "AttrCycleA", payload_a)
        });
        let got_b = p.add_export_with(Export {
            outer: root_pkg,
            ..Export::new(cls_des, "AttrCycleB", payload_b)
        });
        assert_eq!(got_a, attr_a_idx);
        assert_eq!(got_b, attr_b_idx);
        let raw = p.build();
        let pkg = Package::from_bytes(PathBuf::from("CyclicPkg.upk"), "CyclicPkg".to_string(), &raw).unwrap();
        let mut resolver = Resolver::new(vec![IndexedPackage::new(&pkg).unwrap()]);
        assert_eq!(resolver.resolve_attribute("CyclicPkg.AttrCycleA").unwrap(), None);
        assert!(resolver.unresolved.contains("CyclicPkg.AttrCycleA"));
    }

    #[test]
    fn vault_hunter_id_metadata_uniqueness_and_siren_compat() {
        assert_eq!(VaultHunterId::ALL.len(), 6);
        assert_eq!(SIREN_SKILL_TREE_SPEC, VaultHunterId::Siren.skill_tree_spec());

        let mut variants = BTreeSet::new();
        let mut class_keys = BTreeSet::new();
        let mut class_paths = BTreeSet::new();
        let mut tree_paths = BTreeSet::new();
        let mut portrait_paths = BTreeSet::new();
        let mut class_string_keys = BTreeSet::new();
        let mut pkg_labels = BTreeSet::new();

        for &hunter in VaultHunterId::ALL {
            assert!(variants.insert(hunter), "duplicate variant in ALL: {hunter:?}");
            assert!(!hunter.class_key().is_empty());
            assert!(
                class_keys.insert(hunter.class_key()),
                "duplicate class_key: {}",
                hunter.class_key()
            );
            assert!(!hunter.character_class_path().is_empty());
            assert!(
                class_paths.insert(hunter.character_class_path()),
                "duplicate character_class_path: {}",
                hunter.character_class_path()
            );
            assert!(!hunter.skill_tree_def_path().is_empty());
            assert!(
                tree_paths.insert(hunter.skill_tree_def_path()),
                "duplicate skill_tree_def_path: {}",
                hunter.skill_tree_def_path()
            );
            let hints = hunter.streaming_package_hints();
            assert!(!hints.is_empty(), "streaming_package_hints empty for {hunter:?}");
            for hint in hints {
                assert!(
                    hint.to_ascii_lowercase().ends_with(".upk"),
                    "hint {hint} for {hunter:?} must end with .upk"
                );
            }
            let spec = hunter.skill_tree_spec();
            assert_eq!(spec.tree_path, hunter.skill_tree_def_path());
            assert!(portrait_paths.insert(spec.portrait_path));
            assert!(class_string_keys.insert(spec.class_string_key));
            assert!(pkg_labels.insert(spec.skill_package_label));
        }

        assert!(!VaultHunterId::Siren.is_dlc());
        assert!(!VaultHunterId::Commando.is_dlc());
        assert!(!VaultHunterId::Gunzerker.is_dlc());
        assert!(!VaultHunterId::Assassin.is_dlc());
        assert!(VaultHunterId::Mechromancer.is_dlc());
        assert!(VaultHunterId::Psycho.is_dlc());
    }

    #[test]
    fn vault_hunter_from_class_hint_aliases_paths_and_unknowns() {
        let cases = [
            ("maya", VaultHunterId::Siren),
            ("MAYA", VaultHunterId::Siren),
            ("  Siren  ", VaultHunterId::Siren),
            ("axton", VaultHunterId::Commando),
            ("Soldier", VaultHunterId::Commando),
            ("COMMANDO", VaultHunterId::Commando),
            ("salvador", VaultHunterId::Gunzerker),
            ("Mercenary", VaultHunterId::Gunzerker),
            ("gunzerker", VaultHunterId::Gunzerker),
            ("zer0", VaultHunterId::Assassin),
            ("ZERO", VaultHunterId::Assassin),
            ("assassin", VaultHunterId::Assassin),
            ("gaige", VaultHunterId::Mechromancer),
            ("Mechromancer", VaultHunterId::Mechromancer),
            ("mechro", VaultHunterId::Mechromancer),
            ("krieg", VaultHunterId::Psycho),
            ("PSYCHO", VaultHunterId::Psycho),
        ];
        for (hint, expected) in cases {
            assert_eq!(
                VaultHunterId::from_class_hint(hint),
                Some(expected),
                "hint={hint:?}"
            );
        }

        for &hunter in VaultHunterId::ALL {
            assert_eq!(
                VaultHunterId::from_class_hint(hunter.class_key()),
                Some(hunter)
            );
            assert_eq!(
                VaultHunterId::from_class_hint(hunter.character_class_path()),
                Some(hunter)
            );
            assert_eq!(
                VaultHunterId::from_class_hint(&hunter.character_class_path().to_ascii_uppercase()),
                Some(hunter)
            );
            assert_eq!(
                VaultHunterId::from_class_hint(hunter.skill_tree_def_path()),
                Some(hunter)
            );
        }

        for unknown in ["", "   ", "bandit", "claptrap", "vault_hunter", "sir_hammerlock"] {
            assert_eq!(
                VaultHunterId::from_class_hint(unknown),
                None,
                "unknown hint {unknown:?} must return None"
            );
        }
    }

    #[test]
    fn discover_installed_vault_hunters_handles_partial_base_and_dlc_layouts() {
        let touch = |root: &Path, rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).expect("mkdir");
            std::fs::write(&p, b"").expect("touch");
        };

        // 1. Empty directory discovers nothing.
        let empty = make_temp_dir("discover_empty");
        assert!(discover_installed_vault_hunters(&empty).is_empty());
        let _ = std::fs::remove_dir_all(&empty);

        // 2. Partial flat cooked dir + a directory masquerading as a .upk (must be ignored).
        let partial = make_temp_dir("discover_partial");
        touch(&partial, "GD_Soldier_Streaming_SF.upk");
        touch(&partial, "GD_Siren_Streaming_SF.upk");
        std::fs::create_dir_all(partial.join("GD_Assassin_Streaming_SF.upk"))
            .expect("mkdir decoy");
        assert_eq!(
            discover_installed_vault_hunters(&partial),
            vec![VaultHunterId::Siren, VaultHunterId::Commando]
        );
        let _ = std::fs::remove_dir_all(&partial);

        // 3. Base-only Windows-style install -> 4 base classes, then adding Tulip DLC -> 5.
        let win_root = make_temp_dir("discover_win");
        let win_cooked = win_root.join("WillowGame").join("CookedPCConsole");
        touch(&win_cooked, "GD_Siren_Streaming_SF.upk");
        touch(&win_cooked, "GD_Soldier_Streaming_SF.upk");
        touch(&win_cooked, "GD_Mercenary_Streaming_SF.upk");
        touch(&win_cooked, "GD_Assassin_Streaming_SF.upk");
        assert_eq!(
            discover_installed_vault_hunters(&win_cooked),
            vec![
                VaultHunterId::Siren,
                VaultHunterId::Commando,
                VaultHunterId::Gunzerker,
                VaultHunterId::Assassin,
            ]
        );
        touch(
            &win_root,
            "DLC/Tulip/Compat/Content/GD_Tulip_Mechro_Streaming_SF.upk",
        );
        assert_eq!(
            discover_installed_vault_hunters(&win_cooked),
            vec![
                VaultHunterId::Siren,
                VaultHunterId::Commando,
                VaultHunterId::Gunzerker,
                VaultHunterId::Assassin,
                VaultHunterId::Mechromancer,
            ]
        );
        let _ = std::fs::remove_dir_all(&win_root);

        // 4. Lowercase Aspyr Linux layout with all 6 classes (base + Tulip + Lilac).
        let linux_root = make_temp_dir("discover_linux");
        let linux_cooked = linux_root
            .join("steamassets")
            .join("willowgame")
            .join("cookedpcconsole");
        touch(&linux_cooked, "gd_assassin_streaming_sf.upk");
        touch(&linux_cooked, "gd_mercenary_streaming_sf.upk");
        touch(&linux_cooked, "gd_siren_streaming_sf.upk");
        touch(&linux_cooked, "gd_soldier_streaming_sf.upk");
        touch(
            &linux_root,
            "steamassets/dlc/tulip/compat/content/gd_tulip_mechro_streaming_sf.upk",
        );
        touch(
            &linux_root,
            "steamassets/dlc/lilac/compat/content/gd_lilac_psycho_streaming_sf.upk",
        );
        assert_eq!(
            discover_installed_vault_hunters(&linux_cooked),
            VaultHunterId::ALL.to_vec()
        );
        let _ = std::fs::remove_dir_all(&linux_root);
    }

    /// Builds a synthetic single-package skill tree for `tree_def_path` (`Pkg.Group.TreeName`)
    /// with 1 action skill and 2 branches (2 tiers each) exercising tier ordering, column
    /// placement, kill-skill flag, finite stat formatting, and non-finite `NaN` filtering.
    fn build_synthetic_single_class_package(
        tree_def_path: &str,
        action_name: &str,
        branch_names: (&str, &str),
        base_stat: f32,
        per_grade_stat: f32,
    ) -> Package {
        let segs: Vec<&str> = tree_def_path.split('.').collect();
        assert_eq!(segs.len(), 3, "expected 3-segment tree_def_path");

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_tree = b.add_import("Core", "Class", pkg_game, "SkillTreeDefinition");
        let cls_branch = b.add_import("Core", "Class", pkg_game, "SkillTreeBranchDefinition");
        let cls_skill = b.add_import("Core", "Class", pkg_game, "SkillDefinition");
        let cls_pres = b.add_import("Core", "Class", pkg_game, "AttributePresentationDefinition");

        let grp_root = b.add_export(cls_pkg, segs[0], Vec::new());
        let grp_tree = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_pkg, segs[1], Vec::new())
        });

        let add_skill = |b: &mut PackageBuilder,
                         export_name: &str,
                         display_name: &str,
                         desc: &str,
                         max_grade: i32,
                         kill: bool,
                         stat_pair: Option<(f32, f32)>|
         -> i32 {
            let skill_idx = b.add_export_with(Export {
                outer: grp_tree,
                ..Export::new(cls_skill, export_name, Vec::new())
            });
            let mut tags = vec![
                b.str_tag("SkillName", display_name),
                b.str_tag("SkillDescription", desc),
                b.int_tag("MaxGrade", max_grade),
            ];
            if kill {
                tags.push(b.enum_tag("SkillType", "ESkillType", "SKILL_TYPE_Kill"));
            }
            if let Some((base_v, per_v)) = stat_pair {
                let p_finite_tag = b.str_tag("Description", "Synthetic Bonus");
                let p_finite_payload = net_index_payload(&[p_finite_tag], b);
                let p_finite = b.add_export_with(Export {
                    outer: skill_idx,
                    ..Export::new(cls_pres, "PresFinite", p_finite_payload)
                });
                let p_nan_tag = b.str_tag("Description", "Filtered NonFinite");
                let p_nan_payload = net_index_payload(&[p_nan_tag], b);
                let p_nan = b.add_export_with(Export {
                    outer: skill_idx,
                    ..Export::new(cls_pres, "PresNan", p_nan_payload)
                });
                let b_fin = struct_body(&[b.float_tag("BaseValueConstant", base_v)], b);
                let p_fin = struct_body(&[b.float_tag("BaseValueConstant", per_v)], b);
                let eff_fin = struct_body(
                    &[
                        b.struct_tag("BaseModifierValue", "AttributeInitializationData", &b_fin),
                        b.struct_tag("PerGradeUpgrade", "AttributeInitializationData", &p_fin),
                    ],
                    b,
                );
                let b_overflow = struct_body(
                    &[
                        b.float_tag("BaseValueConstant", f32::MAX),
                        b.float_tag("BaseValueScaleConstant", 2.0),
                    ],
                    b,
                );
                let eff_overflow = struct_body(
                    &[b.struct_tag(
                        "BaseModifierValue",
                        "AttributeInitializationData",
                        &b_overflow,
                    )],
                    b,
                );
                let mut eff_bytes = Vec::new();
                eff_bytes.extend_from_slice(&eff_fin);
                eff_bytes.extend_from_slice(&eff_overflow);
                tags.push(b.array_tag("SkillEffectDefinitions", 2, &eff_bytes));
                tags.push(b.array_tag(
                    "SkillEffectPresentations",
                    2,
                    &object_array_body(&[p_finite, p_nan]),
                ));
            }
            let payload = net_index_payload(&tags, b);
            b.set_payload(skill_idx, payload);
            skill_idx
        };

        let s_action = add_skill(
            &mut b,
            "Skill_Action",
            action_name,
            "Activate with <StringAliasMap:Action.ActionSkill> for [skill]Burst[-skill].",
            1,
            false,
            Some((base_stat, per_grade_stat)),
        );
        let s_t1_left = add_skill(&mut b, "Skill_T1_L", "Tier1 Left", "Desc T1L", 5, false, None);
        let s_t1_right = add_skill(&mut b, "Skill_T1_R", "Tier1 Right", "Desc T1R", 5, true, None);
        let s_t2_cap = add_skill(
            &mut b,
            "Skill_T2_Cap",
            "Tier2 Cap",
            "Desc Cap",
            1,
            false,
            Some((0.2, 0.0)),
        );
        let s_b2_0 = add_skill(&mut b, "Skill_B2_0", "B2 Left", "D0", 5, false, None);
        let s_b2_1 = add_skill(&mut b, "Skill_B2_1", "B2 Mid", "D1", 5, false, None);
        let s_b2_2 = add_skill(&mut b, "Skill_B2_2", "B2 Right", "D2", 5, false, None);

        let make_tier = |b: &mut PackageBuilder, unlock: i32, skills: &[i32]| -> Vec<u8> {
            let s_arr = b.array_tag("Skills", skills.len() as i32, &object_array_body(skills));
            let u_tag = b.int_tag("PointsToUnlockNextTier", unlock);
            struct_body(&[u_tag, s_arr], b)
        };
        let make_branch = |b: &mut PackageBuilder,
                           export_name: &str,
                           name: &str,
                           tiers: &[Vec<u8>],
                           children: &[i32]|
         -> i32 {
            let mut tier_bytes = Vec::new();
            for t in tiers {
                tier_bytes.extend_from_slice(t);
            }
            let mut tags = vec![
                b.str_tag("BranchName", name),
                b.array_tag("Tiers", tiers.len() as i32, &tier_bytes),
            ];
            if !children.is_empty() {
                tags.push(b.array_tag(
                    "Children",
                    children.len() as i32,
                    &object_array_body(children),
                ));
            }
            let payload = net_index_payload(&tags, b);
            b.add_export_with(Export {
                outer: grp_tree,
                ..Export::new(cls_branch, export_name, payload)
            })
        };

        let b1_t0 = make_tier(&mut b, 5, &[s_t1_left, s_t1_right]);
        let b1_t1 = make_tier(&mut b, 0, &[s_t2_cap]);
        let br1 = make_branch(&mut b, "Branch_One", branch_names.0, &[b1_t0, b1_t1], &[]);

        let b2_t0 = make_tier(&mut b, 5, &[s_b2_0, s_b2_1, s_b2_2]);
        let br2 = make_branch(&mut b, "Branch_Two", branch_names.1, &[b2_t0], &[]);

        let root_t0 = make_tier(&mut b, 1, &[s_action]);
        let br_root = make_branch(&mut b, "Branch_Root", "Root", &[root_t0], &[br1, br2]);

        let tree_payload = net_index_payload(&[b.object_tag("Root", br_root)], &mut b);
        b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_tree, segs[2], tree_payload)
        });

        Package::from_decoded(PathBuf::new(), segs[0].to_string(), b.build())
            .expect("build synthetic class package")
    }

    #[test]
    fn extract_skill_tree_from_package_synthetic_commando_and_siren() {
        // 1. Commando synthetic tree
        let commando_pkg = build_synthetic_single_class_package(
            VaultHunterId::Commando.skill_tree_def_path(),
            "Synth Turret",
            ("Branch Alpha", "Branch Beta"),
            0.12,
            0.03,
        );
        let commando = extract_skill_tree_from_package(
            &commando_pkg,
            VaultHunterId::Commando.skill_tree_def_path(),
        )
        .expect("extract synthetic Commando tree");

        assert_eq!(commando.portrait_url, "");
        assert_eq!(commando.action_skill.name, "Synth Turret");
        assert_eq!(commando.action_skill_points, 1);
        assert_eq!(
            commando.action_skill.description_html,
            "Activate with F for <font color=\"#FFD100\"><i>Burst</i></font>."
        );
        // Only the finite stat line survives; NaN is filtered cleanly without panic.
        assert_eq!(
            commando.action_skill.stats_by_grade[1],
            vec![SkillStatLine {
                before: String::new(),
                number: "+12%".to_string(),
                after: " Synthetic Bonus".to_string(),
            }]
        );
        assert_eq!(
            commando.action_skill.stats_by_grade[2],
            vec![SkillStatLine {
                before: String::new(),
                number: "+15%".to_string(),
                after: " Synthetic Bonus".to_string(),
            }]
        );
        assert_eq!(commando.branches.len(), 2);
        assert_eq!(commando.branches[0].name, "Branch Alpha");
        assert_eq!(commando.branches[0].tiers.len(), 2);
        assert_eq!(commando.branches[0].tiers[0].points_to_unlock_next, 5);
        assert_eq!(commando.branches[0].tiers[1].points_to_unlock_next, 0);
        assert_eq!(
            commando.branches[0].tiers[0]
                .skills
                .iter()
                .map(|s| s.cell)
                .collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert!(!commando.branches[0].tiers[0].skills[0].kill_skill);
        assert!(commando.branches[0].tiers[0].skills[1].kill_skill);
        assert_eq!(commando.branches[0].tiers[1].skills[0].cell, 1);
        assert_eq!(
            commando.branches[0].tiers[1].skills[0].stats_by_grade[1],
            vec![SkillStatLine {
                before: String::new(),
                number: "+20%".to_string(),
                after: " Synthetic Bonus".to_string(),
            }]
        );
        assert_eq!(commando.branches[1].name, "Branch Beta");
        assert_eq!(
            commando.branches[1].tiers[0]
                .skills
                .iter()
                .map(|s| s.cell)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );

        // 2. Siren synthetic tree through the same generalized entry point
        let siren_pkg = build_synthetic_single_class_package(
            VaultHunterId::Siren.skill_tree_def_path(),
            "Synth Lock",
            ("Branch Gamma", "Branch Delta"),
            0.25,
            0.05,
        );
        let siren = extract_skill_tree_from_package(
            &siren_pkg,
            VaultHunterId::Siren.skill_tree_def_path(),
        )
        .expect("extract synthetic Siren tree");
        assert_eq!(siren.action_skill.name, "Synth Lock");
        assert_eq!(siren.action_skill.stats_by_grade[1][0].number, "+25%");
        assert_eq!(siren.branches[0].name, "Branch Gamma");
        assert_eq!(siren.branches[1].name, "Branch Delta");

        // 3. Missing tree path returns clean Err
        assert!(extract_skill_tree_from_package(&siren_pkg, "MissingPkg.NoTree").is_err());

        // 4. Multi-file `.int` package-stem fallback (Psycho-style split `.int` files)
        let mut ints = IntTable::default();
        ints.insert_bytes(
            "SynthPrimary",
            "[Action.Skill0]\nSkillName=Primary Action\n".as_bytes(),
        );
        ints.insert_bytes(
            "SynthBranchTwo",
            "[Tier1.SkillX]\nSkillName=Split Branch Skill\n".as_bytes(),
        );
        assert_eq!(
            lookup_object_int(
                &ints,
                "SynthPrimary",
                "SynthPrimary.Action.Skill0",
                "Action.Skill0",
                "SkillName"
            ),
            Some("Primary Action")
        );
        assert_eq!(
            lookup_object_int(
                &ints,
                "SynthPrimary",
                "SynthBranchTwo.Tier1.SkillX",
                "Tier1.SkillX",
                "SkillName"
            ),
            Some("Split Branch Skill")
        );
    }

    fn global_cache_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct ScratchDir(PathBuf);

    impl ScratchDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow_skill_tree_cache_{label}_{}_{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn build_synthetic_disk_skill_package_bytes(
        tree_def_path: &str,
        action_name: &str,
    ) -> Vec<u8> {
        let segs: Vec<&str> = tree_def_path.split('.').collect();
        assert_eq!(segs.len(), 3, "expected 3-segment tree_def_path");

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_tree = b.add_import("Core", "Class", pkg_game, "SkillTreeDefinition");
        let cls_branch = b.add_import("Core", "Class", pkg_game, "SkillTreeBranchDefinition");
        let cls_skill = b.add_import("Core", "Class", pkg_game, "SkillDefinition");
        let cls_pres = b.add_import("Core", "Class", pkg_game, "AttributePresentationDefinition");
        let imp_attrs = b.add_import("Core", "Package", 0, "SharedAttrs");
        let imp_rate = b.add_import("WillowGame", "AttributeDefinition", imp_attrs, "AttrSharedRate");

        let grp_root = b.add_export(cls_pkg, segs[0], Vec::new());
        let grp_tree = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_pkg, segs[1], Vec::new())
        });

        let skill_idx = b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_skill, "Skill_Action", Vec::new())
        });
        let pres_tags = vec![
            b.object_tag("Attribute", imp_rate),
            b.str_tag("Description", "Shared Rate Bonus"),
        ];
        let pres_payload = net_index_payload(&pres_tags, &mut b);
        let pres_idx = b.add_export_with(Export {
            outer: skill_idx,
            ..Export::new(cls_pres, "PresRate_0", pres_payload)
        });
        let base_s = struct_body(&[b.object_tag("BaseValueAttribute", imp_rate)], &mut b);
        let eff_body = struct_body(
            &[
                b.object_tag("AttributeToModify", imp_rate),
                b.struct_tag("BaseModifierValue", "AttributeInitializationData", &base_s),
            ],
            &mut b,
        );
        let skill_payload = net_index_payload(
            &[
                b.str_tag("SkillName", action_name),
                b.str_tag("SkillDescription", "Synthetic action skill."),
                b.int_tag("MaxGrade", 1),
                b.array_tag("SkillEffectDefinitions", 1, &eff_body),
                b.array_tag("SkillEffectPresentations", 1, &object_array_body(&[pres_idx])),
            ],
            &mut b,
        );
        b.set_payload(skill_idx, skill_payload);

        let tier0 = struct_body(
            &[
                b.int_tag("PointsToUnlockNextTier", 1),
                b.array_tag("Skills", 1, &object_array_body(&[skill_idx])),
            ],
            &mut b,
        );
        let root_payload = net_index_payload(&[b.array_tag("Tiers", 1, &tier0)], &mut b);
        let br_root = b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_branch, "Branch_Root", root_payload)
        });
        let tree_payload = net_index_payload(&[b.object_tag("Root", br_root)], &mut b);
        b.add_export_with(Export {
            outer: grp_tree,
            ..Export::new(cls_tree, segs[2], tree_payload)
        });

        b.build()
    }

    fn build_synthetic_disk_startup_bytes(shared_rate: f32) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_attr = b.add_import("Core", "Class", pkg_game, "AttributeDefinition");
        let cls_const =
            b.add_import("Core", "Class", pkg_game, "ConstantAttributeValueResolver");
        let pkg_gfx = b.add_import("Core", "Package", 0, "GFxUI");
        let cls_swf = b.add_import("Core", "Class", pkg_gfx, "SwfMovie");

        let grp_attrs = b.add_export(cls_pkg, "SharedAttrs", Vec::new());
        let attr_empty = net_index_payload(&[], &mut b);
        let attr_idx = b.add_export_with(Export {
            outer: grp_attrs,
            ..Export::new(cls_attr, "AttrSharedRate", attr_empty)
        });
        let cv_payload = net_index_payload(&[b.float_tag("ConstantValue", shared_rate)], &mut b);
        b.add_export_with(Export {
            outer: attr_idx,
            ..Export::new(cls_const, "ConstantAttributeValueResolver_0", cv_payload)
        });

        let grp_portraits = b.add_export(cls_pkg, "UI_CharacterPortraits", Vec::new());
        let siren_port = swf_movie_payload(&make_minimal_gfx(b"FWS"), &mut b);
        b.add_export_with(Export {
            outer: grp_portraits,
            ..Export::new(cls_swf, "Siren", siren_port)
        });
        let soldier_port = swf_movie_payload(&make_minimal_gfx(b"FWS"), &mut b);
        b.add_export_with(Export {
            outer: grp_portraits,
            ..Export::new(cls_swf, "Soldier", soldier_port)
        });

        b.build()
    }

    #[test]
    fn synthetic_skill_tree_cache_hit_switch_and_same_size_rewrite_invalidation() {
        let _guard = global_cache_test_guard();
        clear_skill_tree_cache();

        let root = ScratchDir::new("hit_inval");
        let cooked = root.0.join("CookedPCConsole");
        let loc_dir = root.0.join("Localization").join("INT");
        std::fs::create_dir_all(&cooked).expect("create cooked");
        std::fs::create_dir_all(&loc_dir).expect("create Localization/INT");
        let unnormalized_cooked = root.0.join(".").join("CookedPCConsole");

        let siren_path = cooked.join("GD_Siren_Streaming_SF.upk");
        let soldier_path = cooked.join("GD_Soldier_Streaming_SF.upk");
        let startup_path = cooked.join("Startup.upk");
        let willow_int_path = loc_dir.join("WillowGame.int");

        let siren_v1 = build_synthetic_disk_skill_package_bytes(
            VaultHunterId::Siren.skill_tree_def_path(),
            "Lock Alpha",
        );
        let siren_v2 = build_synthetic_disk_skill_package_bytes(
            VaultHunterId::Siren.skill_tree_def_path(),
            "Lock Omega",
        );
        assert_eq!(siren_v1.len(), siren_v2.len(), "siren rewrite must be same size");

        let soldier_v1 = build_synthetic_disk_skill_package_bytes(
            VaultHunterId::Commando.skill_tree_def_path(),
            "Turret One",
        );
        let startup_v1 = build_synthetic_disk_startup_bytes(0.15);
        let int_v1 = utf16le_bom(
            "[SkillTreeMovie]\r\n\
             SkillsSirenClassString=Siren Alpha\r\n\
             SkillsSoldierClassString=Soldier One\r\n",
        );
        let int_v2 = utf16le_bom(
            "[SkillTreeMovie]\r\n\
             SkillsSirenClassString=Siren Omega\r\n\
             SkillsSoldierClassString=Soldier One\r\n",
        );
        assert_eq!(int_v1.len(), int_v2.len(), "int rewrite must be same size");

        std::fs::write(&siren_path, &siren_v1).expect("write siren v1");
        std::fs::write(&soldier_path, &soldier_v1).expect("write soldier v1");
        std::fs::write(&startup_path, &startup_v1).expect("write startup v1");
        std::fs::write(&willow_int_path, &int_v1).expect("write willow int v1");

        // 1. Cold Siren extract, then repeat hit through unnormalized path.
        let s1 = extract_siren_skill_tree_bundle(&cooked, None).expect("first siren extract");
        assert_eq!(SKILL_TREE_BUNDLE_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(s1.class_name, "Siren Alpha");
        assert_eq!(s1.action_skill.name, "Lock Alpha");
        assert_eq!(s1.action_skill.stats_by_grade[1][0].number, "+15%");

        let s2 = extract_siren_skill_tree_bundle(&unnormalized_cooked, None)
            .expect("second siren extract");
        assert_eq!(s1, s2);
        assert_eq!(SKILL_TREE_BUNDLE_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);

        // 2. Switching to Commando reuses cached `Startup.upk` export index AND `.int` loc table.
        let c1 = extract_vault_hunter_skill_tree(&cooked, VaultHunterId::Commando)
            .expect("commando extract");
        assert_eq!(c1.class_name, "Soldier One");
        assert_eq!(c1.action_skill.name, "Turret One");
        assert_eq!(c1.action_skill.stats_by_grade[1][0].number, "+15%");
        assert!(
            SKILL_TREE_LOC_CACHE_HITS.load(AtomicOrdering::Relaxed) >= 1,
            "switching classes must reuse cached .int localization"
        );
        assert!(
            SKILL_TREE_INDEX_CACHE_HITS.load(AtomicOrdering::Relaxed) >= 1,
            "switching classes must reuse cached Startup.upk export index"
        );

        // 3. Same-size rewrite of `GD_Siren_Streaming_SF.upk` invalidates Siren immediately.
        std::fs::write(&siren_path, &siren_v2).expect("rewrite siren v2");
        let s3 = extract_siren_skill_tree_bundle(&cooked, None)
            .expect("siren extract after skill pkg rewrite");
        assert_eq!(SKILL_TREE_BUNDLE_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(s3.action_skill.name, "Lock Omega");
        assert_eq!(s3.class_name, "Siren Alpha");

        // 4. Same-size rewrite of `WillowGame.int` invalidates bundle + loc caches immediately.
        std::fs::write(&willow_int_path, &int_v2).expect("rewrite willow int v2");
        let s4 = extract_siren_skill_tree_bundle(&cooked, None)
            .expect("siren extract after int rewrite");
        assert_eq!(s4.class_name, "Siren Omega");
        assert_eq!(s4.action_skill.name, "Lock Omega");

        clear_skill_tree_cache();
        assert_eq!(
            bundle_cache().read().unwrap_or_else(|e| e.into_inner()).len(),
            0
        );
        assert_eq!(
            loc_cache().read().unwrap_or_else(|e| e.into_inner()).len(),
            0
        );
        assert_eq!(
            index_cache().read().unwrap_or_else(|e| e.into_inner()).len(),
            0
        );
    }

    #[test]
    fn synthetic_skill_tree_cache_preserves_strict_errors() {
        let _guard = global_cache_test_guard();
        clear_skill_tree_cache();

        let root = ScratchDir::new("errors");
        let cooked = root.0.join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).expect("create cooked");

        let siren_path = cooked.join("GD_Siren_Streaming_SF.upk");
        let startup_path = cooked.join("Startup.upk");

        // 1. Missing streaming skill package fails strictly without caching.
        let missing_err = extract_siren_skill_tree_bundle(&cooked, None)
            .expect_err("missing Siren package must fail");
        assert!(
            matches!(missing_err, SwfMovieError::Package(_)),
            "expected Package error on missing skill package, got {missing_err:?}"
        );
        assert_eq!(
            bundle_cache().read().unwrap_or_else(|e| e.into_inner()).len(),
            0
        );

        // 2. Populate valid Siren + Startup packages, verify missing explicit loc_dir fails strictly.
        let valid_siren = build_synthetic_disk_skill_package_bytes(
            VaultHunterId::Siren.skill_tree_def_path(),
            "Valid Lock",
        );
        let valid_startup = build_synthetic_disk_startup_bytes(0.10);
        std::fs::write(&siren_path, &valid_siren).expect("write valid siren");
        std::fs::write(&startup_path, &valid_startup).expect("write valid startup");

        let missing_loc = root.0.join("MissingLocDir");
        let loc_err = extract_siren_skill_tree_bundle(&cooked, Some(&missing_loc))
            .expect_err("missing explicit loc_dir must fail strictly");
        assert!(
            matches!(loc_err, SwfMovieError::Io { .. }),
            "expected Io error on missing explicit loc_dir, got {loc_err:?}"
        );

        let ok = extract_siren_skill_tree_bundle(&cooked, None).expect("valid siren must succeed");
        assert_eq!(ok.action_skill.name, "Valid Lock");

        // 3. Overwriting skill package with same-size corrupt bytes must fail strictly.
        let corrupt_siren = vec![0xE1u8; valid_siren.len()];
        std::fs::write(&siren_path, &corrupt_siren).expect("write corrupt siren");
        let siren_err = extract_siren_skill_tree_bundle(&cooked, None)
            .expect_err("corrupt skill package must fail strictly");
        assert!(
            matches!(siren_err, SwfMovieError::Package(_)),
            "expected Package error on corrupt skill package, got {siren_err:?}"
        );

        // 4. Restore skill package, overwrite Startup.upk with same-size corrupt bytes -> fails strictly.
        std::fs::write(&siren_path, &valid_siren).expect("restore valid siren");
        let corrupt_startup = vec![0xF2u8; valid_startup.len()];
        std::fs::write(&startup_path, &corrupt_startup).expect("write corrupt startup");
        let startup_err = extract_siren_skill_tree_bundle(&cooked, None)
            .expect_err("corrupt Startup.upk must fail strictly");
        assert!(
            matches!(startup_err, SwfMovieError::Package(_)),
            "expected Package error on corrupt Startup.upk, got {startup_err:?}"
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages"]
    fn real_install_all_six_vault_hunters_skill_tree_bundles() {
        let install_root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = install::cooked_or_join(&install_root).expect("resolve CookedPCConsole");
        assert!(
            cooked.is_dir(),
            "installed BL2 CookedPCConsole not found at {}",
            cooked.display()
        );

        let discovered = discover_installed_vault_hunters(&cooked);
        assert!(
            discovered.contains(&VaultHunterId::Siren),
            "installed BL2 must at least discover Siren, got {discovered:?}"
        );

        for hunter in discovered {
            let bundle = extract_vault_hunter_skill_tree(&cooked, hunter)
                .unwrap_or_else(|e| panic!("extract_vault_hunter_skill_tree({hunter:?}) failed: {e}"));
            let tree_skill_count: usize = bundle
                .branches
                .iter()
                .flat_map(|b| &b.tiers)
                .map(|t| t.skills.len())
                .sum();
            let missing_names = std::iter::once(&bundle.action_skill)
                .chain(
                    bundle
                        .branches
                        .iter()
                        .flat_map(|b| &b.tiers)
                        .flat_map(|t| &t.skills),
                )
                .filter(|s| s.name.is_empty())
                .count();
            // Counts only (AGENTS.md rule 1: zero game strings or skill names printed).
            println!(
                "VaultHunter {hunter:?}: branches={}, tree_skills={}, movies={}, virtual_assets={}, missing_names={}, unresolved_notes={}",
                bundle.branches.len(),
                tree_skill_count,
                bundle.movies.len(),
                bundle.virtual_assets.len(),
                missing_names,
                bundle.unresolved_notes.len(),
            );
            assert_eq!(bundle.branches.len(), 3, "{hunter:?} expected 3 branches");
            assert!(tree_skill_count >= 25, "{hunter:?} expected >= 25 tree skills");
            assert_eq!(missing_names, 0, "{hunter:?} had skills with empty name");
            assert!(
                bundle.resolve_asset(&bundle.portrait_url).is_some(),
                "{hunter:?} portrait_url must resolve in virtual_assets"
            );
        }
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages"]
    fn real_install_siren_skill_tree_bundle() {
        let install_root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = install::cooked_or_join(&install_root).expect("resolve CookedPCConsole");
        assert!(
            cooked.is_dir(),
            "installed BL2 CookedPCConsole not found at {}",
            cooked.display()
        );

        let bundle = extract_siren_skill_tree_bundle(&cooked, None)
            .expect("extract_siren_skill_tree_bundle must succeed on installed BL2");

        let tree_skill_count: usize = bundle
            .branches
            .iter()
            .flat_map(|b| &b.tiers)
            .map(|t| t.skills.len())
            .sum();
        let total_skills = tree_skill_count + 1;
        let total_stat_lines: usize = std::iter::once(&bundle.action_skill)
            .chain(
                bundle
                    .branches
                    .iter()
                    .flat_map(|b| &b.tiers)
                    .flat_map(|t| &t.skills),
            )
            .map(|s| s.stats_by_grade.iter().map(Vec::len).sum::<usize>())
            .sum();

        let kill_skill_count: usize = bundle
            .branches
            .iter()
            .flat_map(|b| &b.tiers)
            .flat_map(|t| &t.skills)
            .filter(|s| s.kill_skill)
            .count();
        let total_ext_images: usize = bundle
            .movies
            .iter()
            .map(|m| m.report.external_images.len())
            .sum();
        let found_ext_images: usize = bundle
            .movies
            .iter()
            .flat_map(|m| &m.report.external_images)
            .filter(|i| i.found)
            .count();
        let total_import_urls: usize = bundle
            .virtual_assets
            .values()
            .map(|bytes| swf_movie::list_swf_import_urls(bytes).expect("list_swf_import_urls").len())
            .sum();

        // Counts only (AGENTS.md rule 1: zero game strings or skill names printed).
        println!(
            "Siren SkillTreeBundle census: branches={}, tree_skills={}, total_skills={}, kill_skills={}, movies={}, virtual_assets={}, ext_images={}/{}, import_urls={}, total_stat_lines={}, unresolved_notes={}",
            bundle.branches.len(),
            tree_skill_count,
            total_skills,
            kill_skill_count,
            bundle.movies.len(),
            bundle.virtual_assets.len(),
            found_ext_images,
            total_ext_images,
            total_import_urls,
            total_stat_lines,
            bundle.unresolved_notes.len(),
        );

        // Observed Siren tree structure (`docs/verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md`):
        // 3 branches (10 skills each = 30 tree skills) + 1 action skill = 31 total trainable skills,
        // 4 kill skills, and 32 converted SWF movies (31 unique icons + 1 portrait).
        assert_eq!(bundle.branches.len(), 3, "expected 3 Siren skill branches");
        assert_eq!(tree_skill_count, 30, "expected 30 tree skills (10 per branch)");
        assert_eq!(total_skills, 31, "expected 31 total skills (30 tree + 1 action)");
        assert_eq!(kill_skill_count, 4, "expected 4 kill skills");
        assert!(
            bundle.virtual_assets.len() >= 32,
            "expected >= 32 icon/portrait SWFs, got {}",
            bundle.virtual_assets.len()
        );
        assert_eq!(
            found_ext_images, total_ext_images,
            "every external image in skill icon and portrait SWFs must be decoded"
        );
        assert_eq!(
            total_import_urls, 0,
            "icon and portrait SWFs must not have unresolved external library imports"
        );
        assert!(!bundle.class_name.is_empty(), "class_name must be non-empty");
        assert!(
            !bundle.points_title.is_empty(),
            "points_title must be non-empty"
        );
        assert!(
            !bundle.strings.next_level.is_empty(),
            "strings.next_level must be non-empty"
        );
        assert!(
            !bundle.strings.spend_point.is_empty(),
            "strings.spend_point must be non-empty"
        );
        assert!(
            !bundle.strings.class_mod_bonus.is_empty(),
            "strings.class_mod_bonus must be non-empty"
        );
        assert!(
            bundle.resolve_asset(&bundle.portrait_url).is_some(),
            "portrait_url must resolve in virtual_assets"
        );

        for (key, bytes) in &bundle.virtual_assets {
            assert!(bytes.len() >= 8, "SWF entry must be at least 8 bytes");
            assert_eq!(&bytes[0..3], b"FWS", "every SWF entry must be uncompressed FWS");
            let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
            assert_eq!(declared, bytes.len(), "SWF header length mismatch for {key}");
        }

        for skill in std::iter::once(&bundle.action_skill).chain(
            bundle
                .branches
                .iter()
                .flat_map(|b| &b.tiers)
                .flat_map(|t| &t.skills),
        ) {
            assert!(!skill.id.is_empty(), "skill id must be non-empty");
            assert!(!skill.name.is_empty(), "skill name must be non-empty");
            assert!(
                !skill.description_html.is_empty(),
                "skill description_html must be non-empty"
            );
            assert!(
                skill.cell <= 2,
                "skill cell must be in 0..=2, got {}",
                skill.cell
            );
            assert_eq!(
                skill.stats_by_grade.len(),
                usize::from(skill.max_grade) + usize::from(BONUS_GRADES) + 1,
                "stats_by_grade length must cover 0..=(max_grade + BONUS_GRADES)"
            );
            assert!(
                !skill.icon_url.is_empty() && bundle.resolve_asset(&skill.icon_url).is_some(),
                "every skill icon_url must resolve in virtual_assets"
            );
        }
    }
}
