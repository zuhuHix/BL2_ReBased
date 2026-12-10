//! Owner: lane SK1-SIREN-SKILL-TREE-ASSETS. Pure-Rust extraction of Borderlands 2 playable
//! class skill trees (`SkillTreeDefinition`, `SkillTreeBranchDefinition`, `SkillDefinition`,
//! `AttributePresentationDefinition`, per-grade attribute math, UTF-16 `.int` localization,
//! `DefaultGame.ini` key-alias expansion, and icon/portrait `GFxUI.SwfMovie` conversion).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room pure-Rust port of the project's
//! `tools/prepare_skill_tree.py`, `tools/skill_stats.py`, and `tools/weapon_recipe.py`
//! (`attribute_value` / `formula_value`). Reads the player's own installed Borderlands 2 packages
//! at runtime; no game-derived strings, tables, or colour palettes are embedded in this module
//! (`AGENTS.md` rule 1).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Tier column placement (`1 -> [1]`, `2 -> [0, 2]`, `3 -> [0, 1, 2]`), branch child order,
//!   `BONUS_GRADES = 7`, `[skill]...[-skill]` HTML rewrite with host default gold `#FFD100`,
//!   fallback key-alias defaults (`Action.ActionSkill -> "F"`, `Action.Melee -> "V"`),
//!   `SkillEffectDefinitions` / `SkillEffectPresentations` matching, `format_number` rounding and
//!   sign rules, and `AttributeInitializationData` evaluation are **UNVERIFIED** in the running
//!   game (observations from local UI traces and native evaluator notes, not Gearbox source).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ow_core::fmt::fmt_f;
use ow_core::install;
use ow_core::num::{RoundingMode, f32r, pow_f64, round_half_even, round_mode};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

use crate::swf_movie::{
    self, MovieConvertSummary, SwfMovieError, convert_package_movie, decode_int_text,
    decode_latin1, load_auto_localization, resolve_virtual_asset,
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
            let trimmed = normalized[10..].trim_start_matches('/');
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
pub const SIREN_SKILL_TREE_SPEC: SkillTreeSpec<'static> = SkillTreeSpec {
    tree_path: "GD_Siren_Streaming.SkillTree.SkillTree_Siren",
    portrait_path: "UI_CharacterPortraits.Siren",
    skills_loc_stem: "GD_Siren_Skills",
    class_string_key: "SkillsSirenClassString",
    skill_package_label: "GD_Siren_Streaming_SF.upk",
    portrait_package_label: "Startup.upk",
};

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

struct IndexedPackage<'a> {
    package: &'a Package,
    index: BTreeMap<String, i32>,
    classes: BTreeMap<String, String>,
    cache: BTreeMap<i32, PropMap>,
}

impl<'a> IndexedPackage<'a> {
    fn new(package: &'a Package) -> Result<Self, SwfMovieError> {
        let mut index = BTreeMap::new();
        let mut classes = BTreeMap::new();
        for raw_idx in 1..=package.exports.len() {
            let idx = raw_idx as i32;
            let obj = package.object(idx)?;
            let path = package.path_of(idx)?;
            let class_path = if obj.class == 0 {
                "Class".to_string()
            } else {
                package.path_of(obj.class)?
            };
            index.insert(path.clone(), idx);
            classes.insert(path, class_path);
        }
        Ok(Self {
            package,
            index,
            classes,
            cache: BTreeMap::new(),
        })
    }

