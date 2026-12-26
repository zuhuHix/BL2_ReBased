//! Clean-room pure-Rust PC Borderlands 2 `.sav` (`WSG`) save file importer (lane
//! PHASE-C2-REAL-SAV-IMPORT).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Decodes a player's own PC Borderlands 2 `.sav` file into a [`Bl2SavSummary`] and converts it
//! into an OpenWillow [`PlayerSaveGame`] using only `ow_container::lzo` and the Rust standard
//! library (zero third-party crates, zero `unsafe`).
//!
//! ## Layered Container Format (Clean-Room)
//!
//! 1. **Outer envelope**: 20-byte FIPS 180-4 SHA-1 digest over `bytes[20..]`, followed by either:
//!    - an LZO1X-compressed outer body prefixed by a 4-byte big-endian `outer_uncompressed_size`,
//!    - an uncompressed length-prefixed `WSG` block (`[BE32 inner_size]["WSG"...]`), or
//!    - an uncompressed raw `WSG` block starting directly with `"WSG"`.
//! 2. **Inner `WSG` header & binary Huffman stream**:
//!    - optional 4-byte big-endian `inner_size` matching the remaining `WSG` bytes,
//!    - 3-byte ASCII magic `"WSG"`,
//!    - `version` (`u32`, expected `2`; little-endian on PC, big-endian on console — detected
//!      unambiguously from the version word),
//!    - `crc32` (`u32`, IEEE 802.3 CRC-32 of the Huffman-decoded protobuf payload),
//!    - `uncompressed_size` (`u32`, strictly capped at [`MAX_SAV_DECOMPRESSED_BYTES`] = 16 MiB),
//!    - MSB-first serialized binary Huffman tree (`0` = internal node with left/right children,
//!      `1` = 8-bit literal leaf; bounded to [`MAX_HUFFMAN_NODES`] nodes and [`MAX_HUFFMAN_DEPTH`]
//!      depth) followed by Huffman-encoded payload bits.
//! 3. **Protobuf payload (`WillowTwoPlayerSaveGame`, `UNVERIFIED`)**:
//!    - **UNVERIFIED**: all protobuf field-number mappings below are derived from public format
//!      documentation and have NOT yet been confirmed in a live `Borderlands2.exe` session.
//!    - Unknown fields with valid protobuf wire types (`0`, `1`, `2`, `5`) are skipped cleanly with
//!      strict slice bounds, recursion depth, and total field-count caps.

use std::collections::BTreeSet;
use std::env;
use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::campaign::{
    normalize_first_hour_map_stem, resolve_first_hour_map_from_station_or_map,
};
use crate::model::{
    MAX_AMMO_POOLS, MAX_LEVEL, MAX_MISSIONS, MAX_OBJECTIVES_PER_MISSION, MAX_SKILLS, MAX_STR_LEN,
    MAX_TELEPORTERS, MIN_LEVEL, PlayerSaveGame, SaveAmmoPool, SaveMissionRecord, SaveMissionStatus,
    SaveSkillAllocation, crc32_ieee,
};

/// Maximum permitted `.sav` file size read from disk (16 MiB).
pub const MAX_SAV_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum permitted decompressed size for both outer LZO1X and inner Huffman stages (16 MiB).
pub const MAX_SAV_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

/// Maximum number of nodes allowed in a serialized binary Huffman tree (a full 256-leaf tree has
/// at most 511 nodes; 513 provides a strict upper bound).
pub const MAX_HUFFMAN_NODES: usize = 513;

/// Maximum tree depth allowed when parsing or traversing a binary Huffman tree.
pub const MAX_HUFFMAN_DEPTH: usize = 64;

/// Maximum nested submessage depth allowed when scanning protobuf payloads.
pub const MAX_PROTO_DEPTH: usize = 16;

/// Maximum number of protobuf fields processed across a single `.sav` payload.
pub const MAX_PROTO_FIELDS: usize = 65_536;

/// Maximum number of entries collected for repeated currency slots.
const MAX_CURRENCY_SLOTS: usize = 64;

/// Maximum number of raw item/weapon summary entries collected from protobuf.
const MAX_SUMMARY_ITEMS: usize = 2048;

/// Length in bytes of the leading SHA-1 digest on PC `.sav` files.
const SHA1_LEN: usize = 20;

/// Three-byte `WSG` inner container magic.
pub const WSG_MAGIC: [u8; 3] = *b"WSG";

/// Expected `WSG` container version.
pub const WSG_VERSION: u32 = 2;

/// Minimum byte length of a `WSG` header (`"WSG"` + version + crc32 + uncompressed_size).
const WSG_HEADER_LEN: usize = 3 + 4 + 4 + 4;

/// Errors raised while reading, verifying, decompressing, or decoding a PC Borderlands 2 `.sav`.
#[non_exhaustive]
#[derive(Debug)]
pub enum SavImportError {
    /// Input file or declared decompressed length exceeded its strict safety cap.
    PayloadTooLarge {
        context: &'static str,
        size: usize,
        max: usize,
    },
    /// Input buffer ended before the required header or field could be read.
    UnexpectedEof { context: &'static str },
    /// Leading 20-byte SHA-1 digest did not match the remaining file bytes.
    DigestMismatch {
        expected: [u8; 20],
        actual: [u8; 20],
    },
    /// Outer LZO1X decompression failed.
    LzoDecompress(ow_container::lzo::LzoError),
    /// Big-endian `inner_size` prefix did not match the decompressed `WSG` slice length.
    InvalidInnerSize { declared: usize, actual: usize },
    /// Inner header did not start with `b"WSG"`.
    InvalidMagic { found: [u8; 3] },
    /// Inner `WSG` version word was neither little-endian `2` nor big-endian `2`.
    UnsupportedVersion { found_le: u32, found_be: u32 },
    /// Huffman-decoded protobuf bytes did not match the `WSG` IEEE CRC-32 header field.
    Crc32Mismatch { expected: u32, actual: u32 },
    /// Serialized binary Huffman tree exceeded [`MAX_HUFFMAN_NODES`].
    HuffmanNodeLimitExceeded { max_nodes: usize },
    /// Serialized binary Huffman tree exceeded [`MAX_HUFFMAN_DEPTH`].
    HuffmanDepthExceeded { max_depth: usize },
    /// Serialized binary Huffman tree or encoded symbol stream ended prematurely.
    HuffmanTruncated { context: &'static str },
    /// Protobuf wire framing, varint, recursion depth, or field limit violation.
    Protobuf {
        context: &'static str,
        reason: &'static str,
    },
    /// A protobuf text field contained invalid UTF-8 bytes.
    InvalidUtf8 { field: &'static str },
    /// Filesystem I/O failure while opening or reading a `.sav` file.
    Io {
        operation: &'static str,
        source: io::Error,
    },
}

impl fmt::Display for SavImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge { context, size, max } => {
                write!(f, "{context} size {size} exceeds limit {max}")
            }
            Self::UnexpectedEof { context } => {
                write!(f, "unexpected end of .sav buffer while reading {context}")
            }
            Self::DigestMismatch { expected, actual } => {
                write!(
                    f,
                    "outer SHA-1 digest mismatch: expected {}, got {}",
                    format_hex20(expected),
                    format_hex20(actual)
                )
            }
            Self::LzoDecompress(err) => write!(f, "outer LZO1X decompression failed: {err}"),
            Self::InvalidInnerSize { declared, actual } => {
                write!(
                    f,
                    "inner WSG size prefix {declared} does not match remaining {actual} bytes"
                )
            }
            Self::InvalidMagic { found } => {
                write!(f, "invalid WSG magic {found:?} (expected {WSG_MAGIC:?})")
            }
            Self::UnsupportedVersion { found_le, found_be } => {
                write!(
                    f,
                    "unsupported WSG version (le={found_le}, be={found_be}; expected {WSG_VERSION})"
                )
            }
            Self::Crc32Mismatch { expected, actual } => {
                write!(
                    f,
                    "WSG CRC-32 mismatch: expected {expected:#010x}, got {actual:#010x}"
                )
            }
            Self::HuffmanNodeLimitExceeded { max_nodes } => {
                write!(f, "Huffman tree exceeds maximum node count ({max_nodes})")
            }
            Self::HuffmanDepthExceeded { max_depth } => {
                write!(f, "Huffman tree exceeds maximum depth ({max_depth})")
            }
            Self::HuffmanTruncated { context } => {
                write!(f, "truncated Huffman bitstream while reading {context}")
            }
            Self::Protobuf { context, reason } => {
                write!(f, "malformed protobuf in {context}: {reason}")
            }
            Self::InvalidUtf8 { field } => {
                write!(f, "invalid UTF-8 in protobuf field '{field}'")
            }
            Self::Io { operation, source } => {
                write!(f, ".sav I/O error during {operation}: {source}")
            }
        }
    }
}

impl Error for SavImportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::LzoDecompress(err) => Some(err),
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn format_hex20(bytes: &[u8; 20]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(40);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0F)] as char);
    }
    out
}

/// Vault Hunter class classified from `WillowTwoPlayerSaveGame` field `1` (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CharacterClass {
    Siren,
    Soldier,
    Mercenary,
    Assassin,
    Mechromancer,
    Psycho,
    #[default]
    Unknown,
}

impl CharacterClass {
    /// Classify a UE3 `PlayerClassDefinition` path or class/display token into a
    /// [`CharacterClass`].
    pub fn from_player_class_path(path: &str) -> Self {
        let lower = path.trim().to_ascii_lowercase();
        if lower.contains("siren") || lower == "maya" {
            Self::Siren
        } else if lower.contains("soldier") || lower.contains("commando") || lower == "axton" {
            Self::Soldier
        } else if lower.contains("mercenary") || lower.contains("gunzerker") || lower == "salvador"
        {
            Self::Mercenary
        } else if lower.contains("assassin") || lower == "zero" || lower == "zer0" {
            Self::Assassin
        } else if lower.contains("mechromancer") || lower.contains("tulip") || lower == "gaige" {
            Self::Mechromancer
        } else if lower.contains("psycho") || lower.contains("lilac") || lower == "krieg" {
            Self::Psycho
        } else {
            Self::Unknown
        }
    }

    /// Lowercase canonical key for this class.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Siren => "siren",
            Self::Soldier => "soldier",
            Self::Mercenary => "mercenary",
            Self::Assassin => "assassin",
            Self::Mechromancer => "mechromancer",
            Self::Psycho => "psycho",
            Self::Unknown => "unknown",
        }
    }
}

/// Decoded `skill_data` entry (protobuf field `8`, `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bl2SkillEntry {
    /// UE3 skill definition path (submessage field `1`, `UNVERIFIED`).
    pub skill_path: String,
    /// Invested skill grade (submessage field `2`, `UNVERIFIED`).
    pub grade: i32,
}

/// Decoded `resource_data` ammo/resource pool entry (protobuf field `13`, `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bl2ResourceEntry {
    /// Resource definition object path (submessage field `1`, `UNVERIFIED`).
    pub resource: String,
    /// Resource pool definition object path (submessage field `2`, `UNVERIFIED`).
    pub pool: String,
    /// Current pool amount (submessage field `3`, `UNVERIFIED`).
    pub amount: f32,
    /// Black Market SDU upgrade level (submessage field `4`, `UNVERIFIED`).
    pub upgrade_level: u32,
}

/// Summary of one raw `item_data` record (protobuf field `15`, `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bl2ItemEntrySummary {
    /// Byte length of the opaque item serial blob (submessage field `1`, `UNVERIFIED`).
    pub serial_len: usize,
    /// Item quantity (submessage field `2`, `UNVERIFIED`).
    pub quantity: u32,
    /// Whether the item is currently equipped (submessage field `3`, `UNVERIFIED`).
    pub equipped: bool,
    /// Favorite / trash mark value (submessage field `4`, `UNVERIFIED`).
    pub mark: u32,
}

/// Summary of one raw `weapon_data` record (protobuf field `16`, `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bl2WeaponEntrySummary {
    /// Byte length of the opaque weapon serial blob (submessage field `1`, `UNVERIFIED`).
    pub serial_len: usize,
    /// Quick-slot index (`0` = backpack, `1..=4` = equipped slot; submessage field `2`, `UNVERIFIED`).
    pub quick_slot: u32,
    /// Convenience flag: `quick_slot > 0`.
    pub equipped: bool,
    /// Favorite / trash mark value (submessage field `3`, `UNVERIFIED`).
    pub mark: u32,
}

