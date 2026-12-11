//! Owner: lane SM1-MAP-AND-MISSIONS-ASSETS. Pure-Rust extraction of Borderlands 2 mission-log
//! presentation data (`UI_StatusMenu.StatusMenu_Definition`, `UI_StatusMenu.GFxTextList_Missions`,
//! `GD_Globals.General.Globals`), UTF-16 `.int` localization strings with PC key-alias expansion,
//! and mission-log Scaleform HTML markup constants.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room pure-Rust port of the project's
//! `tools/prepare_mission_log.py` and `tools/hud_overlay/mission_log.js`. Reads the player's own
//! installed Borderlands 2 packages and localization files at runtime; no game-derived prose,
//! colour palettes, or config file readers are embedded in this module (`AGENTS.md` rule 1).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - All fallback host defaults (status frames, neutral fallback colours, list layout fallbacks,
//!   difficulty thresholds, own-words fallback strings, PC keybind alias table, and fallback HTML
//!   markup wrappers) are **UNVERIFIED** in the running game.
//! - Object paths (`UI_StatusMenu.StatusMenu_Definition`, `UI_StatusMenu.GFxTextList_Missions`,
//!   `GD_Globals.General.Globals`) and localization keys match `tools/prepare_mission_log.py` and
//!   `docs/verification/MENUS_PARITY.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use ow_core::install::{self, PathCaseError};
use ow_core::num::pow_f64;
use ow_core::{PackageName, ParityMode};
use ow_object::cdo::instantiate_export;
use ow_object::decode::{DecodeState, ValueCx, native_layout};
use ow_object::heap::ObjectSpace;
use ow_object::layout::PropKind;
use ow_object::prefix::PropertyPrefix;
use ow_object::reflect::CodeIndex;
use ow_object::value::Value;
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropError, PropValue};
use ow_package::store::PackageStore;

use crate::swf_movie::{SwfMovieError, decode_int_text};

/// Standard UE3 property stream byte offset for ordinary definition exports.
pub const MISSION_LOG_PROPERTY_OFFSET: usize = 4;

const STATUS_DEF_PATH: &str = "UI_StatusMenu.StatusMenu_Definition";
const LIST_CONFIG_PATH: &str = "UI_StatusMenu.GFxTextList_Missions";
const GLOBALS_PATH: &str = "GD_Globals.General.Globals";

// ------------------------------------------------------------------------------------------------ Errors

/// Why extracting a [`MissionLogBundle`] failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MissionLogError {
    Package(PackageError),
    Props(PropError),
    Swf(SwfMovieError),
    PathCase(PathCaseError),
    /// I/O error reading localization files.
    Io {
        path: String,
        message: String,
    },
}

impl fmt::Display for MissionLogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MissionLogError::Package(e) => write!(f, "{e}"),
            MissionLogError::Props(e) => write!(f, "{e}"),
            MissionLogError::Swf(e) => write!(f, "{e}"),
            MissionLogError::PathCase(e) => write!(f, "{e}"),
            MissionLogError::Io { path, message } => write!(f, "{path}: {message}"),
        }
    }
}

impl std::error::Error for MissionLogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MissionLogError::Package(e) => Some(e),
            MissionLogError::Props(e) => Some(e),
            MissionLogError::Swf(e) => Some(e),
            MissionLogError::PathCase(e) => Some(e),
            MissionLogError::Io { .. } => None,
        }
    }
}

impl From<PackageError> for MissionLogError {
    fn from(e: PackageError) -> Self {
        MissionLogError::Package(e)
    }
}

impl From<PropError> for MissionLogError {
    fn from(e: PropError) -> Self {
        MissionLogError::Props(e)
    }
}

impl From<SwfMovieError> for MissionLogError {
    fn from(e: SwfMovieError) -> Self {
        MissionLogError::Swf(e)
    }
}

impl From<PathCaseError> for MissionLogError {
    fn from(e: PathCaseError) -> Self {
        MissionLogError::PathCase(e)
    }
}

// ------------------------------------------------------------------------------------------------ Public data types

/// Icon frame label and `#RRGGBB` text colour for one mission status row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionPresentation {
    pub frame: String,
    pub color_hex: String,
}

impl MissionPresentation {
    pub fn new(frame: impl Into<String>, color_hex: impl Into<String>) -> Self {
        Self {
            frame: frame.into(),
            color_hex: color_hex.into(),
        }
    }
}

/// Per-status mission list presentations read from `UI_StatusMenu.StatusMenu_Definition` in
/// `Startup.upk` (with `UNVERIFIED` neutral host defaults when absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionPresentationTable {
    pub not_started: MissionPresentation,
    pub active: MissionPresentation,
    pub active_plot: MissionPresentation,
    pub turn_in: MissionPresentation,
    pub complete: MissionPresentation,
    pub failed: MissionPresentation,
    pub ineligible: MissionPresentation,
}

impl Default for MissionPresentationTable {
    fn default() -> Self {
        // UNVERIFIED neutral host defaults (not copied from installed game colour tables).
        Self {
            not_started: MissionPresentation::new("new", "#FFFFFF"),
            active: MissionPresentation::new("inprogress", "#E0E0E0"),
            active_plot: MissionPresentation::new("inprogressMission", "#FFD100"),
            turn_in: MissionPresentation::new("turnin", "#80E080"),
            complete: MissionPresentation::new("complete", "#909090"),
            failed: MissionPresentation::new("failed", "#E06060"),
            ineligible: MissionPresentation::new("none", "#707070"),
        }
    }
}

/// Mission list container configuration read from `UI_StatusMenu.GFxTextList_Missions` in
/// `Startup.upk` (with `UNVERIFIED` host defaults when absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionListConfig {
    pub entries: usize,
    pub container: String,
    pub more_up: String,
    pub more_down: String,
    pub normal_color: String,
    pub highlight_color: String,
    pub category_prefix: String,
    pub category_postfix: String,
    pub category_icon: String,
}

impl Default for MissionListConfig {
    fn default() -> Self {
        // UNVERIFIED host defaults matching `tools/hud_overlay/mission_log.js` structure.
        Self {
            entries: 10,
            container: "missions.selections".to_string(),
            more_up: "moreUp".to_string(),
            more_down: "moreDown".to_string(),
            normal_color: "#D8D8D8".to_string(),
            highlight_color: "#FFFFFF".to_string(),
            category_prefix: "<b>".to_string(),
            category_postfix: "</b>".to_string(),
            category_icon: "none".to_string(),
        }
    }
}

/// Level-difference thresholds (`mission_level - player_level`) read from
/// `GD_Globals.General.Globals` `LevelDifference_*` in `Startup.upk` (with `UNVERIFIED` host
/// defaults when absent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissionDifficultyThresholds {
    pub impossible: i32,
    pub hard: i32,
    pub tough: i32,
    pub normal: i32,
}

impl Default for MissionDifficultyThresholds {
    fn default() -> Self {
        // UNVERIFIED host fallback thresholds.
        Self {
            impossible: 5,
            hard: 3,
            tough: 1,
            normal: -2,
        }
    }
}

impl MissionDifficultyThresholds {
    /// Returns the difficulty bar frame label (`"impossible"`, `"hard"`, `"tough"`, `"normal"`,
    /// or `"trivial"`) matching `tools/hud_overlay/mission_log.js::difficultyFrame`.
    pub fn difficulty_frame(&self, mission_level: i32, player_level: i32) -> &'static str {
        let diff = mission_level.saturating_sub(player_level);
        if diff >= self.impossible {
            "impossible"
        } else if diff >= self.hard {
            "hard"
        } else if diff >= self.tough {
            "tough"
        } else if diff >= self.normal {
            "normal"
        } else {
            "trivial"
        }
    }
}

/// Localized mission-log UI strings read from `WillowGame.int` (`[StatusMenuExGFxMovie]` and
/// `[Missions]`) and `WillowMenu.int` (`[missions]`), with built-in PC keybind alias expansion
/// and `UNVERIFIED` own-words defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionLogStrings {
    pub level_string: String,
    pub my_missions: String,
    pub no_missions: String,
    pub sort_all: String,
    pub tooltip_cancel: String,
    pub tooltip_track: String,
    pub tooltip_scroll: String,
    pub tooltip_sort: String,
    pub xp_rewards: String,
    pub mission_level: String,
    pub story_mission: String,
    pub optional_mission: String,
    pub divider_in_progress: String,
    pub divider_turn_in: String,
    pub divider_new: String,
    pub divider_completed: String,
    pub divider_failed: String,
    pub colon_and_space: String,
    pub objective_complete: String,
    pub or_word: String,
    pub turn_in_hud: String,
    pub briefing_turn_in: String,
}

impl Default for MissionLogStrings {
    fn default() -> Self {
        // UNVERIFIED own-words host defaults (never copied from game localization files).
        Self {
            level_string: "Level ".to_string(),
            my_missions: "My Missions".to_string(),
            no_missions: "No active missions.".to_string(),
            sort_all: "All".to_string(),
            tooltip_cancel: "[Escape] Close".to_string(),
            tooltip_track: "[Enter] Track".to_string(),
            tooltip_scroll: "[PgUp/PgDn] Scroll".to_string(),
            tooltip_sort: "[Q] Sort".to_string(),
            xp_rewards: "%d XP".to_string(),
            mission_level: "Level %d".to_string(),
            story_mission: "Story Mission".to_string(),
            optional_mission: "Optional Mission".to_string(),
            divider_in_progress: "In Progress".to_string(),
            divider_turn_in: "Ready to Turn In".to_string(),
            divider_new: "Available".to_string(),
            divider_completed: "Completed".to_string(),
            divider_failed: "Failed".to_string(),
            colon_and_space: ": ".to_string(),
            objective_complete: "Done".to_string(),
            or_word: "OR".to_string(),
            turn_in_hud: "Turn In".to_string(),
            briefing_turn_in: "Turn In".to_string(),
        }
    }
}

