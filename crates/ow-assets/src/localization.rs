//! Runtime extraction of localized Borderlands 2 text directly from the user's installed
//! `WillowGame/Localization/INT/*.int` files and cooked `.upk` packages (`Startup.upk` and loaded
//! map packages).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Ships zero game-derived strings in the repository;
//! every mission title, objective description, VO subtitle, interaction prompt, world discovery
//! area name, mission item name, and station name is read at runtime from the player's own
//! Borderlands 2 installation. All host integration hooks are **UNVERIFIED** against a live
//! `Borderlands2.exe` session unless explicitly confirmed.

use std::fs;
use std::path::{Path, PathBuf};

use ow_core::{DetMap, install};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};

/// Safety cap per `.int` file read (4 MiB; largest base-game `.int` is < 200 KiB).
const MAX_INT_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Safety cap on subtitle lines joined from a single `.int` section.
const MAX_SUBTITLE_LINES_PER_EVENT: usize = 16;
/// Safety cap on `WorldDiscoveryArea` exports retained per map.
const MAX_WORLD_DISCOVERY_AREAS: usize = 64;
/// Prefix for cooked Borderlands 2 boss intro titlecard texture exports.
const TITLECARD_TEXTURE_PREFIX: &str = "Prop_TitleCard_02.Textures.";

struct PawnBalanceArrayTyper;

impl props::ArrayTyper for PawnBalanceArrayTyper {
    fn element(&self, _scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if property.eq_ignore_ascii_case("PlayThroughs") {
            Some(props::ElementType::Struct("PlayThroughData".to_string()))
        } else if property.eq_ignore_ascii_case("TransformedNames") {
            Some(props::ElementType::Struct("TransformedNameData".to_string()))
        } else {
            None
        }
    }
}

/// Normalizes a cooked character/boss display name into a lowercase ASCII `snake_case` lookup key.
fn normalize_character_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_sep = true;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// Parsed UE3 `.int` INI localization file (`[Section]` -> `key -> value`, case-insensitive).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntFile {
    sections: DetMap<String, DetMap<String, String>>,
}

impl IntFile {
    /// Decodes UTF-16-LE/BE (BOM) or UTF-8/Latin-1 `.int` bytes into an [`IntFile`].
    pub fn parse_bytes(raw: &[u8]) -> Self {
        let text = decode_int_text(raw);
        Self::parse_str(&text)
    }

    /// Parses decoded `.int` text into section/key maps.
    pub fn parse_str(text: &str) -> Self {
        let mut sections: DetMap<String, DetMap<String, String>> = DetMap::new();
        let mut current_section: Option<String> = None;
        for raw_line in text.lines() {
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with(';') || line.starts_with("//") {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && line.len() >= 3 {
                let sec = line[1..line.len() - 1].trim().to_ascii_lowercase();
                if !sec.is_empty() {
                    current_section = Some(sec);
                }
                continue;
            }
            if let Some(sec) = &current_section
                && let Some((k, v)) = line.split_once('=')
            {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().to_string();
                if !key.is_empty() {
                    sections.entry(sec.clone()).or_default().insert(key, val);
                }
            }
        }
        Self { sections }
    }

    /// Looks up `key` inside `section` (both ASCII case-insensitive).
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let sec = self.sections.get(&section.to_ascii_lowercase())?;
        sec.get(&key.to_ascii_lowercase()).map(String::as_str)
    }

    /// Iterates `(section_lower, keys_map)` in deterministic order.
    pub fn sections(&self) -> impl Iterator<Item = (&str, &DetMap<String, String>)> {
        self.sections.iter().map(|(k, v)| (k.as_str(), v))
    }
}

/// Decodes raw `.int` file bytes (UTF-16-LE BOM, UTF-16-BE BOM, UTF-8 BOM, UTF-8, or Latin-1).
pub fn decode_int_text(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let body = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &raw[3..]
    } else {
        raw
    };
    match std::str::from_utf8(body) {
        Ok(s) => s.to_string(),
        Err(_) => body.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Strips surrounding double quotes and unescapes UE3 `.int` string escapes (`\"`, `\'`, `\n`).
pub fn unquote_int_value(raw: &str) -> String {
    let trimmed = raw.trim();
    let inner = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('n') => out.push(' '),
                Some('r') => {}
                Some('t') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Parses the `Text="..."` payload from a UE3 `Subtitles[N]=(Text="...",Time=...)` entry.
pub fn parse_subtitle_entry(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let key_pos = lower.find("text=")?;
    let after_eq = &raw[key_pos + 5..];
    let after_eq = after_eq.trim_start();
    if !after_eq.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after_eq[1..].chars();
    let mut closed = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('n') => out.push(' '),
                Some('r') => {}
                Some('t') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => break,
            },
            '"' => {
                closed = true;
                break;
            }
            _ => out.push(ch),
        }
    }
    if !closed {
        return None;
    }
    let cleaned = strip_bl2_text_markup(&out);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Strips Borderlands 2 inline formatting tags such as `[place]...[-place]`, `[skill]...[-skill]`,
/// `[item]...[-item]`, `[mission]...[-mission]`, and `[color=...]...[/color]` while preserving
/// plain bracketed prompts like `[E]` or normal punctuation.
pub fn strip_bl2_text_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(rel_end) = input[i + 1..].find(']')
        {
            let tag = &input[i + 1..i + 1 + rel_end];
            if is_bl2_markup_tag(tag) {
                i += rel_end + 2;
                continue;
            }
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_bl2_markup_tag(tag: &str) -> bool {
    let t = tag.trim().to_ascii_lowercase();
    let stem = t
        .strip_prefix('-')
        .or_else(|| t.strip_prefix('/'))
        .unwrap_or(&t);
    matches!(
        stem,
        "place"
            | "skill"
            | "item"
            | "mission"
            | "npc"
            | "enemy"
            | "badass"
            | "tip"
            | "title"
            | "color"
            | "font"
            | "highlight"
    ) || stem.starts_with("color=")
        || stem.starts_with("font=")
        || stem.starts_with("img=")
}

/// Normalizes a Wwise VO event name (`Ak_Play_VO_...`, `Play_VO_...`, or bare `vo_...`) into the
/// lowercase `.int` section key used by `WillowGame/Localization/INT/Ake_VO_*.int`.
pub fn normalize_vo_subtitle_key(event_name: &str) -> String {
    let trimmed = event_name.trim();
    let leaf = trimmed.rsplit('.').next().unwrap_or(trimmed);
    let lower = leaf.to_ascii_lowercase();
    lower
        .strip_prefix("ak_play_")
        .or_else(|| lower.strip_prefix("play_"))
        .unwrap_or(&lower)
        .to_string()
}

/// Resolves the installed `WillowGame/Localization/INT` directory (case-insensitive for Linux
/// Aspyr layouts as well as Windows Steam installs).
pub fn find_localization_int_dir(root_or_cooked: &Path) -> Option<PathBuf> {
    let candidates = [
        root_or_cooked.to_path_buf(),
        root_or_cooked.parent().map(Path::to_path_buf).unwrap_or_default(),
        root_or_cooked
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default(),
    ];
    for base in candidates {
        if base.as_os_str().is_empty() {
            continue;
        }
        // Direct `<base>/Localization/INT` (when base is `WillowGame`)
        if let Some(dir) = find_child_ci(&base, "Localization")
            .and_then(|loc| find_child_ci(&loc, "INT"))
            && dir.is_dir()
        {
            return Some(dir);
        }
        // `<base>/WillowGame/Localization/INT` (when base is install root)
        if let Some(wg) = find_child_ci(&base, "WillowGame")
            .and_then(|w| find_child_ci(&w, "Localization"))
            .and_then(|loc| find_child_ci(&loc, "INT"))
            && dir_ok(&wg)
        {
            return Some(wg);
        }
    }
    None
}

fn dir_ok(p: &Path) -> bool {
    p.is_dir()
}

fn find_child_ci(parent: &Path, name: &str) -> Option<PathBuf> {
    let direct = parent.join(name);
    if direct.exists() {
        return Some(direct);
    }
    let entries = fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        if fname.to_string_lossy().eq_ignore_ascii_case(name) {
            return Some(entry.path());
        }
    }
    None
}