/// One mission status entry inside a playthrough (protobuf field `18.3`, `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bl2MissionEntry {
    /// Mission definition object path (submessage field `1`, `UNVERIFIED`).
    pub mission_name: String,
    /// Raw status integer (submessage field `2`, `UNVERIFIED`: 0=NotStarted, 1=Active,
    /// 2=RequiredObjectivesComplete, 3=ReadyToTurnIn, 4=Complete, 5=Failed).
    pub status: u32,
    /// Per-objective progress counters (submessage field `3`, `UNVERIFIED`).
    pub objectives_progress: Vec<i32>,
}

/// Mission playthrough container (protobuf field `18`, `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bl2MissionPlaythrough {
    /// Zero-based playthrough index (submessage field `1`, `UNVERIFIED`).
    pub playthrough_number: u32,
    /// Currently tracked mission definition path (submessage field `2`, `UNVERIFIED`).
    pub active_mission: String,
    /// All decoded mission entries in this playthrough (submessage field `3`, `UNVERIFIED`).
    pub missions: Vec<Bl2MissionEntry>,
    /// Mission names whose status is active / ready-to-turn-in (`1 | 2 | 3`).
    pub active_missions: Vec<String>,
    /// Mission names whose status is complete (`4`).
    pub completed_missions: Vec<String>,
}

/// Structured summary decoded from a PC Borderlands 2 `.sav` (`WSG` v2) file.
///
/// **Verification note**: Container framing (SHA-1, LZO1X, WSG magic/CRC-32, binary Huffman tree)
/// follows the public container specification; all `WillowTwoPlayerSaveGame` protobuf field-number
/// mappings are **`UNVERIFIED`** until confirmed against a live `Borderlands2.exe` session.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Bl2SavSummary {
    /// Whether the outer container was LZO1X-compressed (`true`) or stored uncompressed (`false`).
    pub outer_lzo_compressed: bool,
    /// Inner `WSG` format version (expected `2`).
    pub wsg_version: u32,
    /// Verified IEEE CRC-32 of the Huffman-decoded protobuf payload.
    pub payload_crc32: u32,
    /// Byte length of the Huffman-decoded protobuf payload.
    pub payload_uncompressed_size: usize,
    /// Field `1` (`UNVERIFIED`): UE3 `PlayerClassDefinition` path.
    pub player_class: String,
    /// Classified Vault Hunter class derived from `player_class`.
    pub character_class: CharacterClass,
    /// Field `2` (`UNVERIFIED`): experience level clamped to `1..=80`.
    pub exp_level: u32,
    /// Field `3` (`UNVERIFIED`): experience points.
    pub exp_points: u32,
    /// Field `4` (`UNVERIFIED`): unspent general skill points.
    pub general_skill_points: u32,
    /// Field `6` (`UNVERIFIED`): raw currency slots (`[0]=money`, `[1]=eridium`,
    /// `[2]=seraph_crystals`, `[3]=torgue_tokens`).
    pub currency_on_hand: Vec<u32>,
    /// Convenience currency `[0]`.
    pub money: u32,
    /// Convenience currency `[1]`.
    pub eridium: u32,
    /// Convenience currency `[2]`.
    pub seraph_crystals: u32,
    /// Convenience currency `[3]`.
    pub torgue_tokens: u32,
    /// Field `7` (`UNVERIFIED`): highest completed playthrough count.
    pub playthroughs_completed: u32,
    /// Field `8` (`UNVERIFIED`): skill tree allocations.
    pub skill_data: Vec<Bl2SkillEntry>,
    /// Field `13` (`UNVERIFIED`): resource / ammo pool entries.
    pub resource_data: Vec<Bl2ResourceEntry>,
    /// Field `15` (`UNVERIFIED`): backpack & equipped non-weapon item entries.
    pub items: Vec<Bl2ItemEntrySummary>,
    /// Total count of `item_data` entries (field `15`).
    pub item_count: usize,
    /// Number of `item_data` entries marked equipped.
    pub equipped_item_count: usize,
    /// Field `16` (`UNVERIFIED`): backpack & quick-slot weapon entries.
    pub weapons: Vec<Bl2WeaponEntrySummary>,
    /// Total count of `weapon_data` entries (field `16`).
    pub weapon_count: usize,
    /// Number of `weapon_data` entries assigned to a quick-slot (`quick_slot > 0`).
    pub equipped_weapon_count: usize,
    /// Field `18` (`UNVERIFIED`): mission playthrough lists.
    pub mission_playthroughs: Vec<Bl2MissionPlaythrough>,
    /// Field `19.1` (`UNVERIFIED`): character display name from UI preferences.
    pub character_name: String,
    /// Field `20` (`UNVERIFIED`): save game slot ID.
    pub save_game_id: u32,
    /// Field `21` (`UNVERIFIED`): last selected overpower level / plot mission slot.
    pub last_overpower_choice: u32,
    /// Field `23` (`UNVERIFIED`): visited fast-travel station identifiers.
    pub visited_teleporters: Vec<String>,
    /// Field `24` (`UNVERIFIED`): last traveled fast-travel station / map name.
    pub last_traveled_teleporter: String,
    /// Field `29` (`UNVERIFIED`): total play time in seconds.
    pub total_play_time_seconds: u32,
    /// Count of top-level protobuf fields skipped because they are outside this summary subset.
    pub skipped_unknown_fields: usize,
}

impl Default for Bl2SavSummary {
    fn default() -> Self {
        Self {
            outer_lzo_compressed: false,
            wsg_version: WSG_VERSION,
            payload_crc32: 0,
            payload_uncompressed_size: 0,
            player_class: String::new(),
            character_class: CharacterClass::Unknown,
            exp_level: MIN_LEVEL,
            exp_points: 0,
            general_skill_points: 0,
            currency_on_hand: Vec::new(),
            money: 0,
            eridium: 0,
            seraph_crystals: 0,
            torgue_tokens: 0,
            playthroughs_completed: 0,
            skill_data: Vec::new(),
            resource_data: Vec::new(),
            items: Vec::new(),
            item_count: 0,
            equipped_item_count: 0,
            weapons: Vec::new(),
            weapon_count: 0,
            equipped_weapon_count: 0,
            mission_playthroughs: Vec::new(),
            character_name: String::new(),
            save_game_id: 0,
            last_overpower_choice: 0,
            visited_teleporters: Vec::new(),
            last_traveled_teleporter: String::new(),
            total_play_time_seconds: 0,
            skipped_unknown_fields: 0,
        }
    }
}

impl Bl2SavSummary {
    /// Resolve this `.sav` summary's active location to a canonical first-hour persistent map stem
    /// (`"Glacial_P"`, `"SouthernShelf_P"`, `"Ice_P"`, or `"Sanctuary_P"`) when identifiable from
    /// `last_traveled_teleporter`, `visited_teleporters`, or a fresh Lv 1 Normal-mode opening save
    /// (`UNVERIFIED` host stand-in).
    pub fn resolved_first_hour_map_name(&self) -> Option<&'static str> {
        if let Some(map) = resolve_first_hour_map_from_station_or_map(&self.last_traveled_teleporter)
        {
            return Some(map);
        }
        let trimmed = self.last_traveled_teleporter.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            if let Some(last_known) = self
                .visited_teleporters
                .iter()
                .rev()
                .find_map(|station| resolve_first_hour_map_from_station_or_map(station))
            {
                return Some(last_known);
            }
            if self.exp_level <= MIN_LEVEL && self.playthroughs_completed == 0 {
                return Some("Glacial_P");
            }
        }
        None
    }

    /// Convert this decoded `.sav` summary into a validated, normalized OpenWillow
    /// [`PlayerSaveGame`] (`UNVERIFIED` field mapping).
    pub fn to_player_save_game(&self) -> PlayerSaveGame {
        let mut save = PlayerSaveGame::new(self.save_game_id);

        save.character.character_class = truncate_utf8(self.player_class.trim(), MAX_STR_LEN);
        save.character.character_name = truncate_utf8(self.character_name.trim(), MAX_STR_LEN);
        save.character.level = self.exp_level.clamp(MIN_LEVEL, MAX_LEVEL);
        save.character.experience = i64::from(self.exp_points);
        save.character.skill_points_unspent = self.general_skill_points;

        save.wallet.money = self.money;
        save.wallet.eridium = self.eridium;
        save.wallet.seraph_crystals = self.seraph_crystals;
        save.wallet.torgue_tokens = self.torgue_tokens;

        for entry in self
            .resource_data
            .iter()
            .filter(|e| !e.pool.trim().is_empty() || !e.resource.trim().is_empty())
            .take(MAX_AMMO_POOLS)
        {
            let raw_key = if !entry.pool.trim().is_empty() {
                entry.pool.trim()
            } else {
                entry.resource.trim()
            };
            let pool_key = truncate_utf8(raw_key, MAX_STR_LEN);
            let current = float_amount_to_u32(entry.amount);
            let sdu_level = entry.upgrade_level.min(u32::from(u8::MAX)) as u8;
            // Preserve current amount through `normalize_for_load()` since the `.sav` resource
            // entry stores current amount and SDU level rather than an explicit cap.
            save.ammo_pools
                .push(SaveAmmoPool::new(pool_key, current, current, sdu_level));
        }

        for skill in self
            .skill_data
            .iter()
            .filter(|s| !s.skill_path.trim().is_empty())
            .take(MAX_SKILLS)
        {
            let path = truncate_utf8(skill.skill_path.trim(), MAX_STR_LEN);
            let grade = skill.grade.clamp(0, i32::from(u8::MAX)) as u8;
            save.skills.push(SaveSkillAllocation::new(path, grade));
        }

        if let Some(pt) = self.select_primary_mission_playthrough() {
            let active_trimmed = pt.active_mission.trim();
            for m in pt
                .missions
                .iter()
                .filter(|m| !m.mission_name.trim().is_empty())
                .take(MAX_MISSIONS)
            {
                let mut rec = SaveMissionRecord::default();
                let mission_name = m.mission_name.trim();
                rec.mission_path = truncate_utf8(mission_name, MAX_STR_LEN);
                rec.status = map_mission_status(m.status);
                rec.objective_progress = m
                    .objectives_progress
                    .iter()
                    .copied()
                    .take(MAX_OBJECTIVES_PER_MISSION)
                    .collect();
                rec.active_tracked =
                    !active_trimmed.is_empty() && active_trimmed.eq_ignore_ascii_case(mission_name);
                save.missions.push(rec);
            }
        }

        let raw_station = self.last_traveled_teleporter.trim();
        let last_station = if raw_station.is_empty() || raw_station.eq_ignore_ascii_case("none") {
            String::new()
        } else {
            truncate_utf8(raw_station, MAX_STR_LEN)
        };
        save.world.last_map_name = if let Some(canonical_map) = self.resolved_first_hour_map_name()
        {
            canonical_map.to_owned()
        } else {
            normalize_first_hour_map_stem(&last_station)
        };
        save.world.last_travel_station = last_station;
        save.world.visited_teleporters = self
            .visited_teleporters
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
            .take(MAX_TELEPORTERS)
            .map(|s| truncate_utf8(s, MAX_STR_LEN))
            .collect();
        save.world.playthrough_index = self.playthroughs_completed.min(u32::from(u8::MAX)) as u8;
        save.world.play_time_seconds = f64::from(self.total_play_time_seconds);

        save.normalize_for_load();
        save
    }

    fn select_primary_mission_playthrough(&self) -> Option<&Bl2MissionPlaythrough> {
        if self.mission_playthroughs.is_empty() {
            return None;
        }
        self.mission_playthroughs
            .iter()
            .find(|pt| pt.playthrough_number == self.playthroughs_completed)
            .or_else(|| self.mission_playthroughs.last())
    }
}

fn map_mission_status(raw: u32) -> SaveMissionStatus {
    match raw {
        1 | 2 => SaveMissionStatus::Active,
        3 => SaveMissionStatus::ReadyToTurnIn,
        4 => SaveMissionStatus::Complete,
        _ => SaveMissionStatus::NotStarted,
    }
}

