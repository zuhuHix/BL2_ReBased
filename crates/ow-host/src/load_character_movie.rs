//! Owner: lane CHARSELECT-EXACT-1 (`lane/charselect-exact-1-redux-and-load-character-swf`).
//! Authentic Borderlands 2 `UI_Lobby_LoadCharacter.LoadCharacter` SWF (`Startup.upk`) driven
//! through our embedded Ruffle 0.7.1 renderer, listing discovered OpenWillow `.owsv` saves +
//! installed Borderlands 2 `.sav` saves + `"Create New <Class>"` entries so `[C] Select Character`
//! on the Main Menu plugs directly into it.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Clean-room & Verification Status (`AGENTS.md` rules 1, 7, 10, 11)
//! - **Observed from installed packages & UnrealScript (`WillowGame.upk`, `Startup.upk`, `WillowMenu.int`):**
//!   - `UI_Lobby_LoadCharacter.LoadCharacter` (`Startup.upk`): emits
//!     `extLoadCharacterLobbyReady(TargetPath, NumEntries)` and exposes `LoadCharacterLobbyGFxObject`
//!     methods: `ClearSlots()`, `SetSlotData(slotIdx, name, class, level, isCurrent)`,
//!     `SetScrollArrows(canUp, canDown)`, `SelectSlotIndex(visibleIdx)`, `HideCharacterInfo()`,
//!     `SetCharacterInfo(level, name, class, playthrough, activeMission, plotMission, saveDate, playedTime)`,
//!     and `SetTooltips(tooltip)`.
//!   - `WillowMenu.int` `[LoadCharacter]`: `NewNameFormat`, `LevelFormat`, `PlaythroughFormat`,
//!     `Tooltip_Select`, `Tooltip_Close`, `Tooltip_Delete`.
//! - **UNVERIFIED in the running game:** mouse hit-testing geometry for visible list rows,
//!   host `.owsv` save metadata formatting, and fallback display strings when no `.int` file is
//!   present are clean-room host stand-ins until confirmed in a live `Borderlands2.exe` session.
//!   Zero Gearbox payloads or verbatim game prose are embedded (`AGENTS.md` rule 1).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ow_assets::localization::{IntFile, find_localization_int_dir, unquote_int_value};
use ow_assets::swf_movie::{convert_package_movie, extract_exported_fonts, load_localization};
use ow_core::install;
use ow_package::package::Package;
use ow_save::bl2_sav::{
    Bl2SavSummary, CharacterClass, discover_bl2_saves_in_dir, discover_installed_bl2_saves,
    import_bl2_sav_file,
};
use ow_save::model::{
    MAX_SESSION_BYTES, LoadRecovery, PlayerSaveGame, read_host_session_file_with_backup_fallback,
};
use ow_ui::movie::{AsValue, MovieCallback, MovieDescriptor, MovieHandle, MoviePlayer};

use crate::char_select_movie::{
    DEFAULT_CHAR_SELECT_ORDER, normalize_as_target_path, patch_swf_string_aliases,
    resolve_string_alias_markup, show_all_stage_rect,
};
use crate::loading_screen::friendly_map_title;
use crate::pause_movie::VaultHunterClass;
use crate::ui::{RuffleMoviePlayer, UiCompositor, UiScaleMode};

// ------------------------------------------------------------------------------------------------
// Constants
// ------------------------------------------------------------------------------------------------

/// Cooked `SwfMovie` export path for Borderlands 2's character selection / save loader dialog
/// inside `Startup.upk`.
pub const LOAD_CHARACTER_EXPORT_PATH: &str = "UI_Lobby_LoadCharacter.LoadCharacter";

/// Default visible slot count when `extLoadCharacterLobbyReady` does not report a positive count
/// (**UNVERIFIED** host fallback; real `LoadCharacter.swf` reports its slot count at load).
pub const DEFAULT_VISIBLE_SLOTS: usize = 7;

/// Maximum `.int` file size accepted during bounded reads (4 MiB).
const MAX_INT_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum number of discovered `.owsv` or `.sav` files loaded into the character list.
const MAX_DISCOVERED_SAVES: usize = 64;
/// Maximum per-frame delta accepted by Ruffle advance (seconds).
const MAX_DT_SEC: f32 = 0.25;
/// Number of settle frames rendered after a state mutation or resize so Scaleform tween/highlight
/// frames finish before switching back to zero-render cached compositing (**UNVERIFIED**).
const LOAD_CHARACTER_SETTLE_FRAMES: u8 = 3;

// ------------------------------------------------------------------------------------------------
// Bounded I/O & Localization Helpers
// ------------------------------------------------------------------------------------------------

fn read_file_bytes_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes {
        return None;
    }
    let cap = usize::try_from(meta.len().min(max_bytes)).ok()?;
    let mut bytes = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || (bytes.len() as u64) > max_bytes {
        return None;
    }
    Some(bytes)
}

fn read_int_file_bounded(path: &Path) -> Option<IntFile> {
    let bytes = read_file_bytes_bounded(path, MAX_INT_FILE_BYTES)?;
    Some(IntFile::parse_bytes(&bytes))
}

fn resolve_cooked_dir(root_or_cooked: &Path) -> Option<PathBuf> {
    if !root_or_cooked.is_dir() {
        return None;
    }
    if let Ok(Some(cooked)) = install::cooked_folder(root_or_cooked) {
        return Some(cooked);
    }
    for probe in ["Core.upk", "Startup.upk"] {
        if install::resolve_child(root_or_cooked, probe)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
        {
            return Some(root_or_cooked.to_path_buf());
        }
    }
    None
}

fn resolve_int_dir(root_or_dir: &Path) -> Option<PathBuf> {
    if let Some(dir) = find_localization_int_dir(root_or_dir) {
        return Some(dir);
    }
    if let Ok(content) = install::content_root(root_or_dir)
        && content != root_or_dir
        && let Some(dir) = find_localization_int_dir(&content)
    {
        return Some(dir);
    }
    if let Some(parent) = root_or_dir.parent()
        && let Some(dir) = find_localization_int_dir(parent)
    {
        return Some(dir);
    }
    None
}

fn default_pc_load_char_aliases() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert("GFx_Accept".to_string(), "[Enter]".to_string());
    map.insert("GFx_Cancel".to_string(), "[Esc]".to_string());
    map.insert("GFx_Delete".to_string(), "[Del]".to_string());
    map.insert("GFx_Special".to_string(), "[C]".to_string());
    map
}

fn class_from_bl2_sav(cls: CharacterClass) -> VaultHunterClass {
    match cls {
        CharacterClass::Siren => VaultHunterClass::Siren,
        CharacterClass::Soldier => VaultHunterClass::Commando,
        CharacterClass::Mercenary => VaultHunterClass::Gunzerker,
        CharacterClass::Assassin => VaultHunterClass::Assassin,
        CharacterClass::Mechromancer => VaultHunterClass::Mechromancer,
        CharacterClass::Psycho => VaultHunterClass::Psycho,
        CharacterClass::Unknown => VaultHunterClass::Siren,
    }
}

fn class_from_path_str(path: &str) -> VaultHunterClass {
    let lower = path.to_ascii_lowercase();
    if lower.contains("soldier") || lower.contains("commando") {
        VaultHunterClass::Commando
    } else if lower.contains("mercenary") || lower.contains("gunzerker") {
        VaultHunterClass::Gunzerker
    } else if lower.contains("assassin") || lower.contains("zero") {
        VaultHunterClass::Assassin
    } else if lower.contains("mechromancer") || lower.contains("tulip") {
        VaultHunterClass::Mechromancer
    } else if lower.contains("psycho") || lower.contains("lilac") {
        VaultHunterClass::Psycho
    } else {
        VaultHunterClass::Siren
    }
}

fn sanitize_display_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_control() {
            continue;
        }
        if out.chars().count() >= max_chars {
            break;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

/// Maximum Unicode scalar characters kept in character names and active mission labels.
const MAX_DISPLAY_NAME_CHARS: usize = 96;
/// Maximum Unicode scalar characters kept in map names / titles.
const MAX_DISPLAY_MAP_CHARS: usize = 64;

fn format_played_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "00:00:00".to_string();
    }
    let total = seconds.floor().min(359_999.0) as u64;
    let hrs = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    format!("{hrs:02}:{mins:02}:{secs:02}")
}

// ------------------------------------------------------------------------------------------------
// Localized Strings & Save List Data Model
// ------------------------------------------------------------------------------------------------

/// Localized `WillowMenu.int` `[LoadCharacter]` format strings & tooltips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadCharacterStrings {
    pub new_name_format: String,
    pub level_format: String,
    pub playthrough_format: String,
    pub tooltip_select: String,
    pub tooltip_close: String,
    pub tooltip_delete: String,
}

impl Default for LoadCharacterStrings {
    fn default() -> Self {
        Self {
            new_name_format: "Create New %class%".to_string(),
            level_format: "Level %level%".to_string(),
            playthrough_format: "%PLAYTHROUGH_NAME%".to_string(),
            tooltip_select: "[Enter] Select".to_string(),
            tooltip_close: "[Esc] Close".to_string(),
            tooltip_delete: "[Del] Delete".to_string(),
        }
    }
}