fn read_int_file_bounded(path: &Path) -> Option<IntFile> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INT_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(IntFile::parse_bytes(&bytes))
}

/// Runtime catalog of verbatim VO subtitles read from `WillowGame/Localization/INT/Ake_VO_*.int`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitleCatalog {
    /// Lowercase normalized event key (e.g. `vo_ep2_pt1_01a_live_claptrap`) -> verbatim subtitle.
    entries: DetMap<String, String>,
}

impl SubtitleCatalog {
    /// Loads every `Ake_VO_*.int` file under the installed game's `Localization/INT` folder.
    pub fn load_from_game(root_or_cooked: &Path) -> Self {
        let Some(int_dir) = find_localization_int_dir(root_or_cooked) else {
            return Self::default();
        };
        let Ok(read_dir) = fs::read_dir(&int_dir) else {
            return Self::default();
        };
        let mut paths: Vec<PathBuf> = read_dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| {
                        let lower = n.to_ascii_lowercase();
                        lower.starts_with("ake_vo_") && lower.ends_with(".int")
                    })
            })
            .collect();
        paths.sort();

        let mut catalog = Self::default();
        for path in paths {
            if let Some(int_file) = read_int_file_bounded(&path) {
                catalog.ingest_int_file(&int_file);
            }
        }
        catalog
    }

    /// Ingests all `Subtitles[N]` sections from a parsed [`IntFile`].
    pub fn ingest_int_file(&mut self, int_file: &IntFile) {
        for (sec_name, kv) in int_file.sections() {
            let mut indexed: Vec<(usize, String)> = Vec::new();
            for (k, v) in kv {
                if let Some(rest) = k.strip_prefix("subtitles[")
                    && let Some(num_str) = rest.strip_suffix(']')
                    && let Ok(idx) = num_str.parse::<usize>()
                    && idx < MAX_SUBTITLE_LINES_PER_EVENT
                    && let Some(text) = parse_subtitle_entry(v)
                {
                    indexed.push((idx, text));
                }
            }
            if indexed.is_empty() {
                continue;
            }
            indexed.sort_by_key(|(idx, _)| *idx);
            let joined = indexed
                .into_iter()
                .map(|(_, t)| t)
                .collect::<Vec<_>>()
                .join(" ");
            if !joined.is_empty() {
                let key = normalize_vo_subtitle_key(sec_name);
                self.entries.insert(key, joined);
            }
        }
    }

    /// Inserts a single subtitle entry (useful for unit tests).
    pub fn insert(&mut self, event_name: &str, text: impl Into<String>) {
        let key = normalize_vo_subtitle_key(event_name);
        self.entries.insert(key, text.into());
    }

    /// Looks up the verbatim subtitle for a Wwise event name (`Ak_Play_...`, `Play_...`, or bare),
    /// transparently matching `_live_` / `_echox_` / `_echo_` delivery-tag variants between Wwise
    /// event names and UE3 `.int` subtitle sections.
    pub fn lookup(&self, event_name: &str) -> Option<&str> {
        let key = normalize_vo_subtitle_key(event_name);
        if let Some(hit) = self.entries.get(&key) {
            return Some(hit.as_str());
        }
        const TAGS: [&str; 3] = ["_live_", "_echox_", "_echo_"];
        for from in TAGS {
            if key.contains(from) {
                for to in TAGS {
                    if to != from {
                        let alt = key.replacen(from, to, 1);
                        if let Some(hit) = self.entries.get(&alt) {
                            return Some(hit.as_str());
                        }
                    }
                }
            }
        }
        None
    }

    /// Total number of loaded subtitle entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no subtitle entries were loaded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Cooked mission & objective strings extracted from `Startup.upk` (and optional `.int` overrides).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissionTextEntry {
    pub mission_name: String,
    pub mission_description: String,
    pub turn_in_description: String,
    pub turn_in_location: String,
    /// Lowercase `ObjectiveName` (or export leaf) -> exact cooked `ProgressMessage`.
    pub objectives: DetMap<String, String>,
}

/// Catalog of cooked mission names and objective messages keyed by lowercase mission leaf
/// (e.g. `"m_ep1_champion"`, `"m_ep2_henchman"`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissionTextCatalog {
    missions: DetMap<String, MissionTextEntry>,
}

fn open_package_file(path: &Path) -> Option<Package> {
    let raw = fs::read(path).ok()?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Package")
        .to_string();
    Package::from_bytes(path.to_path_buf(), stem, &raw).ok()
}

impl MissionTextCatalog {
    /// Extracts mission & objective text from `Startup.upk` in `cooked_dir`.
    pub fn load_from_cooked(cooked_dir: &Path) -> Self {
        let Ok(Some(startup_path)) = install::resolve(cooked_dir, "Startup.upk") else {
            return Self::default();
        };
        let Some(pkg) = open_package_file(&startup_path) else {
            return Self::default();
        };
        Self::extract_from_package(&pkg)
    }