fn float_amount_to_u32(val: f32) -> u32 {
    if !val.is_finite() || val <= 0.0 {
        0
    } else if val >= u32::MAX as f32 {
        u32::MAX
    } else {
        val as u32
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

// =================================================================================================
// Pure-Rust FIPS 180-4 SHA-1
// =================================================================================================

/// Compute the standard FIPS 180-4 / RFC 3174 SHA-1 20-byte digest of `data`.
///
/// Pure Rust, zero heap allocation, zero `unsafe`.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];

    let mut chunks = data.chunks_exact(64);
    for block in &mut chunks {
        sha1_compress(&mut h, block);
    }

    let rem = chunks.remainder();
    let mut tail = [0u8; 128];
    tail[..rem.len()].copy_from_slice(rem);
    tail[rem.len()] = 0x80;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let total_tail_len = if rem.len() < 56 { 64 } else { 128 };
    tail[total_tail_len - 8..total_tail_len].copy_from_slice(&bit_len.to_be_bytes());

    sha1_compress(&mut h, &tail[..64]);
    if total_tail_len == 128 {
        sha1_compress(&mut h, &tail[64..128]);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha1_compress(h: &mut [u32; 5], block: &[u8]) {
    let mut w = [0u32; 80];
    for i in 0..16 {
        let base = i * 4;
        w[i] = u32::from_be_bytes([
            block[base],
            block[base + 1],
            block[base + 2],
            block[base + 3],
        ]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }

    let mut a = h[0];
    let mut b = h[1];
    let mut c = h[2];
    let mut d = h[3];
    let mut e = h[4];

    for (i, &wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
            _ => (b ^ c ^ d, 0xCA62_C1D6u32),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(wi);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }

    h[0] = h[0].wrapping_add(a);
    h[1] = h[1].wrapping_add(b);
    h[2] = h[2].wrapping_add(c);
    h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e);
}

// =================================================================================================
// Inner WSG Container + Binary Huffman Tree Decoder
// =================================================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WsgEndian {
    Little,
    Big,
}

impl WsgEndian {
    fn read_u32(self, bytes: [u8; 4]) -> u32 {
        match self {
            Self::Little => u32::from_le_bytes(bytes),
            Self::Big => u32::from_be_bytes(bytes),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum HuffmanNode {
    Internal { left: u16, right: u16 },
    Leaf(u8),
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_offset: u8, // 0..8, MSB-first (0 = bit 7, 7 = bit 0)
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_offset: 0,
        }
    }

    fn read_bit(&mut self, context: &'static str) -> Result<bool, SavImportError> {
        let &byte = self
            .data
            .get(self.byte_pos)
            .ok_or(SavImportError::HuffmanTruncated { context })?;
        let bit = ((byte >> (7 - self.bit_offset)) & 1) != 0;
        self.bit_offset += 1;
        if self.bit_offset == 8 {
            self.bit_offset = 0;
            self.byte_pos += 1;
        }
        Ok(bit)
    }

    fn read_u8(&mut self, context: &'static str) -> Result<u8, SavImportError> {
        let mut val = 0u8;
        for _ in 0..8 {
            val = (val << 1) | u8::from(self.read_bit(context)?);
        }
        Ok(val)
    }
}

fn parse_huffman_tree(
    bits: &mut BitReader<'_>,
    nodes: &mut Vec<HuffmanNode>,
    depth: usize,
) -> Result<u16, SavImportError> {
    if depth > MAX_HUFFMAN_DEPTH {
        return Err(SavImportError::HuffmanDepthExceeded {
            max_depth: MAX_HUFFMAN_DEPTH,
        });
    }
    if nodes.len() >= MAX_HUFFMAN_NODES {
        return Err(SavImportError::HuffmanNodeLimitExceeded {
            max_nodes: MAX_HUFFMAN_NODES,
        });
    }

    let is_leaf = bits.read_bit("Huffman tree node tag")?;
    let idx = u16::try_from(nodes.len()).map_err(|_| SavImportError::HuffmanNodeLimitExceeded {
        max_nodes: MAX_HUFFMAN_NODES,
    })?;
    if is_leaf {
        let literal = bits.read_u8("Huffman leaf literal")?;
        nodes.push(HuffmanNode::Leaf(literal));
        Ok(idx)
    } else {
        nodes.push(HuffmanNode::Internal { left: 0, right: 0 });
        let next_depth = depth.saturating_add(1);
        let left = parse_huffman_tree(bits, nodes, next_depth)?;
        let right = parse_huffman_tree(bits, nodes, next_depth)?;
        let slot = nodes
            .get_mut(usize::from(idx))
            .ok_or(SavImportError::HuffmanTruncated {
                context: "Huffman internal node slot",
            })?;
        *slot = HuffmanNode::Internal { left, right };
        Ok(idx)
    }
}

fn decode_huffman_stream(
    encoded: &[u8],
    uncompressed_size: usize,
) -> Result<Vec<u8>, SavImportError> {
    if uncompressed_size > MAX_SAV_DECOMPRESSED_BYTES {
        return Err(SavImportError::PayloadTooLarge {
            context: "WSG Huffman uncompressed payload",
            size: uncompressed_size,
            max: MAX_SAV_DECOMPRESSED_BYTES,
        });
    }
    if uncompressed_size == 0 {
        return Ok(Vec::new());
    }

    let mut bits = BitReader::new(encoded);
    let mut nodes = Vec::with_capacity(64);
    let root = parse_huffman_tree(&mut bits, &mut nodes, 0)?;

    // Cap initial allocation so a truncated malicious stream declaring 16 MiB cannot force a
    // 16 MiB upfront allocation before failing on the first missing bit.
    let mut out = Vec::with_capacity(uncompressed_size.min(64 * 1024));
    for _ in 0..uncompressed_size {
        let mut cur = root;
        let mut steps = 0usize;
        loop {
            let node = nodes
                .get(usize::from(cur))
                .copied()
                .ok_or(SavImportError::HuffmanTruncated {
                    context: "Huffman node index",
                })?;
            match node {
                HuffmanNode::Leaf(byte) => {
                    out.push(byte);
                    break;
                }
                HuffmanNode::Internal { left, right } => {
                    steps = steps.saturating_add(1);
                    if steps > MAX_HUFFMAN_DEPTH {
                        return Err(SavImportError::HuffmanDepthExceeded {
                            max_depth: MAX_HUFFMAN_DEPTH,
                        });
                    }
                    let bit = bits.read_bit("Huffman symbol bit")?;
                    cur = if bit { right } else { left };
                }
            }
        }
    }
    Ok(out)
}

struct DecodedWsg {
    wsg_version: u32,
    crc32: u32,
    protobuf_payload: Vec<u8>,
}

fn decode_wsg_block(wsg_slice: &[u8], has_inner_size_prefix: bool) -> Result<DecodedWsg, SavImportError> {
    let body = if has_inner_size_prefix {
        if wsg_slice.len() < 4 {
            return Err(SavImportError::UnexpectedEof {
                context: "inner WSG size prefix",
            });
        }
        let declared_u32 =
            u32::from_be_bytes([wsg_slice[0], wsg_slice[1], wsg_slice[2], wsg_slice[3]]);
        let declared = usize::try_from(declared_u32).map_err(|_| SavImportError::PayloadTooLarge {
            context: "inner WSG size prefix",
            size: usize::MAX,
            max: MAX_SAV_DECOMPRESSED_BYTES,
        })?;
        let rest = &wsg_slice[4..];
        if declared != rest.len() {
            return Err(SavImportError::InvalidInnerSize {
                declared,
                actual: rest.len(),
            });
        }
        rest
    } else {
        wsg_slice
    };

    if body.len() < 3 {
        return Err(SavImportError::UnexpectedEof {
            context: "WSG magic",
        });
    }
    let magic = [body[0], body[1], body[2]];
    if magic != WSG_MAGIC {
        return Err(SavImportError::InvalidMagic { found: magic });
    }
    if body.len() < WSG_HEADER_LEN {
        return Err(SavImportError::UnexpectedEof {
            context: "WSG header",
        });
    }

    let ver_bytes = [body[3], body[4], body[5], body[6]];
    let ver_le = u32::from_le_bytes(ver_bytes);
    let ver_be = u32::from_be_bytes(ver_bytes);
    let endian = if ver_le == WSG_VERSION {
        WsgEndian::Little
    } else if ver_be == WSG_VERSION {
        WsgEndian::Big
    } else {
        return Err(SavImportError::UnsupportedVersion {
            found_le: ver_le,
            found_be: ver_be,
        });
    };

    let expected_crc32 = endian.read_u32([body[7], body[8], body[9], body[10]]);
    let uncompressed_size_u32 = endian.read_u32([body[11], body[12], body[13], body[14]]);
    let uncompressed_size =
        usize::try_from(uncompressed_size_u32).map_err(|_| SavImportError::PayloadTooLarge {
            context: "WSG uncompressed_size",
            size: usize::MAX,
            max: MAX_SAV_DECOMPRESSED_BYTES,
        })?;
    if uncompressed_size > MAX_SAV_DECOMPRESSED_BYTES {
        return Err(SavImportError::PayloadTooLarge {
            context: "WSG uncompressed_size",
            size: uncompressed_size,
            max: MAX_SAV_DECOMPRESSED_BYTES,
        });
    }

    let huffman_bytes = &body[WSG_HEADER_LEN..];
    let protobuf_payload = decode_huffman_stream(huffman_bytes, uncompressed_size)?;

    let actual_crc32 = crc32_ieee(&protobuf_payload);
    if actual_crc32 != expected_crc32 {
        return Err(SavImportError::Crc32Mismatch {
            expected: expected_crc32,
            actual: actual_crc32,
        });
    }

    Ok(DecodedWsg {
        wsg_version: WSG_VERSION,
        crc32: actual_crc32,
        protobuf_payload,
    })
}

// =================================================================================================
// Minimal Bounded Protobuf Wire Reader (WillowTwoPlayerSaveGame, UNVERIFIED)
// =================================================================================================

#[derive(Debug, Clone, Copy)]
enum WireValue<'a> {
    Varint(u64),
    Fixed64,
    Bytes(&'a [u8]),
    Fixed32([u8; 4]),
}

struct ProtoReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ProtoReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn read_varint(&mut self, context: &'static str) -> Result<u64, SavImportError> {
        let mut result = 0u64;
        let mut shift = 0u32;
        for byte_idx in 0..10 {
            let &byte = self.data.get(self.pos).ok_or(SavImportError::Protobuf {
                context,
                reason: "truncated varint",
            })?;
            self.pos += 1;
            if byte_idx == 9 && byte > 1 {
                return Err(SavImportError::Protobuf {
                    context,
                    reason: "varint overflow (> 64 bits)",
                });
            }
            result |= u64::from(byte & 0x7F) << shift;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(SavImportError::Protobuf {
            context,
            reason: "unterminated varint (> 10 bytes)",
        })
    }

    fn read_exact<const N: usize>(
        &mut self,
        context: &'static str,
    ) -> Result<[u8; N], SavImportError> {
        let end = self.pos.checked_add(N).ok_or(SavImportError::Protobuf {
            context,
            reason: "offset overflow",
        })?;
        if end > self.data.len() {
            return Err(SavImportError::Protobuf {
                context,
                reason: "truncated fixed-width field",
            });
        }
        let mut buf = [0u8; N];
        buf.copy_from_slice(&self.data[self.pos..end]);
        self.pos = end;
        Ok(buf)
    }

    fn read_bytes(&mut self, context: &'static str) -> Result<&'a [u8], SavImportError> {
        let raw_len = self.read_varint(context)?;
        let len = usize::try_from(raw_len).map_err(|_| SavImportError::Protobuf {
            context,
            reason: "length-delimited size exceeds usize",
        })?;
        let end = self.pos.checked_add(len).ok_or(SavImportError::Protobuf {
            context,
            reason: "length-delimited offset overflow",
        })?;
        if end > self.data.len() {
            return Err(SavImportError::Protobuf {
                context,
                reason: "truncated length-delimited field",
            });
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn next_field(
        &mut self,
        context: &'static str,
        field_budget: &mut usize,
    ) -> Result<Option<(u32, WireValue<'a>)>, SavImportError> {
        if self.is_eof() {
            return Ok(None);
        }
        if *field_budget == 0 {
            return Err(SavImportError::Protobuf {
                context,
                reason: "maximum field count exceeded",
            });
        }
        *field_budget -= 1;

        let tag = self.read_varint(context)?;
        let wire_type = (tag & 0x07) as u8;
        let field_num_u64 = tag >> 3;
        if field_num_u64 == 0 || field_num_u64 > u64::from(u32::MAX) {
            return Err(SavImportError::Protobuf {
                context,
                reason: "invalid protobuf field number",
            });
        }
        let field_num = field_num_u64 as u32;

        let value = match wire_type {
            0 => WireValue::Varint(self.read_varint(context)?),
            1 => {
                let _ = self.read_exact::<8>(context)?;
                WireValue::Fixed64
            }
            2 => WireValue::Bytes(self.read_bytes(context)?),
            5 => WireValue::Fixed32(self.read_exact::<4>(context)?),
            _ => {
                return Err(SavImportError::Protobuf {
                    context,
                    reason: "unsupported protobuf wire type",
                });
            }
        };
        Ok(Some((field_num, value)))
    }
}

fn check_depth(depth: usize, context: &'static str) -> Result<(), SavImportError> {
    if depth > MAX_PROTO_DEPTH {
        return Err(SavImportError::Protobuf {
            context,
            reason: "maximum protobuf nesting depth exceeded",
        });
    }
    Ok(())
}

fn decode_utf8_field(bytes: &[u8], field: &'static str) -> Result<String, SavImportError> {
    // Strip trailing NUL bytes that UE3/BL2 occasionally leaves in C-string protobuf fields, then
    // validate UTF-8 and drop any embedded ASCII control characters so untrusted saves cannot
    // smuggle NUL/CR/LF bytes downstream.
    let trimmed = match bytes.iter().rposition(|&b| b != 0) {
        Some(last) => &bytes[..=last],
        None => &[],
    };
    let text = std::str::from_utf8(trimmed).map_err(|_| SavImportError::InvalidUtf8 { field })?;
    if text.chars().any(char::is_control) {
        Ok(text.chars().filter(|c| !c.is_control()).collect())
    } else {
        Ok(text.to_owned())
    }
}

fn varint_to_u32_clamped(v: u64) -> u32 {
    // Handles both unsigned u32 varints and sign-extended 64-bit two's-complement negative int32s
    // (clamped safely to 0).
    let signed = v as i64;
    if signed < 0 {
        0
    } else if signed > i64::from(u32::MAX) {
        u32::MAX
    } else {
        signed as u32
    }
}

fn varint_to_i32_clamped(v: u64) -> i32 {
    let signed = v as i64;
    signed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Parse a `WillowTwoPlayerSaveGame` protobuf message (`UNVERIFIED` field-number mappings).
fn parse_willow_save_protobuf(
    payload: &[u8],
    summary: &mut Bl2SavSummary,
) -> Result<(), SavImportError> {
    let mut reader = ProtoReader::new(payload);
    let mut field_budget = MAX_PROTO_FIELDS;
    let mut saw_exp_level = false;

    while let Some((field_num, value)) =
        reader.next_field("WillowTwoPlayerSaveGame", &mut field_budget)?
    {
        match (field_num, value) {
            // Field 1 (UNVERIFIED): player_class (string)
            (1, WireValue::Bytes(raw)) => {
                summary.player_class = decode_utf8_field(raw, "player_class")?;
                summary.character_class =
                    CharacterClass::from_player_class_path(&summary.player_class);
            }
            // Field 2 (UNVERIFIED): exp_level (varint, clamped 1..=80)
            (2, WireValue::Varint(v)) => {
                summary.exp_level = varint_to_u32_clamped(v).clamp(MIN_LEVEL, MAX_LEVEL);
                saw_exp_level = true;
            }
            // Field 3 (UNVERIFIED): exp_points (varint)
            (3, WireValue::Varint(v)) => {
                summary.exp_points = varint_to_u32_clamped(v);
            }
            // Field 4 (UNVERIFIED): general_skill_points (varint)
            (4, WireValue::Varint(v)) => {
                summary.general_skill_points = varint_to_u32_clamped(v);
            }
            // Field 6 (UNVERIFIED): currency_on_hand (unpacked repeated varint)
            (6, WireValue::Varint(v)) => {
                if summary.currency_on_hand.len() < MAX_CURRENCY_SLOTS {
                    summary.currency_on_hand.push(varint_to_u32_clamped(v));
                }
            }
            // Field 6 (UNVERIFIED): currency_on_hand (packed repeated varints)
            (6, WireValue::Bytes(raw)) => {
                let mut packed = ProtoReader::new(raw);
                while !packed.is_eof() && summary.currency_on_hand.len() < MAX_CURRENCY_SLOTS {
                    let v = packed.read_varint("currency_on_hand")?;
                    summary.currency_on_hand.push(varint_to_u32_clamped(v));
                }
            }
            // Field 7 (UNVERIFIED): playthroughs_completed (varint)
            (7, WireValue::Varint(v)) => {
                summary.playthroughs_completed = varint_to_u32_clamped(v);
            }
            // Field 8 (UNVERIFIED): skill_data (repeated submessage)
            (8, WireValue::Bytes(raw)) => {
                if summary.skill_data.len() < MAX_SKILLS {
                    let entry = parse_skill_entry(raw, 1, &mut field_budget)?;
                    summary.skill_data.push(entry);
                }
            }
            // Field 13 (UNVERIFIED): resource_data (repeated submessage)
            (13, WireValue::Bytes(raw)) => {
                if summary.resource_data.len() < MAX_AMMO_POOLS {
                    let entry = parse_resource_entry(raw, 1, &mut field_budget)?;
                    summary.resource_data.push(entry);
                }
            }
            // Field 15 (UNVERIFIED): item_data (repeated submessage)
            (15, WireValue::Bytes(raw)) => {
                let entry = parse_item_entry(raw, 1, &mut field_budget)?;
                summary.item_count = summary.item_count.saturating_add(1);
                if entry.equipped {
                    summary.equipped_item_count = summary.equipped_item_count.saturating_add(1);
                }
                if summary.items.len() < MAX_SUMMARY_ITEMS {
                    summary.items.push(entry);
                }
            }
            // Field 16 (UNVERIFIED): weapon_data (repeated submessage)
            (16, WireValue::Bytes(raw)) => {
                let entry = parse_weapon_entry(raw, 1, &mut field_budget)?;
                summary.weapon_count = summary.weapon_count.saturating_add(1);
                if entry.equipped {
                    summary.equipped_weapon_count =
                        summary.equipped_weapon_count.saturating_add(1);
                }
                if summary.weapons.len() < MAX_SUMMARY_ITEMS {
                    summary.weapons.push(entry);
                }
            }
            // Field 18 (UNVERIFIED): mission_playthroughs (repeated submessage)
            (18, WireValue::Bytes(raw)) => {
                if summary.mission_playthroughs.len() < 16 {
                    let pt = parse_mission_playthrough(raw, 1, &mut field_budget)?;
                    summary.mission_playthroughs.push(pt);
                }
            }
            // Field 19 (UNVERIFIED): ui_preferences (submessage, field 1 = character display name)
            (19, WireValue::Bytes(raw)) => {
                if let Some(name) = parse_ui_preferences_name(raw, 1, &mut field_budget)? {
                    summary.character_name = name;
                }
            }
            // Field 20 (UNVERIFIED): save_game_id (varint)
            (20, WireValue::Varint(v)) => {
                summary.save_game_id = varint_to_u32_clamped(v);
            }
            // Field 21 (UNVERIFIED): last_overpower_choice (varint)
            (21, WireValue::Varint(v)) => {
                summary.last_overpower_choice = varint_to_u32_clamped(v);
            }
            // Field 23 (UNVERIFIED): visited_teleporters (repeated string)
            (23, WireValue::Bytes(raw)) => {
                if summary.visited_teleporters.len() < MAX_TELEPORTERS {
                    let station = decode_utf8_field(raw, "visited_teleporters")?;
                    let clean = station.trim();
                    if !clean.is_empty()
                        && !clean.eq_ignore_ascii_case("none")
                        && !summary
                            .visited_teleporters
                            .iter()
                            .any(|existing| existing.eq_ignore_ascii_case(clean))
                    {
                        summary.visited_teleporters.push(clean.to_owned());
                    }
                }
            }
            // Field 24 (UNVERIFIED): last_traveled_teleporter (string)
            (24, WireValue::Bytes(raw)) => {
                let decoded = decode_utf8_field(raw, "last_traveled_teleporter")?;
                let clean = decoded.trim();
                summary.last_traveled_teleporter =
                    if clean.is_empty() || clean.eq_ignore_ascii_case("none") {
                        String::new()
                    } else {
                        clean.to_owned()
                    };
            }
            // Field 29 (UNVERIFIED): total_play_time (varint seconds)
            (29, WireValue::Varint(v)) => {
                summary.total_play_time_seconds = varint_to_u32_clamped(v);
            }
            _ => {
                summary.skipped_unknown_fields = summary.skipped_unknown_fields.saturating_add(1);
            }
        }
    }

    if !saw_exp_level {
        summary.exp_level = MIN_LEVEL;
    }

    summary.money = summary.currency_on_hand.first().copied().unwrap_or(0);
    summary.eridium = summary.currency_on_hand.get(1).copied().unwrap_or(0);
    summary.seraph_crystals = summary.currency_on_hand.get(2).copied().unwrap_or(0);
    summary.torgue_tokens = summary.currency_on_hand.get(3).copied().unwrap_or(0);

    Ok(())
}

fn parse_skill_entry(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Bl2SkillEntry, SavImportError> {
    check_depth(depth, "skill_data")?;
    let mut r = ProtoReader::new(raw);
    let mut entry = Bl2SkillEntry::default();
    while let Some((num, val)) = r.next_field("skill_data", field_budget)? {
        match (num, val) {
            (1, WireValue::Bytes(b)) => {
                entry.skill_path = decode_utf8_field(b, "skill_data.skill_path")?;
            }
            (2, WireValue::Varint(v)) => {
                entry.grade = varint_to_i32_clamped(v);
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn parse_resource_entry(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Bl2ResourceEntry, SavImportError> {
    check_depth(depth, "resource_data")?;
    let mut r = ProtoReader::new(raw);
    let mut entry = Bl2ResourceEntry::default();
    while let Some((num, val)) = r.next_field("resource_data", field_budget)? {
        match (num, val) {
            (1, WireValue::Bytes(b)) => {
                entry.resource = decode_utf8_field(b, "resource_data.resource")?;
            }
            (2, WireValue::Bytes(b)) => {
                entry.pool = decode_utf8_field(b, "resource_data.pool")?;
            }
            (3, WireValue::Fixed32(b)) => {
                let raw = f32::from_le_bytes(b);
                entry.amount = if raw.is_finite() && raw > 0.0 {
                    raw
                } else {
                    0.0
                };
            }
            (3, WireValue::Varint(v)) => {
                entry.amount = varint_to_u32_clamped(v) as f32;
            }
            (4, WireValue::Varint(v)) => {
                entry.upgrade_level = varint_to_u32_clamped(v);
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn parse_item_entry(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Bl2ItemEntrySummary, SavImportError> {
    check_depth(depth, "item_data")?;
    let mut r = ProtoReader::new(raw);
    let mut entry = Bl2ItemEntrySummary::default();
    while let Some((num, val)) = r.next_field("item_data", field_budget)? {
        match (num, val) {
            (1, WireValue::Bytes(b)) => {
                entry.serial_len = b.len();
            }
            (2, WireValue::Varint(v)) => {
                entry.quantity = varint_to_u32_clamped(v);
            }
            (3, WireValue::Varint(v)) => {
                entry.equipped = v != 0;
            }
            (4, WireValue::Varint(v)) => {
                entry.mark = varint_to_u32_clamped(v);
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn parse_weapon_entry(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Bl2WeaponEntrySummary, SavImportError> {
    check_depth(depth, "weapon_data")?;
    let mut r = ProtoReader::new(raw);
    let mut entry = Bl2WeaponEntrySummary::default();
    while let Some((num, val)) = r.next_field("weapon_data", field_budget)? {
        match (num, val) {
            (1, WireValue::Bytes(b)) => {
                entry.serial_len = b.len();
            }
            (2, WireValue::Varint(v)) => {
                let slot = varint_to_u32_clamped(v);
                entry.quick_slot = slot;
                entry.equipped = slot > 0;
            }
            (3, WireValue::Varint(v)) => {
                entry.mark = varint_to_u32_clamped(v);
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn parse_mission_playthrough(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Bl2MissionPlaythrough, SavImportError> {
    check_depth(depth, "mission_playthroughs")?;
    let mut r = ProtoReader::new(raw);
    let mut pt = Bl2MissionPlaythrough::default();
    while let Some((num, val)) = r.next_field("mission_playthroughs", field_budget)? {
        match (num, val) {
            (1, WireValue::Varint(v)) => {
                pt.playthrough_number = varint_to_u32_clamped(v);
            }
            (2, WireValue::Bytes(b)) => {
                pt.active_mission = decode_utf8_field(b, "mission_playthroughs.active_mission")?;
            }
            (3, WireValue::Bytes(b)) => {
                if pt.missions.len() < MAX_MISSIONS {
                    let mission = parse_mission_entry(b, depth + 1, field_budget)?;
                    if !mission.mission_name.is_empty() {
                        match mission.status {
                            1 | 2 | 3 => pt.active_missions.push(mission.mission_name.clone()),
                            4 => pt.completed_missions.push(mission.mission_name.clone()),
                            _ => {}
                        }
                    }
                    pt.missions.push(mission);
                }
            }
            _ => {}
        }
    }
    Ok(pt)
}

fn parse_mission_entry(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Bl2MissionEntry, SavImportError> {
    check_depth(depth, "mission_data")?;
    let mut r = ProtoReader::new(raw);
    let mut entry = Bl2MissionEntry::default();
    while let Some((num, val)) = r.next_field("mission_data", field_budget)? {
        match (num, val) {
            (1, WireValue::Bytes(b)) => {
                entry.mission_name = decode_utf8_field(b, "mission_data.mission_name")?;
            }
            (2, WireValue::Varint(v)) => {
                entry.status = varint_to_u32_clamped(v);
            }
            (3, WireValue::Varint(v)) => {
                if entry.objectives_progress.len() < MAX_OBJECTIVES_PER_MISSION {
                    entry.objectives_progress.push(varint_to_i32_clamped(v));
                }
            }
            (3, WireValue::Bytes(b)) => {
                let mut packed = ProtoReader::new(b);
                while !packed.is_eof()
                    && entry.objectives_progress.len() < MAX_OBJECTIVES_PER_MISSION
                {
                    let v = packed.read_varint("mission_data.objectives_progress")?;
                    entry.objectives_progress.push(varint_to_i32_clamped(v));
                }
            }
            _ => {}
        }
    }
    Ok(entry)
}

fn parse_ui_preferences_name(
    raw: &[u8],
    depth: usize,
    field_budget: &mut usize,
) -> Result<Option<String>, SavImportError> {
    check_depth(depth, "ui_preferences")?;
    let mut r = ProtoReader::new(raw);
    let mut name = None;
    while let Some((num, val)) = r.next_field("ui_preferences", field_budget)? {
        if let (1, WireValue::Bytes(b)) = (num, val) {
            name = Some(decode_utf8_field(b, "ui_preferences.character_name")?);
        }
    }
    Ok(name)
}

// =================================================================================================
// Public Import & Discovery API
// =================================================================================================

/// Parse a PC Borderlands 2 `.sav` byte buffer into a [`Bl2SavSummary`].
///
/// Verifies the outer 20-byte SHA-1 digest, handles both LZO1X-compressed outer bodies and
/// uncompressed `WSG` fallbacks, decodes the `WSG` v2 header + binary Huffman bitstream, verifies
/// the IEEE CRC-32 of the decompressed protobuf payload, and extracts core
/// `WillowTwoPlayerSaveGame` (`UNVERIFIED`) fields.
pub fn parse_bl2_sav_bytes(bytes: &[u8]) -> Result<Bl2SavSummary, SavImportError> {
    if bytes.len() > MAX_SAV_FILE_BYTES {
        return Err(SavImportError::PayloadTooLarge {
            context: ".sav input buffer",
            size: bytes.len(),
            max: MAX_SAV_FILE_BYTES,
        });
    }
    if bytes.len() <= SHA1_LEN {
        return Err(SavImportError::UnexpectedEof {
            context: "outer SHA-1 digest and body",
        });
    }

    let mut expected_sha1 = [0u8; SHA1_LEN];
    expected_sha1.copy_from_slice(&bytes[..SHA1_LEN]);
    let body = &bytes[SHA1_LEN..];
    let actual_sha1 = sha1(body);
    if actual_sha1 != expected_sha1 {
        return Err(SavImportError::DigestMismatch {
            expected: expected_sha1,
            actual: actual_sha1,
        });
    }

    let (outer_lzo_compressed, decoded_wsg) = if body.starts_with(&WSG_MAGIC) {
        // Uncompressed raw WSG fallback (no 4-byte inner_size prefix).
        (false, decode_wsg_block(body, false)?)
    } else if body.len() >= 7
        && body.get(4..7) == Some(&WSG_MAGIC)
        && usize::try_from(u32::from_be_bytes([body[0], body[1], body[2], body[3]])).ok()
            == Some(body.len().saturating_sub(4))
    {
        // Uncompressed length-prefixed WSG fallback.
        (false, decode_wsg_block(body, true)?)
    } else {
        // Standard PC BL2 `.sav`: 4-byte BE uncompressed length + LZO1X stream.
        if body.len() < 4 {
            return Err(SavImportError::UnexpectedEof {
                context: "outer LZO uncompressed size",
            });
        }
        let outer_uncompressed_size_u32 =
            u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let outer_uncompressed_size = usize::try_from(outer_uncompressed_size_u32).map_err(
            |_| SavImportError::PayloadTooLarge {
                context: "outer LZO uncompressed size",
                size: usize::MAX,
                max: MAX_SAV_DECOMPRESSED_BYTES,
            },
        )?;
        if outer_uncompressed_size > MAX_SAV_DECOMPRESSED_BYTES {
            return Err(SavImportError::PayloadTooLarge {
                context: "outer LZO uncompressed size",
                size: outer_uncompressed_size,
                max: MAX_SAV_DECOMPRESSED_BYTES,
            });
        }
        let lzo_stream = &body[4..];
        let inner = ow_container::lzo::decompress(lzo_stream, outer_uncompressed_size)
            .map_err(SavImportError::LzoDecompress)?;
        let wsg = if inner.starts_with(&WSG_MAGIC) {
            decode_wsg_block(&inner, false)?
        } else {
            decode_wsg_block(&inner, true)?
        };
        (true, wsg)
    };

    let mut summary = Bl2SavSummary {
        outer_lzo_compressed,
        wsg_version: decoded_wsg.wsg_version,
        payload_crc32: decoded_wsg.crc32,
        payload_uncompressed_size: decoded_wsg.protobuf_payload.len(),
        ..Bl2SavSummary::default()
    };
    parse_willow_save_protobuf(&decoded_wsg.protobuf_payload, &mut summary)?;
    Ok(summary)
}

/// Read and import a PC Borderlands 2 `.sav` file from disk into a `(PlayerSaveGame, Bl2SavSummary)`.
///
/// Reads at most `MAX_SAV_FILE_BYTES + 1` bytes so oversized files are refused before allocating
/// unbounded memory.
pub fn import_bl2_sav_file(path: &Path) -> Result<(PlayerSaveGame, Bl2SavSummary), SavImportError> {
    let file = File::open(path).map_err(|source| SavImportError::Io {
        operation: "open .sav file",
        source,
    })?;
    let meta = file.metadata().map_err(|source| SavImportError::Io {
        operation: "stat .sav file",
        source,
    })?;
    if !meta.is_file() {
        return Err(SavImportError::Io {
            operation: "stat .sav file",
            source: io::Error::new(io::ErrorKind::InvalidInput, "path is not a regular file"),
        });
    }
    if meta.len() > MAX_SAV_FILE_BYTES as u64 {
        return Err(SavImportError::PayloadTooLarge {
            context: ".sav file on disk",
            size: usize::try_from(meta.len()).unwrap_or(usize::MAX),
            max: MAX_SAV_FILE_BYTES,
        });
    }
    let cap = usize::try_from(meta.len())
        .unwrap_or(MAX_SAV_FILE_BYTES)
        .min(MAX_SAV_FILE_BYTES);
    let mut limited = file.take((MAX_SAV_FILE_BYTES as u64).saturating_add(1));
    let mut bytes = Vec::with_capacity(cap);
    limited
        .read_to_end(&mut bytes)
        .map_err(|source| SavImportError::Io {
            operation: "read .sav file",
            source,
        })?;
    if bytes.len() > MAX_SAV_FILE_BYTES {
        return Err(SavImportError::PayloadTooLarge {
            context: ".sav file on disk",
            size: bytes.len(),
            max: MAX_SAV_FILE_BYTES,
        });
    }

    let summary = parse_bl2_sav_bytes(&bytes)?;
    let save = summary.to_player_save_game();
    Ok((save, summary))
}

/// Non-destructively discover Borderlands 2 `Save*.sav` paths inside a caller-supplied directory
/// (scanning `root` and immediate SteamID subdirectories, max depth 1).
///
/// Only inspects directory entries; never opens, reads, or modifies any save file.
pub fn discover_bl2_saves_in_dir(root: &Path) -> Vec<PathBuf> {
    discover_bl2_saves_under(&[root.to_path_buf()])
}

/// Non-destructively discover Borderlands 2 `Save*.sav` paths in explicitly configured
/// (`OW_BL2_SAVE_DIR`) or native Linux/macOS `SaveData` locations, if present at runtime.
///
/// Deliberately avoids scanning the player's Documents config tree so `ow-save` never names or
/// touches the game's player config directory (`NATIVE_LOGIN_URL_CONFIG_INPUT.md` census).
/// Pass an explicit path via `--import-bl2-save` or `OW_BL2_SAVE_DIR` / [`discover_bl2_saves_in_dir`]
/// to import saves from any other folder.
///
/// Only inspects directory entries; never opens, reads, or modifies any save file.
pub fn discover_installed_bl2_saves() -> Vec<PathBuf> {
    let mut roots = Vec::new();

    if let Some(explicit) = env::var_os("OW_BL2_SAVE_DIR").filter(|v| !v.is_empty()) {
        roots.push(PathBuf::from(explicit));
    }

    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        roots.push(
            PathBuf::from(xdg)
                .join("aspyr-media")
                .join("borderlands 2")
                .join("willowgame")
                .join("savedata"),
        );
    }

    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let home = PathBuf::from(home);
        // Linux native (Aspyr)
        roots.push(
            home.join(".local")
                .join("share")
                .join("aspyr-media")
                .join("borderlands 2")
                .join("willowgame")
                .join("savedata"),
        );
        // macOS standard location
        roots.push(
            home.join("Library")
                .join("Application Support")
                .join("Borderlands 2")
                .join("WillowGame")
                .join("SaveData"),
        );
    }

    discover_bl2_saves_under(&roots)
}

fn discover_bl2_saves_under(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Ok(sub_entries) = fs::read_dir(&path) {
                    for sub in sub_entries.flatten() {
                        let sub_path = sub.path();
                        if is_bl2_save_filename(&sub_path) {
                            found.insert(sub_path);
                        }
                    }
                }
            } else if is_bl2_save_filename(&path) {
                found.insert(path);
            }
        }
    }
    found.into_iter().collect()
}

fn is_bl2_save_filename(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower.starts_with("save") && lower.ends_with(".sav")
}

// =================================================================================================
// Synthetic Unit Tests (100% Programmatically Generated Fixtures — AGENTS.md Rule 1 & Rule 9)
// =================================================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    // --- Synthetic BitWriter & Huffman Encoder ---------------------------------------------------

    struct BitWriter {
        out: Vec<u8>,
        cur: u8,
        bits_used: u8,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                out: Vec::new(),
                cur: 0,
                bits_used: 0,
            }
        }

        fn push_bit(&mut self, bit: bool) {
            self.cur = (self.cur << 1) | u8::from(bit);
            self.bits_used += 1;
            if self.bits_used == 8 {
                self.out.push(self.cur);
                self.cur = 0;
                self.bits_used = 0;
            }
        }

        fn push_u8(&mut self, byte: u8) {
            for shift in (0..8).rev() {
                self.push_bit(((byte >> shift) & 1) != 0);
            }
        }

        fn finish(mut self) -> Vec<u8> {
            if self.bits_used > 0 {
                self.cur <<= 8 - self.bits_used;
                self.out.push(self.cur);
            }
            self.out
        }
    }

    #[derive(Debug, Clone)]
    enum EncNode {
        Leaf(u8),
        Internal(Box<EncNode>, Box<EncNode>),
    }

    fn build_huffman_tree(data: &[u8]) -> EncNode {
        let mut freq = [0usize; 256];
        for &b in data {
            freq[usize::from(b)] += 1;
        }

        let mut nodes: Vec<EncNode> = Vec::new();
        let mut heap: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::new();
        for (byte, &count) in freq.iter().enumerate() {
            if count > 0 {
                let id = nodes.len();
                nodes.push(EncNode::Leaf(byte as u8));
                heap.push(Reverse((count, id)));
            }
        }
        if heap.is_empty() {
            return EncNode::Leaf(0);
        }
        while heap.len() > 1 {
            let Reverse((f_a, id_a)) = heap.pop().expect("first node");
            let Reverse((f_b, id_b)) = heap.pop().expect("second node");
            let left = nodes[id_a].clone();
            let right = nodes[id_b].clone();
            let id = nodes.len();
            nodes.push(EncNode::Internal(Box::new(left), Box::new(right)));
            heap.push(Reverse((f_a + f_b, id)));
        }
        let Reverse((_, root_id)) = heap.pop().expect("root node");
        nodes[root_id].clone()
    }

    fn serialize_huffman_tree(node: &EncNode, writer: &mut BitWriter) {
        match node {
            EncNode::Leaf(byte) => {
                writer.push_bit(true);
                writer.push_u8(*byte);
            }
            EncNode::Internal(left, right) => {
                writer.push_bit(false);
                serialize_huffman_tree(left, writer);
                serialize_huffman_tree(right, writer);
            }
        }
    }

    fn build_code_table(node: &EncNode, prefix: &mut Vec<bool>, table: &mut [Vec<bool>; 256]) {
        match node {
            EncNode::Leaf(byte) => {
                table[usize::from(*byte)] = prefix.clone();
            }
            EncNode::Internal(left, right) => {
                prefix.push(false);
                build_code_table(left, prefix, table);
                prefix.pop();
                prefix.push(true);
                build_code_table(right, prefix, table);
                prefix.pop();
            }
        }
    }

    fn encode_huffman(payload: &[u8]) -> Vec<u8> {
        if payload.is_empty() {
            return Vec::new();
        }
        let tree = build_huffman_tree(payload);
        let mut writer = BitWriter::new();
        serialize_huffman_tree(&tree, &mut writer);
        let mut table: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
        let mut prefix = Vec::new();
        build_code_table(&tree, &mut prefix, &mut table);
        for &b in payload {
            for &bit in &table[usize::from(b)] {
                writer.push_bit(bit);
            }
        }
        writer.finish()
    }

    /// Minimal valid LZO1X literal-only compressor for synthetic `.sav` tests.
    fn encode_lzo1x_literal_stream(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 16);
        if data.is_empty() {
            // Immediate EOS marker.
        } else if data.len() <= 238 {
            out.push((17 + data.len()) as u8);
            out.extend_from_slice(data);
        } else {
            let rest = data.len() - 19;
            out.push(0x00);
            out.extend(std::iter::repeat_n(0u8, rest / 255));
            out.push((rest % 255) as u8 + 1);
            out.extend_from_slice(data);
        }
        out.extend_from_slice(&[0x11, 0x00, 0x00]);
        out
    }

    /// Encode a synthetic WSG + Huffman + CRC32 + optional LZO1X + SHA1 `.sav` blob.
    fn encode_synthetic_wsg_sav(
        protobuf_payload: &[u8],
        wsg_endian: WsgEndian,
        compress_outer_lzo: bool,
        include_inner_size_when_uncompressed: bool,
    ) -> Vec<u8> {
        let crc = crc32_ieee(protobuf_payload);
        let huffman = encode_huffman(protobuf_payload);

        let write_u32 = |buf: &mut Vec<u8>, v: u32| match wsg_endian {
            WsgEndian::Little => buf.extend_from_slice(&v.to_le_bytes()),
            WsgEndian::Big => buf.extend_from_slice(&v.to_be_bytes()),
        };

        let mut wsg_block = Vec::with_capacity(WSG_HEADER_LEN + huffman.len());
        wsg_block.extend_from_slice(&WSG_MAGIC);
        write_u32(&mut wsg_block, WSG_VERSION);
        write_u32(&mut wsg_block, crc);
        write_u32(&mut wsg_block, protobuf_payload.len() as u32);
        wsg_block.extend_from_slice(&huffman);

        let outer_body = if compress_outer_lzo {
            let mut inner_framed = Vec::with_capacity(4 + wsg_block.len());
            inner_framed.extend_from_slice(&(wsg_block.len() as u32).to_be_bytes());
            inner_framed.extend_from_slice(&wsg_block);

            let lzo = encode_lzo1x_literal_stream(&inner_framed);
            let mut body = Vec::with_capacity(4 + lzo.len());
            body.extend_from_slice(&(inner_framed.len() as u32).to_be_bytes());
            body.extend_from_slice(&lzo);
            body
        } else if include_inner_size_when_uncompressed {
            let mut body = Vec::with_capacity(4 + wsg_block.len());
            body.extend_from_slice(&(wsg_block.len() as u32).to_be_bytes());
            body.extend_from_slice(&wsg_block);
            body
        } else {
            wsg_block
        };

        let digest = sha1(&outer_body);
        let mut sav = Vec::with_capacity(SHA1_LEN + outer_body.len());
        sav.extend_from_slice(&digest);
        sav.extend_from_slice(&outer_body);
        sav
    }

    // --- Synthetic Protobuf Wire Builders --------------------------------------------------------

    fn pb_write_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let mut byte = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if v == 0 {
                break;
            }
        }
    }

    fn pb_tag(out: &mut Vec<u8>, field_num: u32, wire_type: u8) {
        pb_write_varint(out, (u64::from(field_num) << 3) | u64::from(wire_type));
    }

    fn pb_varint(out: &mut Vec<u8>, field_num: u32, value: u64) {
        pb_tag(out, field_num, 0);
        pb_write_varint(out, value);
    }

    fn pb_bytes(out: &mut Vec<u8>, field_num: u32, data: &[u8]) {
        pb_tag(out, field_num, 2);
        pb_write_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    fn pb_string(out: &mut Vec<u8>, field_num: u32, text: &str) {
        pb_bytes(out, field_num, text.as_bytes());
    }

    fn pb_fixed32_f32(out: &mut Vec<u8>, field_num: u32, value: f32) {
        pb_tag(out, field_num, 5);
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn build_synthetic_protobuf_payload(packed_currency: bool) -> Vec<u8> {
        let mut pb = Vec::new();
        // Field 1: player_class
        pb_string(&mut pb, 1, "GD_Siren.Character.CharClass_Siren");
        // Field 2: exp_level
        pb_varint(&mut pb, 2, 42);
        // Field 3: exp_points
        pb_varint(&mut pb, 3, 2_150_400);
        // Field 4: general_skill_points
        pb_varint(&mut pb, 4, 3);
        // Field 6: currency_on_hand [money, eridium, seraph, torgue]
        if packed_currency {
            let mut packed = Vec::new();
            pb_write_varint(&mut packed, 987_654);
            pb_write_varint(&mut packed, 123);
            pb_write_varint(&mut packed, 45);
            pb_write_varint(&mut packed, 678);
            pb_bytes(&mut pb, 6, &packed);
        } else {
            pb_varint(&mut pb, 6, 987_654);
            pb_varint(&mut pb, 6, 123);
            pb_varint(&mut pb, 6, 45);
            pb_varint(&mut pb, 6, 678);
        }
        // Field 7: playthroughs_completed
        pb_varint(&mut pb, 7, 1);

        // Field 8: skill_data (two synthetic skills)
        for (path, grade) in [
            ("Synth_Siren.Skills.ActionSkill_Phaselock", 1u64),
            ("Synth_Siren.Skills.Motion_Ward", 5u64),
        ] {
            let mut sub = Vec::new();
            pb_string(&mut sub, 1, path);
            pb_varint(&mut sub, 2, grade);
            pb_bytes(&mut pb, 8, &sub);
        }

        // Field 13: resource_data (synthetic ammo pool)
        {
            let mut sub = Vec::new();
            pb_string(&mut sub, 1, "Synth_Resources.Ammo_Smg");
            pb_string(&mut sub, 2, "Synth_Pools.Ammo_Smg_Pool");
            pb_fixed32_f32(&mut sub, 3, 540.0);
            pb_varint(&mut sub, 4, 4);
            pb_bytes(&mut pb, 13, &sub);
        }

        // Field 15: item_data (2 items, 1 equipped)
        for (serial, qty, eq, mark) in [
            (&[0xAA, 0xBB, 0xCC][..], 1u64, 1u64, 2u64),
            (&[0x11, 0x22][..], 1u64, 0u64, 0u64),
        ] {
            let mut sub = Vec::new();
            pb_bytes(&mut sub, 1, serial);
            pb_varint(&mut sub, 2, qty);
            pb_varint(&mut sub, 3, eq);
            pb_varint(&mut sub, 4, mark);
            pb_bytes(&mut pb, 15, &sub);
        }

        // Field 16: weapon_data (3 weapons, 2 equipped in slots 1 and 2)
        for (serial, slot, mark) in [
            (&[0x01, 0x02, 0x03, 0x04][..], 1u64, 2u64),
            (&[0x05, 0x06, 0x07][..], 2u64, 0u64),
            (&[0x08, 0x09][..], 0u64, 1u64),
        ] {
            let mut sub = Vec::new();
            pb_bytes(&mut sub, 1, serial);
            pb_varint(&mut sub, 2, slot);
            pb_varint(&mut sub, 3, mark);
            pb_bytes(&mut pb, 16, &sub);
        }

        // Field 18: mission_playthroughs (playthrough 1 with 1 complete + 1 active mission)
        {
            let mut m_done = Vec::new();
            pb_string(&mut m_done, 1, "Synth_Missions.M_Opening");
            pb_varint(&mut m_done, 2, 4); // Complete
            pb_varint(&mut m_done, 3, 1);

            let mut m_active = Vec::new();
            pb_string(&mut m_active, 1, "Synth_Missions.M_SanctuaryRange");
            pb_varint(&mut m_active, 2, 1); // Active
            pb_varint(&mut m_active, 3, 2);
            pb_varint(&mut m_active, 3, 0);

            let mut pt = Vec::new();
            pb_varint(&mut pt, 1, 1);
            pb_string(&mut pt, 2, "Synth_Missions.M_SanctuaryRange");
            pb_bytes(&mut pt, 3, &m_done);
            pb_bytes(&mut pt, 3, &m_active);
            pb_bytes(&mut pb, 18, &pt);
        }

        // Field 19: ui_preferences (character display name with trailing NUL to test trimming)
        {
            let mut ui = Vec::new();
            pb_bytes(&mut ui, 1, b"SynthMaya\0");
            pb_bytes(&mut pb, 19, &ui);
        }

        // Field 20: save_game_id, Field 21: last_overpower_choice
        pb_varint(&mut pb, 20, 7);
        pb_varint(&mut pb, 21, 3);

        // Field 23: visited_teleporters
        pb_string(&mut pb, 23, "SynthStation_Glacier");
        pb_string(&mut pb, 23, "SynthStation_Sanctuary");

        // Field 24: last_traveled_teleporter
        pb_string(&mut pb, 24, "SynthStation_Sanctuary");

        // Field 29: total_play_time
        pb_varint(&mut pb, 29, 14_425);

        // Unknown fields (fixed64, fixed32, varint, bytes) that must be skipped cleanly
        pb_tag(&mut pb, 99, 1);
        pb.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        pb_fixed32_f32(&mut pb, 100, 12.5);
        pb_varint(&mut pb, 101, 42);
        pb_bytes(&mut pb, 102, b"ignored_future_field");

        pb
    }

    // --- Crypto & Checksum Vectors ---------------------------------------------------------------

    #[test]
    fn sha1_matches_rfc3174_vectors() {
        assert_eq!(
            format_hex20(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            format_hex20(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        // 56-byte input exercises the two-block padding path (>= 56 bytes mod 64).
        assert_eq!(
            format_hex20(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn crc32_ieee_matches_standard_vectors() {
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    // --- Full Round-Trip Tests -------------------------------------------------------------------

    #[test]
    fn synthetic_wsg_lzo_sav_round_trip_pc_little_endian_and_console_big_endian() {
        for (endian, packed_currency) in [
            (WsgEndian::Little, false),
            (WsgEndian::Big, true),
        ] {
            let pb = build_synthetic_protobuf_payload(packed_currency);
            let sav = encode_synthetic_wsg_sav(&pb, endian, true, false);

            let summary = parse_bl2_sav_bytes(&sav).expect("synthetic .sav should parse");
            assert!(summary.outer_lzo_compressed);
            assert_eq!(summary.wsg_version, 2);
            assert_eq!(summary.payload_crc32, crc32_ieee(&pb));
            assert_eq!(summary.payload_uncompressed_size, pb.len());
            assert_eq!(summary.player_class, "GD_Siren.Character.CharClass_Siren");
            assert_eq!(summary.character_class, CharacterClass::Siren);
            assert_eq!(summary.character_class.key(), "siren");
            assert_eq!(summary.exp_level, 42);
            assert_eq!(summary.exp_points, 2_150_400);
            assert_eq!(summary.general_skill_points, 3);
            assert_eq!(summary.money, 987_654);
            assert_eq!(summary.eridium, 123);
            assert_eq!(summary.seraph_crystals, 45);
            assert_eq!(summary.torgue_tokens, 678);
            assert_eq!(summary.playthroughs_completed, 1);
            assert_eq!(summary.skill_data.len(), 2);
            assert_eq!(
                summary.skill_data[0].skill_path,
                "Synth_Siren.Skills.ActionSkill_Phaselock"
            );
            assert_eq!(summary.skill_data[0].grade, 1);
            assert_eq!(summary.skill_data[1].grade, 5);
            assert_eq!(summary.resource_data.len(), 1);
            assert_eq!(summary.resource_data[0].pool, "Synth_Pools.Ammo_Smg_Pool");
            assert_eq!(summary.resource_data[0].amount, 540.0);
            assert_eq!(summary.resource_data[0].upgrade_level, 4);
            assert_eq!(summary.item_count, 2);
            assert_eq!(summary.equipped_item_count, 1);
            assert_eq!(summary.weapon_count, 3);
            assert_eq!(summary.equipped_weapon_count, 2);
            assert_eq!(summary.mission_playthroughs.len(), 1);
            assert_eq!(
                summary.mission_playthroughs[0].completed_missions,
                vec!["Synth_Missions.M_Opening"]
            );
            assert_eq!(
                summary.mission_playthroughs[0].active_missions,
                vec!["Synth_Missions.M_SanctuaryRange"]
            );
            assert_eq!(summary.character_name, "SynthMaya");
            assert_eq!(summary.save_game_id, 7);
            assert_eq!(summary.last_overpower_choice, 3);
            assert_eq!(
                summary.visited_teleporters,
                vec!["SynthStation_Glacier", "SynthStation_Sanctuary"]
            );
            assert_eq!(summary.last_traveled_teleporter, "SynthStation_Sanctuary");
            assert_eq!(summary.total_play_time_seconds, 14_425);
            assert_eq!(summary.skipped_unknown_fields, 4);

            // Convert to PlayerSaveGame and verify every mapped field + validation.
            let save = summary.to_player_save_game();
            save.validate().expect("converted PlayerSaveGame must validate");
            assert_eq!(save.save_slot_id, 7);
            assert_eq!(
                save.character.character_class,
                "GD_Siren.Character.CharClass_Siren"
            );
            assert_eq!(save.character.character_name, "SynthMaya");
            assert_eq!(save.character.level, 42);
            assert_eq!(save.character.experience, 2_150_400);
            assert_eq!(save.character.skill_points_unspent, 3);
            assert_eq!(save.wallet.money, 987_654);
            assert_eq!(save.wallet.eridium, 123);
            assert_eq!(save.wallet.seraph_crystals, 45);
            assert_eq!(save.wallet.torgue_tokens, 678);
            assert_eq!(save.skills.len(), 2);
            assert_eq!(save.ammo_pools.len(), 1);
            assert_eq!(save.ammo_pools[0].current, 540);
            assert_eq!(save.ammo_pools[0].sdu_level, 4);
            assert_eq!(save.missions.len(), 2);
            assert_eq!(save.missions[0].status, SaveMissionStatus::Complete);
            assert!(!save.missions[0].active_tracked);
            assert_eq!(save.missions[1].status, SaveMissionStatus::Active);
            assert!(save.missions[1].active_tracked);
            assert_eq!(save.missions[1].objective_progress, vec![2, 0]);
            assert_eq!(save.world.last_map_name, "SynthStation_Sanctuary");
            assert_eq!(save.world.last_travel_station, "SynthStation_Sanctuary");
            assert_eq!(
                save.world.visited_teleporters,
                vec!["SynthStation_Glacier", "SynthStation_Sanctuary"]
            );
            assert_eq!(save.world.playthrough_index, 1);
            assert_eq!(save.world.play_time_seconds, 14_425.0);
        }
    }

    #[test]
    fn uncompressed_wsg_fallbacks_both_raw_and_framed_parse_cleanly() {
        let pb = build_synthetic_protobuf_payload(false);

        // Raw WSG immediately after SHA-1.
        let raw_sav = encode_synthetic_wsg_sav(&pb, WsgEndian::Little, false, false);
        let raw_summary = parse_bl2_sav_bytes(&raw_sav).expect("raw uncompressed WSG");
        assert!(!raw_summary.outer_lzo_compressed);
        assert_eq!(raw_summary.exp_level, 42);
        assert_eq!(raw_summary.character_name, "SynthMaya");

        // Length-prefixed WSG immediately after SHA-1.
        let framed_sav = encode_synthetic_wsg_sav(&pb, WsgEndian::Big, false, true);
        let framed_summary = parse_bl2_sav_bytes(&framed_sav).expect("framed uncompressed WSG");
        assert!(!framed_summary.outer_lzo_compressed);
        assert_eq!(framed_summary.exp_level, 42);
        assert_eq!(framed_summary.money, 987_654);
    }

    #[test]
    fn single_symbol_and_empty_payload_huffman_edge_cases() {
        // Empty protobuf payload (0 bytes) -> valid defaults (level clamped to 1).
        let empty_sav = encode_synthetic_wsg_sav(&[], WsgEndian::Little, false, false);
        let summary = parse_bl2_sav_bytes(&empty_sav).expect("empty protobuf payload");
        assert_eq!(summary.exp_level, 1);
        assert_eq!(summary.payload_uncompressed_size, 0);
        summary.to_player_save_game().validate().expect("valid empty save");

        // Single-leaf Huffman tree (all identical bytes: valid repeated unknown varint field 1=0 or
        // direct Huffman decode test).
        let repeated = vec![0x41u8; 32];
        let encoded = encode_huffman(&repeated);
        let decoded = decode_huffman_stream(&encoded, repeated.len()).expect("single-leaf tree");
        assert_eq!(decoded, repeated);
    }

    #[test]
    fn exp_level_clamps_to_valid_range_and_file_import_round_trips() {
        let mut pb = Vec::new();
        pb_string(&mut pb, 1, "GD_Assassin.Character.CharClass_Assassin");
        pb_varint(&mut pb, 2, 999); // above MAX_LEVEL -> clamps to 80

        let sav_bytes = encode_synthetic_wsg_sav(&pb, WsgEndian::Little, true, false);
        let unique = TEST_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow_bl2_sav_test_{}_{}",
            std::process::id(),
            unique
        ));
        fs::create_dir_all(&tmp_dir).expect("create temp dir");
        let sav_path = tmp_dir.join("Save0001.sav");
        fs::write(&sav_path, &sav_bytes).expect("write synthetic .sav");

        let (save, summary) = import_bl2_sav_file(&sav_path).expect("import from disk");
        assert_eq!(summary.character_class, CharacterClass::Assassin);
        assert_eq!(summary.exp_level, MAX_LEVEL);
        assert_eq!(save.character.level, MAX_LEVEL);
        save.validate().expect("validated save");

        // Also test non-destructive save discovery helper against our temp dir.
        let nested = tmp_dir.join("profile_synth");
        fs::create_dir_all(&nested).expect("create nested dir");
        let nested_sav = nested.join("Save0002.sav");
        fs::write(&nested_sav, b"").expect("create synthetic placeholder");
        fs::write(nested.join("profile.bin"), b"").expect("create non-save file");
        fs::write(nested.join("Save0002.sav.bak"), b"").expect("create backup file");

        let discovered = discover_bl2_saves_under(std::slice::from_ref(&tmp_dir));
        assert_eq!(discovered, vec![sav_path.clone(), nested_sav]);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    // --- Corruption & Bounds-Check Tests ---------------------------------------------------------

    #[test]
    fn rejects_bad_sha1_digest() {
        let pb = build_synthetic_protobuf_payload(false);
        let mut sav = encode_synthetic_wsg_sav(&pb, WsgEndian::Little, true, false);
        sav[0] ^= 0xFF;
        assert!(matches!(
            parse_bl2_sav_bytes(&sav),
            Err(SavImportError::DigestMismatch { .. })
        ));
    }

    #[test]
    fn rejects_truncated_outer_header() {
        assert!(matches!(
            parse_bl2_sav_bytes(&[0u8; 19]),
            Err(SavImportError::UnexpectedEof { .. })
        ));
        assert!(matches!(
            parse_bl2_sav_bytes(&[0u8; 20]),
            Err(SavImportError::UnexpectedEof { .. })
        ));
    }

    #[test]
    fn rejects_bad_wsg_magic_and_bad_version() {
        // Bad magic inside uncompressed outer body that doesn't pass LZO either: craft valid LZO
        // wrapping bad magic so we hit InvalidMagic deterministically.
        let mut inner = Vec::new();
        let bad_body = b"BAD\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        inner.extend_from_slice(&(bad_body.len() as u32).to_be_bytes());
        inner.extend_from_slice(bad_body);
        let lzo = encode_lzo1x_literal_stream(&inner);
        let mut body = Vec::new();
        body.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        body.extend_from_slice(&lzo);
        let mut sav = sha1(&body).to_vec();
        sav.extend_from_slice(&body);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav),
            Err(SavImportError::InvalidMagic {
                found: [b'B', b'A', b'D']
            })
        ));

        // Bad WSG version (99) directly in raw WSG.
        let mut bad_ver = Vec::new();
        bad_ver.extend_from_slice(b"WSG");
        bad_ver.extend_from_slice(&99u32.to_le_bytes());
        bad_ver.extend_from_slice(&0u32.to_le_bytes());
        bad_ver.extend_from_slice(&0u32.to_le_bytes());
        let mut sav_ver = sha1(&bad_ver).to_vec();
        sav_ver.extend_from_slice(&bad_ver);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav_ver),
            Err(SavImportError::UnsupportedVersion { found_le: 99, .. })
        ));
    }

    #[test]
    fn rejects_bad_crc32() {
        let pb = build_synthetic_protobuf_payload(false);
        let mut raw = encode_synthetic_wsg_sav(&pb, WsgEndian::Little, false, false);
        // Corrupt CRC-32 byte in WSG header (offset 20 + 3 + 4 = 27), then recompute outer SHA-1.
        raw[27] ^= 0x01;
        let digest = sha1(&raw[SHA1_LEN..]);
        raw[..SHA1_LEN].copy_from_slice(&digest);
        assert!(matches!(
            parse_bl2_sav_bytes(&raw),
            Err(SavImportError::Crc32Mismatch { .. })
        ));
    }

    #[test]
    fn rejects_oversized_uncompressed_sizes_outer_and_inner() {
        // Outer LZO size > 16 MiB.
        let mut body_outer = Vec::new();
        body_outer.extend_from_slice(&((MAX_SAV_DECOMPRESSED_BYTES as u32) + 1).to_be_bytes());
        body_outer.extend_from_slice(&[0x11, 0x00, 0x00]);
        let mut sav_outer = sha1(&body_outer).to_vec();
        sav_outer.extend_from_slice(&body_outer);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav_outer),
            Err(SavImportError::PayloadTooLarge { .. })
        ));

        // Inner WSG uncompressed_size > 16 MiB.
        let mut body_inner = Vec::new();
        body_inner.extend_from_slice(b"WSG");
        body_inner.extend_from_slice(&WSG_VERSION.to_le_bytes());
        body_inner.extend_from_slice(&0u32.to_le_bytes());
        body_inner.extend_from_slice(&((MAX_SAV_DECOMPRESSED_BYTES as u32) + 1).to_le_bytes());
        let mut sav_inner = sha1(&body_inner).to_vec();
        sav_inner.extend_from_slice(&body_inner);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav_inner),
            Err(SavImportError::PayloadTooLarge { .. })
        ));
    }

    #[test]
    fn rejects_truncated_huffman_bitstream() {
        // Valid 2-leaf tree (`0`, `1` 'A', `1` 'B') followed by no symbol bits while declaring 4
        // output bytes.
        let mut w = BitWriter::new();
        w.push_bit(false);
        w.push_bit(true);
        w.push_u8(b'A');
        w.push_bit(true);
        w.push_u8(b'B');
        // Note: 19 bits -> padded to 3 bytes (5 trailing zero bits = 5 'A's), so request 10 bytes
        // to force EOF mid-stream.
        let huff = w.finish();

        let mut body = Vec::new();
        body.extend_from_slice(b"WSG");
        body.extend_from_slice(&WSG_VERSION.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&huff);
        let mut sav = sha1(&body).to_vec();
        sav.extend_from_slice(&body);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav),
            Err(SavImportError::HuffmanTruncated { .. })
        ));
    }

    #[test]
    fn rejects_overdeep_and_oversized_huffman_trees() {
        // 1. Overdeep tree: 70 leading `0` bits (depth exceeds MAX_HUFFMAN_DEPTH = 64).
        let overdeep = vec![0u8; 16];
        assert!(matches!(
            decode_huffman_stream(&overdeep, 1),
            Err(SavImportError::HuffmanDepthExceeded { max_depth: 64 })
        ));

        // 2. Oversized balanced tree: depth 9 full binary tree has 1023 nodes (> MAX_HUFFMAN_NODES = 513).
        fn emit_full_tree(w: &mut BitWriter, depth: usize) {
            if depth == 0 {
                w.push_bit(true);
                w.push_u8(0x5A);
            } else {
                w.push_bit(false);
                emit_full_tree(w, depth - 1);
                emit_full_tree(w, depth - 1);
            }
        }
        let mut w = BitWriter::new();
        emit_full_tree(&mut w, 9);
        let wide_tree = w.finish();
        assert!(matches!(
            decode_huffman_stream(&wide_tree, 1),
            Err(SavImportError::HuffmanNodeLimitExceeded { max_nodes: 513 })
        ));
    }

    #[test]
    fn rejects_truncated_and_malformed_protobuf() {
        // 1. Truncated varint (continuation bit set on final byte).
        let truncated_varint = vec![0x10, 0x80]; // field 2, wire type 0, incomplete varint
        let sav = encode_synthetic_wsg_sav(&truncated_varint, WsgEndian::Little, false, false);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav),
            Err(SavImportError::Protobuf { .. })
        ));

        // 2. Overlong (>10 byte) varint.
        let overlong_varint = vec![0x10, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
        let sav2 = encode_synthetic_wsg_sav(&overlong_varint, WsgEndian::Little, false, false);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav2),
            Err(SavImportError::Protobuf { .. })
        ));

        // 3. Truncated length-delimited string.
        let truncated_str = vec![0x0A, 0x10, b'A', b'B']; // field 1 len 16, only 2 bytes
        let sav3 = encode_synthetic_wsg_sav(&truncated_str, WsgEndian::Little, false, false);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav3),
            Err(SavImportError::Protobuf { .. })
        ));

        // 4. Unsupported wire type (group start = 3).
        let bad_wire = vec![(1 << 3) | 3];
        let sav4 = encode_synthetic_wsg_sav(&bad_wire, WsgEndian::Little, false, false);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav4),
            Err(SavImportError::Protobuf { .. })
        ));

        // 5. Invalid UTF-8 in player_class.
        let bad_utf8 = vec![0x0A, 0x02, 0xFF, 0xFE];
        let sav5 = encode_synthetic_wsg_sav(&bad_utf8, WsgEndian::Little, false, false);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav5),
            Err(SavImportError::InvalidUtf8 {
                field: "player_class"
            })
        ));
    }

    #[test]
    fn rejects_invalid_inner_size_and_corrupt_lzo() {
        // Corrupt LZO stream after valid outer SHA-1.
        let mut bad_lzo = Vec::new();
        bad_lzo.extend_from_slice(&64u32.to_be_bytes());
        bad_lzo.extend_from_slice(&[0x11, 0x04, 0x00]); // invalid back-reference before output
        let mut sav = sha1(&bad_lzo).to_vec();
        sav.extend_from_slice(&bad_lzo);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav),
            Err(SavImportError::LzoDecompress(_))
        ));

        // Valid LZO wrapping mismatched inner_size prefix.
        let wsg = b"WSG\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        let mut inner = Vec::new();
        inner.extend_from_slice(&999u32.to_be_bytes()); // wrong declared inner_size
        inner.extend_from_slice(wsg);
        let lzo = encode_lzo1x_literal_stream(&inner);
        let mut body = Vec::new();
        body.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        body.extend_from_slice(&lzo);
        let mut sav2 = sha1(&body).to_vec();
        sav2.extend_from_slice(&body);
        assert!(matches!(
            parse_bl2_sav_bytes(&sav2),
            Err(SavImportError::InvalidInnerSize { declared: 999, .. })
        ));
    }

    #[test]
    fn classifies_all_six_vault_hunters_and_clamps_extreme_values() {
        assert_eq!(
            CharacterClass::from_player_class_path("GD_Siren.Character.CharClass_Siren"),
            CharacterClass::Siren
        );
        assert_eq!(
            CharacterClass::from_player_class_path("GD_Soldier.Character.CharClass_Soldier"),
            CharacterClass::Soldier
        );
        assert_eq!(
            CharacterClass::from_player_class_path("GD_Mercenary.Character.CharClass_Mercenary"),
            CharacterClass::Mercenary
        );
        assert_eq!(
            CharacterClass::from_player_class_path("GD_Assassin.Character.CharClass_Assassin"),
            CharacterClass::Assassin
        );
        assert_eq!(
            CharacterClass::from_player_class_path(
                "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer"
            ),
            CharacterClass::Mechromancer
        );
        assert_eq!(
            CharacterClass::from_player_class_path(
                "GD_Lilac_PlayerClass.Character.CharClass_LilacPlayerClass"
            ),
            CharacterClass::Psycho
        );
        assert_eq!(
            CharacterClass::from_player_class_path("Synth_Custom"),
            CharacterClass::Unknown
        );

        // Extreme synthetic strings and negative signed varints still yield a valid PlayerSaveGame.
        let mut pb = Vec::new();
        let long_name = "S".repeat(MAX_STR_LEN + 64);
        pb_string(&mut pb, 1, &long_name);
        pb_varint(&mut pb, 2, 0); // level 0 -> clamps to MIN_LEVEL (1)
        pb_varint(&mut pb, 6, (-50i64) as u64); // negative money -> clamps to 0
        let sav = encode_synthetic_wsg_sav(&pb, WsgEndian::Little, false, false);
        let summary = parse_bl2_sav_bytes(&sav).expect("clamped extreme payload");
        assert_eq!(summary.exp_level, MIN_LEVEL);
        assert_eq!(summary.money, 0);
        let converted = summary.to_player_save_game();
        converted
            .validate()
            .expect("clamped conversion must validate cleanly");
        assert_eq!(converted.character.character_class.len(), MAX_STR_LEN);
    }

    #[test]
    fn first_hour_pc_sav_station_mapping_none_sentinel_and_nan_resource_hardening() {
        // 1. Fresh Windshear Waste Maya `.sav` with UE3 "None" teleporter sentinel & NaN/Inf
        //    resource amounts must resolve to `Glacial_P` with clean empty teleporter list.
        let mut pb_fresh = Vec::new();
        pb_string(&mut pb_fresh, 1, "GD_Siren.Character.CharClass_Siren");
        pb_varint(&mut pb_fresh, 2, 1);
        pb_varint(&mut pb_fresh, 3, 0);
        pb_varint(&mut pb_fresh, 4, 0);
        {
            let mut ui = Vec::new();
            pb_string(&mut ui, 1, "SynthMaya\0\r\n");
            pb_bytes(&mut pb_fresh, 19, &ui);
        }
        pb_string(&mut pb_fresh, 23, "None");
        pb_string(&mut pb_fresh, 23, "   ");
        pb_string(&mut pb_fresh, 24, "None");
        // Resource entry with NaN float and another with -Inf float.
        for bad_amount in [f32::NAN, f32::NEG_INFINITY, -42.0] {
            let mut res = Vec::new();
            pb_string(&mut res, 1, "Synth_Res");
            pb_string(&mut res, 2, "Pistol");
            pb_fixed32_f32(&mut res, 3, bad_amount);
            pb_varint(&mut res, 4, 0);
            pb_bytes(&mut pb_fresh, 13, &res);
        }

        let sav_fresh = encode_synthetic_wsg_sav(&pb_fresh, WsgEndian::Little, true, false);
        let summary_fresh = parse_bl2_sav_bytes(&sav_fresh).expect("parse fresh first-hour .sav");
        assert_eq!(summary_fresh.character_class, CharacterClass::Siren);
        assert_eq!(summary_fresh.character_name, "SynthMaya");
        assert_eq!(summary_fresh.last_traveled_teleporter, "");
        assert!(summary_fresh.visited_teleporters.is_empty());
        assert_eq!(summary_fresh.resolved_first_hour_map_name(), Some("Glacial_P"));
        for res in &summary_fresh.resource_data {
            assert_eq!(res.amount, 0.0, "non-finite/negative resource amounts sanitize to 0.0");
        }
        let converted_fresh = summary_fresh.to_player_save_game();
        converted_fresh.validate().expect("converted fresh save validates");
        assert_eq!(converted_fresh.world.last_map_name, "Glacial_P");
        assert_eq!(converted_fresh.world.last_travel_station, "");
        assert!(converted_fresh.world.visited_teleporters.is_empty());

        // 2. First-hour station tokens map cleanly to canonical persistent map stems.
        for (station_token, expected_map) in [
            ("GlacialIgloo", "Glacial_P"),
            ("WindshearWaste", "Glacial_P"),
            ("SouthernShelfTown", "SouthernShelf_P"),
            ("LiarsBerg", "SouthernShelf_P"),
            ("IceEast", "Ice_P"),
            ("ThreeHornsDivide", "Ice_P"),
            ("Sanctuary", "Sanctuary_P"),
            ("sanctuary_p", "Sanctuary_P"),
        ] {
            let mut pb = Vec::new();
            pb_string(&mut pb, 1, "Maya");
            pb_varint(&mut pb, 2, 6);
            pb_string(&mut pb, 23, station_token);
            pb_string(&mut pb, 23, &station_token.to_ascii_lowercase());
            pb_string(&mut pb, 24, station_token);
            let sav = encode_synthetic_wsg_sav(&pb, WsgEndian::Little, false, false);
            let sum = parse_bl2_sav_bytes(&sav).expect("parse station .sav");
            assert_eq!(sum.character_class, CharacterClass::Siren);
            assert_eq!(sum.visited_teleporters.len(), 1, "case-duplicate station deduped");
            assert_eq!(sum.resolved_first_hour_map_name(), Some(expected_map));
            let save = sum.to_player_save_game();
            assert_eq!(save.world.last_map_name, expected_map);
            assert_eq!(save.world.last_travel_station, station_token);
        }
    }
}