impl LoadCharacterStrings {
    pub fn from_install(root_or_cooked: &Path) -> Self {
        let mut out = Self::default();
        let Some(int_dir) = resolve_int_dir(root_or_cooked) else {
            return out;
        };
        let Some(path) = install::resolve_child(&int_dir, "WillowMenu.int").ok().flatten() else {
            return out;
        };
        let Some(int_file) = read_int_file_bounded(&path) else {
            return out;
        };
        let read_key = |k: &str| -> Option<String> {
            int_file
                .get("LoadCharacter", k)
                .map(unquote_int_value)
                .map(|s| resolve_string_alias_markup(&s))
                .filter(|s| !s.is_empty())
        };
        if let Some(v) = read_key("NewNameFormat") {
            out.new_name_format = v;
        }
        if let Some(v) = read_key("LevelFormat") {
            out.level_format = v;
        }
        if let Some(v) = read_key("PlaythroughFormat") {
            out.playthrough_format = v;
        }
        if let Some(v) = read_key("Tooltip_Select") {
            out.tooltip_select = v;
        }
        if let Some(v) = read_key("Tooltip_Close") {
            out.tooltip_close = v;
        }
        if let Some(v) = read_key("Tooltip_Delete") {
            out.tooltip_delete = v;
        }
        out
    }

    pub fn format_create_new(&self, class_title: &str) -> String {
        if self.new_name_format.contains("%class%") {
            self.new_name_format.replace("%class%", class_title)
        } else {
            format!("Create New {class_title}")
        }
    }

    pub fn format_level(&self, level: u32) -> String {
        if self.level_format.contains("%level%") {
            self.level_format.replace("%level%", &level.to_string())
        } else {
            format!("Level {level}")
        }
    }
}

/// Distinguishes discovered OpenWillow `.owsv` saves, imported PC `.sav` saves, and
/// `"Create New <Class>"` entries in [`LoadCharacterState`].
#[derive(Debug, Clone)]
pub enum LoadCharacterEntryKind {
    /// OpenWillow host-session save file (`local/saves/slot_<N>.owsv`).
    SavedOwsv {
        path: PathBuf,
        slot: Option<u32>,
        save: Box<PlayerSaveGame>,
    },
    /// Player's own installed Borderlands 2 PC `.sav` (`WSG`) file.
    SavedBl2 {
        path: PathBuf,
        summary: Box<Bl2SavSummary>,
    },
    /// Create a brand-new level 1 Vault Hunter of `class`.
    CreateNew { class: VaultHunterClass },
}

/// One row displayed in `UI_Lobby_LoadCharacter.LoadCharacter`.
#[derive(Debug, Clone)]
pub struct LoadCharacterEntry {
    pub kind: LoadCharacterEntryKind,
    pub character_name: String,
    pub class_title: String,
    pub class: VaultHunterClass,
    pub level: u32,
    pub playthrough: String,
    pub active_mission: String,
    pub plot_mission: String,
    pub map_name: String,
    pub save_date: String,
    pub played_time: String,
    pub is_current: bool,
}

impl LoadCharacterEntry {
    /// True when this entry represents a `"Create New <Class>"` row (matching `SaveDataId == -1`
    /// in `WillowGFxLobbyLoadCharacter`).
    pub const fn is_create_new(&self) -> bool {
        matches!(self.kind, LoadCharacterEntryKind::CreateNew { .. })
    }

    /// Creates a `"Create New <Class>"` row for `class`.
    pub fn create_new(class: VaultHunterClass, strings: &LoadCharacterStrings) -> Self {
        let class_title = class.class_title().to_string();
        Self {
            kind: LoadCharacterEntryKind::CreateNew { class },
            character_name: strings.format_create_new(&class_title),
            class_title,
            class,
            level: 1,
            playthrough: String::new(),
            active_mission: String::new(),
            plot_mission: String::new(),
            map_name: "Glacial_P".to_string(),
            save_date: String::new(),
            played_time: String::new(),
            is_current: false,
        }
    }

    /// Creates a saved character row from a decoded OpenWillow `.owsv` [`PlayerSaveGame`].
    pub fn from_owsv(
        path: PathBuf,
        slot: Option<u32>,
        save: PlayerSaveGame,
        is_current: bool,
    ) -> Self {
        let class = class_from_path_str(&save.character.character_class);
        let cleaned_name = sanitize_display_text(&save.character.character_name, MAX_DISPLAY_NAME_CHARS);
        let char_name = if cleaned_name.is_empty() {
            class.display_name().to_string()
        } else {
            cleaned_name
        };
        let camp_map = sanitize_display_text(&save.campaign.current_map, MAX_DISPLAY_MAP_CHARS);
        let world_map = sanitize_display_text(&save.world.last_map_name, MAX_DISPLAY_MAP_CHARS);
        let map_name = if !camp_map.is_empty() {
            camp_map
        } else if !world_map.is_empty() {
            world_map
        } else {
            "Glacial_P".to_string()
        };
        let active_mission = save
            .missions
            .first()
            .map(|m| {
                let leaf = m.mission_path.rsplit('.').next().unwrap_or(&m.mission_path);
                sanitize_display_text(leaf, MAX_DISPLAY_NAME_CHARS)
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| friendly_map_title(&map_name));
        let plot_mission = human_readable_map_name(&map_name);
        let played_time = format_played_time(save.world.play_time_seconds);
        let level = save.character.level.max(1);

        Self {
            kind: LoadCharacterEntryKind::SavedOwsv {
                path,
                slot,
                save: Box::new(save),
            },
            character_name: char_name,
            class_title: class.class_title().to_string(),
            class,
            level,
            playthrough: "Normal".to_string(),
            active_mission,
            plot_mission,
            map_name,
            save_date: "Host Save".to_string(),
            played_time,
            is_current,
        }
    }

    /// Creates a saved character row from a parsed Borderlands 2 PC `.sav` [`Bl2SavSummary`].
    pub fn from_bl2_sav(path: PathBuf, summary: Bl2SavSummary, is_current: bool) -> Self {
        let class = class_from_bl2_sav(summary.character_class);
        let cleaned_name = sanitize_display_text(&summary.character_name, MAX_DISPLAY_NAME_CHARS);
        let char_name = if cleaned_name.is_empty() {
            class.display_name().to_string()
        } else {
            cleaned_name
        };
        let map_name = if let Some(canonical) = summary.resolved_first_hour_map_name() {
            canonical.to_string()
        } else {
            let cleaned_station =
                sanitize_display_text(&summary.last_traveled_teleporter, MAX_DISPLAY_MAP_CHARS);
            if !cleaned_station.is_empty() && !cleaned_station.eq_ignore_ascii_case("none") {
                cleaned_station
            } else {
                "Glacial_P".to_string()
            }
        };
        let active_mission = summary
            .mission_playthroughs
            .first()
            .and_then(|pt| {
                let active_clean = sanitize_display_text(&pt.active_mission, MAX_DISPLAY_NAME_CHARS);
                if !active_clean.is_empty() {
                    Some(active_clean)
                } else {
                    pt.missions
                        .first()
                        .map(|m| sanitize_display_text(&m.mission_name, MAX_DISPLAY_NAME_CHARS))
                }
            })
            .map(|m| {
                let leaf = m.rsplit('.').next().unwrap_or(&m);
                sanitize_display_text(leaf, MAX_DISPLAY_NAME_CHARS)
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| human_readable_map_name(&map_name));
        let plot_mission = human_readable_map_name(&map_name);
        let level = summary.exp_level.max(1);
        let played_time = format_played_time(f64::from(summary.total_play_time_seconds));
        let playthrough = match summary.playthroughs_completed {
            0 => "Normal".to_string(),
            1 => "True Vault Hunter".to_string(),
            _ => "Ultimate Vault Hunter".to_string(),
        };

        Self {
            kind: LoadCharacterEntryKind::SavedBl2 {
                path,
                summary: Box::new(summary),
            },
            character_name: char_name,
            class_title: class.class_title().to_string(),
            class,
            level,
            playthrough,
            active_mission,
            plot_mission,
            map_name,
            save_date: "BL2 Save".to_string(),
            played_time,
            is_current,
        }
    }
}

/// Discovers `.owsv` saves in `owsv_dir` (if provided, with automatic `.bak` fallback recovery on
/// corrupted primary files) and `.sav` files in `bl2_sav_dir` (or `discover_installed_bl2_saves()`
/// when `bl2_sav_dir` is `None`), followed by `"Create New <Class>"` entries for every class in
/// `available_classes`.
pub fn discover_load_character_entries(
    owsv_dir: Option<&Path>,
    bl2_sav_dir: Option<&Path>,
    available_classes: &[VaultHunterClass],
    strings: &LoadCharacterStrings,
) -> Vec<LoadCharacterEntry> {
    discover_load_character_entries_with_health(owsv_dir, bl2_sav_dir, available_classes, strings)
        .into_iter()
        .map(|(entry, _badge)| entry)
        .collect()
}

/// Like [`discover_load_character_entries`], but also returns the exact [`SaveSlotHealthBadge`]
/// derived from load recovery status (`Clean`, `RecoveredFromBackup`, `ImportedBl2Sav`, or `None`
/// for `"Create New <Class>"` rows; `UNVERIFIED` host UX).
pub fn discover_load_character_entries_with_health(
    owsv_dir: Option<&Path>,
    bl2_sav_dir: Option<&Path>,
    available_classes: &[VaultHunterClass],
    strings: &LoadCharacterStrings,
) -> Vec<(LoadCharacterEntry, Option<SaveSlotHealthBadge>)> {
    let mut entries = Vec::new();
    let _max_owsv_u64 = MAX_SESSION_BYTES as u64;

    // 1. Discover OpenWillow `.owsv` saves with bounded `.bak` fallback recovery.
    if let Some(dir) = owsv_dir
        && dir.is_dir()
        && let Ok(rd) = fs::read_dir(dir)
    {
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("owsv"))
            })
            .collect();
        paths.sort();
        for path in paths.into_iter().take(MAX_DISCOVERED_SAVES) {
            let (save, recovery) = match read_host_session_file_with_backup_fallback(&path) {
                Ok(pair) => pair,
                Err(err) => {
                    eprintln!(
                        "load_character_movie: skipping unreadable .owsv {}: {err}",
                        path.display()
                    );
                    continue;
                }
            };
            let badge = SaveSlotHealthBadge::for_save_origin(
                false,
                recovery == LoadRecovery::RecoveredFromBackup,
            );
            let slot = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("slot_"))
                .and_then(|n| n.parse::<u32>().ok());
            entries.push((
                LoadCharacterEntry::from_owsv(path, slot, save, false),
                Some(badge),
            ));
        }
    }

    // 2. Discover Borderlands 2 `.sav` saves non-destructively.
    let sav_paths = match bl2_sav_dir {
        Some(dir) => discover_bl2_saves_in_dir(dir),
        None => discover_installed_bl2_saves(),
    };
    for path in sav_paths
        .into_iter()
        .take(MAX_DISCOVERED_SAVES.saturating_sub(entries.len()))
    {
        match import_bl2_sav_file(&path) {
            Ok((_save, summary)) => {
                entries.push((
                    LoadCharacterEntry::from_bl2_sav(path, summary, false),
                    Some(SaveSlotHealthBadge::ImportedBl2Sav),
                ));
            }
            Err(err) => {
                eprintln!(
                    "load_character_movie: skipping unreadable BL2 .sav {}: {err}",
                    path.display()
                );
            }
        }
    }

    // 3. Append `"Create New <Class>"` entries for all available classes.
    let classes = if available_classes.is_empty() {
        &DEFAULT_CHAR_SELECT_ORDER[..4]
    } else {
        available_classes
    };
    for &class in classes {
        entries.push((LoadCharacterEntry::create_new(class, strings), None));
    }
    entries
}