/// Scaleform HTML font/header wrappers used by the mission log (`tools/hud_overlay/mission_log.js`).
/// Read from installed `WillowGame.upk` script string literals when present, falling back to
/// clean `UNVERIFIED` host defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionLogMarkup {
    pub optional_objective_open: String,
    pub description_open: String,
    pub header_sort_open: String,
    pub header_sort_close: String,
}

impl Default for MissionLogMarkup {
    fn default() -> Self {
        // UNVERIFIED neutral host defaults matching `tools/hud_overlay/mission_log.js` markup structure.
        Self {
            optional_objective_open: "<font color='#A0A0A0'>".to_string(),
            description_open: "<font color=\"#D0D0D0\">".to_string(),
            header_sort_open: "<font size=\"14\">(".to_string(),
            header_sort_close: ")</font>".to_string(),
        }
    }
}

/// Complete extracted mission-log presentation and localization bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionLogBundle {
    pub presentation: MissionPresentationTable,
    pub list: MissionListConfig,
    pub difficulty: MissionDifficultyThresholds,
    pub strings: MissionLogStrings,
    pub markup: MissionLogMarkup,
}

/// One mission objective extracted from a `MissionObjectiveDefinition` export.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedObjectiveDef {
    pub name: String,
    pub progress_message: String,
    pub count: u32,
    pub optional: bool,
}

/// Pure-Rust extracted `MissionDefinition` payload read at runtime from the player's installed
/// Borderlands 2 packages (e.g. `GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire` in `Startup.upk`
/// / `Sanctuary_P.upk`).
///
/// **Verification status (`AGENTS.md` rule 7):**
/// - Property names match `crates/ow-mission/src/tracker.rs` and `crates/ow-mission/src/bridge.rs`.
/// - Direct XP estimation from `ExperienceRewardPercentage` without `ow-balance` `EvalCx` uses the
///   level-curve expression verified for levels `1..59` in `REALGAME_GROUND_TRUTH.md`
///   (`NATIVE_PROGRESSION.md` section 3), while the direct `ow-assets` fallback path itself is
///   **UNVERIFIED** in the running game.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedMissionDef {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub turn_in_description: Option<String>,
    pub teaser: Option<String>,
    pub level: u32,
    pub xp: u32,
    pub credits: u32,
    pub objectives: Vec<ExtractedObjectiveDef>,
}

// ------------------------------------------------------------------------------------------------ Color & property helpers