    /// Extracts every `MissionDefinition` and `MissionObjectiveDefinition` from `pkg`.
    pub fn extract_from_package(pkg: &Package) -> Self {
        let mut missions: DetMap<String, MissionTextEntry> = DetMap::new();
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(class_leaf) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if class_leaf.eq_ignore_ascii_case("MissionDefinition") {
                let Ok(path) = pkg.path_of(exp) else { continue };
                let mission_key = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                let Ok(stream) = props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes) else {
                    continue;
                };
                let entry = missions.entry(mission_key).or_default();
                if let Some(v) = prop_string(&stream.entries, "MissionName") {
                    entry.mission_name = strip_bl2_text_markup(&v).trim().to_string();
                }
                if let Some(v) = prop_string(&stream.entries, "MissionDescription") {
                    entry.mission_description = strip_bl2_text_markup(&v).trim().to_string();
                }
                if let Some(v) = prop_string(&stream.entries, "TurnInDescription") {
                    entry.turn_in_description = strip_bl2_text_markup(&v).trim().to_string();
                }
                if let Some(v) = prop_string(&stream.entries, "MissionTurnInLocation") {
                    entry.turn_in_location = strip_bl2_text_markup(&v).trim().to_string();
                }
            } else if class_leaf.eq_ignore_ascii_case("MissionObjectiveDefinition") {
                let Ok(path) = pkg.path_of(exp) else { continue };
                let mut parts = path.rsplit('.');
                let obj_leaf = parts.next().unwrap_or("").to_ascii_lowercase();
                let mission_key = parts.next().unwrap_or("").to_ascii_lowercase();
                if mission_key.is_empty() || obj_leaf.is_empty() {
                    continue;
                }
                let Ok(stream) = props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes) else {
                    continue;
                };
                let Some(progress) = prop_string(&stream.entries, "ProgressMessage") else {
                    continue;
                };
                let cleaned = strip_bl2_text_markup(&progress).trim().to_string();
                if cleaned.is_empty() {
                    continue;
                }
                let entry = missions.entry(mission_key).or_default();
                entry.objectives.insert(obj_leaf, cleaned.clone());
                if let Some(obj_name) = prop_string(&stream.entries, "ObjectiveName") {
                    let key = obj_name.trim().to_ascii_lowercase();
                    if !key.is_empty() {
                        entry.objectives.insert(key, cleaned);
                    }
                }
            }
        }
        Self { missions }
    }

    /// Returns the cooked mission entry for `mission_key` (ASCII case-insensitive leaf name).
    pub fn get(&self, mission_key: &str) -> Option<&MissionTextEntry> {
        self.missions.get(&mission_key.to_ascii_lowercase())
    }

    /// Returns the cooked mission title (e.g. for `"M_Ep1_Champion"`).
    pub fn mission_name(&self, mission_key: &str) -> Option<&str> {
        let name = self.get(mission_key)?.mission_name.as_str();
        (!name.is_empty()).then_some(name)
    }

    /// Returns the cooked `ProgressMessage` for `(mission_key, objective_key)`.
    pub fn objective_text(&self, mission_key: &str, objective_key: &str) -> Option<&str> {
        let entry = self.get(mission_key)?;
        let msg = entry.objectives.get(&objective_key.to_ascii_lowercase())?.as_str();
        (!msg.is_empty()).then_some(msg)
    }

    /// Inserts or updates a mission entry (useful for tests).
    pub fn insert_mission(&mut self, mission_key: &str, entry: MissionTextEntry) {
        self.missions.insert(mission_key.to_ascii_lowercase(), entry);
    }

    /// Number of missions loaded.
    pub fn len(&self) -> usize {
        self.missions.len()
    }

    /// Returns `true` when no missions were loaded.
    pub fn is_empty(&self) -> bool {
        self.missions.is_empty()
    }
}

/// Cooked `WillowGame.WorldDiscoveryArea` trigger extracted from a map `.upk`.
#[derive(Debug, Clone, PartialEq)]
pub struct CookedDiscoveryArea {
    pub display_name: String,
    pub location_uu: [f32; 3],
    pub radius_uu: f32,
}

/// Map-local cooked prompts (`InteractionIconDefinition`), discovery areas (`WorldDiscoveryArea`),
/// mission item names (`MissionItemDefinition`), level/fast-travel station display names,
/// runtime boss display names (`AIPawnBalanceDefinition`), and titlecard `Texture2D` paths.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapTextCatalog {
    /// Lowercase `InteractionIconDefinition` leaf -> exact cooked `Text` string.
    pub interaction_prompts: DetMap<String, String>,
    /// Placed `WorldDiscoveryArea` volumes with non-empty `WorldAreaDisplayName`.
    pub discovery_areas: Vec<CookedDiscoveryArea>,
    /// Lowercase `MissionItemDefinition` leaf -> exact cooked `ItemName`.
    pub mission_items: DetMap<String, String>,
    /// Lowercase station section/leaf -> exact `StationDisplayName` from `.int` files.
    pub station_names: DetMap<String, String>,
    /// Lowercase `AIPawnBalanceDefinition` leaf (and normalized short key) -> cooked `DisplayName`.
    pub boss_display_names: DetMap<String, String>,
    /// Lowercase `Prop_TitleCard_02.Textures.*` `Texture2D` leaf -> full export path.
    pub titlecard_textures: DetMap<String, String>,
}

impl MapTextCatalog {
    /// Extracts map-local cooked prompts, discovery areas, mission items, and station `.int` names.
    pub fn load_from_packages(pkgs: &[&Package], root_or_cooked: Option<&Path>) -> Self {
        let mut out = Self::default();
        for &pkg in pkgs {
            out.ingest_package(pkg);
        }
        if let Some(root) = root_or_cooked
            && let Some(int_dir) = find_localization_int_dir(root)
        {
            for file_name in ["GD_LevelTravelStations.int", "GD_FastTravelStations.int"] {
                if let Some(path) = find_child_ci(&int_dir, file_name)
                    && let Some(int_file) = read_int_file_bounded(&path)
                {
                    out.ingest_station_int(&int_file);
                }
            }
        }
        out
    }