// ------------------------------------------------------------------------------------------------
// Pure `LoadCharacterState` Navigation State Machine
// ------------------------------------------------------------------------------------------------

/// Result emitted when the user activates an entry or closes the Load Character menu.
#[derive(Debug, Clone)]
pub enum LoadCharacterOutcome {
    Selected(LoadCharacterEntry),
    Cancelled,
}

/// Pure, unit-testable navigation & scrolling state machine mirroring `WillowGFxLobbyLoadCharacter`.
#[derive(Debug, Clone)]
pub struct LoadCharacterState {
    pub entries: Vec<LoadCharacterEntry>,
    pub strings: LoadCharacterStrings,
    pub visible_slots: usize,
    pub top_index: usize,
    pub selected_index: usize,
    pub outcome: Option<LoadCharacterOutcome>,
}

impl LoadCharacterState {
    pub fn new(
        entries: Vec<LoadCharacterEntry>,
        strings: LoadCharacterStrings,
        visible_slots: usize,
    ) -> Self {
        Self {
            entries,
            strings,
            visible_slots: visible_slots.max(1),
            top_index: 0,
            selected_index: 0,
            outcome: None,
        }
    }

    pub fn selected_entry(&self) -> Option<&LoadCharacterEntry> {
        self.entries.get(self.selected_index)
    }

    pub fn visible_slot_index(&self) -> usize {
        self.selected_index.saturating_sub(self.top_index)
    }

    pub fn can_scroll_up(&self) -> bool {
        self.top_index > 0
    }

    pub fn can_scroll_down(&self) -> bool {
        self.top_index.saturating_add(self.visible_slots) < self.entries.len()
    }

    /// Sets selection to `index` (wrapping cleanly across `0..entries.len()`) and updates
    /// `top_index` scroll window matching `WillowGFxLobbyLoadCharacter.SetListSelection`.
    pub fn set_selection(&mut self, index: isize) -> bool {
        if self.entries.is_empty() || self.outcome.is_some() {
            return false;
        }
        let len = self.entries.len() as isize;
        let next = index.rem_euclid(len) as usize;
        self.selected_index = next;
        if self.selected_index < self.top_index {
            self.top_index = self.selected_index;
        } else if self.selected_index >= self.top_index.saturating_add(self.visible_slots) {
            self.top_index = self
                .selected_index
                .saturating_sub(self.visible_slots)
                .saturating_add(1);
        }
        true
    }

    /// Moves selection up (`-1`) or down (`+1`) with wrap-around.
    pub fn move_selection(&mut self, delta: isize) -> bool {
        self.set_selection(self.selected_index as isize + delta)
    }

    /// Selects a visible slot index (`0..visible_slots`) via mouse hover/click.
    pub fn select_visible_slot(&mut self, slot: usize) -> bool {
        let target = self.top_index.saturating_add(slot);
        if target >= self.entries.len() {
            return false;
        }
        self.set_selection(target as isize)
    }

    /// Activates the currently selected entry (Enter / mouse click).
    pub fn accept(&mut self) -> Option<LoadCharacterOutcome> {
        if self.outcome.is_some() {
            return self.outcome.clone();
        }
        let entry = self.selected_entry()?.clone();
        let res = LoadCharacterOutcome::Selected(entry);
        self.outcome = Some(res.clone());
        Some(res)
    }

    /// Cancels and closes the Load Character menu (Escape).
    pub fn cancel(&mut self) -> LoadCharacterOutcome {
        let res = LoadCharacterOutcome::Cancelled;
        self.outcome = Some(res.clone());
        res
    }

    pub fn is_active(&self) -> bool {
        self.outcome.is_none()
    }