    fn props_by_path(&mut self, path: &str) -> Result<Option<&PropMap>, SwfMovieError> {
        let Some(&idx) = self.index.get(path) else {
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
    fn load_dir(dir: &Path) -> Result<Self, SwfMovieError> {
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

        let mut table = Self::default();
        for path in files {
            let raw = std::fs::read(&path).map_err(|e| SwfMovieError::Io {
                path: path.display().to_string(),
                message: e.to_string(),
            })?;
            let raw_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            table.insert_bytes(raw_stem, &raw);
        }
        Ok(table)
    }

    fn insert_bytes(&mut self, raw_stem: &str, raw: &[u8]) {
        let stem = if raw_stem
            .as_bytes()
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"patched"))
        {
            &raw_stem[7..]
        } else {
            raw_stem
        }
        .to_ascii_lowercase();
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

/// Converts a UE3 object path into its `.int` section name: drops the leading package name and
/// joins the first subobject inside a non-`Core.Package` outer with `:` (`tools/skill_stats.py`).
pub fn localization_key(path: &str, classes: &BTreeMap<String, String>) -> String {
    let parts: Vec<&str> = path.split('.').collect();
    if parts.len() <= 1 {
        return path.to_string();
    }
    let mut key = parts[1].to_string();
    let mut joined = false;
    for i in 2..parts.len() {
        let outer = parts[..i].join(".");
        let is_package = classes
            .get(&outer)
            .map(|c| c == "Core.Package")
            .unwrap_or(true);
        let sep = if !joined && !is_package { ':' } else { '.' };
        if sep == ':' {
            joined = true;
        }
        key.push(sep);
        key.push_str(parts[i]);
    }
    key
}

/// Builds the `<StringAliasMap:...>` lookup table from fallback PC action defaults
/// (`Action.ActionSkill -> "F"`, `Action.Melee -> "V"`, UNVERIFIED) plus `MenuInputMapArray`
/// (`Set="PC"`) entries parsed from `DefaultGame.ini`, resolving nested aliases and
/// `<Strings:File.Section.Key>` tokens across 3 passes (`tools/prepare_skill_tree.py:key_aliases`).
fn build_key_aliases(default_game_ini: Option<&str>, ints: &IntTable) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::new();
    // Fallback PC key names (UNVERIFIED; profile-driven in the running game).
    aliases.insert("Action.ActionSkill".to_string(), "F".to_string());
    aliases.insert("Action.Melee".to_string(), "V".to_string());

    if let Some(ini) = default_game_ini {
        let mut cursor = ini;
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
                .classes
                .get(path)
                .is_some_and(|c| c == "WillowGame.DesignerAttributeDefinition");
            if is_designer {
                let base_val = self.packages[pkg_idx]
                    .props_by_path(path)?
                    .and_then(|p| p.get_struct("BaseValue").cloned());
                resolved = self.eval_init(pkg_idx, base_val.as_ref(), 0)?;
                break;
            }
            let candidate = self.packages[pkg_idx]
                .index
                .keys()
                .find(|k| k.starts_with(&prefix))
                .cloned();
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

    let mut lines: Vec<Vec<SkillStatLine>> = vec![Vec::new(); max_grade_plus_bonus + 1];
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

        let key = localization_key(pres_path, &resolver.packages[pres_pkg].classes);
        let text = ints
            .get(skills_loc_stem, &key, "Description")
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

    let loc_key = localization_key(skill_path, &resolver.packages[0].classes);
    let name = ctx
        .ints
        .get(ctx.spec.skills_loc_stem, &loc_key, "SkillName")
        .or_else(|| props.get_str("SkillName"))
        .unwrap_or("")
        .to_string();
    let raw_desc = ctx
        .ints
        .get(ctx.spec.skills_loc_stem, &loc_key, "SkillDescription")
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
/// localization directory, optional `DefaultGame.ini` text, and TFC texture directory.
///
/// Synthetic tests call this entry point with `Package::from_decoded` packages so every extraction,
/// localization, alias, stat-math, and SWF conversion rule is exercised without disk BL2 files.
pub fn extract_skill_tree_bundle_from_packages(
    skill_package: &Package,
    startup_package: &Package,
    tfc_root: &Path,
    loc_dir: Option<&Path>,
    default_game_ini: Option<&str>,
    spec: &SkillTreeSpec<'_>,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let swf_loc_map = match loc_dir {
        Some(dir) if dir.is_dir() => swf_movie::load_localization(dir)?,
        _ => BTreeMap::new(),
    };
    extract_skill_tree_bundle_inner(
        skill_package,
        startup_package,
        tfc_root,
        loc_dir,
        (!swf_loc_map.is_empty()).then_some(&swf_loc_map),
        default_game_ini,
        spec,
    )
}

fn extract_skill_tree_bundle_inner(
    skill_package: &Package,
    startup_package: &Package,
    tfc_root: &Path,
    loc_dir: Option<&Path>,
    swf_loc: Option<&BTreeMap<String, String>>,
    default_game_ini: Option<&str>,
    spec: &SkillTreeSpec<'_>,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let ints = match loc_dir {
        Some(dir) if dir.is_dir() => IntTable::load_dir(dir)?,
        _ => IntTable::default(),
    };
    let aliases = build_key_aliases(default_game_ini, &ints);

    let indexed_skill = IndexedPackage::new(skill_package)?;
    let indexed_startup = IndexedPackage::new(startup_package)?;
    let mut resolver = Resolver::new(vec![indexed_skill, indexed_startup]);

    let tree_props = resolver.packages[0]
        .props_by_path(spec.tree_path)?
        .cloned()
        .ok_or_else(|| SwfMovieError::Io {
            path: spec.tree_path.to_string(),
            message: format!("SkillTreeDefinition not found in {}", skill_package.name),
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
            message: format!("Root branch not found in {}", skill_package.name),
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
        ints: &ints,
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
        let branch_loc_key = localization_key(branch_path, &resolver.packages[0].classes);
        let branch_name = ints
            .get(spec.skills_loc_stem, &branch_loc_key, "BranchName")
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

    // Convert character portrait SwfMovie from Startup.upk.
    let portrait_swf = convert_package_movie(
        startup_package,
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

    // Gather localized UI strings from WillowGame.int without panicking if optional keys are absent.
    let read_willow = |section: &str, key: &str| -> String {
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
        portrait_url: movie_url(spec.portrait_path),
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

/// Loads `GD_Siren_Streaming_SF.upk`, `Startup.upk`, `.int` localization, and `DefaultGame.ini`
/// from the player's installed Borderlands 2 `CookedPCConsole` directory and extracts Maya's
/// complete skill tree bundle (tree structure, localized text, per-grade stat lines, icon SWFs,
/// and character portrait SWF).
///
/// If `loc_dir` is `None`, auto-discovers `<install>/WillowGame/Localization/INT` relative to
/// `cooked` (matching [`swf_movie::convert_status_menu_bundle_with_loc`]).
pub fn extract_siren_skill_tree_bundle(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<SkillTreeBundle, SwfMovieError> {
    let siren_path = install::resolve_or_join(cooked, "GD_Siren_Streaming_SF.upk")?;
    let startup_path = install::resolve_or_join(cooked, "Startup.upk")?;
    let siren_pkg = Package::load(&siren_path)?;
    let startup_pkg = Package::load(&startup_path)?;

    let effective_loc_dir = match loc_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => discover_install_subpath(cooked, "Localization/INT")?.filter(|p| p.is_dir()),
    };
    let swf_loc_map = load_auto_localization(cooked, effective_loc_dir.as_deref())?;

    let default_game_ini = match discover_install_subpath(cooked, "Config/DefaultGame.ini")? {
        Some(path) if path.is_file() => {
            let bytes = std::fs::read(&path).map_err(|e| SwfMovieError::Io {
                path: path.display().to_string(),
                message: e.to_string(),
            })?;
            Some(decode_latin1(&bytes))
        }
        _ => None,
    };

    extract_skill_tree_bundle_inner(
        &siren_pkg,
        &startup_pkg,
        cooked,
        effective_loc_dir.as_deref(),
        (!swf_loc_map.is_empty()).then_some(&swf_loc_map),
        default_game_ini.as_deref(),
        &SIREN_SKILL_TREE_SPEC,
    )
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swf_movie::zlib_compress_stored;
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