/// Formats RGB byte channels as uppercase `#RRGGBB` hex (`tools/prepare_mission_log.py::hex_color`).
pub fn format_hex_color(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

#[derive(Debug, Clone)]
enum PlainVal {
    Int(i32),
    Byte(u8),
    Str(String),
    Struct(PlainStruct),
}

#[derive(Debug, Clone, Default)]
struct PlainStruct {
    /// Lowercase property name -> decoded value.
    fields: BTreeMap<String, PlainVal>,
}

impl PlainStruct {
    fn get_i32(&self, key: &str) -> Option<i32> {
        match self.fields.get(&key.to_ascii_lowercase()) {
            Some(PlainVal::Int(v)) => Some(*v),
            Some(PlainVal::Byte(v)) => Some(i32::from(*v)),
            _ => None,
        }
    }

    fn get_u8(&self, key: &str) -> Option<u8> {
        match self.fields.get(&key.to_ascii_lowercase()) {
            Some(PlainVal::Byte(v)) => Some(*v),
            Some(PlainVal::Int(v)) => u8::try_from(*v).ok(),
            _ => None,
        }
    }

    fn get_str(&self, key: &str) -> Option<&str> {
        match self.fields.get(&key.to_ascii_lowercase()) {
            Some(PlainVal::Str(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    fn get_struct(&self, key: &str) -> Option<&PlainStruct> {
        match self.fields.get(&key.to_ascii_lowercase()) {
            Some(PlainVal::Struct(s)) => Some(s),
            _ => None,
        }
    }

    fn get_hex_color(&self, key: &str) -> Option<String> {
        let color = self.get_struct(key)?;
        let r = color.get_u8("r")?;
        let g = color.get_u8("g")?;
        let b = color.get_u8("b")?;
        Some(format_hex_color(r, g, b))
    }
}

fn plain_from_prop_value(value: &PropValue) -> Option<PlainVal> {
    match value {
        PropValue::Int(v) => Some(PlainVal::Int(*v)),
        PropValue::Byte(v) => Some(PlainVal::Byte(*v)),
        PropValue::Str(s) | PropValue::Name(s) | PropValue::Enum(s) => {
            Some(PlainVal::Str(s.clone()))
        }
        PropValue::Struct { fields, .. } => Some(PlainVal::Struct(plain_from_prop_entries(fields))),
        _ => None,
    }
}

fn plain_from_prop_entries(entries: &[PropEntry]) -> PlainStruct {
    let mut fields = BTreeMap::new();
    for entry in entries {
        if let Some(val) = plain_from_prop_value(&entry.value) {
            fields.insert(entry.name.to_ascii_lowercase(), val);
        }
    }
    PlainStruct { fields }
}

fn plain_from_object_value(space: &ObjectSpace, value: &Value, depth: u32) -> Option<PlainVal> {
    if depth > 8 {
        return None;
    }
    match value {
        Value::Int(v) => Some(PlainVal::Int(*v)),
        Value::Byte(v) => Some(PlainVal::Byte(*v)),
        Value::Str(s) => Some(PlainVal::Str(s.to_string())),
        Value::Name(n) => Some(PlainVal::Str(space.names.text(*n).into_owned())),
        Value::Struct(s) => {
            let layout = space.classes.struct_layout(s.ty)?;
            let mut fields = BTreeMap::new();
            if let Some((names, _)) = native_layout(layout.path().name()) {
                for name in names {
                    if let Some(name_id) = space.names.find(name)
                        && let Some((slot, _)) = layout.field(name_id)
                        && let Some(val) = s.fields.get(slot as usize)
                        && let Some(plain) = plain_from_object_value(space, val, depth + 1)
                    {
                        fields.insert(name.to_ascii_lowercase(), plain);
                    }
                }
            } else {
                for (first, decl) in layout.fields() {
                    if decl.array_dim > 1 && !matches!(decl.kind, PropKind::Array(_)) {
                        continue;
                    }
                    if let Some(val) = s.fields.get(first as usize)
                        && let Some(plain) = plain_from_object_value(space, val, depth + 1)
                    {
                        let key = space.names.text(decl.name).to_ascii_lowercase();
                        fields.insert(key, plain);
                    }
                }
            }
            Some(PlainVal::Struct(PlainStruct { fields }))
        }
        _ => None,
    }
}

fn plain_from_instantiated_object(
    space: &ObjectSpace,
    object: ow_object::ids::ObjRef,
) -> Option<PlainStruct> {
    let instance = space.heap.get(object).ok()?;
    let props = space.classes.props(instance.class).ok()?;
    let mut fields = BTreeMap::new();
    for (prop, decl) in props {
        if decl.array_dim > 1 && !matches!(decl.kind, PropKind::Array(_)) {
            continue;
        }
        if let Some(val) = instance.slots.get(prop.slot as usize)
            && let Some(plain) = plain_from_object_value(space, val, 0)
        {
            let key = space.names.text(decl.name).to_ascii_lowercase();
            fields.insert(key, plain);
        }
    }
    Some(PlainStruct { fields })
}

/// Loads `UI_StatusMenu.StatusMenu_Definition`, `UI_StatusMenu.GFxTextList_Missions`, and
/// `GD_Globals.General.Globals` from `Startup.upk`. Prefers full CDO-merged instantiation via
/// `ow_object::cdo::instantiate_export` (matching `ow-package --object-dump ... --all`), and
/// falls back to direct tagged-property walking (`props::read_tagged`) when class packages are
/// unavailable (e.g. minimal synthetic packages).
fn load_startup_objects(
    cooked: &Path,
    startup: &Package,
) -> Result<BTreeMap<String, PlainStruct>, MissionLogError> {
    let targets = [STATUS_DEF_PATH, LIST_CONFIG_PATH, GLOBALS_PATH];
    let mut export_indices: BTreeMap<&str, i32> = BTreeMap::new();
    for raw_idx in 1..=startup.exports.len() {
        let idx = raw_idx as i32;
        let path = startup.path_of(idx)?;
        for target in targets {
            if path == target {
                export_indices.insert(target, idx);
            }
        }
    }

    let mut out = BTreeMap::new();

    // Primary path: full CDO + export override instantiation via `ow_object`.
    if let Ok(mut store) = PackageStore::open(cooked.to_path_buf())
        && let Ok(pkg_name) = PackageName::parse(&startup.name)
        && let Ok(pkg_id) = store.load(&pkg_name)
    {
        let mut code = CodeIndex::new();
        let mut space = ObjectSpace::new();
        let mut state = DecodeState::new();
        let mut cx = ValueCx::new(&mut store, &mut code, &mut space, &mut state, ParityMode::Off);
        for (&path, &idx) in &export_indices {
            if let Ok(inst) =
                instantiate_export(&mut cx, pkg_id, idx, PropertyPrefix::Ordinary)
                && let Some(plain) = plain_from_instantiated_object(cx.space, inst.object)
            {
                out.insert(path.to_string(), plain);
            }
        }
    }

    // Fallback path: direct tagged properties at offset 4 for any target not instantiated above.
    for (&path, &idx) in &export_indices {
        if out.contains_key(path) {
            continue;
        }
        if let Ok(walked) = props::read_tagged(
            startup,
            idx,
            MISSION_LOG_PROPERTY_OFFSET,
            &NoArrayTypes,
        ) {
            out.insert(path.to_string(), plain_from_prop_entries(&walked.entries));
        }
    }

    Ok(out)
}

fn apply_presentation(target: &mut MissionPresentation, props: &PlainStruct, field: &str) {
    let Some(entry) = props.get_struct(field) else {
        return;
    };
    if let Some(frame) = entry.get_str("iconframe")
        && !frame.is_empty()
    {
        target.frame = frame.to_string();
    }
    if let Some(color) = entry.get_hex_color("textcolor") {
        target.color_hex = color;
    }
}

fn decode_presentation_table(props: Option<&PlainStruct>) -> MissionPresentationTable {
    let mut table = MissionPresentationTable::default();
    let Some(props) = props else {
        return table;
    };
    apply_presentation(&mut table.not_started, props, "pres_notstarted");
    apply_presentation(&mut table.active, props, "pres_active");
    apply_presentation(&mut table.active_plot, props, "pres_activeplot");
    apply_presentation(&mut table.turn_in, props, "pres_readytoturnin");
    apply_presentation(&mut table.complete, props, "pres_complete");
    apply_presentation(&mut table.failed, props, "pres_failed");
    apply_presentation(&mut table.ineligible, props, "pres_ineligible");
    table
}

fn decode_list_config(props: Option<&PlainStruct>) -> MissionListConfig {
    let mut cfg = MissionListConfig::default();
    let Some(props) = props else {
        return cfg;
    };
    if let Some(n) = props.get_i32("initialentrycount")
        && let Ok(u) = usize::try_from(n)
        && u > 0
    {
        cfg.entries = u;
    }
    if let Some(s) = props.get_str("containername")
        && !s.is_empty()
    {
        cfg.container = s.to_string();
    }
    if let Some(s) = props.get_str("moreupname")
        && !s.is_empty()
    {
        cfg.more_up = s.to_string();
    }
    if let Some(s) = props.get_str("moredownname")
        && !s.is_empty()
    {
        cfg.more_down = s.to_string();
    }
    if let Some(c) = props.get_hex_color("textnormalcolor") {
        cfg.normal_color = c;
    }
    if let Some(c) = props.get_hex_color("texthighlightcolor") {
        cfg.highlight_color = c;
    }
    if let Some(s) = props.get_str("categoryprefix") {
        cfg.category_prefix = s.to_string();
    }
    if let Some(s) = props.get_str("categorypostfix") {
        cfg.category_postfix = s.to_string();
    }
    if let Some(s) = props.get_str("categoryiconlabel")
        && !s.is_empty()
    {
        cfg.category_icon = s.to_string();
    }
    cfg
}

fn decode_difficulty(props: Option<&PlainStruct>) -> MissionDifficultyThresholds {
    let mut diff = MissionDifficultyThresholds::default();
    let Some(props) = props else {
        return diff;
    };
    if let Some(v) = props.get_i32("leveldifference_impossible") {
        diff.impossible = v;
    }
    if let Some(v) = props.get_i32("leveldifference_hard") {
        diff.hard = v;
    }
    if let Some(v) = props.get_i32("leveldifference_tough") {
        diff.tough = v;
    }
    if let Some(v) = props.get_i32("leveldifference_normal") {
        diff.normal = v;
    }
    diff
}

// ------------------------------------------------------------------------------------------------ Localization & PC key aliases

/// Parsed `.int` localization table keyed by lowercase `(file_stem, section, key)`.
#[derive(Debug, Clone, Default)]
pub(crate) struct MissionIntTable {
    entries: BTreeMap<(String, String, String), String>,
}

impl MissionIntTable {
    fn load_dir(dir: &Path) -> Result<Self, MissionLogError> {
        let dir_entries = std::fs::read_dir(dir).map_err(|e| MissionLogError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let mut files = Vec::new();
        for entry in dir_entries {
            let entry = entry.map_err(|e| MissionLogError::Io {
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
        // Apply base files first, `Patched*` overrides second (matching `skill_tree.rs` & `swf_movie.rs`).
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
            let raw = std::fs::read(&path).map_err(|e| MissionLogError::Io {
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
                let value = unquote_single_pair(val.trim()).to_string();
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

fn unquote_single_pair(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(text)
}

/// Built-in PC keybind alias table (`UNVERIFIED` host defaults; reads NO configuration files on
/// disk to preserve `off_url_and_config_have_no_readers_in_source`).
pub fn default_pc_key_aliases() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (k, v) in [
        ("GFx_Accept", "[Enter]"),
        ("GFx_Cancel", "[Escape]"),
        ("GFx_Y", "[Q]"),
        ("GFx_X", "[E]"),
        ("MissionScroll", "[PgUp/PgDn]"),
        ("ToggleFilter", "[Space]"),
        ("Action.ActionSkill", "F"),
        ("Action.Melee", "V"),
        ("Menu.Accept", "[Enter]"),
        ("Menu.Select", "[Enter]"),
        ("Menu.Cancel", "[Escape]"),
        ("Menu.Back", "[Escape]"),
        ("Menu.Special1", "[Q]"),
        ("Menu.Special2", "[R]"),
        ("Menu.Primary", "[Enter]"),
        ("Menu.Secondary", "[Escape]"),
        ("Menu.Tertiary", "[Q]"),
        ("Menu.Quaternary", "[R]"),
        ("Menu.Scroll", "[PgUp/PgDn]"),
        ("Menu.ScrollText", "[PgUp/PgDn]"),
        ("Menu.RightStick", "[PgUp/PgDn]"),
        ("Menu.UpDown", "[Up/Down]"),
        ("Menu.PageUp", "[PgUp]"),
        ("Menu.PageDown", "[PgDn]"),
        ("Menu.Sort", "[Q]"),
        ("Menu.Track", "[Enter]"),
        ("Enter", "[Enter]"),
        ("Escape", "[Escape]"),
        ("Q", "[Q]"),
        ("R", "[R]"),
        ("PgUp", "[PgUp]"),
        ("PgDn", "[PgDn]"),
    ] {
        map.insert(k.to_string(), v.to_string());
    }
    map
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Expands `<StringAliasMap:...>` tokens using `aliases` (case-insensitive fallback if exact key
/// is absent), then `<Strings:File.Section.Key>` tokens using `ints`, and converts literal `\n`
/// sequences into real newlines.
fn expand_mission_string(
    raw: &str,
    aliases: &BTreeMap<String, String>,
    ints: &MissionIntTable,
) -> String {
    let mut current = raw.to_string();
    for _ in 0..3 {
        let step1 = expand_alias_tokens(&current, aliases);
        let step2 = expand_strings_tokens(&step1, ints);
        if step2 == current {
            break;
        }
        current = step2;
    }
    current.replace("\\n", "\n")
}

fn expand_alias_tokens(input: &str, aliases: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<StringAliasMap:") {
        out.push_str(&rest[..start]);
        let after_prefix = &rest[start + "<StringAliasMap:".len()..];
        if let Some(end) = after_prefix.find('>') {
            let name = &after_prefix[..end];
            let found = aliases.get(name).or_else(|| {
                aliases
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            });
            if let Some(replacement) = found {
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

fn expand_strings_tokens(input: &str, ints: &MissionIntTable) -> String {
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
                        && file.bytes().all(is_word_byte)
                        && sec.bytes().all(is_word_byte)
                        && key.bytes().all(is_word_byte) =>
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

fn build_mission_strings(ints: &MissionIntTable) -> MissionLogStrings {
    let aliases = default_pc_key_aliases();
    let mut strings = MissionLogStrings::default();

    let apply = |target: &mut String, file: &str, sec: &str, key: &str| {
        if let Some(raw) = ints.get(file, sec, key) {
            *target = expand_mission_string(raw, &aliases, ints);
        }
    };

    apply(
        &mut strings.level_string,
        "willowgame",
        "statusmenuexgfxmovie",
        "levelstring",
    );
    apply(
        &mut strings.my_missions,
        "willowgame",
        "statusmenuexgfxmovie",
        "missionlogmymissions",
    );
    apply(
        &mut strings.no_missions,
        "willowgame",
        "statusmenuexgfxmovie",
        "nomissionsstring",
    );
    apply(
        &mut strings.sort_all,
        "willowgame",
        "statusmenuexgfxmovie",
        "sortall",
    );
    apply(
        &mut strings.tooltip_cancel,
        "willowgame",
        "statusmenuexgfxmovie",
        "missionlogtooltip_cancel",
    );
    apply(
        &mut strings.tooltip_track,
        "willowgame",
        "statusmenuexgfxmovie",
        "missionlogtooltip_track",
    );
    apply(
        &mut strings.tooltip_scroll,
        "willowgame",
        "statusmenuexgfxmovie",
        "missionlogtooltip_scroll",
    );
    apply(
        &mut strings.tooltip_sort,
        "willowgame",
        "statusmenuexgfxmovie",
        "missionlogtooltip_sort",
    );
    apply(&mut strings.xp_rewards, "willowmenu", "missions", "xprewards");
    apply(
        &mut strings.mission_level,
        "willowmenu",
        "missions",
        "missionlevel",
    );
    apply(
        &mut strings.story_mission,
        "willowmenu",
        "missions",
        "storymission",
    );
    apply(
        &mut strings.optional_mission,
        "willowmenu",
        "missions",
        "optionalmission",
    );
    apply(
        &mut strings.divider_in_progress,
        "willowmenu",
        "missions",
        "divider_inprogress",
    );
    apply(
        &mut strings.divider_turn_in,
        "willowmenu",
        "missions",
        "divider_turnin",
    );
    apply(
        &mut strings.divider_new,
        "willowmenu",
        "missions",
        "divider_new",
    );
    apply(
        &mut strings.divider_completed,
        "willowmenu",
        "missions",
        "divider_completed",
    );
    apply(
        &mut strings.divider_failed,
        "willowmenu",
        "missions",
        "divider_failed",
    );
    apply(
        &mut strings.colon_and_space,
        "willowgame",
        "missions",
        "colonandspace",
    );
    apply(
        &mut strings.objective_complete,
        "willowgame",
        "missions",
        "singlecountobjectivecomplete",
    );
    apply(&mut strings.or_word, "willowmenu", "missions", "or");
    apply(
        &mut strings.turn_in_hud,
        "willowmenu",
        "missions",
        "divider_turninhud",
    );
    apply(
        &mut strings.briefing_turn_in,
        "willowmenu",
        "missions",
        "briefing_turnin",
    );

    strings
}

// ------------------------------------------------------------------------------------------------ Script markup constants (clean-room bytecode literal scan)

/// Scans a `UFunction` export payload for unique NUL-terminated ASCII string literals matching
/// `predicate`, matching `tools/prepare_mission_log.py::script_markup` without embedding game
/// constants in tracked source.
fn find_unique_ascii_literal<F>(payload: &[u8], predicate: F) -> Option<String>
where
    F: Fn(&str) -> bool,
{
    let mut matches = BTreeSet::new();
    let mut start = 0usize;
    while start < payload.len() {
        // Scan runs of printable ASCII ending in NUL (UnrealScript EX_StringConst format).
        while start < payload.len() && !(0x20..=0x7E).contains(&payload[start]) {
            start += 1;
        }
        let mut end = start;
        while end < payload.len() && (0x20..=0x7E).contains(&payload[end]) {
            end += 1;
        }
        if end > start && end < payload.len() && payload[end] == 0 {
            if let Ok(s) = std::str::from_utf8(&payload[start..end])
                && predicate(s)
            {
                matches.insert(s.to_string());
            }
        }
        start = end.saturating_add(1);
    }
    if matches.len() == 1 {
        matches.into_iter().next()
    } else {
        None
    }
}

fn is_hex_color_font_tag(s: &str, quote: char) -> bool {
    let prefix = format!("<font color={quote}#");
    let suffix = format!("{quote}>");
    let Some(rest) = s.strip_prefix(&prefix) else {
        return false;
    };
    let Some(hex) = rest.strip_suffix(&suffix) else {
        return false;
    };
    hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_header_sort_open_tag(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("<font size=\"") else {
        return false;
    };
    let Some(digits) = rest.strip_suffix("\">(") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn extract_markup_from_willow_game(cooked: &Path) -> MissionLogMarkup {
    let mut markup = MissionLogMarkup::default();
    let Ok(Some(willow_path)) = install::resolve(cooked, "WillowGame.upk") else {
        return markup;
    };
    let Ok(pkg) = Package::load(&willow_path) else {
        return markup;
    };

    for raw_idx in 1..=pkg.exports.len() {
        let idx = raw_idx as i32;
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        if path == "WillowPlayerController.GetMissionDescriptionForUI" {
            if let Some(slice) = export_payload_slice(&pkg, idx) {
                if let Some(opt_open) =
                    find_unique_ascii_literal(slice, |s| is_hex_color_font_tag(s, '\''))
                {
                    markup.optional_objective_open = opt_open;
                }
                if let Some(desc_open) =
                    find_unique_ascii_literal(slice, |s| is_hex_color_font_tag(s, '"'))
                {
                    markup.description_open = desc_open;
                }
            }
        } else if path == "StatusMenuExGFxMovie.extSetupMissionLogScreen"
            && let Some(slice) = export_payload_slice(&pkg, idx)
        {
            if let Some(sort_open) = find_unique_ascii_literal(slice, is_header_sort_open_tag) {
                markup.header_sort_open = sort_open;
            }
            if let Some(sort_close) = find_unique_ascii_literal(slice, |s| s == ")</font>") {
                markup.header_sort_close = sort_close;
            }
        }
    }

    markup
}

fn export_payload_slice(pkg: &Package, idx: i32) -> Option<&[u8]> {
    let obj = pkg.object(idx).ok()?;
    let start = usize::try_from(obj.offset).ok()?;
    let size = usize::try_from(obj.size).ok()?;
    let end = start.checked_add(size)?;
    pkg.data.get(start..end)
}

// ------------------------------------------------------------------------------------------------ Main entry point

fn load_auto_int_table(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<MissionIntTable, MissionLogError> {
    match loc_dir {
        Some(dir) => MissionIntTable::load_dir(dir),
        None => {
            if let Some(parent) = cooked.parent()
                && let Some(auto_int) = install::resolve(parent, "Localization/INT")?
                && auto_int.is_dir()
            {
                MissionIntTable::load_dir(&auto_int)
            } else {
                Ok(MissionIntTable::default())
            }
        }
    }
}

/// Extracts a complete [`MissionLogBundle`] from `Startup.upk` (and optional `WillowGame.upk` +
/// `.int` localization directory) in the player's installed `CookedPCConsole` folder (`cooked`).
///
/// If `loc_dir` is `None`, resolves `<install>/WillowGame/Localization/INT` relative to `cooked`
/// when present, and falls back to clean `UNVERIFIED` own-words defaults for any absent key.
pub fn extract_mission_log_bundle(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<MissionLogBundle, MissionLogError> {
    let startup_path = install::resolve_or_join(cooked, "Startup.upk")?;
    let startup = Package::load(&startup_path)?;
    let objects = load_startup_objects(cooked, &startup)?;

    let presentation = decode_presentation_table(objects.get(STATUS_DEF_PATH));
    let list = decode_list_config(objects.get(LIST_CONFIG_PATH));
    let difficulty = decode_difficulty(objects.get(GLOBALS_PATH));

    let ints = load_auto_int_table(cooked, loc_dir)?;
    let strings = build_mission_strings(&ints);
    let markup = extract_markup_from_willow_game(cooked);

    Ok(MissionLogBundle {
        presentation,
        list,
        difficulty,
        strings,
        markup,
    })
}

// ------------------------------------------------------------------------------------------------ MissionDefinition extraction

/// `ArrayTyper` decoding object-reference arrays found on `MissionDefinition` and
/// `MissionObjectiveSetDefinition` exports without guessing unknown arrays.
struct MissionDefArrayTyper;

impl ArrayTyper for MissionDefArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        if property.eq_ignore_ascii_case("ObjectiveSetDefs")
            || property.eq_ignore_ascii_case("ObjectiveDefinitions")
            || property.eq_ignore_ascii_case("BranchedObjectiveDefinitions")
            || property.eq_ignore_ascii_case("ObjectiveSetDefinitions")
            || property.eq_ignore_ascii_case("ObjectiveDefs")
            || property.eq_ignore_ascii_case("ValueResolverChain")
        {
            Some(ElementType::Object)
        } else {
            None
        }
    }
}

fn find_prop_entry<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropEntry> {
    entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))
}

fn entry_str<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    match &find_prop_entry(entries, name)?.value {
        PropValue::Str(s) | PropValue::Name(s) | PropValue::Enum(s) => Some(s.as_str()),
        _ => None,
    }
}

fn entry_i32(entries: &[PropEntry], name: &str) -> Option<i32> {
    match &find_prop_entry(entries, name)?.value {
        PropValue::Int(v) => Some(*v),
        PropValue::Byte(v) => Some(i32::from(*v)),
        _ => None,
    }
}

fn entry_f64(entries: &[PropEntry], name: &str) -> Option<f64> {
    match &find_prop_entry(entries, name)?.value {
        PropValue::Float(f) if f.is_finite() => Some(f64::from(*f)),
        PropValue::Int(v) => Some(f64::from(*v)),
        PropValue::Byte(v) => Some(f64::from(*v)),
        _ => None,
    }
}

fn entry_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match &find_prop_entry(entries, name)?.value {
        PropValue::Bool(b) => Some(*b),
        _ => None,
    }
}

fn entry_obj(entries: &[PropEntry], name: &str) -> Option<i32> {
    match &find_prop_entry(entries, name)?.value {
        PropValue::Object(r) => Some(*r),
        _ => None,
    }
}

fn entry_struct_fields<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a [PropEntry]> {
    match &find_prop_entry(entries, name)?.value {
        PropValue::Struct { fields, .. } => Some(fields.as_slice()),
        _ => None,
    }
}

fn entry_obj_array(entries: &[PropEntry], name: &str) -> Vec<i32> {
    let Some(entry) = find_prop_entry(entries, name) else {
        return Vec::new();
    };
    let PropValue::Array(items) = &entry.value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| match v {
            PropValue::Object(r) => Some(*r),
            _ => None,
        })
        .collect()
}

fn non_empty_opt(s: Option<&str>) -> Option<String> {
    s.filter(|t| !t.is_empty()).map(str::to_string)
}

/// Reads a constant attribute value from an `AttributeDefinition` / `DesignerAttributeDefinition`
/// export inside `pkg` (`ConstantValue`, `BaseValue`, `ValueResolver`, `ValueResolverChain`, or a
/// child `ConstantAttributeValueResolver_*` export; `UNVERIFIED` standalone helper).
fn resolve_pkg_attribute_constant(pkg: &Package, attr_ref: i32) -> Option<f64> {
    if attr_ref <= 0 {
        return None;
    }
    let attr_props = props::read_tagged(
        pkg,
        attr_ref,
        MISSION_LOG_PROPERTY_OFFSET,
        &MissionDefArrayTyper,
    )
    .ok()?;
    if let Some(c) = entry_f64(&attr_props.entries, "ConstantValue") {
        return Some(c);
    }
    if let Some(base_fields) = entry_struct_fields(&attr_props.entries, "BaseValue") {
        let base = entry_f64(base_fields, "BaseValueConstant").unwrap_or(0.0);
        let scale = entry_f64(base_fields, "BaseValueScaleConstant").unwrap_or(1.0);
        let val = base * scale;
        if val.is_finite() && val > 0.0 {
            return Some(val);
        }
    }
    if let Some(resolver_ref) = entry_obj(&attr_props.entries, "ValueResolver")
        && resolver_ref > 0
        && let Ok(res_props) = props::read_tagged(
            pkg,
            resolver_ref,
            MISSION_LOG_PROPERTY_OFFSET,
            &NoArrayTypes,
        )
        && let Some(c) = entry_f64(&res_props.entries, "ConstantValue")
    {
        return Some(c);
    }
    for resolver_ref in entry_obj_array(&attr_props.entries, "ValueResolverChain") {
        if resolver_ref > 0
            && let Ok(res_props) = props::read_tagged(
                pkg,
                resolver_ref,
                MISSION_LOG_PROPERTY_OFFSET,
                &NoArrayTypes,
            )
            && let Some(c) = entry_f64(&res_props.entries, "ConstantValue")
        {
            return Some(c);
        }
    }
    for raw_idx in 1..=pkg.exports.len() {
        let idx = raw_idx as i32;
        if let Ok(obj) = pkg.object(idx)
            && obj.outer == attr_ref
            && obj.name.starts_with("ConstantAttributeValueResolver")
            && let Ok(res_props) =
                props::read_tagged(pkg, idx, MISSION_LOG_PROPERTY_OFFSET, &NoArrayTypes)
            && let Some(c) = entry_f64(&res_props.entries, "ConstantValue")
        {
            return Some(c);
        }
    }
    None
}

/// Evaluates an `ExperienceRewardPercentage` property (plain `Int`/`Float`, or UE3
/// `AttributeInitializationData` struct with `BaseValueConstant`, `BaseValueAttribute`,
/// `BaseValueScaleConstant`) inside `pkg`.
fn resolve_reward_percentage(pkg: &Package, value: &PropValue) -> Option<f64> {
    match value {
        PropValue::Int(v) if *v > 0 => Some(f64::from(*v)),
        PropValue::Float(f) if f.is_finite() && *f > 0.0 => Some(f64::from(*f)),
        PropValue::Struct { fields, .. } => {
            let mut base = entry_f64(fields, "BaseValueConstant").unwrap_or(0.0);
            if base == 0.0
                && let Some(attr_ref) = entry_obj(fields, "BaseValueAttribute")
                && let Some(attr_val) = resolve_pkg_attribute_constant(pkg, attr_ref)
            {
                base = attr_val;
            }
            let scale = entry_f64(fields, "BaseValueScaleConstant").unwrap_or(1.0);
            let out = base * scale;
            if out.is_finite() && out > 0.0 {
                Some(out)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Experience span `R(level + 1) - R(level)` using the `NATIVE_PROGRESSION.md` section 3 curve
/// (`60 * (n^2.8 + 7.33)`, verified live for levels `1..59` in `REALGAME_GROUND_TRUTH.md`;
/// direct `ow-assets` computation without `ow-balance` `EvalCx` is `UNVERIFIED`).
fn exp_level_span_estimate(level: u32) -> f64 {
    let l = f64::from(level.max(1));
    let next = f64::from(level.max(1).saturating_add(1));
    let cur_val = (60.0 * (pow_f64(l, 2.8) + 7.33)).trunc();
    let next_val = (60.0 * (pow_f64(next, 2.8) + 7.33)).trunc();
    let span = next_val - cur_val;
    if span.is_finite() && span > 0.0 {
        span
    } else {
        0.0
    }
}

fn decode_mission_xp(pkg: &Package, entries: &[PropEntry], level: u32) -> u32 {
    if let Some(xp) = entry_i32(entries, "RewardExperience")
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
    {
        return xp;
    }
    let reward_fields = entry_struct_fields(entries, "Reward");
    if let Some(xp) = reward_fields
        .and_then(|r| entry_i32(r, "RewardExperience"))
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
    {
        return xp;
    }

    let pct_entry = find_prop_entry(entries, "ExperienceRewardPercentage")
        .or_else(|| reward_fields.and_then(|r| find_prop_entry(r, "ExperienceRewardPercentage")));
    let Some(pct) = pct_entry.and_then(|e| resolve_reward_percentage(pkg, &e.value)) else {
        return 0;
    };

    let raw = if pct > 2.0 {
        pct.trunc()
    } else {
        (exp_level_span_estimate(level) * pct).trunc()
    };
    if raw.is_finite() && raw > 0.0 {
        raw.min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

fn decode_mission_credits(entries: &[PropEntry]) -> u32 {
    if let Some(c) = entry_i32(entries, "RewardCredits").and_then(|v| u32::try_from(v).ok()) {
        return c;
    }
    if let Some(c) = entry_struct_fields(entries, "Reward")
        .and_then(|r| entry_i32(r, "RewardCredits"))
        .and_then(|v| u32::try_from(v).ok())
    {
        return c;
    }
    0
}

fn collect_set_objectives(
    pkg: &Package,
    start_set_ref: i32,
    visited_sets: &mut BTreeSet<i32>,
    seen_objs: &mut BTreeSet<i32>,
    out_obj_refs: &mut Vec<i32>,
    depth: u32,
) {
    if depth > 8 {
        return;
    }
    let mut current_ref = start_set_ref;
    while current_ref > 0 && visited_sets.insert(current_ref) {
        let Ok(walked) = props::read_tagged(
            pkg,
            current_ref,
            MISSION_LOG_PROPERTY_OFFSET,
            &MissionDefArrayTyper,
        ) else {
            break;
        };
        for prop_name in ["ObjectiveDefinitions", "BranchedObjectiveDefinitions"] {
            for obj_ref in entry_obj_array(&walked.entries, prop_name) {
                if obj_ref > 0 && seen_objs.insert(obj_ref) {
                    out_obj_refs.push(obj_ref);
                }
            }
        }
        for sub_set in entry_obj_array(&walked.entries, "ObjectiveSetDefinitions") {
            collect_set_objectives(pkg, sub_set, visited_sets, seen_objs, out_obj_refs, depth + 1);
        }
        current_ref = entry_obj(&walked.entries, "NextSet").unwrap_or(0);
    }
}

fn decode_objective_export(pkg: &Package, obj_ref: i32) -> Option<ExtractedObjectiveDef> {
    if obj_ref <= 0 {
        return None;
    }
    let fallback_name = pkg.object(obj_ref).ok()?.name.clone();
    let walked = props::read_tagged(
        pkg,
        obj_ref,
        MISSION_LOG_PROPERTY_OFFSET,
        &MissionDefArrayTyper,
    )
    .ok()?;
    let entries = &walked.entries;
    let name = entry_str(entries, "ObjectiveName")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_name);
    let progress_message = entry_str(entries, "ProgressMessage")
        .unwrap_or("")
        .to_string();
    let count = entry_i32(entries, "ObjectiveCount")
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(1);
    let optional = entry_bool(entries, "bObjectiveIsOptional")
        .or_else(|| entry_bool(entries, "bOptional"))
        .unwrap_or(false);
    Some(ExtractedObjectiveDef {
        name,
        progress_message,
        count,
        optional,
    })
}

fn find_mission_export_index(pkg: &Package, mission_path: &str) -> Result<Option<i32>, MissionLogError> {
    let trimmed = mission_path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let pkg_prefix = format!("{}.", pkg.name);
    let stripped = if trimmed
        .get(..pkg_prefix.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(&pkg_prefix))
    {
        &trimmed[pkg_prefix.len()..]
    } else {
        trimmed
    };

    let mut ci_match = None;
    for raw_idx in 1..=pkg.exports.len() {
        let idx = raw_idx as i32;
        let path = pkg.path_of(idx)?;
        if path == trimmed || path == stripped {
            return Ok(Some(idx));
        }
        if ci_match.is_none()
            && (path.eq_ignore_ascii_case(trimmed) || path.eq_ignore_ascii_case(stripped))
        {
            ci_match = Some(idx);
        }
    }
    Ok(ci_match)
}

/// Extracts a [`ExtractedMissionDef`] directly from an already-loaded [`Package`] by object path
/// (e.g. `"GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire"`).
///
/// Pure and testable on synthetic packages without an installed Borderlands 2 copy. Returns
/// `Ok(None)` when `mission_path` is empty or no matching export exists in `pkg`.
pub fn extract_mission_definition_from_package(
    pkg: &Package,
    mission_path: &str,
) -> Result<Option<ExtractedMissionDef>, MissionLogError> {
    let Some(export_idx) = find_mission_export_index(pkg, mission_path)? else {
        return Ok(None);
    };
    let id = pkg.path_of(export_idx)?;
    let fallback_name = pkg.object(export_idx)?.name.clone();
    let walked = props::read_tagged(
        pkg,
        export_idx,
        MISSION_LOG_PROPERTY_OFFSET,
        &MissionDefArrayTyper,
    )?;
    let entries = &walked.entries;

    let name = entry_str(entries, "MissionName")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_name);
    let summary = entry_str(entries, "MissionSummary")
        .unwrap_or("")
        .to_string();
    let description = entry_str(entries, "MissionDescription")
        .unwrap_or("")
        .to_string();
    let turn_in_description = non_empty_opt(
        entry_str(entries, "MissionTurnInDescription")
            .or_else(|| entry_str(entries, "TurnInDescription")),
    );
    let teaser = non_empty_opt(entry_str(entries, "MissionTeaser"));
    let level = entry_i32(entries, "GameStage")
        .or_else(|| entry_i32(entries, "MissionLevel"))
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(1);
    let xp = decode_mission_xp(pkg, entries, level);
    let credits = decode_mission_credits(entries);

    let mut visited_sets = BTreeSet::new();
    let mut seen_objs = BTreeSet::new();
    let mut obj_refs = Vec::new();

    for set_ref in entry_obj_array(entries, "ObjectiveSetDefs") {
        collect_set_objectives(pkg, set_ref, &mut visited_sets, &mut seen_objs, &mut obj_refs, 0);
    }
    if let Some(init_set) = entry_obj(entries, "InitialObjectiveSet") {
        collect_set_objectives(pkg, init_set, &mut visited_sets, &mut seen_objs, &mut obj_refs, 0);
    }
    for obj_ref in entry_obj_array(entries, "ObjectiveDefs") {
        if obj_ref > 0 && seen_objs.insert(obj_ref) {
            obj_refs.push(obj_ref);
        }
    }

    let mut objectives = Vec::with_capacity(obj_refs.len());
    for obj_ref in obj_refs {
        if let Some(obj) = decode_objective_export(pkg, obj_ref) {
            objectives.push(obj);
        }
    }

    Ok(Some(ExtractedMissionDef {
        id,
        name,
        summary,
        description,
        turn_in_description,
        teaser,
        level,
        xp,
        credits,
        objectives,
    }))
}

fn expand_extracted_mission_strings(def: &mut ExtractedMissionDef, ints: &MissionIntTable) {
    let aliases = default_pc_key_aliases();
    def.name = expand_mission_string(&def.name, &aliases, ints);
    def.summary = expand_mission_string(&def.summary, &aliases, ints);
    def.description = expand_mission_string(&def.description, &aliases, ints);
    if let Some(ref mut turn_in) = def.turn_in_description {
        *turn_in = expand_mission_string(turn_in, &aliases, ints);
    }
    if let Some(ref mut teaser) = def.teaser {
        *teaser = expand_mission_string(teaser, &aliases, ints);
    }
    for obj in &mut def.objectives {
        obj.progress_message = expand_mission_string(&obj.progress_message, &aliases, ints);
    }
}

/// Extracts a [`ExtractedMissionDef`] by object path (e.g.
/// `"GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire"`) from the player's installed
/// `CookedPCConsole` folder (`cooked`), probing `Startup.upk`, `Sanctuary_P.upk`, and (when
/// `mission_path` begins with a package stem) `<stem>.upk`.
///
/// Expands any `<StringAliasMap:...>` or `<Strings:...>` tokens when `Localization/INT` sits next
/// to `cooked`. Returns `Ok(None)` if no searched package contains `mission_path`.
pub fn extract_mission_definition(
    cooked: &Path,
    mission_path: &str,
) -> Result<Option<ExtractedMissionDef>, MissionLogError> {
    let trimmed = mission_path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let mut candidates: Vec<String> = vec!["Startup.upk".to_string(), "Sanctuary_P.upk".to_string()];
    if let Some((head, _)) = trimmed.split_once('.')
        && !head.is_empty()
        && head.bytes().all(is_word_byte)
    {
        let named = format!("{head}.upk");
        if !candidates.iter().any(|c| c.eq_ignore_ascii_case(&named)) {
            candidates.push(named);
        }
    }

    for candidate in candidates {
        let Some(pkg_path) = install::resolve(cooked, &candidate)? else {
            continue;
        };
        if !pkg_path.is_file() {
            continue;
        }
        let pkg = Package::load(&pkg_path)?;
        if let Some(mut def) = extract_mission_definition_from_package(&pkg, trimmed)? {
            let ints = load_auto_int_table(cooked, None)?;
            expand_extracted_mission_strings(&mut def, &ints);
            return Ok(Some(def));
        }
    }

    Ok(None)
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn encode_utf16le_bom(text: &str) -> Vec<u8> {
        let mut out = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    #[test]
    fn hex_color_and_difficulty_thresholds() {
        assert_eq!(format_hex_color(0, 0, 0), "#000000");
        assert_eq!(format_hex_color(255, 16, 171), "#FF10AB");

        let thresholds = MissionDifficultyThresholds {
            impossible: 5,
            hard: 3,
            tough: 1,
            normal: -2,
        };
        assert_eq!(thresholds.difficulty_frame(15, 10), "impossible");
        assert_eq!(thresholds.difficulty_frame(13, 10), "hard");
        assert_eq!(thresholds.difficulty_frame(11, 10), "tough");
        assert_eq!(thresholds.difficulty_frame(10, 10), "normal");
        assert_eq!(thresholds.difficulty_frame(8, 10), "normal");
        assert_eq!(thresholds.difficulty_frame(7, 10), "trivial");
    }

    #[test]
    fn presentation_list_and_difficulty_decode_with_defaults() {
        // Synthetic PlainStruct simulating StatusMenu_Definition with partial overrides.
        let mut color_fields = BTreeMap::new();
        color_fields.insert("r".to_string(), PlainVal::Byte(0x12));
        color_fields.insert("g".to_string(), PlainVal::Byte(0xAB));
        color_fields.insert("b".to_string(), PlainVal::Byte(0x34));

        let mut active_fields = BTreeMap::new();
        active_fields.insert("iconframe".to_string(), PlainVal::Str("active_icon".to_string()));
        active_fields.insert(
            "textcolor".to_string(),
            PlainVal::Struct(PlainStruct {
                fields: color_fields,
            }),
        );

        let mut status_fields = BTreeMap::new();
        status_fields.insert(
            "pres_active".to_string(),
            PlainVal::Struct(PlainStruct {
                fields: active_fields,
            }),
        );
        let table = decode_presentation_table(Some(&PlainStruct {
            fields: status_fields,
        }));
        assert_eq!(table.active.frame, "active_icon");
        assert_eq!(table.active.color_hex, "#12AB34");
        // Unspecified fields retain clean host defaults.
        assert_eq!(table.turn_in, MissionPresentationTable::default().turn_in);

        // Synthetic GFxTextList_Missions.
        let mut norm_rgb = BTreeMap::new();
        norm_rgb.insert("r".to_string(), PlainVal::Byte(10));
        norm_rgb.insert("g".to_string(), PlainVal::Byte(20));
        norm_rgb.insert("b".to_string(), PlainVal::Byte(30));

        let mut list_fields = BTreeMap::new();
        list_fields.insert("initialentrycount".to_string(), PlainVal::Int(12));
        list_fields.insert("containername".to_string(), PlainVal::Str("listBox".to_string()));
        list_fields.insert(
            "textnormalcolor".to_string(),
            PlainVal::Struct(PlainStruct { fields: norm_rgb }),
        );
        list_fields.insert("categoryprefix".to_string(), PlainVal::Str("[".to_string()));
        list_fields.insert("categorypostfix".to_string(), PlainVal::Str("]".to_string()));
        let cfg = decode_list_config(Some(&PlainStruct {
            fields: list_fields,
        }));
        assert_eq!(cfg.entries, 12);
        assert_eq!(cfg.container, "listBox");
        assert_eq!(cfg.normal_color, "#0A141E");
        assert_eq!(cfg.category_prefix, "[");
        assert_eq!(cfg.category_postfix, "]");
        assert_eq!(cfg.more_up, MissionListConfig::default().more_up);

        // Synthetic GD_Globals.General.Globals.
        let mut glob_fields = BTreeMap::new();
        glob_fields.insert("leveldifference_impossible".to_string(), PlainVal::Int(6));
        glob_fields.insert("leveldifference_hard".to_string(), PlainVal::Int(4));
        glob_fields.insert("leveldifference_tough".to_string(), PlainVal::Int(2));
        glob_fields.insert("leveldifference_normal".to_string(), PlainVal::Int(-1));
        let diff = decode_difficulty(Some(&PlainStruct {
            fields: glob_fields,
        }));
        assert_eq!(
            diff,
            MissionDifficultyThresholds {
                impossible: 6,
                hard: 4,
                tough: 2,
                normal: -1,
            }
        );
    }

    #[test]
    fn int_localization_utf16_patched_override_and_key_aliases() {
        let mut table = MissionIntTable::default();
        let base_willowgame = encode_utf16le_bom(
            "[StatusMenuExGFxMovie]\r\n\
             LevelString=\"LVL \"\r\n\
             MissionLogMyMissions=\"Quest Journal\"\r\n\
             MissionLogTooltip_Cancel=\"<StringAliasMap:Menu.Cancel> Exit\\nNow\"\r\n\
             MissionLogTooltip_Track=\"<StringAliasMap:Menu.Accept> Pin\"\r\n\
             MissionLogTooltip_Sort=\"<StringAliasMap:Menu.Special1> Filter\"\r\n\
             [Missions]\r\n\
             ColonAndSpace=\": \"\r\n\
             SingleCountObjectiveComplete=\"Finished\"\r\n",
        );
        let patched_willowgame = encode_utf16le_bom(
            "[StatusMenuExGFxMovie]\r\n\
             MissionLogMyMissions=\"Patched Journal\"\r\n",
        );
        let base_willowmenu = encode_utf16le_bom(
            "[missions]\r\n\
             XPRewards=\"+%d Experience\"\r\n\
             MissionLevel=\"Rank %d\"\r\n\
             Divider_InProgress=\"Active Tasks\"\r\n\
             Or=\"<Strings:WillowGame.Missions.SingleCountObjectiveComplete>\"\r\n",
        );

        table.insert_bytes("WillowGame", &base_willowgame);
        table.insert_bytes("PatchedWillowGame", &patched_willowgame);
        table.insert_bytes("WillowMenu", &base_willowmenu);

        let strings = build_mission_strings(&table);
        assert_eq!(strings.level_string, "LVL ");
        assert_eq!(strings.my_missions, "Patched Journal");
        assert_eq!(strings.tooltip_cancel, "[Escape] Exit\nNow");
        assert_eq!(strings.tooltip_track, "[Enter] Pin");
        assert_eq!(strings.tooltip_sort, "[Q] Filter");
        assert_eq!(strings.xp_rewards, "+%d Experience");
        assert_eq!(strings.mission_level, "Rank %d");
        assert_eq!(strings.divider_in_progress, "Active Tasks");
        assert_eq!(strings.or_word, "Finished");
        // Missing keys cleanly fall back to host defaults.
        assert_eq!(strings.divider_failed, MissionLogStrings::default().divider_failed);
    }

    #[test]
    fn markup_literal_scanner_finds_unique_font_wrappers() {
        let mut payload = Vec::new();
        payload.extend_from_slice(b"\x00\x1F<font color='#112233'>\x00");
        payload.extend_from_slice(b"\x1F<font color=\"#445566\">\x00");
        payload.extend_from_slice(b"\x1F<font size=\"16\">(\x00");
        payload.extend_from_slice(b"\x1F)</font>\x00");

        assert_eq!(
            find_unique_ascii_literal(&payload, |s| is_hex_color_font_tag(s, '\'')).as_deref(),
            Some("<font color='#112233'>")
        );
        assert_eq!(
            find_unique_ascii_literal(&payload, |s| is_hex_color_font_tag(s, '"')).as_deref(),
            Some("<font color=\"#445566\">")
        );
        assert_eq!(
            find_unique_ascii_literal(&payload, is_header_sort_open_tag).as_deref(),
            Some("<font size=\"16\">(")
        );
        assert_eq!(
            find_unique_ascii_literal(&payload, |s| s == ")</font>").as_deref(),
            Some(")</font>")
        );

        // Ambiguous (two different tags of same kind) returns None so caller keeps fallback.
        payload.extend_from_slice(b"\x1F<font color='#778899'>\x00");
        assert_eq!(
            find_unique_ascii_literal(&payload, |s| is_hex_color_font_tag(s, '\'')),
            None
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages"]
    fn real_install_mission_log_bundle() {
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

        let bundle = extract_mission_log_bundle(&cooked, None)
            .expect("extract_mission_log_bundle must succeed on installed BL2");

        let pres_list = [
            &bundle.presentation.not_started,
            &bundle.presentation.active,
            &bundle.presentation.active_plot,
            &bundle.presentation.turn_in,
            &bundle.presentation.complete,
            &bundle.presentation.failed,
            &bundle.presentation.ineligible,
        ];
        let valid_hex = |s: &str| {
            s.len() == 7
                && s.starts_with('#')
                && s.as_bytes()[1..].iter().all(|b| b.is_ascii_hexdigit())
        };
        let non_empty_frames = pres_list.iter().filter(|p| !p.frame.is_empty()).count();
        let valid_pres_colors = pres_list.iter().filter(|p| valid_hex(&p.color_hex)).count();

        let string_fields = [
            &bundle.strings.level_string,
            &bundle.strings.my_missions,
            &bundle.strings.no_missions,
            &bundle.strings.sort_all,
            &bundle.strings.tooltip_cancel,
            &bundle.strings.tooltip_track,
            &bundle.strings.tooltip_scroll,
            &bundle.strings.tooltip_sort,
            &bundle.strings.xp_rewards,
            &bundle.strings.mission_level,
            &bundle.strings.story_mission,
            &bundle.strings.optional_mission,
            &bundle.strings.divider_in_progress,
            &bundle.strings.divider_turn_in,
            &bundle.strings.divider_new,
            &bundle.strings.divider_completed,
            &bundle.strings.divider_failed,
            &bundle.strings.colon_and_space,
            &bundle.strings.objective_complete,
            &bundle.strings.or_word,
            &bundle.strings.turn_in_hud,
            &bundle.strings.briefing_turn_in,
        ];
        let non_empty_strings = string_fields.iter().filter(|s| !s.is_empty()).count();
        let unresolved_aliases = string_fields
            .iter()
            .filter(|s| s.contains("<StringAliasMap:") || s.contains("<Strings:"))
            .count();

        // Counts and numeric metadata only (AGENTS.md rule 1: no game prose or strings printed).
        println!(
            "MissionLogBundle census: presentations_frames={}/7, presentations_colors={}/7, list_entries={}, difficulty=({},{},{},{}), strings_non_empty={}/22, unresolved_alias_strings={}, markup_non_empty=4/4",
            non_empty_frames,
            valid_pres_colors,
            bundle.list.entries,
            bundle.difficulty.impossible,
            bundle.difficulty.hard,
            bundle.difficulty.tough,
            bundle.difficulty.normal,
            non_empty_strings,
            unresolved_aliases,
        );

        assert_eq!(non_empty_frames, 7, "all 7 presentation entries must have frames");
        assert_eq!(valid_pres_colors, 7, "all 7 presentation entries must have #RRGGBB colors");
        assert!(bundle.list.entries > 0, "list.entries must be > 0");
        assert!(!bundle.list.container.is_empty());
        assert!(valid_hex(&bundle.list.normal_color));
        assert!(valid_hex(&bundle.list.highlight_color));
        assert!(bundle.difficulty.impossible > bundle.difficulty.hard);
        assert!(bundle.difficulty.hard > bundle.difficulty.tough);
        assert!(bundle.difficulty.tough > bundle.difficulty.normal);
        assert_eq!(non_empty_strings, 22, "all 22 localized strings must be non-empty");
        assert_eq!(
            unresolved_aliases, 0,
            "all mission log tooltip StringAliasMap placeholders must resolve with PC defaults"
        );
        assert!(!bundle.markup.optional_objective_open.is_empty());
        assert!(!bundle.markup.description_open.is_empty());
        assert!(!bundle.markup.header_sort_open.is_empty());
        assert!(!bundle.markup.header_sort_close.is_empty());
    }

    fn synthetic_net_index_payload(
        tags: &[Vec<u8>],
        b: &mut ow_package::testkit::PackageBuilder,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0i32.to_le_bytes()); // 4-byte ordinary property prefix (NetIndex)
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn synthetic_struct_body(
        tags: &[Vec<u8>],
        b: &mut ow_package::testkit::PackageBuilder,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for tag in tags {
            out.extend_from_slice(tag);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn synthetic_object_array_body(refs: &[i32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(refs.len() * 4);
        for &r in refs {
            out.extend_from_slice(&r.to_le_bytes());
        }
        out
    }

    #[test]
    fn synthetic_extract_mission_definition_from_package_reads_metadata_and_objectives() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_mission = b.add_import("Core", "Class", pkg_game, "MissionDefinition");
        let cls_set = b.add_import("Core", "Class", pkg_game, "MissionObjectiveSetDefinition");
        let cls_obj = b.add_import("Core", "Class", pkg_game, "MissionObjectiveDefinition");

        let grp_root = b.add_export(cls_pkg, "SynthMissionGroup", Vec::new());

        // Objective 1: enter range
        let obj1_tags = vec![
            b.str_tag("ObjectiveName", "ObjEnterBay"),
            b.str_tag("ProgressMessage", "Enter calibration bay"),
            b.int_tag("ObjectiveCount", 1),
            b.bool_tag("bObjectiveIsOptional", false),
        ];
        let obj1_payload = synthetic_net_index_payload(&obj1_tags, &mut b);
        let obj1 = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_obj, "Obj_EnterBay", obj1_payload)
        });

        // Objective 2: multi-count target objective
        let obj2_tags = vec![
            b.str_tag("ObjectiveName", "ObjClearTargets"),
            b.str_tag("ProgressMessage", "Disable calibration drones"),
            b.int_tag("ObjectiveCount", 3),
            b.bool_tag("bObjectiveIsOptional", false),
        ];
        let obj2_payload = synthetic_net_index_payload(&obj2_tags, &mut b);
        let obj2 = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_obj, "Obj_ClearTargets", obj2_payload)
        });

        // Objective 3: optional bonus
        let obj3_tags = vec![
            b.str_tag("ObjectiveName", "ObjOptionalBonus"),
            b.str_tag("ProgressMessage", "Test thermal optic"),
            b.int_tag("ObjectiveCount", 1),
            b.bool_tag("bObjectiveIsOptional", true),
        ];
        let obj3_payload = synthetic_net_index_payload(&obj3_tags, &mut b);
        let obj3 = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_obj, "Obj_OptionalBonus", obj3_payload)
        });

        // Set 1 holds obj1; Set 2 holds obj2 + obj3.
        let set1_tags = vec![b.array_tag(
            "ObjectiveDefinitions",
            1,
            &synthetic_object_array_body(&[obj1]),
        )];
        let set1_payload = synthetic_net_index_payload(&set1_tags, &mut b);
        let set1 = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_set, "Set_Arrival", set1_payload)
        });

        let set2_tags = vec![b.array_tag(
            "ObjectiveDefinitions",
            2,
            &synthetic_object_array_body(&[obj2, obj3]),
        )];
        let set2_payload = synthetic_net_index_payload(&set2_tags, &mut b);
        let set2 = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_set, "Set_Targets", set2_payload)
        });

        // MissionDefinition referencing both sets + reward struct.
        let xp_pct_body = synthetic_struct_body(
            &[
                b.float_tag("BaseValueConstant", 0.05),
                b.float_tag("BaseValueScaleConstant", 1.0),
            ],
            &mut b,
        );
        let reward_body = synthetic_struct_body(
            &[
                b.struct_tag(
                    "ExperienceRewardPercentage",
                    "AttributeInitializationData",
                    &xp_pct_body,
                ),
                b.int_tag("RewardCredits", 125),
            ],
            &mut b,
        );
        let mission_tags = vec![
            b.str_tag("MissionName", "Synthetic Calibration Exercise"),
            b.str_tag("MissionSummary", "Run a brief bay calibration."),
            b.str_tag("MissionDescription", "Check equipment inside the synthetic bay."),
            b.str_tag("TurnInDescription", "Return to the bay console."),
            b.str_tag("MissionTeaser", "Calibration ready."),
            b.int_tag("GameStage", 8),
            b.struct_tag("Reward", "MissionRewardData", &reward_body),
            b.array_tag("ObjectiveSetDefs", 2, &synthetic_object_array_body(&[set1, set2])),
        ];
        let mission_payload = synthetic_net_index_payload(&mission_tags, &mut b);
        let _mission = b.add_export_with(Export {
            outer: grp_root,
            ..Export::new(cls_mission, "M_SyntheticCalib", mission_payload)
        });

        let pkg = Package::from_decoded(
            PathBuf::from("SynthStartup.upk"),
            "SynthStartup".to_string(),
            b.build(),
        )
        .expect("load synthetic mission package");

        let extracted = extract_mission_definition_from_package(
            &pkg,
            "SynthMissionGroup.M_SyntheticCalib",
        )
        .expect("extract must succeed")
        .expect("mission export must be found");

        assert_eq!(extracted.id, "SynthMissionGroup.M_SyntheticCalib");
        assert_eq!(extracted.name, "Synthetic Calibration Exercise");
        assert_eq!(extracted.summary, "Run a brief bay calibration.");
        assert_eq!(
            extracted.description,
            "Check equipment inside the synthetic bay."
        );
        assert_eq!(
            extracted.turn_in_description.as_deref(),
            Some("Return to the bay console.")
        );
        assert_eq!(extracted.teaser.as_deref(), Some("Calibration ready."));
        assert_eq!(extracted.level, 8);
        assert_eq!(extracted.xp, 395);
        assert_eq!(extracted.credits, 125);
        assert_eq!(extracted.objectives.len(), 3);
        assert_eq!(
            extracted.objectives[0],
            ExtractedObjectiveDef {
                name: "ObjEnterBay".to_string(),
                progress_message: "Enter calibration bay".to_string(),
                count: 1,
                optional: false,
            }
        );
        assert_eq!(
            extracted.objectives[1],
            ExtractedObjectiveDef {
                name: "ObjClearTargets".to_string(),
                progress_message: "Disable calibration drones".to_string(),
                count: 3,
                optional: false,
            }
        );
        assert_eq!(
            extracted.objectives[2],
            ExtractedObjectiveDef {
                name: "ObjOptionalBonus".to_string(),
                progress_message: "Test thermal optic".to_string(),
                count: 1,
                optional: true,
            }
        );

        // Missing path and empty path cleanly return Ok(None).
        assert_eq!(
            extract_mission_definition_from_package(&pkg, "SynthMissionGroup.NoSuchMission")
                .unwrap(),
            None
        );
        assert_eq!(extract_mission_definition_from_package(&pkg, "   ").unwrap(), None);
    }

    #[test]
    fn synthetic_extract_mission_definition_handles_direct_xp_and_defaults() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_mission = b.add_import("Core", "Class", pkg_game, "MissionDefinition");

        let grp = b.add_export(cls_pkg, "MinimalGroup", Vec::new());
        let tags = vec![
            b.str_tag("MissionName", "Minimal Trial"),
            b.int_tag("RewardExperience", 420),
            b.int_tag("RewardCredits", 50),
        ];
        let payload = synthetic_net_index_payload(&tags, &mut b);
        let _m = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_mission, "M_Minimal", payload)
        });

        let pkg = Package::from_decoded(
            PathBuf::from("SynthPkg.upk"),
            "SynthPkg".to_string(),
            b.build(),
        )
        .expect("load synthetic package");
        let extracted =
            extract_mission_definition_from_package(&pkg, "SynthPkg.MinimalGroup.M_Minimal")
                .expect("extract must succeed")
                .expect("package-prefixed path must resolve");

        assert_eq!(extracted.name, "Minimal Trial");
        assert_eq!(extracted.level, 1);
        assert_eq!(extracted.xp, 420);
        assert_eq!(extracted.credits, 50);
        assert!(extracted.turn_in_description.is_none());
        assert!(extracted.teaser.is_none());
        assert!(extracted.objectives.is_empty());
    }

    #[test]
    fn synthetic_extract_mission_definition_follows_initial_to_next_set_chain() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_mission = b.add_import("Core", "Class", pkg_game, "MissionDefinition");
        let cls_set = b.add_import("Core", "Class", pkg_game, "MissionObjectiveSetDefinition");
        let cls_obj = b.add_import("Core", "Class", pkg_game, "MissionObjectiveDefinition");

        let grp = b.add_export(cls_pkg, "ChainGroup", Vec::new());

        let obj1_payload = synthetic_net_index_payload(
            &[
                b.str_tag("ObjectiveName", "StepOne"),
                b.str_tag("ProgressMessage", "Reach checkpoint"),
                b.int_tag("ObjectiveCount", 1),
            ],
            &mut b,
        );
        let obj1 = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_obj, "Obj1", obj1_payload)
        });

        let obj2_payload = synthetic_net_index_payload(
            &[
                b.str_tag("ObjectiveName", "StepTwo"),
                b.str_tag("ProgressMessage", "Clear test targets"),
                b.int_tag("ObjectiveCount", 2),
            ],
            &mut b,
        );
        let obj2 = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_obj, "Obj2", obj2_payload)
        });

        let mut set2_arr = Vec::new();
        set2_arr.extend_from_slice(&1u32.to_le_bytes());
        set2_arr.extend_from_slice(&obj2.to_le_bytes());
        let set2_payload = synthetic_net_index_payload(
            &[b.tag("ObjectiveDefinitions", "ArrayProperty", &set2_arr)],
            &mut b,
        );
        let set2 = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_set, "Set2", set2_payload)
        });

        let mut set1_arr = Vec::new();
        set1_arr.extend_from_slice(&1u32.to_le_bytes());
        set1_arr.extend_from_slice(&obj1.to_le_bytes());
        let set1_payload = synthetic_net_index_payload(
            &[
                b.tag("ObjectiveDefinitions", "ArrayProperty", &set1_arr),
                b.object_tag("NextSet", set2),
            ],
            &mut b,
        );
        let set1 = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_set, "Set1", set1_payload)
        });

        let mission_payload = synthetic_net_index_payload(
            &[
                b.str_tag("MissionName", "Chained Sets Trial"),
                b.object_tag("InitialObjectiveSet", set1),
            ],
            &mut b,
        );
        let _m = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_mission, "M_Chained", mission_payload)
        });

        let pkg = Package::from_decoded(
            PathBuf::from("SynthChain.upk"),
            "SynthChain".to_string(),
            b.build(),
        )
        .expect("load synthetic package");
        let extracted = extract_mission_definition_from_package(&pkg, "ChainGroup.M_Chained")
            .expect("extract must succeed")
            .expect("chained mission must resolve");
        assert_eq!(extracted.objectives.len(), 2);
        assert_eq!(extracted.objectives[0].name, "StepOne");
        assert_eq!(extracted.objectives[1].name, "StepTwo");
        assert_eq!(extracted.objectives[1].count, 2);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages"]
    fn real_install_extract_fire_mission_definition() {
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

        const FIRE_MISSION_PATH: &str = "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire";
        let def = extract_mission_definition(&cooked, FIRE_MISSION_PATH)
            .expect("extract_mission_definition must succeed on installed BL2")
            .expect("Fire mission definition must exist in installed packages");

        // Counts and numeric metadata only (AGENTS.md rule 1: no game prose printed).
        println!(
            "ExtractedMissionDef census: id_match={}, name_len={}, summary_len={}, desc_len={}, turn_in_present={}, teaser_present={}, level={}, xp={}, credits={}, objectives={}",
            def.id == FIRE_MISSION_PATH,
            def.name.len(),
            def.summary.len(),
            def.description.len(),
            def.turn_in_description.is_some(),
            def.teaser.is_some(),
            def.level,
            def.xp,
            def.credits,
            def.objectives.len(),
        );

        assert_eq!(def.id, FIRE_MISSION_PATH);
        assert!(!def.name.is_empty(), "MissionName must be non-empty");
        assert!(
            !def.summary.is_empty() || !def.description.is_empty(),
            "MissionSummary or MissionDescription must be non-empty"
        );
        assert!(def.level >= 1, "mission level must be >= 1");
        assert!(
            !def.objectives.is_empty(),
            "Fire mission must extract at least one objective"
        );
        assert!(
            def.objectives.iter().all(|o| !o.name.is_empty() && o.count >= 1),
            "every extracted objective must have a non-empty name and positive count"
        );
    }
}