    /// Reorders entries according to `mode` while keeping `"Create New <Class>"` entries grouped
    /// cleanly at the end in their original order (`UNVERIFIED` host picker UX).
    pub fn sort_entries(&mut self, mode: CharacterPickerSortMode) {
        let selected_key = self
            .selected_entry()
            .map(|e| (e.is_create_new(), e.character_name.clone(), e.map_name.clone()));
        let mut saves: Vec<LoadCharacterEntry> = Vec::new();
        let mut create_new: Vec<LoadCharacterEntry> = Vec::new();
        for entry in self.entries.drain(..) {
            if entry.is_create_new() {
                create_new.push(entry);
            } else {
                saves.push(entry);
            }
        }
        sort_save_entries(&mut saves, mode);
        saves.extend(create_new);
        self.entries = saves;

        // Keep selection anchored on the previously selected item when possible.
        if let Some((is_new, name, map)) = selected_key
            && let Some(new_idx) = self
                .entries
                .iter()
                .position(|e| e.is_create_new() == is_new && e.character_name == name && e.map_name == map)
        {
            self.selected_index = new_idx;
        } else {
            self.selected_index = self.selected_index.min(self.entries.len().saturating_sub(1));
        }
        if self.selected_index < self.top_index {
            self.top_index = self.selected_index;
        } else if self.selected_index >= self.top_index.saturating_add(self.visible_slots) {
            self.top_index = self
                .selected_index
                .saturating_sub(self.visible_slots)
                .saturating_add(1);
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Rich Save-Slot Formatting & Deterministic Picker Sorting (`UNVERIFIED` host UX)
// ------------------------------------------------------------------------------------------------

/// Deterministic sort orders for the save-slot / character picker (`UNVERIFIED` host UX).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharacterPickerSortMode {
    /// Highest play-time / recency proxy first, breaking ties deterministically by slot then name.
    Recent,
    /// Highest Vault Hunter level first, breaking ties by name then slot.
    Level,
    /// Case-insensitive Unicode-safe character name ascending, breaking ties by level desc then slot.
    Name,
    /// Numeric save slot ascending (`.owsv` slot or `.sav` `save_game_id`), unslotted last.
    Slot,
}

/// Human-readable Title Case map name for save slot summaries (`UNVERIFIED` host display labels).
pub fn human_readable_map_name(map_name: &str) -> String {
    let trimmed = map_name.trim();
    if trimmed.is_empty() {
        return "Pandora".to_string();
    }
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = stem
        .strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem);
    match stem.to_ascii_lowercase().as_str() {
        "glacial_p"
        | "glacial"
        | "glacialintro_p"
        | "glacialintro"
        | "glacialigloo"
        | "windshearwaste"
        | "claptrapsplace"
        | "station_windshearwaste"
        | "station_claptrapsplace" => "Windshear Waste".to_string(),
        "southernshelf_p"
        | "southernshelf"
        | "southernshelftown"
        | "liarsberg"
        | "station_liarsberg"
        | "station_southernshelf" => "Southern Shelf".to_string(),
        "southernshelfboss_p" => "Southern Shelf - Bay".to_string(),
        "ice_p" | "ice" | "iceeast" | "threehornsdivide" | "station_threehornsdivide" => {
            "Three Horns - Divide".to_string()
        }
        "sanctuary_p" | "sanctuary" | "sanctuaryair_p" | "station_sanctuary" => {
            "Sanctuary".to_string()
        }
        _ => title_case_ascii_words(&friendly_map_title(trimmed)),
    }
}

fn title_case_ascii_words(upper: &str) -> String {
    let mut out = String::with_capacity(upper.len());
    let mut start_of_word = true;
    for ch in upper.chars() {
        if ch.is_alphabetic() {
            if start_of_word {
                for up in ch.to_uppercase() {
                    out.push(up);
                }
                start_of_word = false;
            } else {
                for lo in ch.to_lowercase() {
                    out.push(lo);
                }
            }
        } else {
            out.push(ch);
            start_of_word = ch.is_whitespace() || ch == '-' || ch == '/';
        }
    }
    out
}

/// Formats a currency integer with ASCII thousands separators (`12345` -> `"12,345"`).
pub fn format_currency_commas(amount: u32) -> String {
    let digits = amount.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Rich formatted summary for one save-slot or discovered BL2 PC `.sav` entry (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSlotSummary {
    pub slot_label: String,
    pub character_name: String,
    pub class_label: String,
    pub level: u32,
    pub level_label: String,
    pub map_name: String,
    pub cash: u32,
    pub eridium: u32,
    pub currency_readout: String,
    pub active_mission: String,
    pub is_create_new: bool,
    pub summary_line: String,
}

impl LoadCharacterEntry {
    /// Returns numeric slot ID when available (`.owsv` slot or BL2 `.sav` `save_game_id`).
    pub fn slot_number(&self) -> Option<u32> {
        match &self.kind {
            LoadCharacterEntryKind::SavedOwsv { slot, save, .. } => {
                (*slot).or((save.save_slot_id > 0).then_some(save.save_slot_id))
            }
            LoadCharacterEntryKind::SavedBl2 { summary, .. } => {
                (summary.save_game_id > 0).then_some(summary.save_game_id)
            }
            LoadCharacterEntryKind::CreateNew { .. } => None,
        }
    }

    /// Returns `(cash, eridium)` wallet amounts for saved entries (`(0, 0)` for `CreateNew`).
    pub fn wallet_currencies(&self) -> (u32, u32) {
        match &self.kind {
            LoadCharacterEntryKind::SavedOwsv { save, .. } => {
                (save.wallet.money, save.wallet.eridium)
            }
            LoadCharacterEntryKind::SavedBl2 { summary, .. } => {
                (summary.money, summary.eridium)
            }
            LoadCharacterEntryKind::CreateNew { .. } => (0, 0),
        }
    }

    /// Returns total recorded play time in seconds (`0.0` for `CreateNew` or non-finite values).
    pub fn play_time_seconds(&self) -> f64 {
        let raw = match &self.kind {
            LoadCharacterEntryKind::SavedOwsv { save, .. } => save.world.play_time_seconds,
            LoadCharacterEntryKind::SavedBl2 { summary, .. } => {
                f64::from(summary.total_play_time_seconds)
            }
            LoadCharacterEntryKind::CreateNew { .. } => 0.0,
        };
        if raw.is_finite() && raw > 0.0 {
            raw
        } else {
            0.0
        }
    }

    /// Produces a rich, Unicode-safe display summary with class label, level, human-readable map
    /// name, cash/Eridium readout, and active mission label (`UNVERIFIED` host formatting).
    pub fn format_slot_summary(&self) -> CharacterSlotSummary {
        let is_create_new = self.is_create_new();
        let class_label = {
            let cleaned = sanitize_display_text(&self.class_title, MAX_DISPLAY_NAME_CHARS);
            if cleaned.is_empty() {
                self.class.class_title().to_string()
            } else {
                cleaned
            }
        };
        let char_name = {
            let cleaned = sanitize_display_text(&self.character_name, MAX_DISPLAY_NAME_CHARS);
            if cleaned.is_empty() {
                class_label.clone()
            } else {
                cleaned
            }
        };
        let level = self.level.max(1);
        let level_label = format!("Lv.{level}");
        let map_name = sanitize_display_text(&human_readable_map_name(&self.map_name), MAX_DISPLAY_MAP_CHARS);
        let (cash, eridium) = self.wallet_currencies();
        let currency_readout = if is_create_new {
            String::new()
        } else {
            format!("${} | {} Eridium", format_currency_commas(cash), format_currency_commas(eridium))
        };
        let active_mission = if is_create_new {
            "New Campaign".to_string()
        } else {
            let cleaned = sanitize_display_text(&self.active_mission, MAX_DISPLAY_NAME_CHARS);
            if cleaned.is_empty() {
                map_name.clone()
            } else {
                cleaned
            }
        };
        let slot_label = match self.slot_number() {
            Some(n) => format!("Slot {n}"),
            None if is_create_new => "New".to_string(),
            None => "Import".to_string(),
        };
        let summary_line = if is_create_new {
            format!("[{slot_label}] {char_name} ({class_label}, {level_label}) - {map_name}")
        } else {
            format!(
                "[{slot_label}] {char_name} - {class_label} {level_label} | {map_name} | {currency_readout} | {active_mission}"
            )
        };
        CharacterSlotSummary {
            slot_label,
            character_name: char_name,
            class_label,
            level,
            level_label,
            map_name,
            cash,
            eridium,
            currency_readout,
            active_mission,
            is_create_new,
            summary_line,
        }
    }
}

fn normalized_sort_name(entry: &LoadCharacterEntry) -> String {
    let base = if entry.character_name.trim().is_empty() {
        entry.class_title.trim()
    } else {
        entry.character_name.trim()
    };
    base.chars().flat_map(char::to_lowercase).collect()
}

/// Deterministically sorts saved entries in place according to `mode`.
pub fn sort_save_entries(entries: &mut [LoadCharacterEntry], mode: CharacterPickerSortMode) {
    entries.sort_by(|a, b| {
        let slot_a = a.slot_number().unwrap_or(u32::MAX);
        let slot_b = b.slot_number().unwrap_or(u32::MAX);
        let name_a = normalized_sort_name(a);
        let name_b = normalized_sort_name(b);
        match mode {
            CharacterPickerSortMode::Recent => {
                let ta = a.play_time_seconds().to_bits();
                let tb = b.play_time_seconds().to_bits();
                b.play_time_seconds()
                    .total_cmp(&a.play_time_seconds())
                    .then_with(|| tb.cmp(&ta))
                    .then_with(|| slot_a.cmp(&slot_b))
                    .then_with(|| name_a.cmp(&name_b))
            }
            CharacterPickerSortMode::Level => b
                .level
                .cmp(&a.level)
                .then_with(|| name_a.cmp(&name_b))
                .then_with(|| slot_a.cmp(&slot_b)),
            CharacterPickerSortMode::Name => name_a
                .cmp(&name_b)
                .then_with(|| b.level.cmp(&a.level))
                .then_with(|| slot_a.cmp(&slot_b)),
            CharacterPickerSortMode::Slot => slot_a
                .cmp(&slot_b)
                .then_with(|| name_a.cmp(&name_b))
                .then_with(|| b.level.cmp(&a.level)),
        }
    });
}

// ------------------------------------------------------------------------------------------------
// Real `UI_Lobby_LoadCharacter.LoadCharacter` SWF Extraction & GPU Stage
// ------------------------------------------------------------------------------------------------

/// Extracted & converted `UI_Lobby_LoadCharacter.LoadCharacter` SWF bundle ready for Ruffle.
#[derive(Debug, Clone)]
pub struct LoadCharacterSwfBundle {
    pub movie_swf: Vec<u8>,
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    pub strings: LoadCharacterStrings,
    pub available_classes: Vec<VaultHunterClass>,
    pub external_images_found: usize,
    pub fonts_inlined: usize,
}

/// Extracts and converts Borderlands 2's cooked `UI_Lobby_LoadCharacter.LoadCharacter` SWF from
/// `Startup.upk` along with `UI_FontsEn.FontsEn`, shared Scaleform libraries, localized
/// `WillowMenu.int` `[LoadCharacter]` strings, and detected installed Vault Hunter classes.
pub fn prepare_load_character_swf_bundle(
    root_or_cooked: &Path,
) -> Result<LoadCharacterSwfBundle, String> {
    let never = AtomicBool::new(false);
    prepare_load_character_swf_bundle_cancellable(root_or_cooked, &never)
}

/// Cancellable variant of [`prepare_load_character_swf_bundle`] safe to run on a worker thread.
pub fn prepare_load_character_swf_bundle_cancellable(
    root_or_cooked: &Path,
    cancel: &AtomicBool,
) -> Result<LoadCharacterSwfBundle, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("UI_Lobby_LoadCharacter preparation cancelled".to_string());
    }
    let cooked = resolve_cooked_dir(root_or_cooked).ok_or_else(|| {
        format!(
            "CookedPCConsole directory not found under {}",
            root_or_cooked.display()
        )
    })?;
    let startup_path = install::resolve_child(&cooked, "Startup.upk")
        .map_err(|e| format!("resolving Startup.upk: {e}"))?
        .ok_or_else(|| format!("Startup.upk not found in {}", cooked.display()))?;
    let startup_pkg =
        Package::load(&startup_path).map_err(|e| format!("loading Startup.upk: {e}"))?;
    if cancel.load(Ordering::Acquire) {
        return Err("UI_Lobby_LoadCharacter preparation cancelled".to_string());
    }

    let int_dir = resolve_int_dir(root_or_cooked).or_else(|| resolve_int_dir(&cooked));
    let localization = int_dir.as_deref().and_then(|d| load_localization(d).ok());
    let loc_opt = localization.as_ref().filter(|m| !m.is_empty());

    let mut virtual_assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut font_libs: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();

    match convert_package_movie(&startup_pkg, "UI_FontsEn.FontsEn", &cooked, None, None) {
        Ok(fonts_swf) => {
            match extract_exported_fonts(&fonts_swf.bytes) {
                Ok(exported) if !exported.is_empty() => {
                    font_libs.insert("gfxfontlib.swf".to_string(), exported);
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!(
                        "load_character_movie: failed extracting UI_FontsEn.FontsEn fonts: {err}"
                    );
                }
            }
            for key in [
                "gfxfontlib.swf",
                "UI_Lobby_LoadCharacter/gfxfontlib.swf",
                "SharedWillowFrontEnd/gfxfontlib.swf",
                "SharedWillowComponents/gfxfontlib.swf",
                "SharedComponents/gfxfontlib.swf",
            ] {
                virtual_assets.insert(key.to_string(), fonts_swf.bytes.clone());
            }
        }
        Err(err) => {
            eprintln!("load_character_movie: failed converting UI_FontsEn.FontsEn: {err}");
        }
    }

    let font_arg = (!font_libs.is_empty()).then_some(&font_libs);
    match convert_package_movie(
        &startup_pkg,
        "SharedWillowFrontEnd.SharedWillowFrontEnd",
        &cooked,
        loc_opt,
        font_arg,
    ) {
        Ok(shared_fe) => {
            virtual_assets.insert(
                "SharedWillowFrontEnd/SharedWillowFrontEnd.swf".to_string(),
                shared_fe.bytes,
            );
        }
        Err(err) => {
            eprintln!(
                "load_character_movie: failed converting SharedWillowFrontEnd.SharedWillowFrontEnd: {err}"
            );
        }
    }

    if cancel.load(Ordering::Acquire) {
        return Err("UI_Lobby_LoadCharacter preparation cancelled".to_string());
    }
    if let Ok(Some(willow_path)) = install::resolve_child(&cooked, "WillowGame.upk") {
        match Package::load(&willow_path) {
            Ok(willow_pkg) => {
                match convert_package_movie(
                    &willow_pkg,
                    "SharedWillowComponents.SharedWillowComponents",
                    &cooked,
                    loc_opt,
                    font_arg,
                ) {
                    Ok(shared_comp) => {
                        virtual_assets.insert(
                            "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
                            shared_comp.bytes,
                        );
                    }
                    Err(err) => {
                        eprintln!(
                            "load_character_movie: failed converting SharedWillowComponents.SharedWillowComponents: {err}"
                        );
                    }
                }
                match convert_package_movie(
                    &willow_pkg,
                    "SharedComponents.ConsoleComponents",
                    &cooked,
                    loc_opt,
                    font_arg,
                ) {
                    Ok(console_comp) => {
                        virtual_assets.insert(
                            "SharedComponents/ConsoleComponents.swf".to_string(),
                            console_comp.bytes,
                        );
                    }
                    Err(err) => {
                        eprintln!(
                            "load_character_movie: failed converting SharedComponents.ConsoleComponents: {err}"
                        );
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "load_character_movie: failed loading WillowGame.upk for shared UI libs: {err}"
                );
            }
        }
    }

    let converted = convert_package_movie(
        &startup_pkg,
        LOAD_CHARACTER_EXPORT_PATH,
        &cooked,
        loc_opt,
        font_arg,
    )
    .map_err(|e| format!("converting {LOAD_CHARACTER_EXPORT_PATH} from Startup.upk: {e}"))?;

    let aliases = default_pc_load_char_aliases();
    let movie_swf = patch_swf_string_aliases(&converted.bytes, &aliases).unwrap_or(converted.bytes);
    let external_images_found = converted
        .report
        .external_images
        .iter()
        .filter(|img| img.found)
        .count();
    let fonts_inlined = converted.report.inlined_fonts.len();

    virtual_assets.insert(
        "UI_Lobby_LoadCharacter/LoadCharacter.swf".to_string(),
        movie_swf.clone(),
    );

    // Detect base + installed DLC Vault Hunter classes for `"Create New <Class>"` entries.
    let mut available_classes = vec![
        VaultHunterClass::Commando,
        VaultHunterClass::Siren,
        VaultHunterClass::Gunzerker,
        VaultHunterClass::Assassin,
    ];
    let dlc_roots = install::dlc_content_roots(&cooked);
    let has_dlc_pkg = |leaf: &str| {
        install::resolve_child(&cooked, leaf)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
            || dlc_roots.iter().any(|r| {
                install::resolve_child(r, leaf)
                    .ok()
                    .flatten()
                    .is_some_and(|p| p.is_file())
            })
    };
    if has_dlc_pkg("Tulip_Startup_SF.upk") {
        available_classes.push(VaultHunterClass::Mechromancer);
    }
    if has_dlc_pkg("Lilac_Startup_SF.upk") {
        available_classes.push(VaultHunterClass::Psycho);
    }

    let strings = LoadCharacterStrings::from_install(root_or_cooked);

    Ok(LoadCharacterSwfBundle {
        movie_swf,
        virtual_assets,
        strings,
        available_classes,
        external_images_found,
        fonts_inlined,
    })
}

/// Interactive GPU presentation stage for Borderlands 2's cooked
/// `UI_Lobby_LoadCharacter.LoadCharacter` SWF (`Startup.upk`), ready to wire directly into
/// `[C] Select Character` on the Main Menu.
pub struct LoadCharacterMovieStage {
    player: RuffleMoviePlayer,
    movie: MovieHandle,
    compositor: UiCompositor,
    state: LoadCharacterState,
    render_size: (u32, u32),
    lobby_path: String,
    external_images_found: usize,
    fonts_inlined: usize,
    last_cursor_pos: Option<(f64, f64)>,
    cached_layer: Option<(u64, wgpu::BindGroup)>,
    state_dirty: bool,
    settle_frames: u8,
    has_rendered_once: bool,
}

impl LoadCharacterMovieStage {
    /// Initializes [`LoadCharacterMovieStage`] from an already-converted [`LoadCharacterSwfBundle`]
    /// reusing the live `Gpu`'s `instance`, `adapter`, `device`, and `queue`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_bundle_with_wgpu(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        bundle: &LoadCharacterSwfBundle,
        entries: Vec<LoadCharacterEntry>,
        viewport_size: (u32, u32),
    ) -> Result<Self, String> {
        let size = (viewport_size.0.max(1), viewport_size.1.max(1));
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            size,
        )
        .map_err(|e| format!("RuffleMoviePlayer::new_wgpu for LoadCharacter: {e}"))?;

        let desc = MovieDescriptor::new(
            "UI_Lobby_LoadCharacter/LoadCharacter.swf",
            bundle.movie_swf.clone(),
        );
        let movie = player
            .load_with_virtual_assets(&desc, bundle.virtual_assets.clone())
            .map_err(|e| format!("loading UI_Lobby_LoadCharacter/LoadCharacter.swf: {e}"))?;
        let _ = player.set_scale_mode(movie, UiScaleMode::ShowAll);

        let mut lobby_path = "loadCharacter".to_string();
        let mut visible_slots = DEFAULT_VISIBLE_SLOTS;
        let mut saw_ready = false;

        for _ in 0..24 {
            if let Ok(cbs) = player.drain_callbacks(movie) {
                for cb in cbs {
                    if let MovieCallback::ExternalInterface { method, args } = cb
                        && method.eq_ignore_ascii_case("extLoadCharacterLobbyReady")
                    {
                        if let Some(AsValue::String(s)) = args.first()
                            && !s.is_empty()
                        {
                            lobby_path = normalize_as_target_path(s);
                        }
                        if let Some(AsValue::Number(n)) = args.get(1)
                            && n.is_finite()
                            && *n >= 1.0
                        {
                            visible_slots = (*n as usize).clamp(1, 16);
                        }
                        saw_ready = true;
                    }
                }
            }
            if saw_ready {
                break;
            }
            let _ = player.advance(movie, 1.0 / 30.0);
        }

        let state = LoadCharacterState::new(entries, bundle.strings.clone(), visible_slots);
        let compositor = UiCompositor::new(device, format);

        let mut stage = Self {
            player,
            movie,
            compositor,
            state,
            render_size: size,
            lobby_path,
            external_images_found: bundle.external_images_found,
            fonts_inlined: bundle.fonts_inlined,
            last_cursor_pos: None,
            cached_layer: None,
            state_dirty: true,
            settle_frames: LOAD_CHARACTER_SETTLE_FRAMES,
            has_rendered_once: false,
        };
        // Confirmed from `WillowGFxMovie.GetQuadrantForControllerId` (`WillowGame.upk`):
        // PC platform (`0`) passes quadrant `9` to `LoadCharacterLobbyGFxObject.SetQuadrant(9)`.
        // Keep root on frame 2 (where `lobby` lives; frame 7 is the closed state) and settle any
        // Scaleform `gfx.motion.Tween` entrance animation so `lobby` is centered at full opacity.
        stage.invoke_lobby("SetQuadrant", &[AsValue::Number(9.0)]);
        stage.sync_swf_from_state();
        stage.invoke_lobby("tweenEnd", &[AsValue::Bool(true)]);
        stage.invoke_lobby("selectedCharacterInfo.tweenEnd", &[AsValue::Bool(true)]);
        stage.advance_timeline(0.5);
        stage.invoke_lobby("tweenEnd", &[AsValue::Bool(true)]);
        stage.invoke_lobby("selectedCharacterInfo.tweenEnd", &[AsValue::Bool(true)]);

        let lp = stage.lobby_path.clone();
        if let Ok(AsValue::Number(alpha)) =
            stage.player.get_variable(stage.movie, &format!("{lp}._alpha"))
            && alpha < 95.0
        {
            let _ = stage
                .player
                .set_variable(stage.movie, &format!("{lp}._alpha"), AsValue::Number(100.0));
        }
        if let Ok(AsValue::Number(x)) = stage.player.get_variable(stage.movie, &format!("{lp}._x"))
            && let Ok(AsValue::Number(w)) =
                stage.player.get_variable(stage.movie, &format!("{lp}._width"))
            && x.is_finite()
            && w.is_finite()
            && w > 100.0
            && (x + w > 1250.0 || x < 16.0)
        {
            let centered_x = ((1280.0 - w) * 0.5).max(32.0);
            let _ = stage
                .player
                .set_variable(stage.movie, &format!("{lp}._x"), AsValue::Number(centered_x));
        }
        if let Ok(AsValue::Number(y)) = stage.player.get_variable(stage.movie, &format!("{lp}._y"))
            && let Ok(AsValue::Number(h)) =
                stage.player.get_variable(stage.movie, &format!("{lp}._height"))
            && y.is_finite()
            && h.is_finite()
            && h > 100.0
            && (y < 24.0 || y + h > 700.0)
        {
            let centered_y = ((720.0 - h) * 0.5).max(32.0);
            let _ = stage
                .player
                .set_variable(stage.movie, &format!("{lp}._y"), AsValue::Number(centered_y));
        }
        Ok(stage)
    }