    /// Ingests `InteractionIconDefinition`, `WorldDiscoveryArea`, `MissionItemDefinition`,
    /// `AIPawnBalanceDefinition` (`PlayThroughs[0].DisplayName` / `Title` / `TransformedNames`),
    /// `AIClassDefinition` (`DefaultDisplayName`), `WillowDialogNameTag` (`CallerName`), and
    /// `Prop_TitleCard_02.Textures.*` `Texture2D` exports from one cooked package.
    pub fn ingest_package(&mut self, pkg: &Package) {
        let mut exact_balance_keys: Vec<String> = Vec::new();
        let mut pb_records: Vec<(String, String, Vec<String>)> = Vec::new();

        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Some(class_leaf) = export_class_leaf(pkg, exp) else {
                continue;
            };
            if class_leaf.eq_ignore_ascii_case("InteractionIconDefinition") {
                if let Ok(path) = pkg.path_of(exp)
                    && let Ok(stream) =
                        props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
                    && let Some(text) = prop_string(&stream.entries, "Text")
                {
                    let cleaned = strip_bl2_text_markup(&text).trim().to_string();
                    let leaf = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                    if !leaf.is_empty() && !cleaned.is_empty() {
                        self.interaction_prompts.insert(leaf, cleaned);
                    }
                }
            } else if class_leaf.eq_ignore_ascii_case("MissionItemDefinition") {
                if let Ok(path) = pkg.path_of(exp)
                    && let Ok(stream) =
                        props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
                    && let Some(name) = prop_string(&stream.entries, "ItemName")
                {
                    let cleaned = strip_bl2_text_markup(&name).trim().to_string();
                    let leaf = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                    if !leaf.is_empty() && !cleaned.is_empty() {
                        self.mission_items.insert(leaf, cleaned);
                    }
                }
            } else if class_leaf.eq_ignore_ascii_case("WorldDiscoveryArea")
                && self.discovery_areas.len() < MAX_WORLD_DISCOVERY_AREAS
            {
                if let Ok(path) = pkg.path_of(exp)
                    && path.starts_with("TheWorld.PersistentLevel.")
                    && let Ok(stream) =
                        props::read_tagged(pkg, exp, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
                    && let Some(name) = prop_string(&stream.entries, "WorldAreaDisplayName")
                    && let Some(loc) = prop_vec3(&stream.entries, "Location")
                {
                    let cleaned = strip_bl2_text_markup(&name).trim().to_string();
                    if !cleaned.is_empty() && loc.iter().all(|c| c.is_finite()) {
                        let explicit_r = prop_float(&stream.entries, "WorldAreaRadius");
                        let draw_scale = prop_float(&stream.entries, "DrawScale").unwrap_or(1.0);
                        // Default UE3 sphere trigger radius (~64 uu * DrawScale) when explicit radius absent (UNVERIFIED).
                        let raw_r = explicit_r.unwrap_or_else(|| (draw_scale * 64.0).max(500.0));
                        let radius_uu = if raw_r.is_finite() {
                            raw_r.clamp(250.0, 6_000.0)
                        } else {
                            1_200.0
                        };
                        if !self
                            .discovery_areas
                            .iter()
                            .any(|a| a.display_name.eq_ignore_ascii_case(&cleaned))
                        {
                            self.discovery_areas.push(CookedDiscoveryArea {
                                display_name: cleaned,
                                location_uu: loc,
                                radius_uu,
                            });
                        }
                    }
                }
            } else if class_leaf.eq_ignore_ascii_case("AIPawnBalanceDefinition") {
                if let Ok(path) = pkg.path_of(exp)
                    && let Ok(stream) = props::read_tagged(
                        pkg,
                        exp,
                        PropertyPrefix::Ordinary.bytes(),
                        &PawnBalanceArrayTyper,
                    )
                {
                    let (primary_name, transformed_names) = pawn_balance_names(&stream.entries);
                    let leaf = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                    let cleaned_primary = primary_name
                        .map(|n| strip_bl2_text_markup(&n).trim().to_string())
                        .filter(|n| !n.is_empty());
                    let cleaned_transformed: Vec<String> = transformed_names
                        .into_iter()
                        .map(|n| strip_bl2_text_markup(&n).trim().to_string())
                        .filter(|n| !n.is_empty())
                        .collect();

                    if !leaf.is_empty() {
                        if let Some(cleaned) = &cleaned_primary {
                            self.boss_display_names.insert(leaf.clone(), cleaned.clone());
                            let norm_key = normalize_character_key(cleaned);
                            if !norm_key.is_empty() {
                                self.boss_display_names.insert(norm_key.clone(), cleaned.clone());
                                if !exact_balance_keys.contains(&norm_key) {
                                    exact_balance_keys.push(norm_key);
                                }
                            }
                            if let Some(after_pb) = leaf.strip_prefix("pawnbalance_")
                                && !after_pb.is_empty()
                            {
                                if !exact_balance_keys.iter().any(|k| k == after_pb) {
                                    self.boss_display_names.insert(after_pb.to_string(), cleaned.clone());
                                }
                                if let Some((_, short_key)) = after_pb.split_once('_')
                                    && !short_key.is_empty()
                                    && !exact_balance_keys.iter().any(|k| k == short_key)
                                {
                                    self.boss_display_names.insert(short_key.to_string(), cleaned.clone());
                                }
                            }
                        }

                        for tx_name in &cleaned_transformed {
                            let tx_key = normalize_character_key(tx_name);
                            if !tx_key.is_empty() {
                                self.boss_display_names.insert(tx_key.clone(), tx_name.clone());
                                if !exact_balance_keys.contains(&tx_key) {
                                    exact_balance_keys.push(tx_key);
                                }
                            }
                        }

                        if let Some(after_pb) = leaf.strip_prefix("pawnbalance_")
                            && !after_pb.is_empty()
                            && (cleaned_primary.is_some() || !cleaned_transformed.is_empty())
                        {
                            pb_records.push((
                                after_pb.to_string(),
                                cleaned_primary.unwrap_or_default(),
                                cleaned_transformed,
                            ));
                        }
                    }
                }
            } else if class_leaf.eq_ignore_ascii_case("AIClassDefinition") {
                if let Ok(path) = pkg.path_of(exp)
                    && let Ok(stream) =
                        props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
                    && let Some(name) = prop_string(&stream.entries, "DefaultDisplayName")
                        .or_else(|| prop_string(&stream.entries, "Title"))
                {
                    let cleaned = strip_bl2_text_markup(&name).trim().to_string();
                    let leaf = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                    if !leaf.is_empty() && !cleaned.is_empty() {
                        self.boss_display_names
                            .entry(leaf.clone())
                            .or_insert_with(|| cleaned.clone());
                        let norm_key = normalize_character_key(&cleaned);
                        if !norm_key.is_empty() {
                            self.boss_display_names
                                .entry(norm_key)
                                .or_insert_with(|| cleaned.clone());
                        }
                        if let Some(short) = strip_ai_class_prefix(&leaf)
                            && !short.is_empty()
                        {
                            self.boss_display_names
                                .entry(short.to_string())
                                .or_insert_with(|| cleaned.clone());
                        }
                    }
                }
            } else if class_leaf.eq_ignore_ascii_case("WillowDialogNameTag") {
                if let Ok(path) = pkg.path_of(exp)
                    && let Ok(stream) =
                        props::read_tagged(pkg, exp, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
                    && let Some(name) = prop_string(&stream.entries, "CallerName")
                        .or_else(|| prop_string(&stream.entries, "NameTag"))
                {
                    let cleaned = strip_bl2_text_markup(&name).trim().to_string();
                    let leaf = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                    if !leaf.is_empty() && !cleaned.is_empty() {
                        self.boss_display_names
                            .entry(leaf.clone())
                            .or_insert_with(|| cleaned.clone());
                        let norm_key = normalize_character_key(&cleaned);
                        if !norm_key.is_empty() {
                            self.boss_display_names
                                .entry(norm_key)
                                .or_insert_with(|| cleaned.clone());
                        }
                        if let Some(short) = leaf.strip_prefix("dialogname_")
                            && !short.is_empty()
                        {
                            self.boss_display_names
                                .entry(short.to_string())
                                .or_insert_with(|| cleaned.clone());
                        }
                    }
                }
            } else if class_leaf.eq_ignore_ascii_case("Texture2D") {
                if let Ok(path) = pkg.path_of(exp)
                    && path
                        .as_bytes()
                        .get(..TITLECARD_TEXTURE_PREFIX.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(TITLECARD_TEXTURE_PREFIX.as_bytes()))
                {
                    let leaf = path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase();
                    if !leaf.is_empty() {
                        self.titlecard_textures.insert(leaf, path);
                    }
                }
            }
        }

        // Compose paired duo-boss display names dynamically when a `PawnBalance_<stem>*` export's
        // `TransformedName` matches a sibling `PawnBalance_<stem>` export's stem with a distinct
        // `DisplayName` (zero hardcoded names; e.g. paired pilot + companion exports).
        for (stem_a, _, tx_list) in &pb_records {
            for tx_name in tx_list {
                let tx_norm = normalize_character_key(tx_name);
                if tx_norm.is_empty() || !stem_a.starts_with(&tx_norm) {
                    continue;
                }
                for (stem_b, disp_b, _) in &pb_records {
                    if stem_b == &tx_norm && !disp_b.is_empty() && !disp_b.eq_ignore_ascii_case(tx_name) {
                        let b_norm = normalize_character_key(disp_b);
                        if !b_norm.is_empty() {
                            let combo_key = format!("{tx_norm}_{b_norm}");
                            let combo_display = format!("{tx_name} {disp_b}");
                            self.boss_display_names
                                .entry(combo_key)
                                .or_insert(combo_display);
                        }
                    }
                }
            }
        }
    }

    /// Ingests `StationDisplayName` entries from a `GD_*TravelStations.int` file.
    pub fn ingest_station_int(&mut self, int_file: &IntFile) {
        for (sec_name, kv) in int_file.sections() {
            if let Some(raw) = kv.get("stationdisplayname") {
                let cleaned = strip_bl2_text_markup(&unquote_int_value(raw))
                    .trim()
                    .to_string();
                if cleaned.is_empty() {
                    continue;
                }
                let head = sec_name.split_whitespace().next().unwrap_or(sec_name);
                let leaf = head.rsplit('.').next().unwrap_or(head).to_ascii_lowercase();
                if !leaf.is_empty() {
                    self.station_names.insert(leaf, cleaned);
                }
            }
        }
    }

    /// Returns the cooked `InteractionIconDefinition.Text` for `icon_leaf` (e.g. `"Icon_Ep2_OpenLocker"`).
    pub fn interaction_prompt(&self, icon_leaf: &str) -> Option<&str> {
        self.interaction_prompts
            .get(&icon_leaf.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Returns the cooked `MissionItemDefinition.ItemName` for `item_leaf` (e.g. `"ID_ClaptrapsEye"`).
    pub fn mission_item_name(&self, item_leaf: &str) -> Option<&str> {
        self.mission_items
            .get(&item_leaf.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Returns a station display name by station leaf (ASCII case-insensitive).
    pub fn station_name(&self, station_leaf: &str) -> Option<&str> {
        self.station_names
            .get(&station_leaf.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Resolves a runtime boss display name from ingested `AIPawnBalanceDefinition` exports.
    ///
    /// Matches in order:
    /// 1. Exact lowercase key (full export leaf or normalized short key).
    /// 2. Exact underscore-stripped lowercase key.
    /// 3. Underscore-stripped substring match against `pawnbalance_*` keys.
    /// 4. Trailing/word token match against `pawnbalance_*` suffix keys (e.g. `"title_name"` -> `"pawnbalance_name"`).
    pub fn boss_display_name(&self, key: &str) -> Option<&str> {
        let lower = key.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        if let Some(hit) = self.boss_display_names.get(&lower) {
            return Some(hit.as_str());
        }
        let compact = lower.replace('_', "");
        if compact.is_empty() {
            return None;
        }
        if let Some(hit) = self.boss_display_names.get(&compact) {
            return Some(hit.as_str());
        }
        if compact.len() >= 4 {
            let mut best: Option<(&str, &str)> = None;
            for (k, v) in &self.boss_display_names {
                if !k.starts_with("pawnbalance_") {
                    continue;
                }
                let k_compact = k.replace('_', "");
                if k_compact.contains(&compact)
                    && best.is_none_or(|(prev_k, _)| k.len() < prev_k.len())
                {
                    best = Some((k.as_str(), v.as_str()));
                }
            }
            if let Some((_, v)) = best {
                return Some(v);
            }

            let mut best_token: Option<(&str, &str)> = None;
            for (k, v) in &self.boss_display_names {
                let Some(after_pb) = k.strip_prefix("pawnbalance_") else {
                    continue;
                };
                let tail = after_pb.rsplit('_').next().unwrap_or(after_pb);
                if tail.len() >= 4
                    && lower.split('_').any(|tok| tok == tail)
                    && best_token.is_none_or(|(prev_k, _)| k.len() < prev_k.len())
                {
                    best_token = Some((k.as_str(), v.as_str()));
                }
            }
            if let Some((_, v)) = best_token {
                return Some(v);
            }

            let mut best_class_token: Option<(&str, &str)> = None;
            for (k, v) in &self.boss_display_names {
                let Some(after_cls) = strip_ai_class_prefix(k) else {
                    continue;
                };
                let tail = after_cls.rsplit('_').next().unwrap_or(after_cls);
                if tail.len() >= 4
                    && lower.split('_').any(|tok| tok == tail)
                    && best_class_token.is_none_or(|(prev_k, _)| k.len() < prev_k.len())
                {
                    best_class_token = Some((k.as_str(), v.as_str()));
                }
            }
            if let Some((_, v)) = best_class_token {
                return Some(v);
            }
        }
        None
    }

    /// Resolves a runtime boss display name, falling back to `fallback` when unavailable.
    pub fn boss_display_name_or<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.boss_display_name(key).unwrap_or(fallback)
    }

    /// Returns a discovered `Prop_TitleCard_02.Textures.*` export path by lowercase texture leaf.
    pub fn titlecard_texture(&self, texture_leaf: &str) -> Option<&str> {
        self.titlecard_textures
            .get(&texture_leaf.trim().to_ascii_lowercase())
            .map(String::as_str)
    }
}

/// Complete runtime game-text bundle extracted from the user's installed Borderlands 2 files.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameTextCatalog {
    pub subtitles: SubtitleCatalog,
    pub missions: MissionTextCatalog,
    pub map_text: MapTextCatalog,
}

impl GameTextCatalog {
    /// Loads subtitles (`Localization/INT/Ake_VO_*.int`), cooked missions (`Startup.upk`), and
    /// map-local prompts/discovery areas/items (`map_pkg_paths`) from the installed game.
    pub fn load_for_map(cooked_dir: &Path, map_pkg_paths: &[PathBuf]) -> Self {
        let subtitles = SubtitleCatalog::load_from_game(cooked_dir);
        let startup_pkg = install::resolve(cooked_dir, "Startup.upk")
            .ok()
            .flatten()
            .and_then(|p| open_package_file(&p));
        let missions = startup_pkg
            .as_ref()
            .map(MissionTextCatalog::extract_from_package)
            .unwrap_or_else(|| MissionTextCatalog::load_from_cooked(cooked_dir));
        let mut opened: Vec<Package> = Vec::with_capacity(map_pkg_paths.len() + 1);
        // Ingest `Startup.upk` first so shared `GD_InteractionIcons.Default.*` prompts
        // (`Icon_DefaultUse`, `Icon_DefaultPickUp`, `Icon_DefaultTalk`) resolve verbatim before
        // map-local packages optionally override them.
        if let Some(startup) = startup_pkg {
            opened.push(startup);
        }
        for path in map_pkg_paths {
            if let Some(pkg) = open_package_file(path) {
                opened.push(pkg);
            }
        }
        let refs: Vec<&Package> = opened.iter().collect();
        let map_text = MapTextCatalog::load_from_packages(&refs, Some(cooked_dir));
        Self {
            subtitles,
            missions,
            map_text,
        }
    }

    /// Resolves the verbatim subtitle for a Wwise VO event name, or `None` when not found.
    pub fn subtitle_for_event(&self, event_name: &str) -> Option<&str> {
        self.subtitles.lookup(event_name)
    }

    /// Resolves a cooked mission title, falling back to `fallback` if unavailable.
    pub fn mission_title_or<'a>(&'a self, mission_key: &str, fallback: &'a str) -> &'a str {
        self.missions.mission_name(mission_key).unwrap_or(fallback)
    }

    /// Resolves a cooked objective `ProgressMessage`, falling back to `fallback` if unavailable.
    pub fn objective_text_or<'a>(
        &'a self,
        mission_key: &str,
        objective_key: &str,
        fallback: &'a str,
    ) -> &'a str {
        self.missions
            .objective_text(mission_key, objective_key)
            .unwrap_or(fallback)
    }

    /// Resolves a cooked `InteractionIconDefinition.Text` prompt, falling back to `fallback`.
    pub fn interaction_prompt_or<'a>(&'a self, icon_leaf: &str, fallback: &'a str) -> &'a str {
        self.map_text
            .interaction_prompt(icon_leaf)
            .unwrap_or(fallback)
    }

    /// Resolves a runtime boss display name from loaded map `AIPawnBalanceDefinition` exports.
    pub fn boss_display_name(&self, key: &str) -> Option<&str> {
        self.map_text.boss_display_name(key)
    }

    /// Resolves a runtime boss display name, falling back to `fallback` when unavailable.
    pub fn boss_display_name_or<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.map_text.boss_display_name_or(key, fallback)
    }
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let entry = pkg.object(exp).ok()?;
    if entry.class == 0 {
        return None;
    }
    let class_path = pkg.path_of(entry.class).ok()?;
    Some(class_path.rsplit('.').next().unwrap_or(&class_path).to_string())
}

fn strip_ai_class_prefix(leaf: &str) -> Option<&str> {
    leaf.strip_prefix("charclass_")
        .or_else(|| leaf.strip_prefix("characterclass_npc"))
        .or_else(|| leaf.strip_prefix("characterclass_"))
}

/// Extracts `(primary_display_name, transformed_names)` from an `AIPawnBalanceDefinition` property stream.
///
/// Prefers `PlayThroughs[0].DisplayName`, falling back to `PlayThroughs[0].Title` and then top-level
/// `DisplayName` / `Title`, while also collecting any non-empty `TransformedNames[*].TransformedName`.
fn pawn_balance_names(entries: &[props::PropEntry]) -> (Option<String>, Vec<String>) {
    let mut primary: Option<String> = None;
    let mut transformed: Vec<String> = Vec::new();

    for entry in entries {
        if entry.name.eq_ignore_ascii_case("PlayThroughs")
            && let PropValue::Array(elems) = &entry.value
        {
            for elem in elems {
                if let PropValue::Struct { fields, .. } = elem {
                    if primary.is_none() {
                        let cand = prop_string(fields, "DisplayName")
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| prop_string(fields, "Title").filter(|s| !s.trim().is_empty()));
                        if cand.is_some() {
                            primary = cand;
                        }
                    }
                    for field in fields {
                        if field.name.eq_ignore_ascii_case("TransformedNames")
                            && let PropValue::Array(tx_elems) = &field.value
                        {
                            for tx in tx_elems {
                                if let PropValue::Struct { fields: tx_fields, .. } = tx
                                    && let Some(tx_name) = prop_string(tx_fields, "TransformedName")
                                    && !tx_name.trim().is_empty()
                                    && !transformed.iter().any(|existing| existing.eq_ignore_ascii_case(&tx_name))
                                {
                                    transformed.push(tx_name);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if primary.is_none() {
        primary = prop_string(entries, "DisplayName")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| prop_string(entries, "Title").filter(|s| !s.trim().is_empty()));
    }

    (primary, transformed)
}

fn prop_string(entries: &[props::PropEntry], name: &str) -> Option<String> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Str(s) = &e.value
        {
            Some(s.clone())
        } else {
            None
        }
    })
}

fn prop_float(entries: &[props::PropEntry], name: &str) -> Option<f32> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Float(v) = e.value
            && v.is_finite()
        {
            Some(v)
        } else {
            None
        }
    })
}

fn prop_vec3(entries: &[props::PropEntry], name: &str) -> Option<[f32; 3]> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Struct { fields, .. } = &e.value
        {
            let x = prop_float(fields, "X")?;
            let y = prop_float(fields, "Y")?;
            let z = prop_float(fields, "Z")?;
            Some([x, y, z])
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder};

    #[test]
    fn parses_utf16le_and_utf8_int_subtitles_and_strips_bl2_markup() {
        let utf8_ini = "\
[vo_synth_01_live_bot]
bManualWordWrap=False
Subtitles[0]=(Text=\"Hello [place]Frost Ridge[-place]! \\\"Ready\\\" to roll?\",Time=0)
Subtitles[1]=(Text=\"Follow [npc]Bot[-npc] now.\",Time=2.5)
";
        // Encode as UTF-16-LE with BOM to match Borderlands 2 Windows `.int` files.
        let mut utf16_bytes = vec![0xFFu8, 0xFEu8];
        for unit in utf8_ini.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let parsed = IntFile::parse_bytes(&utf16_bytes);
        let mut subs = SubtitleCatalog::default();
        subs.ingest_int_file(&parsed);

        assert_eq!(
            subs.lookup("Ak_Play_VO_Synth_01_Live_Bot"),
            Some("Hello Frost Ridge! \"Ready\" to roll? Follow Bot now.")
        );
        assert_eq!(
            subs.lookup("Play_VO_Synth_01_Live_Bot"),
            Some("Hello Frost Ridge! \"Ready\" to roll? Follow Bot now.")
        );
        assert_eq!(subs.lookup("Ak_Play_VO_Missing"), None);

        // Plain `[E]` prompt brackets must never be stripped.
        assert_eq!(strip_bl2_text_markup("[E] SEARCH [item]LOCKER[-item]"), "[E] SEARCH LOCKER");
    }

    #[test]
    fn extracts_synthetic_mission_objective_prompt_item_and_discovery_area() {
        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_mission = b.add_import("Core", "Class", pkg_willow, "MissionDefinition");
        let cls_obj = b.add_import("Core", "Class", pkg_willow, "MissionObjectiveDefinition");
        let cls_icon = b.add_import("Core", "Class", pkg_willow, "InteractionIconDefinition");
        let cls_item = b.add_import("Core", "Class", pkg_willow, "MissionItemDefinition");
        let cls_disc = b.add_import("Core", "Class", pkg_willow, "WorldDiscoveryArea");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");

        let g_ep = b.add_export(cls_pkg, "GD_SynthEp", Vec::new());
        let mut m_pay = vec![0u8; 4];
        m_pay.extend(b.str_tag("MissionName", "Synth First Quest"));
        m_pay.extend(b.str_tag("MissionDescription", "Explore [place]Snow Basin[-place]."));
        m_pay.extend(b.none());
        let mut m_desc = Export::new(cls_mission, "M_Synth_Quest", m_pay);
        m_desc.outer = g_ep;
        let m_exp = b.add_export_with(m_desc);

        let mut o_pay = vec![0u8; 4];
        o_pay.extend(b.str_tag("ObjectiveName", "OpenBox"));
        o_pay.extend(b.str_tag("ProgressMessage", "Open synth box"));
        o_pay.extend(b.none());
        let mut o_desc = Export::new(cls_obj, "OpenBox", o_pay);
        o_desc.outer = m_exp;
        b.add_export_with(o_desc);

        let mut icon_pay = vec![0u8; 4];
        icon_pay.extend(b.str_tag("Text", "SEARCH SYNTH LOCKER"));
        icon_pay.extend(b.none());
        b.add_export(cls_icon, "Icon_Synth_Locker", icon_pay);

        let mut item_pay = vec![0u8; 4];
        item_pay.extend(b.str_tag("ItemName", "Bot Optic"));
        item_pay.extend(b.none());
        b.add_export(cls_item, "ID_BotOptic", item_pay);

        let world = b.add_export(cls_world, "TheWorld", Vec::new());
        let mut lvl_desc = Export::new(cls_level, "PersistentLevel", Vec::new());
        lvl_desc.outer = world;
        let level = b.add_export_with(lvl_desc);
        let mut vec_bytes = Vec::with_capacity(12);
        for c in [120.0f32, -40.0, 15.0] {
            vec_bytes.extend_from_slice(&c.to_le_bytes());
        }
        let mut disc_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        disc_pay.extend(b.str_tag("WorldAreaDisplayName", "Bot Igloo"));
        disc_pay.extend(b.struct_tag("Location", "Vector", &vec_bytes));
        disc_pay.extend(b.float_tag("DrawScale", 15.0));
        disc_pay.extend(b.none());
        let mut d_desc = Export::new(cls_disc, "WorldDiscoveryArea_1", disc_pay);
        d_desc.outer = level;
        b.add_export_with(d_desc);

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthLoc.upk"), "SynthLoc".to_string(), &raw)
            .expect("parse synthetic pkg");
        let missions = MissionTextCatalog::extract_from_package(&pkg);
        assert_eq!(missions.mission_name("M_Synth_Quest"), Some("Synth First Quest"));
        assert_eq!(
            missions.objective_text("M_Synth_Quest", "OpenBox"),
            Some("Open synth box")
        );

        let map_text = MapTextCatalog::load_from_packages(&[&pkg], None);
        assert_eq!(
            map_text.interaction_prompt("Icon_Synth_Locker"),
            Some("SEARCH SYNTH LOCKER")
        );
        assert_eq!(map_text.mission_item_name("ID_BotOptic"), Some("Bot Optic"));
        assert_eq!(map_text.discovery_areas.len(), 1);
        assert_eq!(map_text.discovery_areas[0].display_name, "Bot Igloo");
        assert_eq!(map_text.discovery_areas[0].location_uu, [120.0, -40.0, 15.0]);
    }

    #[test]
    fn extracts_synthetic_pawn_balance_boss_display_names_and_titlecard_textures() {
        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_pawn_bal = b.add_import("Core", "Class", pkg_willow, "AIPawnBalanceDefinition");
        let cls_tex2d = b.add_import("Core", "Class", pkg_engine, "Texture2D");

        // Synthetic boss with faction prefix: PawnBalance_Synth_FrostBeast -> "Synth Frost Beast".
        let mut pt_body = Vec::new();
        pt_body.extend(b.str_tag("DisplayName", "[enemy]Synth Frost Beast[-enemy]"));
        pt_body.extend(b.none());
        let mut pb_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        pb_pay.extend(b.array_tag("PlayThroughs", 1, &pt_body));
        pb_pay.extend(b.none());
        b.add_export(cls_pawn_bal, "PawnBalance_Synth_FrostBeast", pb_pay);

        // Synthetic short-named boss without faction prefix: PawnBalance_Blaze -> "Synth Pyro Boss".
        let mut pt2_body = Vec::new();
        pt2_body.extend(b.str_tag("DisplayName", "Synth Pyro Boss"));
        pt2_body.extend(b.none());
        let mut pb2_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        pb2_pay.extend(b.array_tag("PlayThroughs", 1, &pt2_body));
        pb2_pay.extend(b.none());
        b.add_export(cls_pawn_bal, "PawnBalance_Blaze", pb2_pay);

        // Synthetic titlecard texture under Prop_TitleCard_02.Textures.*.
        let g_tc = b.add_export(cls_pkg, "Prop_TitleCard_02", Vec::new());
        let mut g_tex_desc = Export::new(cls_pkg, "Textures", Vec::new());
        g_tex_desc.outer = g_tc;
        let g_tex = b.add_export_with(g_tex_desc);
        let mut tex_desc = Export::new(cls_tex2d, "Tex_TCNames_FrostBeast", Vec::new());
        tex_desc.outer = g_tex;
        b.add_export_with(tex_desc);

        // Unrelated Texture2D outside Prop_TitleCard_02.Textures must be ignored.
        b.add_export(cls_tex2d, "Tex_Unrelated_Crate", Vec::new());

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthBoss.upk"), "SynthBoss".to_string(), &raw)
            .expect("parse synthetic boss pkg");
        let map_text = MapTextCatalog::load_from_packages(&[&pkg], None);

        assert_eq!(
            map_text.boss_display_name("PawnBalance_Synth_FrostBeast"),
            Some("Synth Frost Beast")
        );
        assert_eq!(
            map_text.boss_display_name("synth_frost_beast"),
            Some("Synth Frost Beast")
        );
        assert_eq!(
            map_text.boss_display_name("frost_beast"),
            Some("Synth Frost Beast")
        );
        assert_eq!(
            map_text.boss_display_name("captain_blaze"),
            Some("Synth Pyro Boss")
        );
        assert_eq!(map_text.boss_display_name("unknown_boss"), None);
        assert_eq!(
            map_text.boss_display_name_or("unknown_boss", "SYNTH FALLBACK"),
            "SYNTH FALLBACK"
        );
        assert_eq!(
            map_text.titlecard_texture("Tex_TCNames_FrostBeast"),
            Some("Prop_TitleCard_02.Textures.Tex_TCNames_FrostBeast")
        );
        assert_eq!(map_text.titlecard_textures.len(), 1);

        let game_cat = GameTextCatalog {
            map_text,
            ..GameTextCatalog::default()
        };
        assert_eq!(
            game_cat.boss_display_name("frost_beast"),
            Some("Synth Frost Beast")
        );
        assert_eq!(
            game_cat.boss_display_name_or("frost_beast", "FALLBACK"),
            "Synth Frost Beast"
        );
        assert_eq!(
            game_cat.boss_display_name_or("missing_boss", "FALLBACK"),
            "FALLBACK"
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_loads_glacial_localization_subtitles_missions_prompts_and_areas() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let map_pkgs: Vec<PathBuf> = ["Glacial_P.upk", "Glacial_Dynamic.upk"]
            .into_iter()
            .filter_map(|f| install::resolve(&cooked, f).ok().flatten())
            .collect();
        let cat = GameTextCatalog::load_for_map(&cooked, &map_pkgs);
        eprintln!(
            "GameTextCatalog: {} subtitles, {} missions, {} prompts, {} discovery areas, {} items, {} stations, {} boss names, {} titlecard textures",
            cat.subtitles.len(),
            cat.missions.len(),
            cat.map_text.interaction_prompts.len(),
            cat.map_text.discovery_areas.len(),
            cat.map_text.mission_items.len(),
            cat.map_text.station_names.len(),
            cat.map_text.boss_display_names.len(),
            cat.map_text.titlecard_textures.len(),
        );
        assert!(cat.subtitles.len() > 100);
        assert!(cat.subtitle_for_event("Ak_Play_VO_Ep2_Pt1_01a_Live_Claptrap").is_some());
        assert!(cat.subtitle_for_event("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap").is_some());
        assert!(cat.subtitle_for_event("Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap").is_some());
        assert!(cat.subtitle_for_event("Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap").is_some());
        assert!(cat.subtitle_for_event("Ak_Play_VO_Ep2_Pt1_07a_Live_Claptrap").is_some());
        assert!(cat.missions.mission_name("M_Ep1_Champion").is_some());
        assert!(cat.missions.objective_text("M_Ep1_Champion", "OpenLocker").is_some());
        assert!(cat.missions.mission_name("M_Ep2_Henchman").is_some());
        assert!(cat.missions.objective_text("M_Ep2_Henchman", "Defend3").is_some());
        assert!(cat.missions.objective_text("M_Ep2_Henchman", "FindClaptrapsEye").is_some());
        assert!(cat.map_text.interaction_prompt("Icon_Ep2_OpenLocker").is_some());
        assert!(cat.map_text.mission_item_name("ID_ClaptrapsEye").is_some());
        assert!(cat.map_text.discovery_areas.len() >= 2);
        assert!(cat.boss_display_name("knuckle_dragger").is_some_and(|s| !s.is_empty()));
        assert!(cat.map_text.titlecard_textures.contains_key("tex_tcnames_knuckledragger"));
    }

    #[test]
    fn extracts_synthetic_title_fallback_transformed_duo_boss_and_npc_class_names() {
        let mut b = PackageBuilder::new_empty();
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_pawn_bal = b.add_import("Core", "Class", pkg_willow, "AIPawnBalanceDefinition");
        let cls_ai_class = b.add_import("Core", "Class", pkg_willow, "AIClassDefinition");
        let cls_dialog_name = b.add_import("Core", "Class", pkg_willow, "WillowDialogNameTag");

        // 1. WillowDialogNameTag lower-priority fallback (like Startup.upk) must be overridden by AIPawnBalanceDefinition.
        let mut dn_captain = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        dn_captain.extend(b.str_tag("CallerName", "Cinder"));
        dn_captain.extend(b.none());
        b.add_export(cls_dialog_name, "DialogName_Cinder", dn_captain);

        // 2. AIPawnBalanceDefinition using PlayThroughs[0].Title fallback when DisplayName is absent.
        let mut pt_title = Vec::new();
        pt_title.extend(b.str_tag("Title", "Admiral Cinder"));
        pt_title.extend(b.none());
        let mut pb_cinder = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        pb_cinder.extend(b.array_tag("PlayThroughs", 1, &pt_title));
        pb_cinder.extend(b.none());
        b.add_export(cls_pawn_bal, "PawnBalance_Cinder", pb_cinder);

        // 3. Synthetic paired duo boss: PawnBalance_Clang ("Bong") + PawnBalance_ClangClang ("Big Mortar", TransformedName="Clang").
        let mut pt_bong = Vec::new();
        pt_bong.extend(b.str_tag("DisplayName", "Bong"));
        pt_bong.extend(b.none());
        let mut pb_bong = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        pb_bong.extend(b.array_tag("PlayThroughs", 1, &pt_bong));
        pb_bong.extend(b.none());
        b.add_export(cls_pawn_bal, "PawnBalance_Clang", pb_bong);

        let mut tx_clang = Vec::new();
        tx_clang.extend(b.str_tag("TransformedName", "Clang"));
        tx_clang.extend(b.none());
        let mut pt_mortar = Vec::new();
        pt_mortar.extend(b.str_tag("DisplayName", "Big Mortar"));
        pt_mortar.extend(b.array_tag("TransformedNames", 1, &tx_clang));
        pt_mortar.extend(b.none());
        let mut pb_mortar = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        pb_mortar.extend(b.array_tag("PlayThroughs", 1, &pt_mortar));
        pb_mortar.extend(b.none());
        b.add_export(cls_pawn_bal, "PawnBalance_ClangClang", pb_mortar);

        // 4. Friendly NPC with AIClassDefinition.DefaultDisplayName (no AIPawnBalanceDefinition).
        let mut cls_npc = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        cls_npc.extend(b.str_tag("DefaultDisplayName", "Lord Sprocket"));
        cls_npc.extend(b.none());
        b.add_export(cls_ai_class, "CharClass_Sprocket", cls_npc);

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthShelf.upk"), "SynthShelf".to_string(), &raw)
            .expect("parse synthetic shelf pkg");
        let map_text = MapTextCatalog::load_from_packages(&[&pkg], None);

        // Title fallback works AND overrides earlier DialogNameTag ("Cinder" -> "Admiral Cinder").
        assert_eq!(map_text.boss_display_name("admiral_cinder"), Some("Admiral Cinder"));
        assert_eq!(map_text.boss_display_name("cinder"), Some("Admiral Cinder"));

        // Duo boss names resolve individually AND as composed pair.
        assert_eq!(map_text.boss_display_name("clang"), Some("Clang"));
        assert_eq!(map_text.boss_display_name("bong"), Some("Bong"));
        assert_eq!(map_text.boss_display_name("big_mortar"), Some("Big Mortar"));
        assert_eq!(map_text.boss_display_name("clang_bong"), Some("Clang Bong"));

        // Friendly NPC resolves via full normalized display name, class stem, and token match.
        assert_eq!(map_text.boss_display_name("lord_sprocket"), Some("Lord Sprocket"));
        assert_eq!(map_text.boss_display_name("sprocket"), Some("Lord Sprocket"));
        assert_eq!(map_text.boss_display_name("sir_sprocket"), Some("Lord Sprocket"));
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_loads_southern_shelf_missions_and_boss_display_names() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let map_pkgs: Vec<PathBuf> = ["SouthernShelf_P.upk", "SouthernShelf_Dynamic.upk"]
            .into_iter()
            .filter_map(|f| install::resolve(&cooked, f).ok().flatten())
            .collect();
        assert_eq!(map_pkgs.len(), 2, "expected both SouthernShelf_P.upk and SouthernShelf_Dynamic.upk");

        let cat = GameTextCatalog::load_for_map(&cooked, &map_pkgs);

        // Chapter 2 main missions from Startup.upk.
        for mission_key in ["M_Ep2a_MoreGuns", "M_Ep2b_Henchman", "M_Ep2c_Henchman"] {
            let title = cat
                .missions
                .mission_name(mission_key)
                .unwrap_or_else(|| panic!("missing mission title for {mission_key}"));
            assert!(!title.is_empty(), "empty mission title for {mission_key}");
        }
        assert!(cat.missions.objective_text("M_Ep2a_MoreGuns", "GiveEye").is_some());
        assert!(cat.missions.objective_text("M_Ep2b_Henchman", "FusePickedUp").is_some());
        assert!(cat.missions.objective_text("M_Ep2c_Henchman", "KillBoomBoom").is_some());
        assert!(cat.missions.objective_text("M_Ep2c_Henchman", "KillFlynt").is_some());

        // Dynamic runtime display names for Sir Hammerlock, Boom, Bewm, Boom Bewm, and Captain Flynt
        // extracted from SouthernShelf_Dynamic.upk + Startup.upk (zero hardcoded game strings).
        let hammerlock = cat
            .boss_display_name("sir_hammerlock")
            .expect("sir_hammerlock display name must resolve dynamically");
        let boom = cat
            .boss_display_name("boom")
            .expect("boom display name must resolve dynamically");
        let bewm = cat
            .boss_display_name("bewm")
            .expect("bewm display name must resolve dynamically");
        let boom_bewm = cat
            .boss_display_name("boom_bewm")
            .expect("boom_bewm display name must resolve dynamically");
        let flynt = cat
            .boss_display_name("captain_flynt")
            .expect("captain_flynt display name must resolve dynamically");

        for (label, val) in [
            ("sir_hammerlock", hammerlock),
            ("boom", boom),
            ("bewm", bewm),
            ("boom_bewm", boom_bewm),
            ("captain_flynt", flynt),
        ] {
            assert!(!val.is_empty(), "{label} resolved empty display name");
        }
        assert_ne!(boom, bewm, "boom and bewm must resolve distinct display names");
        assert_eq!(boom_bewm, format!("{boom} {bewm}"));
        assert_eq!(cat.boss_display_name("hammerlock"), Some(hammerlock));
        assert_eq!(cat.boss_display_name("flynt"), Some(flynt));

        // Southern Shelf discovery areas and Prop_TitleCard_02 texture exports.
        assert!(cat.map_text.discovery_areas.len() >= 3);
        assert!(cat.map_text.titlecard_textures.contains_key("tex_tcnames_sirhammerlock"));
        assert!(cat.map_text.titlecard_textures.contains_key("tex_tcnames_boomboom"));
        assert!(cat.map_text.titlecard_textures.contains_key("tex_tcnames_captainflint"));

        eprintln!(
            "SouthernShelf GameTextCatalog OK: {} missions, {} prompts, {} discovery areas, {} boss names, {} titlecard textures (hammerlock_len={}, boom_len={}, bewm_len={}, boom_bewm_len={}, flynt_len={})",
            cat.missions.len(),
            cat.map_text.interaction_prompts.len(),
            cat.map_text.discovery_areas.len(),
            cat.map_text.boss_display_names.len(),
            cat.map_text.titlecard_textures.len(),
            hammerlock.len(),
            boom.len(),
            bewm.len(),
            boom_bewm.len(),
            flynt.len(),
        );
    }
}