    fn invoke_lobby(&mut self, method: &str, args: &[AsValue]) {
        let full = if self.lobby_path.is_empty() {
            method.to_string()
        } else {
            format!("{}.{method}", self.lobby_path)
        };
        let _ = self.player.invoke(self.movie, &full, args);
    }

    /// Synchronizes `UI_Lobby_LoadCharacter.LoadCharacter` slots, selection highlight, info panel,
    /// scroll arrows, and tooltips with [`Self::state`].
    pub fn sync_swf_from_state(&mut self) {
        self.invoke_lobby("ClearSlots", &[]);

        let visible = self.state.visible_slots;
        let top = self.state.top_index;
        let strings = self.state.strings.clone();

        for slot_idx in 0..visible {
            let data_idx = top + slot_idx;
            let Some(entry) = self.state.entries.get(data_idx).cloned() else {
                break;
            };
            let (name_str, class_str, level_str, is_current) = if entry.is_create_new() {
                (
                    entry.character_name,
                    String::new(),
                    String::new(),
                    false,
                )
            } else {
                (
                    entry.character_name,
                    entry.class_title,
                    strings.format_level(entry.level),
                    entry.is_current,
                )
            };
            self.invoke_lobby(
                "SetSlotData",
                &[
                    AsValue::Number(slot_idx as f64),
                    AsValue::String(name_str),
                    AsValue::String(class_str),
                    AsValue::String(level_str),
                    AsValue::Bool(is_current),
                ],
            );
        }

        self.invoke_lobby(
            "SetScrollArrows",
            &[
                AsValue::Bool(self.state.can_scroll_up()),
                AsValue::Bool(self.state.can_scroll_down()),
            ],
        );

        self.invoke_lobby(
            "SelectSlotIndex",
            &[AsValue::Number(self.state.visible_slot_index() as f64)],
        );

        if let Some(selected) = self.state.selected_entry().cloned() {
            if selected.is_create_new() {
                self.invoke_lobby("HideCharacterInfo", &[]);
                let tip = format!("{}    {}", strings.tooltip_select, strings.tooltip_close);
                self.invoke_lobby("SetTooltips", &[AsValue::String(tip)]);
            } else {
                self.invoke_lobby(
                    "SetCharacterInfo",
                    &[
                        AsValue::Number(f64::from(selected.level)),
                        AsValue::String(selected.character_name),
                        AsValue::String(selected.class_title),
                        AsValue::String(selected.playthrough),
                        AsValue::String(selected.active_mission),
                        AsValue::String(selected.plot_mission),
                        AsValue::String(selected.save_date),
                        AsValue::String(selected.played_time),
                    ],
                );
                let tip = format!(
                    "{}    {}    {}",
                    strings.tooltip_select, strings.tooltip_delete, strings.tooltip_close
                );
                self.invoke_lobby("SetTooltips", &[AsValue::String(tip)]);
            }
        }
        self.state_dirty = true;
        self.settle_frames = LOAD_CHARACTER_SETTLE_FRAMES;
    }

    pub fn advance_timeline(&mut self, seconds: f32) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let step = 1.0 / 30.0;
        let mut rem = seconds.min(10.0);
        while rem > 1e-4 {
            let dt = rem.min(step);
            let _ = self.player.advance(self.movie, dt);
            rem -= dt;
        }
        self.state_dirty = true;
    }

    pub fn state(&self) -> &LoadCharacterState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut LoadCharacterState {
        self.state_dirty = true;
        self.settle_frames = LOAD_CHARACTER_SETTLE_FRAMES;
        &mut self.state
    }

    pub fn is_active(&self) -> bool {
        self.state.is_active()
    }

    pub fn take_outcome(&mut self) -> Option<LoadCharacterOutcome> {
        self.state.outcome.take()
    }

    pub const fn external_images_found(&self) -> usize {
        self.external_images_found
    }

    pub const fn fonts_inlined(&self) -> usize {
        self.fonts_inlined
    }

    /// Diagnostic inspection of the loaded `LoadCharacter` clip's stage and MovieClip transform.
    pub fn debug_metrics(&mut self) -> String {
        let lp = self.lobby_path.clone();
        let stage_sz = self.player.movie_stage_size(self.movie);
        let cf = self.player.get_variable(self.movie, "_currentframe").ok();
        let tf = self.player.get_variable(self.movie, "_totalframes").ok();
        let lx = self.player.get_variable(self.movie, &format!("{lp}._x")).ok();
        let ly = self.player.get_variable(self.movie, &format!("{lp}._y")).ok();
        let lw = self.player.get_variable(self.movie, &format!("{lp}._width")).ok();
        let lh = self.player.get_variable(self.movie, &format!("{lp}._height")).ok();
        let la = self.player.get_variable(self.movie, &format!("{lp}._alpha")).ok();
        let lcf = self.player.get_variable(self.movie, &format!("{lp}._currentframe")).ok();
        let ltf = self.player.get_variable(self.movie, &format!("{lp}._totalframes")).ok();
        format!(
            "lobby_path={lp:?} stage={stage_sz:?} root=({cf:?}/{tf:?}) clip=(x={lx:?}, y={ly:?}, w={lw:?}, h={lh:?}, alpha={la:?}, frame={lcf:?}/{ltf:?})"
        )
    }

    /// Maps a viewport pixel coordinate to a visible list slot index (`0..visible_slots`) inside
    /// `UI_Lobby_LoadCharacter`'s left character list column, compensating for 16:9 `ShowAll`
    /// letterboxing/pillarboxing on non-16:9 displays (**UNVERIFIED** host layout bounds).
    fn hit_test_visible_slot(&self, px: f64, py: f64) -> Option<usize> {
        if self.render_size.0 == 0 || self.render_size.1 == 0 {
            return None;
        }
        let (rx, ry, rw, rh) = show_all_stage_rect(self.render_size, (1280.0, 720.0));
        if rw <= 0.0 || rh <= 0.0 {
            return None;
        }
        let nx = (px - f64::from(rx)) / f64::from(rw);
        let ny = (py - f64::from(ry)) / f64::from(rh);
        if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
            return None;
        }
        // Left-center character list card region on 1280x720 stage.
        if !(0.12..=0.56).contains(&nx) || !(0.22..=0.78).contains(&ny) {
            return None;
        }
        let frac = ((ny - 0.22) / (0.78 - 0.22)).clamp(0.0, 0.999);
        let slot = (frac * self.state.visible_slots as f64).floor() as usize;
        (self.state.top_index + slot < self.state.entries.len()).then_some(slot)
    }

    /// Handles Up/Down/PageUp/PageDown/Enter/Escape/Mouse-click/Mouse-wheel input cleanly.
    pub fn window_event(&mut self, event: &winit::event::WindowEvent) -> Option<LoadCharacterOutcome> {
        use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
        use winit::keyboard::{KeyCode, PhysicalKey};

        let mut dirty = false;
        let mut result = None;

        match event {
            WindowEvent::KeyboardInput { event: key_ev, .. }
                if key_ev.state == ElementState::Pressed =>
            {
                match key_ev.physical_key {
                    PhysicalKey::Code(KeyCode::ArrowUp) | PhysicalKey::Code(KeyCode::KeyW) => {
                        dirty = self.state.move_selection(-1);
                    }
                    PhysicalKey::Code(KeyCode::ArrowDown) | PhysicalKey::Code(KeyCode::KeyS) => {
                        dirty = self.state.move_selection(1);
                    }
                    PhysicalKey::Code(KeyCode::PageUp) => {
                        dirty = self.state.move_selection(-(self.state.visible_slots as isize));
                    }
                    PhysicalKey::Code(KeyCode::PageDown) => {
                        dirty = self.state.move_selection(self.state.visible_slots as isize);
                    }
                    PhysicalKey::Code(KeyCode::Enter)
                    | PhysicalKey::Code(KeyCode::NumpadEnter)
                    | PhysicalKey::Code(KeyCode::Space)
                        if !key_ev.repeat =>
                    {
                        result = self.state.accept();
                    }
                    PhysicalKey::Code(KeyCode::Escape) if !key_ev.repeat => {
                        result = Some(self.state.cancel());
                    }
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.last_cursor_pos = Some((position.x, position.y));
                if let Some(slot) = self.hit_test_visible_slot(position.x, position.y) {
                    dirty = self.state.select_visible_slot(slot);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some((px, py)) = self.last_cursor_pos
                    && let Some(slot) = self.hit_test_visible_slot(px, py)
                {
                    if self.state.select_visible_slot(slot) {
                        dirty = true;
                    }
                    result = self.state.accept();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(p) => p.y,
                };
                if dy > 0.1 {
                    dirty = self.state.move_selection(-1);
                } else if dy < -0.1 {
                    dirty = self.state.move_selection(1);
                }
            }
            _ => {}
        }

        if dirty {
            self.sync_swf_from_state();
        }
        result
    }

    /// Renders `UI_Lobby_LoadCharacter.LoadCharacter` onto `target`. When `clear_background` is
    /// `true`, clears `target` to a dark translucent-ready backdrop first; set to `false` to
    /// composite directly over the live 3D `Menumap` scene!
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
        clear_background: bool,
    ) -> Result<(), String> {
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        if size != self.render_size
            && self.player.resize(self.movie, size.0, size.1).is_ok()
        {
            self.render_size = size;
            self.cached_layer = None;
            self.state_dirty = true;
            self.settle_frames = LOAD_CHARACTER_SETTLE_FRAMES;
        }

        let needs_render = self.state_dirty
            || self.settle_frames > 0
            || !self.has_rendered_once
            || self.cached_layer.is_none();
        if needs_render {
            let dt_sec = dt.as_secs_f32().clamp(0.0, MAX_DT_SEC);
            if dt_sec > 0.0 {
                let _ = self.player.advance(self.movie, dt_sec);
            }

            let (texture, texture_gen) = self
                .player
                .render_to_texture_with_generation(self.movie)
                .map_err(|e| format!("rendering UI_Lobby_LoadCharacter Ruffle frame: {e}"))?;
            let reuse_bg = self
                .cached_layer
                .as_ref()
                .is_some_and(|(gen_id, _)| *gen_id == texture_gen);
            if !reuse_bg {
                let movie_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bg = self.compositor.create_bind_group(device, &movie_view);
                self.cached_layer = Some((texture_gen, bg));
            }
            self.state_dirty = false;
            self.settle_frames = self.settle_frames.saturating_sub(1);
            self.has_rendered_once = true;
        }

        if clear_background {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("load character backdrop clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.02,
                            g: 0.03,
                            b: 0.05,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }

        if let Some((_, ref bind_group)) = self.cached_layer {
            self.compositor
                .encode_cached_layers(encoder, target, &[(bind_group, false)]);
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------
// Wave 23 Shell UX Polish: Save-Slot Health Badge & 2-Step Delete Confirmation (`UNVERIFIED`)
// ------------------------------------------------------------------------------------------------

/// Integrity/origin badge displayed alongside a save slot in `UI_Lobby_LoadCharacter`
/// (**UNVERIFIED** host UI classification; zero verbatim game prose).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SaveSlotHealthBadge {
    /// Native `.owsv` host save decoded cleanly with no backup recovery required.
    Clean,
    /// Save slot restored from a backup copy after a primary read issue.
    RecoveredFromBackup,
    /// Read-only imported Borderlands 2 PC `.sav` (`WSG`) save file.
    ImportedBl2Sav,
}

impl SaveSlotHealthBadge {
    /// Compact badge label for slot rows (**UNVERIFIED** host copy).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Clean => "CLEAN",
            Self::RecoveredFromBackup => "RECOVERED BACKUP",
            Self::ImportedBl2Sav => "IMPORTED BL2 SAV",
        }
    }

    /// Own-words tooltip explaining the badge status (**UNVERIFIED** host copy).
    pub const fn description(self) -> &'static str {
        match self {
            Self::Clean => "Host save passed integrity validation.",
            Self::RecoveredFromBackup => {
                "Restored from a backup snapshot; verify progress before overwriting."
            }
            Self::ImportedBl2Sav => "Imported from an installed Borderlands 2 PC save file.",
        }
    }

    /// True when the player should double-check slot contents before continuing or overwriting.
    pub const fn is_warning(self) -> bool {
        matches!(self, Self::RecoveredFromBackup)
    }

    /// True when this entry originates from an external Borderlands 2 `.sav` file.
    pub const fn is_external_import(self) -> bool {
        matches!(self, Self::ImportedBl2Sav)
    }

    /// RGBA badge accent color (`0..=255`; **UNVERIFIED** host styling).
    pub const fn accent_rgba(self) -> [u8; 4] {
        match self {
            Self::Clean => [72, 208, 132, 255],
            Self::RecoveredFromBackup => [244, 178, 56, 255],
            Self::ImportedBl2Sav => [84, 178, 244, 255],
        }
    }

    /// Classifies a save slot from explicit origin flags.
    pub const fn for_save_origin(is_bl2_sav: bool, recovered_from_backup: bool) -> Self {
        if is_bl2_sav {
            Self::ImportedBl2Sav
        } else if recovered_from_backup {
            Self::RecoveredFromBackup
        } else {
            Self::Clean
        }
    }

    /// Derives the health badge for a [`LoadCharacterEntry`], returning `None` for
    /// `"Create New <Class>"` entries that have no backing save file.
    pub fn from_entry(entry: &LoadCharacterEntry) -> Option<Self> {
        match &entry.kind {
            LoadCharacterEntryKind::SavedOwsv { path, .. } => {
                let lower = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let recovered = lower.contains("backup")
                    || lower.contains("recovered")
                    || lower.contains(".bak");
                Some(Self::for_save_origin(false, recovered))
            }
            LoadCharacterEntryKind::SavedBl2 { .. } => Some(Self::ImportedBl2Sav),
            LoadCharacterEntryKind::CreateNew { .. } => None,
        }
    }
}

/// Outcome returned when advancing or cancelling [`DeleteConfirmState`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeleteConfirmOutcome {
    /// Confirmation workflow is still active (no slot deleted).
    Pending,
    /// Player cancelled or selection shifted (no slot deleted).
    Cancelled,
    /// Player completed both confirmation steps for `entry_index`.
    ConfirmedDelete { entry_index: usize },
}

/// Two-step delete confirmation state machine protecting save slots from stray key presses
/// (`Idle -> Armed -> AwaitingFinalConfirm -> ConfirmedDelete`; **UNVERIFIED** host UX guard).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DeleteConfirmState {
    #[default]
    Idle,
    Armed {
        entry_index: usize,
        character_name: String,
        class_title: String,
        level: u32,
        badge: SaveSlotHealthBadge,
    },
    AwaitingFinalConfirm {
        entry_index: usize,
        character_name: String,
        class_title: String,
        level: u32,
        badge: SaveSlotHealthBadge,
    },
}

impl DeleteConfirmState {
    /// Returns a fresh, closed confirmation state.
    pub const fn new() -> Self {
        Self::Idle
    }

    /// True when either confirmation step is currently open.
    pub const fn is_open(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    /// True when the state machine is on the final confirmation step.
    pub const fn is_final_step(&self) -> bool {
        matches!(self, Self::AwaitingFinalConfirm { .. })
    }

    /// Numeric step indicator (`0` = idle, `1` = armed, `2` = final confirm).
    pub const fn step_number(&self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Armed { .. } => 1,
            Self::AwaitingFinalConfirm { .. } => 2,
        }
    }

    /// Index of the slot currently pending deletion, if any.
    pub const fn target_index(&self) -> Option<usize> {
        match self {
            Self::Idle => None,
            Self::Armed { entry_index, .. } | Self::AwaitingFinalConfirm { entry_index, .. } => {
                Some(*entry_index)
            }
        }
    }

    /// Health badge associated with the pending deletion target, if any.
    pub const fn target_badge(&self) -> Option<SaveSlotHealthBadge> {
        match self {
            Self::Idle => None,
            Self::Armed { badge, .. } | Self::AwaitingFinalConfirm { badge, .. } => Some(*badge),
        }
    }

    /// Arms step 1 for explicit save metadata. Returns `false` if already armed for a slot.
    pub fn request_delete_slot(
        &mut self,
        entry_index: usize,
        character_name: impl Into<String>,
        class_title: impl Into<String>,
        level: u32,
        badge: SaveSlotHealthBadge,
    ) -> bool {
        if !matches!(self, Self::Idle) {
            return false;
        }
        *self = Self::Armed {
            entry_index,
            character_name: character_name.into(),
            class_title: class_title.into(),
            level: level.max(1),
            badge,
        };
        true
    }

    /// Arms step 1 for a [`LoadCharacterEntry`]. Refuses `"Create New <Class>"` rows.
    pub fn request_delete_entry(&mut self, entry_index: usize, entry: &LoadCharacterEntry) -> bool {
        let Some(badge) = SaveSlotHealthBadge::from_entry(entry) else {
            return false;
        };
        self.request_delete_slot(
            entry_index,
            entry.character_name.clone(),
            entry.class_title.clone(),
            entry.level,
            badge,
        )
    }

    /// Advances the 2-step confirmation flow by one explicit confirm action.
    ///
    /// - `Idle` -> stays `Idle` (`Pending`)
    /// - `Armed` -> transitions to `AwaitingFinalConfirm` (`Pending`)
    /// - `AwaitingFinalConfirm` -> resets to `Idle` and emits `ConfirmedDelete { entry_index }`
    pub fn confirm_step(&mut self) -> DeleteConfirmOutcome {
        let current = std::mem::take(self);
        match current {
            Self::Idle => DeleteConfirmOutcome::Pending,
            Self::Armed {
                entry_index,
                character_name,
                class_title,
                level,
                badge,
            } => {
                *self = Self::AwaitingFinalConfirm {
                    entry_index,
                    character_name,
                    class_title,
                    level,
                    badge,
                };
                DeleteConfirmOutcome::Pending
            }
            Self::AwaitingFinalConfirm { entry_index, .. } => {
                *self = Self::Idle;
                DeleteConfirmOutcome::ConfirmedDelete { entry_index }
            }
        }
    }

    /// Advances the 2-step flow only if `selected_index` still matches the armed slot; otherwise
    /// cancels safely to `Idle` so a stray keypress can never delete the wrong slot.
    pub fn confirm_with_index(&mut self, selected_index: usize) -> DeleteConfirmOutcome {
        if let Some(target) = self.target_index()
            && target != selected_index
        {
            *self = Self::Idle;
            return DeleteConfirmOutcome::Cancelled;
        }
        self.confirm_step()
    }

    /// Cancels any active confirmation prompt immediately, returning to `Idle`.
    pub fn cancel(&mut self) -> DeleteConfirmOutcome {
        let was_open = self.is_open();
        *self = Self::Idle;
        if was_open {
            DeleteConfirmOutcome::Cancelled
        } else {
            DeleteConfirmOutcome::Pending
        }
    }

    /// Automatically cancels the pending confirmation if list selection changes away from the
    /// armed slot. Returns `true` when cancelled.
    pub fn on_selection_changed(&mut self, new_selected_index: usize) -> bool {
        if let Some(target) = self.target_index()
            && target != new_selected_index
        {
            *self = Self::Idle;
            return true;
        }
        false
    }

    /// Clean-room prompt text describing the active confirmation step (**UNVERIFIED** host copy).
    pub fn prompt_label(&self) -> Option<String> {
        match self {
            Self::Idle => None,
            Self::Armed {
                character_name,
                class_title,
                level,
                badge,
                ..
            } => Some(format!(
                "Step 1/2: Delete {character_name} (Lv {level} {class_title}, {})? Confirm to continue or Esc to cancel.",
                badge.label()
            )),
            Self::AwaitingFinalConfirm {
                character_name,
                class_title,
                level,
                ..
            } => Some(format!(
                "Step 2/2: Permanently remove {character_name} (Lv {level} {class_title})? Confirm again to erase or Esc to cancel."
            )),
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Unit Tests
// ------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ow_save::model::write_host_session_file;

    #[test]
    fn load_character_state_navigates_scrolls_and_activates_saves_and_create_new() {
        let strings = LoadCharacterStrings::default();
        let mut save = PlayerSaveGame::new(1);
        save.character.character_class = "GD_Siren.Character.CharClass_Siren".to_string();
        save.character.character_name = "SynthMaya".to_string();
        save.character.level = 14;
        save.world.last_map_name = "Sanctuary_P".to_string();
        save.world.play_time_seconds = 3725.0;

        let entries = vec![
            LoadCharacterEntry::from_owsv(PathBuf::from("slot_1.owsv"), Some(1), save, true),
            LoadCharacterEntry::create_new(VaultHunterClass::Commando, &strings),
            LoadCharacterEntry::create_new(VaultHunterClass::Siren, &strings),
            LoadCharacterEntry::create_new(VaultHunterClass::Gunzerker, &strings),
            LoadCharacterEntry::create_new(VaultHunterClass::Assassin, &strings),
        ];
        let mut st = LoadCharacterState::new(entries, strings, 3);
        assert_eq!(st.selected_index, 0);
        assert_eq!(st.top_index, 0);
        assert!(!st.can_scroll_up());
        assert!(st.can_scroll_down());
        assert!(!st.selected_entry().unwrap().is_create_new());
        assert_eq!(st.selected_entry().unwrap().played_time, "01:02:05");

        // Scroll past visible window (3 slots) -> top_index advances cleanly.
        assert!(st.move_selection(1));
        assert!(st.move_selection(1));
        assert!(st.move_selection(1));
        assert_eq!(st.selected_index, 3);
        assert_eq!(st.top_index, 1);
        assert!(st.can_scroll_up());
        assert!(st.can_scroll_down());
        assert!(st.selected_entry().unwrap().is_create_new());

        // Wrap around from last item to 0.
        assert!(st.move_selection(1));
        assert_eq!(st.selected_index, 4);
        assert!(!st.can_scroll_down());
        assert!(st.move_selection(1));
        assert_eq!(st.selected_index, 0);
        assert_eq!(st.top_index, 0);

        // Activate selected save.
        let out = st.accept().expect("outcome");
        match out {
            LoadCharacterOutcome::Selected(e) => {
                assert_eq!(e.character_name, "SynthMaya");
                assert_eq!(e.level, 14);
            }
            LoadCharacterOutcome::Cancelled => panic!("expected Selected"),
        }
        assert!(!st.is_active());
    }

    #[test]
    fn discover_load_character_entries_reads_synthetic_owsv_and_appends_create_new() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = TempDirGuard(std::env::temp_dir().join(format!(
            "ow_load_char_disc_{}",
            std::process::id()
        )));
        let _ = fs::remove_dir_all(&dir.0);
        fs::create_dir_all(&dir.0).unwrap();

        let mut save = PlayerSaveGame::new(2);
        save.character.character_class = "GD_Siren.Character.CharClass_Siren".to_string();
        save.character.character_name = "SynthHero".to_string();
        save.character.level = 7;
        save.campaign.current_map = "SouthernShelf_P".to_string();
        write_host_session_file(&dir.0.join("slot_2.owsv"), &save).unwrap();

        let strings = LoadCharacterStrings::default();
        let entries = discover_load_character_entries(
            Some(&dir.0),
            Some(&dir.0),
            &DEFAULT_CHAR_SELECT_ORDER[..4],
            &strings,
        );
        assert_eq!(entries.len(), 5, "1 synthetic .owsv + 4 Create New classes");
        assert!(!entries[0].is_create_new());
        assert_eq!(entries[0].character_name, "SynthHero");
        assert_eq!(entries[0].level, 7);
        assert_eq!(entries[0].map_name, "SouthernShelf_P");
        assert!(entries[1].is_create_new());
        assert_eq!(entries[1].character_name, "Create New Commando");
    }
}
