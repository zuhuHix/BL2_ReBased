//! Owner: lane W7-SAVE (implemented by lane WA3-SAVE-MODEL-AND-HOST-SESSION-CODEC).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room `PlayerSaveGame` model, canonical load-order pipeline, save-trigger rules, and a
//! bounded OpenWillow host-session binary snapshot codec (`OWSV` v1).
//!
//! ## Verification & Format Boundaries
//!
//! - **Native BL2 `.sav` on-disk format**: NOT implemented here; it waits on maintainer decision
//!   D9 (`crates/ow-save/src/lib.rs`). This module contains zero BL2 `.sav` binary offsets and
//!   never reads or writes real Borderlands 2 save files.
//! - **Host-session codec (`OWSV` v1)**: explicitly an **`UNVERIFIED` OpenWillow host stand-in**
//!   format intended so `ow-host --play` can persist and reload sessions cleanly under ignored
//!   `local/saves/` without touching player saves.
//! - **Load-order and save-trigger rules**: **`UNVERIFIED` in the running game**, modelled after
//!   the own-words analysis in `docs/verification/NATIVE_SAVE_LOAD.md` (`GeneratePlayerSaveGame`,
//!   `LoadPlayerSaveGame`, `AttemptPreSaveGameLoadFixup`, and `SaveGame` trigger points).

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::campaign::{
    CampaignChapter, CampaignCodecError, CampaignSaveState, MAX_CAMPAIGN_KV_BYTES,
    decode_campaign_kv, encode_campaign_kv, normalize_first_hour_map_stem,
    resolve_first_hour_map_from_station_or_map,
};

/// Four-byte magic prefix for the OpenWillow host-session snapshot format (`UNVERIFIED` host
/// stand-in, NOT the native BL2 `.sav` format).
pub const HOST_SESSION_MAGIC: [u8; 4] = *b"OWSV";

/// Four-byte section tag introducing the optional additive UTF-8 `[campaign]` KV extension inside
/// an `OWSV` v1 host-session snapshot before the trailing CRC-32 (lane STORY-D1, `UNVERIFIED`).
pub const CAMPAIGN_SECTION_MAGIC: [u8; 4] = *b"OWCM";

/// Four-byte section tag introducing the optional additive OpenWillow host-detail binary extension
/// (weapon/gear stats, 3D visual recipes, SDU tiers, and Badass Rank bonus stats) inside an
/// `OWSV` v1 host-session snapshot before the trailing CRC-32 (lane WA-10, `UNVERIFIED` host
/// stand-in).
pub const HOST_DETAIL_SECTION_MAGIC: [u8; 4] = *b"OWHD";

/// Legacy wire version of the optional `OWHD` host-detail extension section (10 Badass Rank stat
/// slots; accepted on decode for backward compatibility, `UNVERIFIED` host stand-in).
pub const LEGACY_HOST_DETAIL_SECTION_VERSION: u32 = 1;

/// Wire version of the optional `OWHD` host-detail extension section (14 Badass Rank stat slots;
/// `UNVERIFIED` host stand-in).
pub const HOST_DETAIL_SECTION_VERSION: u32 = 2;

/// Four-byte section tag introducing the optional additive Sanctuary Bank & Claptrap's Secret Stash
/// storage section inside an `OWSV` v1 host-session snapshot before the trailing CRC-32 (Wave 13,
/// `UNVERIFIED` host stand-in).
pub const BANK_SECTION_MAGIC: [u8; 4] = *b"OWBK";

/// Wire version of the optional `OWBK` Bank & Stash extension section (`UNVERIFIED` host stand-in).
pub const BANK_SECTION_VERSION: u32 = 1;

/// Four-byte section tag introducing the optional additive Badass Challenge progress section inside
/// an `OWSV` v1 host-session snapshot before the trailing CRC-32 (Wave 13, `UNVERIFIED` host
/// stand-in).
pub const CHALLENGE_SECTION_MAGIC: [u8; 4] = *b"OWCH";

/// Wire version of the optional `OWCH` Badass Challenge progress extension section (`UNVERIFIED`
/// host stand-in).
pub const CHALLENGE_SECTION_VERSION: u32 = 1;

/// Maximum number of items stored in the Sanctuary Bank (`OWBK`, `UNVERIFIED`).
pub const MAX_BANK_ITEMS: usize = 64;

/// Maximum number of items stored in Claptrap's Secret Stash (`OWBK`, `UNVERIFIED`; matches BL2's
/// 4-slot Secret Stash with headroom).
pub const MAX_STASH_ITEMS: usize = 16;

/// Maximum number of Badass Challenge progress entries persisted in `OWCH` (`UNVERIFIED`).
pub const MAX_SAVED_CHALLENGES: usize = 256;

/// Maximum UTF-8 byte length of a challenge identifier persisted in `OWCH` (`UNVERIFIED`).
pub const MAX_CHALLENGE_ID_LEN: usize = 128;

/// Maximum completed tier persisted per Badass Challenge (`0..=5`, `UNVERIFIED`).
pub const MAX_CHALLENGE_TIER: u8 = 5;

/// Current schema and wire version of the OpenWillow host-session snapshot codec (`OWSV` v1).
pub const HOST_SESSION_VERSION: u32 = 1;

/// Maximum serialized size of a host-session snapshot (4 MiB), checked before allocation.
pub const MAX_SESSION_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of weapons stored in a single `PlayerSaveGame`.
pub const MAX_WEAPONS: usize = 256;

/// Maximum number of non-weapon gear records (shields, grenade mods, class mods, relics).
pub const MAX_GEAR: usize = 256;

/// Maximum number of skill allocations stored in a single `PlayerSaveGame`.
pub const MAX_SKILLS: usize = 128;

/// Maximum number of mission records stored in a single `PlayerSaveGame` (matches the 512-entry
/// cap noted in `docs/verification/NATIVE_SAVE_LOAD.md`, `UNVERIFIED` in game).
pub const MAX_MISSIONS: usize = 512;

/// Maximum number of visited fast-travel station identifiers.
pub const MAX_TELEPORTERS: usize = 128;

/// Maximum number of part object paths per weapon or gear record.
pub const MAX_PARTS_PER_ITEM: usize = 32;

/// Maximum UTF-8 byte length of any single string field in a `PlayerSaveGame`.
pub const MAX_STR_LEN: usize = 512;

/// Maximum UTF-8 byte length of rich Scaleform Flash markup strings stored in `OWHD` details.
pub const MAX_MARKUP_LEN: usize = 2048;

/// Maximum number of card text lines stored per weapon in `OWHD`.
pub const MAX_CARD_TEXT_LINES: usize = 32;

/// Maximum number of material vector parameter overrides stored per weapon in `OWHD`.
pub const MAX_VECTOR_OVERRIDES: usize = 32;

/// Maximum number of stat rows stored per gear item in `OWHD`.
pub const MAX_GEAR_STATS: usize = 32;

/// Legacy number of core Badass Rank bonus stat slots in `OWHD` v1 snapshots
/// (`[GunDamage, FireRate, ReloadSpeed, ShieldCapacity, ShieldRechargeRate, MaxHealth,
/// ElementalEffectChance, MeleeDamage, GrenadeDamage, CriticalDamage]`; `UNVERIFIED`).
pub const LEGACY_BADASS_STAT_COUNT: usize = 10;

/// Number of Badass Rank bonus stat slots persisted in `SaveWorldState::badass_stat_bonuses_pct`
/// (`[GunDamage, FireRate, ReloadSpeed, ShieldCapacity, ShieldRechargeRate, MaxHealth,
/// ElementalEffectChance, MeleeDamage, GrenadeDamage, CriticalDamage, ShieldRechargeDelay,
/// GunAccuracy, RecoilReduction, ElementalEffectDamage]`; `UNVERIFIED`).
pub const BADASS_STAT_COUNT: usize = 14;

/// Maximum number of ammo pools stored in a single `PlayerSaveGame`.
pub const MAX_AMMO_POOLS: usize = 64;

/// Maximum number of objective progress counters stored per mission record.
pub const MAX_OBJECTIVES_PER_MISSION: usize = 64;

/// Minimum valid character experience level (per `AttemptPreSaveGameLoadFixup` in
/// `docs/verification/NATIVE_SAVE_LOAD.md`, `UNVERIFIED` in game).
pub const MIN_LEVEL: u32 = 1;

/// Maximum valid character experience level (base 50 + three DLC cap increments 11 + 11 + 8 = 80,
/// per `docs/verification/NATIVE_SAVE_LOAD.md`, `UNVERIFIED` in game).
pub const MAX_LEVEL: u32 = 80;

/// Number of equipped weapon quick-slots (`0..4`).
pub const MAX_WEAPON_SLOTS: u8 = 4;

/// Header size: 4-byte magic + 4-byte little-endian version.
const HEADER_LEN: usize = 8;

/// Trailer size: 4-byte little-endian IEEE 802.3 CRC-32.
const TRAILER_LEN: usize = 4;

/// Standard IEEE 802.3 reflected CRC-32 polynomial.
const CRC32_IEEE_POLY: u32 = 0xEDB8_8320;

/// Compile-time IEEE 802.3 CRC-32 lookup table (zero external dependencies).
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ CRC32_IEEE_POLY;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// Monotonic counter used to disambiguate sibling temporary files during atomic writes.
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Compute the IEEE 802.3 CRC-32 checksum of `bytes`.
pub fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        let idx = ((crc ^ u32::from(byte)) & 0xFF) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

/// Validation, codec, or I/O error raised by `PlayerSaveGame` and the `OWSV` v1 session codec.
#[non_exhaustive]
#[derive(Debug)]
pub enum SaveError {
    /// Snapshot exceeds `MAX_SESSION_BYTES`.
    PayloadTooLarge { size: usize, max: usize },
    /// Snapshot header does not start with `HOST_SESSION_MAGIC` (`b"OWSV"`).
    InvalidMagic { found: [u8; 4] },
    /// Snapshot or model `schema_version` is not supported by this build.
    UnsupportedSchemaVersion { found: u32, expected: u32 },
    /// Trailing IEEE CRC-32 did not match the header + payload bytes.
    ChecksumMismatch { expected: u32, actual: u32 },
    /// Input buffer ended before the expected field could be read.
    UnexpectedEof { context: &'static str },
    /// Extra unparsed bytes remained after decoding the payload body.
    TrailingBytes { remaining: usize },
    /// A length-prefixed string field was not valid UTF-8.
    InvalidUtf8 { field: &'static str },
    /// An encoded enum discriminant or option presence tag was out of range.
    InvalidTag { field: &'static str, value: u8 },
    /// An encoded boolean byte was neither `0` nor `1`.
    InvalidBool { field: &'static str, value: u8 },
    /// A string field exceeded `MAX_STR_LEN` UTF-8 bytes.
    StringTooLong {
        field: &'static str,
        len: usize,
        max: usize,
    },
    /// A vector field exceeded its configured element cap.
    CollectionTooLarge {
        field: &'static str,
        count: usize,
        max: usize,
    },
    /// Character level is outside `MIN_LEVEL..=MAX_LEVEL` (`1..=80`).
    InvalidLevel { level: u32, min: u32, max: u32 },
    /// Character experience points are negative.
    NegativeExperience { experience: i64 },
    /// `play_time_seconds` is non-finite (NaN / infinity) or negative.
    InvalidPlayTime { seconds: f64 },
    /// A floating-point field in `OWHD` host details was non-finite (NaN / infinity) or out of range.
    InvalidFloat { field: &'static str },
    /// An `OWHD` extension section entry count did not match the core `OWSV` v1 collection length.
    SectionMismatch {
        field: &'static str,
        expected: usize,
        actual: usize,
    },
    /// A weapon `equipped_slot` is `>= MAX_WEAPON_SLOTS` (`4`).
    InvalidWeaponSlot { slot: u8, max_slots: u8 },
    /// Two or more weapons claim the same equipped quick-slot.
    DuplicateEquippedWeaponSlot { slot: u8 },
    /// Two or more equipped gear records claim the same `SaveGearSlotKind`.
    DuplicateEquippedGearSlot { slot_kind: SaveGearSlotKind },
    /// Optional campaign progression section failed validation or decoding.
    InvalidCampaign(CampaignCodecError),
    /// Filesystem I/O failure during atomic host-session write or read.
    Io {
        operation: &'static str,
        source: io::Error,
    },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge { size, max } => {
                write!(f, "host session payload too large: {size} bytes (max {max})")
            }
            Self::InvalidMagic { found } => {
                write!(
                    f,
                    "invalid host session magic: {:?} (expected {:?})",
                    found, HOST_SESSION_MAGIC
                )
            }
            Self::UnsupportedSchemaVersion { found, expected } => {
                write!(
                    f,
                    "unsupported host session schema version: {found} (expected {expected})"
                )
            }
            Self::ChecksumMismatch { expected, actual } => {
                write!(
                    f,
                    "host session CRC-32 mismatch: expected {expected:#010x}, got {actual:#010x}"
                )
            }
            Self::UnexpectedEof { context } => {
                write!(f, "unexpected end of host session buffer while reading {context}")
            }
            Self::TrailingBytes { remaining } => {
                write!(f, "host session buffer has {remaining} trailing byte(s)")
            }
            Self::InvalidUtf8 { field } => {
                write!(f, "invalid UTF-8 in host session field '{field}'")
            }
            Self::InvalidTag { field, value } => {
                write!(f, "invalid tag {value} for host session field '{field}'")
            }
            Self::InvalidBool { field, value } => {
                write!(f, "invalid boolean byte {value} for host session field '{field}'")
            }
            Self::StringTooLong { field, len, max } => {
                write!(f, "string field '{field}' is {len} bytes (max {max})")
            }
            Self::CollectionTooLarge { field, count, max } => {
                write!(f, "collection '{field}' has {count} entries (max {max})")
            }
            Self::InvalidLevel { level, min, max } => {
                write!(f, "character level {level} outside valid range {min}..={max}")
            }
            Self::NegativeExperience { experience } => {
                write!(f, "character experience {experience} must be non-negative")
            }
            Self::InvalidPlayTime { seconds } => {
                write!(f, "play_time_seconds {seconds} must be finite and >= 0.0")
            }
            Self::InvalidFloat { field } => {
                write!(f, "host session float field '{field}' must be finite and in range")
            }
            Self::SectionMismatch {
                field,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "host session extension '{field}' count {actual} does not match expected {expected}"
                )
            }
            Self::InvalidWeaponSlot { slot, max_slots } => {
                write!(f, "weapon equipped_slot {slot} must be < {max_slots}")
            }
            Self::DuplicateEquippedWeaponSlot { slot } => {
                write!(f, "duplicate equipped weapon in quick-slot {slot}")
            }
            Self::DuplicateEquippedGearSlot { slot_kind } => {
                write!(f, "duplicate equipped gear item in slot {slot_kind:?}")
            }
            Self::InvalidCampaign(err) => {
                write!(f, "host session campaign section error: {err}")
            }
            Self::Io { operation, source } => {
                write!(f, "host session I/O error during {operation}: {source}")
            }
        }
    }
}

impl Error for SaveError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidCampaign(err) => Some(err),
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Clean-room character identity and progression header.
///
/// Maps to `SavePlayerSaveGameData` / customization fields in
/// `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveCharacterIdentity {
    pub character_class: String,
    pub character_name: String,
    pub level: u32,
    pub experience: i64,
    pub skill_points_unspent: u32,
    pub head_customization: String,
    pub skin_customization: String,
}

impl Default for SaveCharacterIdentity {
    fn default() -> Self {
        Self {
            character_class: String::new(),
            character_name: String::new(),
            level: MIN_LEVEL,
            experience: 0,
            skill_points_unspent: 0,
            head_customization: String::new(),
            skin_customization: String::new(),
        }
    }
}

/// Player currencies tracked by the host session.
///
/// Subset of `CurrencyOnHand[13]` described in `docs/verification/NATIVE_SAVE_LOAD.md`
/// (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SaveWallet {
    pub money: u32,
    pub eridium: u32,
    pub seraph_crystals: u32,
    pub torgue_tokens: u32,
}

/// Persisted ammo resource pool entry and Black Market SDU upgrade level.
///
/// Corresponds to the `ResourceData` / black-market upgrade entries in
/// `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SaveAmmoPool {
    pub pool_key: String,
    pub current: u32,
    pub max: u32,
    pub sdu_level: u8,
}

impl SaveAmmoPool {
    /// Construct an ammo pool entry with explicit values.
    pub fn new(pool_key: impl Into<String>, current: u32, max: u32, sdu_level: u8) -> Self {
        Self {
            pool_key: pool_key.into(),
            current,
            max,
            sdu_level,
        }
    }
}

/// Persisted skill grade in the character's skill tree.
///
/// Corresponds to `SkillData` in `docs/verification/NATIVE_SAVE_LOAD.md` and
/// `docs/verification/NATIVE_SKILLS.md` (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SaveSkillAllocation {
    pub skill_path: String,
    pub grade: u8,
}

impl SaveSkillAllocation {
    /// Construct a skill allocation record.
    pub fn new(skill_path: impl Into<String>, grade: u8) -> Self {
        Self {
            skill_path: skill_path.into(),
            grade,
        }
    }
}

/// Backpack favorite / trash mark on a saved weapon or gear record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SaveItemMark {
    #[default]
    None,
    Favorite,
    Junk,
}

impl SaveItemMark {
    fn to_u8(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Favorite => 1,
            Self::Junk => 2,
        }
    }

    fn from_u8(value: u8, field: &'static str) -> Result<Self, SaveError> {
        match value {
            0 => Ok(Self::None),
            1 => Ok(Self::Favorite),
            2 => Ok(Self::Junk),
            _ => Err(SaveError::InvalidTag { field, value }),
        }
    }
}

/// Extended OpenWillow host weapon stats, magazine count, card/elemental metadata, firing profile
/// hints, and 3D Gestalt visual recipe persisted in the optional `OWHD` extension section (lane
/// WA-10; `UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SaveWeaponDetail {
    pub damage: f64,
    pub fire_interval: f64,
    pub projectiles: Option<f64>,
    pub range: Option<f64>,
    pub automatic_burst_count: i32,
    pub burst_interval: f64,
    pub spread_degrees: f64,
    pub clip_size: Option<i32>,
    pub shot_cost: i32,
    pub reload_time: Option<f64>,
    pub reload_complete_percent: f64,
    pub in_clip: Option<i32>,
    pub card_element: Option<String>,
    pub card_status_dps: Option<f32>,
    pub card_status_chance: Option<f32>,
    pub card_accuracy: Option<f32>,
    pub card_text_lines: Vec<String>,
    pub card_fun_stats_markup: Option<String>,
    pub mission_weapon: bool,
    pub grade_index: i32,
    pub gestalt_def_path: Option<String>,
    pub nongestalt_meshes: Vec<String>,
    pub skin_material_path: Option<String>,
    pub part_vector_overrides: Vec<(String, [f32; 4])>,
    pub fire_kind: u8,
    pub speed_uu_s: f64,
    pub air_friction: f64,
    pub gravity_scale: f64,
    pub trace_extent_uu: f64,
    pub max_lifetime_s: f64,
    pub zoom_fire_interval_scale: f64,
    pub zoom_spread_scale: f64,
    pub zoomed_recoil_anim_scale: f64,
    pub splash_radius: Option<f64>,
    pub splash_damage_scale: f64,
    pub splash_full_damage: bool,
}

impl Default for SaveWeaponDetail {
    fn default() -> Self {
        Self {
            damage: 10.0,
            fire_interval: 0.25,
            projectiles: None,
            range: None,
            automatic_burst_count: 0,
            burst_interval: 0.0,
            spread_degrees: 0.0,
            clip_size: None,
            shot_cost: 1,
            reload_time: None,
            reload_complete_percent: 0.75,
            in_clip: None,
            card_element: None,
            card_status_dps: None,
            card_status_chance: None,
            card_accuracy: None,
            card_text_lines: Vec::new(),
            card_fun_stats_markup: None,
            mission_weapon: false,
            grade_index: 0,
            gestalt_def_path: None,
            nongestalt_meshes: Vec::new(),
            skin_material_path: None,
            part_vector_overrides: Vec::new(),
            fire_kind: 0,
            speed_uu_s: 0.0,
            air_friction: 0.0,
            gravity_scale: 0.0,
            trace_extent_uu: 0.0,
            max_lifetime_s: 5.0,
            zoom_fire_interval_scale: 1.0,
            zoom_spread_scale: 1.0,
            zoomed_recoil_anim_scale: 0.1,
            splash_radius: None,
            splash_damage_scale: 1.0,
            splash_full_damage: false,
        }
    }
}

/// Clean-room weapon entry in a player's equipped quick-slots or backpack.
///
/// Corresponds to `WeaponData` in `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the
/// running game). Mission-lent weapons (`CanBeSaved == false`) are intentionally excluded from
/// native BL2 saves and re-granted by mission tracker restoration; OpenWillow host sessions may
/// carry optional [`SaveWeaponDetail`] in `OWHD` to round-trip exact live weapon stats & visuals.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SaveWeaponRecord {
    pub balance_path: String,
    pub definition_path: String,
    pub manufacturer: String,
    pub title: String,
    pub weapon_family: u8,
    pub level: u32,
    pub rarity_name: String,
    pub monetary_value: i32,
    pub part_paths: Vec<String>,
    pub equipped_slot: Option<u8>,
    pub mark: SaveItemMark,
    /// Optional extended host weapon stats, magazine count, and 3D visuals serialized in `OWHD`
    /// (`None` in legacy `OWSV` v1 snapshots; lane WA-10, `UNVERIFIED` host stand-in).
    pub detail: Option<SaveWeaponDetail>,
}

impl Default for SaveWeaponRecord {
    fn default() -> Self {
        Self {
            balance_path: String::new(),
            definition_path: String::new(),
            manufacturer: String::new(),
            title: String::new(),
            weapon_family: 0,
            level: MIN_LEVEL,
            rarity_name: String::new(),
            monetary_value: 0,
            part_paths: Vec::new(),
            equipped_slot: None,
            mark: SaveItemMark::None,
            detail: None,
        }
    }
}

/// Equipment slot kind for non-weapon player gear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SaveGearSlotKind {
    #[default]
    Shield,
    GrenadeMod,
    ClassMod,
    Relic,
}

impl SaveGearSlotKind {
    fn to_u8(self) -> u8 {
        match self {
            Self::Shield => 0,
            Self::GrenadeMod => 1,
            Self::ClassMod => 2,
            Self::Relic => 3,
        }
    }

    fn from_u8(value: u8, field: &'static str) -> Result<Self, SaveError> {
        match value {
            0 => Ok(Self::Shield),
            1 => Ok(Self::GrenadeMod),
            2 => Ok(Self::ClassMod),
            3 => Ok(Self::Relic),
            _ => Err(SaveError::InvalidTag { field, value }),
        }
    }
}

/// One persisted stat row on a non-weapon gear item card (`OWHD` extension; lane WA-10,
/// `UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SaveGearStatRow {
    pub key: String,
    pub label: String,
    pub value: f32,
    pub display: String,
    pub decimals: u8,
    pub higher_is_better: Option<bool>,
}

impl Default for SaveGearStatRow {
    fn default() -> Self {
        Self {
            key: String::new(),
            label: String::new(),
            value: 0.0,
            display: String::new(),
            decimals: 0,
            higher_is_better: None,
        }
    }
}

/// Extended OpenWillow host non-weapon gear stats, card metadata, and 3D visual recipe persisted
/// in the optional `OWHD` extension section (lane WA-10; `UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaveGearDetail {
    pub stats: Vec<SaveGearStatRow>,
    pub flavor: Option<String>,
    pub grade_index: i32,
    pub element: Option<String>,
    pub fun_stats_markup: Option<String>,
    pub gestalt_def_path: Option<String>,
    pub gestalt_mesh_path: Option<String>,
    pub skeletal_mesh_path: Option<String>,
    pub material_path: Option<String>,
}

/// Clean-room non-weapon gear entry (shield, grenade mod, class mod, or relic).
///
/// Corresponds to `ItemData` in `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the
/// running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SaveGearRecord {
    pub slot_kind: SaveGearSlotKind,
    pub balance_path: String,
    pub definition_path: String,
    pub manufacturer: String,
    pub title: String,
    pub level: u32,
    pub rarity_name: String,
    pub monetary_value: i32,
    pub part_paths: Vec<String>,
    pub equipped: bool,
    pub mark: SaveItemMark,
    /// Optional extended host gear stats and 3D visuals serialized in `OWHD` (`None` in legacy
    /// `OWSV` v1 snapshots; lane WA-10, `UNVERIFIED` host stand-in).
    pub detail: Option<SaveGearDetail>,
}

impl Default for SaveGearRecord {
    fn default() -> Self {
        Self {
            slot_kind: SaveGearSlotKind::Shield,
            balance_path: String::new(),
            definition_path: String::new(),
            manufacturer: String::new(),
            title: String::new(),
            level: MIN_LEVEL,
            rarity_name: String::new(),
            monetary_value: 0,
            part_paths: Vec::new(),
            equipped: false,
            mark: SaveItemMark::None,
            detail: None,
        }
    }
}

/// Persisted mission status for a single mission record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SaveMissionStatus {
    #[default]
    NotStarted,
    Active,
    ReadyToTurnIn,
    Complete,
}

impl SaveMissionStatus {
    fn to_u8(self) -> u8 {
        match self {
            Self::NotStarted => 0,
            Self::Active => 1,
            Self::ReadyToTurnIn => 2,
            Self::Complete => 3,
        }
    }

    fn from_u8(value: u8, field: &'static str) -> Result<Self, SaveError> {
        match value {
            0 => Ok(Self::NotStarted),
            1 => Ok(Self::Active),
            2 => Ok(Self::ReadyToTurnIn),
            3 => Ok(Self::Complete),
            _ => Err(SaveError::InvalidTag { field, value }),
        }
    }
}

/// Persisted state of a single mission and its objective progress counters.
///
/// Corresponds to `MissionData` + `ActiveMission` tracking in
/// `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SaveMissionRecord {
    pub mission_path: String,
    pub status: SaveMissionStatus,
    pub objective_progress: Vec<i32>,
    pub active_tracked: bool,
}

/// Persisted world location, fast-travel stations, inventory capacity, play time, and Badass Rank
/// counters.
///
/// Maps to `VisitedTeleporters`, `LastVisitedTeleporter`, `LastPlaythroughNumber`,
/// `InventorySlotMax_Misc`, and `TotalPlayTime` in `docs/verification/NATIVE_SAVE_LOAD.md`
/// (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SaveWorldState {
    pub last_map_name: String,
    pub last_travel_station: String,
    pub visited_teleporters: Vec<String>,
    pub playthrough_index: u8,
    pub backpack_capacity: u32,
    pub active_weapon_slot: u8,
    pub play_time_seconds: f64,
    pub badass_rank: u32,
    pub badass_tokens: u32,
    /// Purchased Black Market Backpack SDU upgrade tier (`0` in legacy `OWSV` v1 snapshots;
    /// persisted in `OWHD`, lane WA-10, `UNVERIFIED` host stand-in).
    pub backpack_sdu_level: u8,
    /// Purchased Black Market Bank SDU upgrade tier (`0` in legacy `OWSV` v1 snapshots;
    /// persisted in `OWHD`, lane WA-10, `UNVERIFIED` host stand-in).
    pub bank_sdu_level: u8,
    /// Whether Badass Rank bonus stats are enabled (`true` by default / in legacy `OWSV` v1
    /// snapshots; persisted in `OWHD`, lane WA-10, `UNVERIFIED` host stand-in).
    pub badass_bonuses_enabled: bool,
    /// Per-stat Badass Rank bonus percentages in canonical 14-stat order (`0.0` in legacy `OWSV`
    /// v1 snapshots; indices `10..14` zero-filled when decoding legacy `OWHD` v1 snapshots;
    /// persisted in `OWHD` v2, lane WA-10 / Wave 10 #6, `UNVERIFIED` host stand-in).
    pub badass_stat_bonuses_pct: [f32; BADASS_STAT_COUNT],
}

impl Default for SaveWorldState {
    fn default() -> Self {
        Self {
            last_map_name: String::new(),
            last_travel_station: String::new(),
            visited_teleporters: Vec::new(),
            playthrough_index: 0,
            backpack_capacity: 12,
            active_weapon_slot: 0,
            play_time_seconds: 0.0,
            badass_rank: 0,
            badass_tokens: 0,
            backpack_sdu_level: 0,
            bank_sdu_level: 0,
            badass_bonuses_enabled: true,
            badass_stat_bonuses_pct: [0.0; BADASS_STAT_COUNT],
        }
    }
}

/// Host save trigger classification (`UNVERIFIED` host stand-in).
///
/// Per `docs/verification/NATIVE_SAVE_LOAD.md` ("Save trigger points", `UNVERIFIED` in the
/// running game), the real game's `WillowPlayerController.SaveGame` runs from fast-travel/New-U
/// station registration (newly discovered or >= 60 s cooldown), status-menu close when dirty,
/// quit-to-menu/title, and preference/playthrough changes; mission tracker updates do not write a
/// save by themselves. The OpenWillow host may additionally invoke session snapshots on
/// `MissionUpdate`, `VendorTransaction`, or `LevelUp` as convenience triggers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SaveTriggerKind {
    ManualSaveAndQuit,
    FastTravel,
    NewUCheckpoint,
    MissionUpdate,
    VendorTransaction,
    LevelUp,
}

impl SaveTriggerKind {
    /// Whether this trigger matches a direct `SaveGame` trigger point documented in
    /// `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the running game).
    pub const fn is_documented_game_trigger(self) -> bool {
        matches!(
            self,
            Self::ManualSaveAndQuit | Self::FastTravel | Self::NewUCheckpoint
        )
    }
}

/// Ordered stages for applying a loaded `PlayerSaveGame` to a live player session (`UNVERIFIED`
/// host stand-in).
///
/// Follows the stage dependency order in `LoadPlayerSaveGame`
/// (`docs/verification/NATIVE_SAVE_LOAD.md`, "Load order", `UNVERIFIED` in the running game):
/// player identity/level & wallet/SDU capacities before skills, equipped/backpack items before
/// ammo pool restoration, then missions/objectives and world/teleporter registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoadStage {
    IdentityAndLevel,
    WalletAndSdu,
    Skills,
    EquippedAndBackpackItems,
    AmmoPools,
    MissionsAndObjectives,
    WorldAndTeleporters,
}

const CANONICAL_LOAD_ORDER: [LoadStage; 7] = [
    LoadStage::IdentityAndLevel,
    LoadStage::WalletAndSdu,
    LoadStage::Skills,
    LoadStage::EquippedAndBackpackItems,
    LoadStage::AmmoPools,
    LoadStage::MissionsAndObjectives,
    LoadStage::WorldAndTeleporters,
];

/// One stored weapon or non-weapon gear item persisted inside the optional `OWBK` Sanctuary Bank
/// or Claptrap's Secret Stash section (Wave 13; `UNVERIFIED` host stand-in).
///
/// Reuses [`SaveWeaponRecord`] / [`SaveGearRecord`] (including their optional `OWHD` detail
/// payloads) with `equipped_slot = None` / `equipped = false`.
#[derive(Debug, Clone, PartialEq)]
pub enum HostStoredItem {
    Weapon(SaveWeaponRecord),
    Gear(SaveGearRecord),
}

impl HostStoredItem {
    fn tag(&self) -> u8 {
        match self {
            Self::Weapon(_) => 0,
            Self::Gear(_) => 1,
        }
    }
}

/// Persisted progress counter and completed tier (`0..=5`) for one Badass Challenge inside the
/// optional `OWCH` extension section (Wave 13; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedChallengeProgress {
    pub id: String,
    pub current_value: u64,
    pub completed_tier: u8,
}

impl SavedChallengeProgress {
    /// Construct a saved challenge progress record.
    pub fn new(id: impl Into<String>, current_value: u64, completed_tier: u8) -> Self {
        Self {
            id: id.into(),
            current_value,
            completed_tier,
        }
    }
}

/// Complete clean-room player save snapshot for the OpenWillow host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerSaveGame {
    pub save_slot_id: u32,
    pub schema_version: u32,
    pub character: SaveCharacterIdentity,
    pub wallet: SaveWallet,
    pub ammo_pools: Vec<SaveAmmoPool>,
    pub skills: Vec<SaveSkillAllocation>,
    pub weapons: Vec<SaveWeaponRecord>,
    pub gear: Vec<SaveGearRecord>,
    pub missions: Vec<SaveMissionRecord>,
    pub world: SaveWorldState,
    /// Optional early-game campaign progression state (lane STORY-D1; `UNVERIFIED` host
    /// stand-in). Defaults to [`CampaignSaveState::default`] when absent in legacy `OWSV` v1
    /// snapshots.
    pub campaign: CampaignSaveState,
    /// Optional Sanctuary Bank vault items persisted in trailing `OWBK` section (Wave 13;
    /// `UNVERIFIED` host stand-in). Empty when absent in legacy `OWSV`/`OWHD` snapshots.
    pub bank_items: Vec<HostStoredItem>,
    /// Optional Claptrap's Secret Stash items persisted in trailing `OWBK` section (Wave 13;
    /// `UNVERIFIED` host stand-in). Empty when absent in legacy `OWSV`/`OWHD` snapshots.
    pub stash_items: Vec<HostStoredItem>,
    /// Optional Badass Challenge progress counters/tiers persisted in trailing `OWCH` section
    /// (Wave 13; `UNVERIFIED` host stand-in). Empty when absent in legacy `OWSV`/`OWHD` snapshots.
    pub challenge_progress: Vec<SavedChallengeProgress>,
}

impl Default for PlayerSaveGame {
    fn default() -> Self {
        Self {
            save_slot_id: 0,
            schema_version: HOST_SESSION_VERSION,
            character: SaveCharacterIdentity::default(),
            wallet: SaveWallet::default(),
            ammo_pools: Vec::new(),
            skills: Vec::new(),
            weapons: Vec::new(),
            gear: Vec::new(),
            missions: Vec::new(),
            world: SaveWorldState::default(),
            campaign: CampaignSaveState::default(),
            bank_items: Vec::new(),
            stash_items: Vec::new(),
            challenge_progress: Vec::new(),
        }
    }
}

impl PlayerSaveGame {
    /// Construct an empty, valid `PlayerSaveGame` for `save_slot_id` at the current schema
    /// version.
    pub fn new(save_slot_id: u32) -> Self {
        Self {
            save_slot_id,
            ..Self::default()
        }
    }

    /// Return the canonical stage order in which a loaded `PlayerSaveGame` is applied to a host
    /// session (`UNVERIFIED` host stand-in; see `docs/verification/NATIVE_SAVE_LOAD.md`).
    pub fn canonical_load_order() -> &'static [LoadStage] {
        &CANONICAL_LOAD_ORDER
    }

    /// Enforce all hard structural, bounds, and slot-uniqueness invariants.
    pub fn validate(&self) -> Result<(), SaveError> {
        if self.schema_version != HOST_SESSION_VERSION {
            return Err(SaveError::UnsupportedSchemaVersion {
                found: self.schema_version,
                expected: HOST_SESSION_VERSION,
            });
        }

        // Character identity.
        check_str_len("character.character_class", &self.character.character_class)?;
        check_str_len("character.character_name", &self.character.character_name)?;
        check_str_len(
            "character.head_customization",
            &self.character.head_customization,
        )?;
        check_str_len(
            "character.skin_customization",
            &self.character.skin_customization,
        )?;
        if !(MIN_LEVEL..=MAX_LEVEL).contains(&self.character.level) {
            return Err(SaveError::InvalidLevel {
                level: self.character.level,
                min: MIN_LEVEL,
                max: MAX_LEVEL,
            });
        }
        if self.character.experience < 0 {
            return Err(SaveError::NegativeExperience {
                experience: self.character.experience,
            });
        }

        // Ammo pools.
        check_collection_len("ammo_pools", self.ammo_pools.len(), MAX_AMMO_POOLS)?;
        for pool in &self.ammo_pools {
            check_str_len("ammo_pools[].pool_key", &pool.pool_key)?;
        }

        // Skills.
        check_collection_len("skills", self.skills.len(), MAX_SKILLS)?;
        for skill in &self.skills {
            check_str_len("skills[].skill_path", &skill.skill_path)?;
        }

        // Weapons and quick-slot uniqueness.
        check_collection_len("weapons", self.weapons.len(), MAX_WEAPONS)?;
        let mut equipped_weapon_slots = [false; MAX_WEAPON_SLOTS as usize];
        for weapon in &self.weapons {
            check_str_len("weapons[].balance_path", &weapon.balance_path)?;
            check_str_len("weapons[].definition_path", &weapon.definition_path)?;
            check_str_len("weapons[].manufacturer", &weapon.manufacturer)?;
            check_str_len("weapons[].title", &weapon.title)?;
            check_str_len("weapons[].rarity_name", &weapon.rarity_name)?;
            if !(MIN_LEVEL..=MAX_LEVEL).contains(&weapon.level) {
                return Err(SaveError::InvalidLevel {
                    level: weapon.level,
                    min: MIN_LEVEL,
                    max: MAX_LEVEL,
                });
            }
            check_collection_len(
                "weapons[].part_paths",
                weapon.part_paths.len(),
                MAX_PARTS_PER_ITEM,
            )?;
            for part in &weapon.part_paths {
                check_str_len("weapons[].part_paths[]", part)?;
            }
            if let Some(slot) = weapon.equipped_slot {
                if slot >= MAX_WEAPON_SLOTS {
                    return Err(SaveError::InvalidWeaponSlot {
                        slot,
                        max_slots: MAX_WEAPON_SLOTS,
                    });
                }
                let slot_idx = usize::from(slot);
                if equipped_weapon_slots[slot_idx] {
                    return Err(SaveError::DuplicateEquippedWeaponSlot { slot });
                }
                equipped_weapon_slots[slot_idx] = true;
            }
            if let Some(ref detail) = weapon.detail {
                validate_weapon_detail(detail)?;
            }
        }

        // Gear and equipped gear-slot uniqueness.
        check_collection_len("gear", self.gear.len(), MAX_GEAR)?;
        let mut equipped_gear_slots = [false; 4];
        for item in &self.gear {
            check_str_len("gear[].balance_path", &item.balance_path)?;
            check_str_len("gear[].definition_path", &item.definition_path)?;
            check_str_len("gear[].manufacturer", &item.manufacturer)?;
            check_str_len("gear[].title", &item.title)?;
            check_str_len("gear[].rarity_name", &item.rarity_name)?;
            if !(MIN_LEVEL..=MAX_LEVEL).contains(&item.level) {
                return Err(SaveError::InvalidLevel {
                    level: item.level,
                    min: MIN_LEVEL,
                    max: MAX_LEVEL,
                });
            }
            check_collection_len(
                "gear[].part_paths",
                item.part_paths.len(),
                MAX_PARTS_PER_ITEM,
            )?;
            for part in &item.part_paths {
                check_str_len("gear[].part_paths[]", part)?;
            }
            if item.equipped {
                let kind_idx = usize::from(item.slot_kind.to_u8());
                if equipped_gear_slots[kind_idx] {
                    return Err(SaveError::DuplicateEquippedGearSlot {
                        slot_kind: item.slot_kind,
                    });
                }
                equipped_gear_slots[kind_idx] = true;
            }
            if let Some(ref detail) = item.detail {
                validate_gear_detail(detail)?;
            }
        }

        // Missions.
        check_collection_len("missions", self.missions.len(), MAX_MISSIONS)?;
        for mission in &self.missions {
            check_str_len("missions[].mission_path", &mission.mission_path)?;
            check_collection_len(
                "missions[].objective_progress",
                mission.objective_progress.len(),
                MAX_OBJECTIVES_PER_MISSION,
            )?;
        }

        // World state.
        check_str_len("world.last_map_name", &self.world.last_map_name)?;
        check_str_len("world.last_travel_station", &self.world.last_travel_station)?;
        check_collection_len(
            "world.visited_teleporters",
            self.world.visited_teleporters.len(),
            MAX_TELEPORTERS,
        )?;
        for teleporter in &self.world.visited_teleporters {
            check_str_len("world.visited_teleporters[]", teleporter)?;
        }
        if self.world.active_weapon_slot >= MAX_WEAPON_SLOTS {
            return Err(SaveError::InvalidWeaponSlot {
                slot: self.world.active_weapon_slot,
                max_slots: MAX_WEAPON_SLOTS,
            });
        }
        if !self.world.play_time_seconds.is_finite() || self.world.play_time_seconds < 0.0 {
            return Err(SaveError::InvalidPlayTime {
                seconds: self.world.play_time_seconds,
            });
        }
        for &pct in &self.world.badass_stat_bonuses_pct {
            if !pct.is_finite() || pct < 0.0 {
                return Err(SaveError::InvalidFloat {
                    field: "world.badass_stat_bonuses_pct[]",
                });
            }
        }

        self.campaign
            .validate()
            .map_err(SaveError::InvalidCampaign)?;

        // Sanctuary Bank & Claptrap's Secret Stash (`OWBK`).
        check_collection_len("bank_items", self.bank_items.len(), MAX_BANK_ITEMS)?;
        for item in &self.bank_items {
            validate_stored_item("bank_items[]", item)?;
        }
        check_collection_len("stash_items", self.stash_items.len(), MAX_STASH_ITEMS)?;
        for item in &self.stash_items {
            validate_stored_item("stash_items[]", item)?;
        }

        // Badass Challenge progress (`OWCH`).
        check_collection_len(
            "challenge_progress",
            self.challenge_progress.len(),
            MAX_SAVED_CHALLENGES,
        )?;
        for ch in &self.challenge_progress {
            check_str_len_max("challenge_progress[].id", &ch.id, MAX_CHALLENGE_ID_LEN)?;
            if ch.completed_tier > MAX_CHALLENGE_TIER {
                return Err(SaveError::InvalidTag {
                    field: "challenge_progress[].completed_tier",
                    value: ch.completed_tier,
                });
            }
        }

        Ok(())
    }

    /// Normalize soft load-time invariants before applying a save to the host session
    /// (`UNVERIFIED` host stand-in):
    ///
    /// 1. Clamp `character.level` (`1..=80`), `character.experience` (`>= 0`), and item levels.
    /// 2. Clamp every ammo pool's `current` to `<= max`.
    /// 3. Demote invalid/duplicate equipped weapon slots and duplicate equipped gear slots cleanly
    ///    to the backpack, and ensure `world.active_weapon_slot < 4` (falling back to the lowest
    ///    valid equipped weapon slot, or `0` if none).
    /// 4. Normalize first-hour map stem casing (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
    ///    `Sanctuary_P`), trim/deduplicate `world.visited_teleporters` case-insensitively while
    ///    preserving first-seen order and stripping `"None"` / empty entries, and guard fresh
    ///    Windshear Waste (`Glacial_P`) saves from carrying spurious later-chapter stations.
    /// 5. Ensure at most one mission has `active_tracked == true` (keeping the first tracked
    ///    mission in slice order).
    /// 6. Sanitize non-finite / negative play time, Badass bonus floats, and `-0.0` bits, then
    ///    sanitize `campaign`.
    pub fn normalize_for_load(&mut self) {
        self.character.level = self.character.level.clamp(MIN_LEVEL, MAX_LEVEL);
        if self.character.experience < 0 {
            self.character.experience = 0;
        }

        for pool in &mut self.ammo_pools {
            if pool.current > pool.max {
                pool.current = pool.max;
            }
        }

        let mut claimed_weapon_slots = [false; MAX_WEAPON_SLOTS as usize];
        for weapon in &mut self.weapons {
            weapon.level = weapon.level.clamp(MIN_LEVEL, MAX_LEVEL);
            if let Some(slot) = weapon.equipped_slot {
                if slot >= MAX_WEAPON_SLOTS {
                    weapon.equipped_slot = None;
                } else {
                    let idx = usize::from(slot);
                    if claimed_weapon_slots[idx] {
                        weapon.equipped_slot = None;
                    } else {
                        claimed_weapon_slots[idx] = true;
                    }
                }
            }
            if let Some(ref mut detail) = weapon.detail {
                canonicalize_weapon_detail(detail);
            }
        }

        let mut claimed_gear_slots = [false; 4];
        for item in &mut self.gear {
            item.level = item.level.clamp(MIN_LEVEL, MAX_LEVEL);
            if item.equipped {
                let kind_idx = usize::from(item.slot_kind.to_u8());
                if claimed_gear_slots[kind_idx] {
                    item.equipped = false;
                } else {
                    claimed_gear_slots[kind_idx] = true;
                }
            }
            if let Some(ref mut detail) = item.detail {
                canonicalize_gear_detail(detail);
            }
        }

        if self.world.active_weapon_slot >= MAX_WEAPON_SLOTS {
            self.world.active_weapon_slot = self
                .weapons
                .iter()
                .filter_map(|weapon| weapon.equipped_slot.filter(|&slot| slot < MAX_WEAPON_SLOTS))
                .min()
                .unwrap_or(0);
        }

        self.world.last_map_name = normalize_first_hour_map_stem(&self.world.last_map_name);
        let trimmed_station = self.world.last_travel_station.trim();
        if trimmed_station.is_empty() || trimmed_station.eq_ignore_ascii_case("none") {
            self.world.last_travel_station.clear();
        } else if trimmed_station.len() != self.world.last_travel_station.len() {
            self.world.last_travel_station = trimmed_station.to_owned();
        }

        let mut seen_teleporters = BTreeSet::new();
        let mut clean_teleporters =
            Vec::with_capacity(self.world.visited_teleporters.len().min(MAX_TELEPORTERS));
        for raw_station in self.world.visited_teleporters.drain(..) {
            let trimmed = raw_station.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                continue;
            }
            let key = trimmed.to_ascii_lowercase();
            if seen_teleporters.insert(key) {
                clean_teleporters.push(trimmed.to_owned());
                if clean_teleporters.len() >= MAX_TELEPORTERS {
                    break;
                }
            }
        }
        self.world.visited_teleporters = clean_teleporters;

        let mut saw_tracked = false;
        for mission in &mut self.missions {
            if mission.active_tracked {
                if saw_tracked {
                    mission.active_tracked = false;
                } else {
                    saw_tracked = true;
                }
            }
        }

        if !self.world.play_time_seconds.is_finite() || self.world.play_time_seconds <= 0.0 {
            self.world.play_time_seconds = 0.0;
        }
        for pct in &mut self.world.badass_stat_bonuses_pct {
            *pct = if pct.is_finite() && *pct > 0.0 {
                *pct
            } else {
                0.0
            };
        }

        self.campaign.sanitize();

        // Guard fresh Windshear Waste (`Glacial_P`) opening saves against leaking later-chapter
        // Fast Travel stations (e.g. a host default `"Sanctuary"` station before the player has
        // ever left Chapter 1 or unlocked any campaign Fast Travel station).
        let is_unprogressed_windshear = !self.campaign.is_default_empty()
            && self.campaign.chapter == CampaignChapter::WindshearWaste
            && self.campaign.unlocked_fast_travel_stations.is_empty()
            && resolve_first_hour_map_from_station_or_map(&self.campaign.current_map)
                == Some("Glacial_P")
            && (self.world.last_map_name.is_empty()
                || resolve_first_hour_map_from_station_or_map(&self.world.last_map_name)
                    == Some("Glacial_P"));
        if is_unprogressed_windshear {
            self.world.visited_teleporters.retain(|station| {
                !CampaignChapter::from_first_hour_map_or_station(station)
                    .is_some_and(|ch| ch > CampaignChapter::WindshearWaste)
            });
            if CampaignChapter::from_first_hour_map_or_station(&self.world.last_travel_station)
                .is_some_and(|ch| ch > CampaignChapter::WindshearWaste)
            {
                self.world.last_travel_station.clear();
            }
        }

        // Normalize stored Bank / Stash items: clamp levels, clear equipped markers, canonicalize
        // optional `OWHD` details, and enforce collection caps.
        self.bank_items.truncate(MAX_BANK_ITEMS);
        for item in &mut self.bank_items {
            canonicalize_stored_item(item);
        }
        self.stash_items.truncate(MAX_STASH_ITEMS);
        for item in &mut self.stash_items {
            canonicalize_stored_item(item);
        }

        // Normalize Badass Challenge progress: trim/deduplicate IDs (case-insensitive, keeping
        // the furthest `(completed_tier, current_value)` entry), clamp tier `0..=5`, and cap count.
        let mut challenge_indices: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut clean_challenges: Vec<SavedChallengeProgress> =
            Vec::with_capacity(self.challenge_progress.len().min(MAX_SAVED_CHALLENGES));
        for mut ch in self.challenge_progress.drain(..) {
            let trimmed = ch.id.trim();
            if trimmed.is_empty() || trimmed.len() > MAX_CHALLENGE_ID_LEN {
                continue;
            }
            ch.completed_tier = ch.completed_tier.min(MAX_CHALLENGE_TIER);
            let key = trimmed.to_ascii_lowercase();
            if let Some(&existing_idx) = challenge_indices.get(&key) {
                let existing = &mut clean_challenges[existing_idx];
                if (ch.completed_tier, ch.current_value)
                    > (existing.completed_tier, existing.current_value)
                {
                    existing.current_value = ch.current_value;
                    existing.completed_tier = ch.completed_tier;
                }
            } else if clean_challenges.len() < MAX_SAVED_CHALLENGES {
                ch.id = trimmed.to_owned();
                challenge_indices.insert(key, clean_challenges.len());
                clean_challenges.push(ch);
            }
        }
        self.challenge_progress = clean_challenges;
    }

    /// True when any optional `OWBK` Bank / Secret Stash storage items are present.
    pub fn has_bank_section(&self) -> bool {
        !self.bank_items.is_empty() || !self.stash_items.is_empty()
    }

    /// True when any optional `OWCH` Badass Challenge progress records are present.
    pub fn has_challenge_section(&self) -> bool {
        !self.challenge_progress.is_empty()
    }

    /// True when any optional `OWHD` host-detail extension field carries non-default data.
    pub fn has_host_detail_extension(&self) -> bool {
        self.world.backpack_sdu_level != 0
            || self.world.bank_sdu_level != 0
            || !self.world.badass_bonuses_enabled
            || self
                .world
                .badass_stat_bonuses_pct
                .iter()
                .any(|&v| v != 0.0)
            || self.weapons.iter().any(|w| w.detail.is_some())
            || self.gear.iter().any(|g| g.detail.is_some())
    }

    /// Deterministically encode this save into the `OWSV` v1 OpenWillow host-session binary format
    /// (`UNVERIFIED` host stand-in, NOT the native BL2 `.sav` format).
    ///
    /// Runs [`Self::validate`] before encoding and appends a trailing IEEE CRC-32 over the entire
    /// header + payload.
    pub fn encode_host_session(&self) -> Result<Vec<u8>, SaveError> {
        self.validate()?;

        let mut out = Vec::with_capacity(256);
        // Header: magic + wire version.
        out.extend_from_slice(&HOST_SESSION_MAGIC);
        write_u32(&mut out, HOST_SESSION_VERSION);

        // Top-level identity fields.
        write_u32(&mut out, self.save_slot_id);
        write_u32(&mut out, self.schema_version);

        // Character identity.
        write_str(&mut out, &self.character.character_class)?;
        write_str(&mut out, &self.character.character_name)?;
        write_u32(&mut out, self.character.level);
        write_i64(&mut out, self.character.experience);
        write_u32(&mut out, self.character.skill_points_unspent);
        write_str(&mut out, &self.character.head_customization)?;
        write_str(&mut out, &self.character.skin_customization)?;

        // Wallet.
        write_u32(&mut out, self.wallet.money);
        write_u32(&mut out, self.wallet.eridium);
        write_u32(&mut out, self.wallet.seraph_crystals);
        write_u32(&mut out, self.wallet.torgue_tokens);

        // Ammo pools.
        write_len(&mut out, self.ammo_pools.len())?;
        for pool in &self.ammo_pools {
            write_str(&mut out, &pool.pool_key)?;
            write_u32(&mut out, pool.current);
            write_u32(&mut out, pool.max);
            out.push(pool.sdu_level);
        }

        // Skills.
        write_len(&mut out, self.skills.len())?;
        for skill in &self.skills {
            write_str(&mut out, &skill.skill_path)?;
            out.push(skill.grade);
        }

        // Weapons.
        write_len(&mut out, self.weapons.len())?;
        for weapon in &self.weapons {
            write_str(&mut out, &weapon.balance_path)?;
            write_str(&mut out, &weapon.definition_path)?;
            write_str(&mut out, &weapon.manufacturer)?;
            write_str(&mut out, &weapon.title)?;
            out.push(weapon.weapon_family);
            write_u32(&mut out, weapon.level);
            write_str(&mut out, &weapon.rarity_name)?;
            write_i32(&mut out, weapon.monetary_value);
            write_len(&mut out, weapon.part_paths.len())?;
            for part in &weapon.part_paths {
                write_str(&mut out, part)?;
            }
            match weapon.equipped_slot {
                None => out.push(0),
                Some(slot) => {
                    out.push(1);
                    out.push(slot);
                }
            }
            out.push(weapon.mark.to_u8());
        }

        // Gear.
        write_len(&mut out, self.gear.len())?;
        for item in &self.gear {
            out.push(item.slot_kind.to_u8());
            write_str(&mut out, &item.balance_path)?;
            write_str(&mut out, &item.definition_path)?;
            write_str(&mut out, &item.manufacturer)?;
            write_str(&mut out, &item.title)?;
            write_u32(&mut out, item.level);
            write_str(&mut out, &item.rarity_name)?;
            write_i32(&mut out, item.monetary_value);
            write_len(&mut out, item.part_paths.len())?;
            for part in &item.part_paths {
                write_str(&mut out, part)?;
            }
            out.push(u8::from(item.equipped));
            out.push(item.mark.to_u8());
        }

        // Missions.
        write_len(&mut out, self.missions.len())?;
        for mission in &self.missions {
            write_str(&mut out, &mission.mission_path)?;
            out.push(mission.status.to_u8());
            write_len(&mut out, mission.objective_progress.len())?;
            for &progress in &mission.objective_progress {
                write_i32(&mut out, progress);
            }
            out.push(u8::from(mission.active_tracked));
        }

        // World state.
        write_str(&mut out, &self.world.last_map_name)?;
        write_str(&mut out, &self.world.last_travel_station)?;
        write_len(&mut out, self.world.visited_teleporters.len())?;
        for station in &self.world.visited_teleporters {
            write_str(&mut out, station)?;
        }
        out.push(self.world.playthrough_index);
        write_u32(&mut out, self.world.backpack_capacity);
        out.push(self.world.active_weapon_slot);
        let canonical_play_time = if self.world.play_time_seconds == 0.0 {
            0.0_f64
        } else {
            self.world.play_time_seconds
        };
        write_u64(&mut out, canonical_play_time.to_bits());
        write_u32(&mut out, self.world.badass_rank);
        write_u32(&mut out, self.world.badass_tokens);

        // Optional additive campaign progression section (`OWCM`, lane STORY-D1, UNVERIFIED).
        // Omitted when equal to `CampaignSaveState::default()` after sanitization so saves without
        // campaign state remain byte-identical to legacy `OWSV` v1 snapshots.
        let mut clean_campaign = self.campaign.clone();
        clean_campaign.sanitize();
        if !clean_campaign.is_default_empty() {
            let campaign_kv = encode_campaign_kv(&clean_campaign);
            if campaign_kv.len() > MAX_CAMPAIGN_KV_BYTES {
                return Err(SaveError::InvalidCampaign(
                    CampaignCodecError::PayloadTooLarge {
                        size: campaign_kv.len(),
                        max: MAX_CAMPAIGN_KV_BYTES,
                    },
                ));
            }
            out.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
            write_len(&mut out, campaign_kv.len())?;
            out.extend_from_slice(campaign_kv.as_bytes());
        }

        // Optional additive host-detail binary extension section (`OWHD`, lane WA-10, UNVERIFIED).
        // Omitted when all extended weapon/gear/SDU/Badass Rank fields are default so legacy v1
        // snapshots remain byte-identical.
        if self.has_host_detail_extension() {
            let detail_bytes = encode_host_detail_section(self)?;
            out.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
            write_u32(&mut out, HOST_DETAIL_SECTION_VERSION);
            write_len(&mut out, detail_bytes.len())?;
            out.extend_from_slice(&detail_bytes);
        }

        // Optional additive Sanctuary Bank & Claptrap's Secret Stash section (`OWBK`, Wave 13,
        // UNVERIFIED). Omitted when both vectors are empty for full backward compatibility.
        if self.has_bank_section() {
            let bank_bytes = encode_bank_section(&self.bank_items, &self.stash_items)?;
            out.extend_from_slice(&BANK_SECTION_MAGIC);
            write_u32(&mut out, BANK_SECTION_VERSION);
            write_len(&mut out, bank_bytes.len())?;
            out.extend_from_slice(&bank_bytes);
        }

        // Optional additive Badass Challenge progress section (`OWCH`, Wave 13, UNVERIFIED).
        // Omitted when empty for full backward compatibility.
        if self.has_challenge_section() {
            let challenge_bytes = encode_challenge_section(&self.challenge_progress)?;
            out.extend_from_slice(&CHALLENGE_SECTION_MAGIC);
            write_u32(&mut out, CHALLENGE_SECTION_VERSION);
            write_len(&mut out, challenge_bytes.len())?;
            out.extend_from_slice(&challenge_bytes);
        }

        let total_size = out.len().saturating_add(TRAILER_LEN);
        if total_size > MAX_SESSION_BYTES {
            return Err(SaveError::PayloadTooLarge {
                size: total_size,
                max: MAX_SESSION_BYTES,
            });
        }

        let crc = crc32_ieee(&out);
        write_u32(&mut out, crc);
        Ok(out)
    }

    /// Decode an `OWSV` v1 host-session snapshot into a validated `PlayerSaveGame`.
    ///
    /// Convenience alias for the module-level [`decode_host_session`] function.
    pub fn decode_host_session(bytes: &[u8]) -> Result<Self, SaveError> {
        decode_host_session(bytes)
    }

    /// Read and decode an `OWSV` v1 host-session snapshot from `path`, falling back to its clean
    /// `.bak` sibling if the primary file is missing, truncated, or corrupted.
    pub fn load_with_backup_fallback(path: &Path) -> Result<(Self, LoadRecovery), SaveError> {
        read_host_session_file_with_backup_fallback(path)
    }
}

/// Decode and validate an `OWSV` v1 OpenWillow host-session binary buffer (`UNVERIFIED` host
/// stand-in, NOT the native BL2 `.sav` format).
///
/// Enforces `MAX_SESSION_BYTES`, magic, version, and trailing IEEE CRC-32 **before** allocating
/// any collection or string, then validates every length prefix, UTF-8 slice, discriminant, and
/// model invariant, rejecting trailing bytes.
pub fn decode_host_session(bytes: &[u8]) -> Result<PlayerSaveGame, SaveError> {
    if bytes.len() > MAX_SESSION_BYTES {
        return Err(SaveError::PayloadTooLarge {
            size: bytes.len(),
            max: MAX_SESSION_BYTES,
        });
    }
    if bytes.len() < HEADER_LEN + TRAILER_LEN {
        return Err(SaveError::UnexpectedEof {
            context: "host session header/trailer",
        });
    }

    let magic: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if magic != HOST_SESSION_MAGIC {
        return Err(SaveError::InvalidMagic { found: magic });
    }

    let wire_version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if wire_version != HOST_SESSION_VERSION {
        return Err(SaveError::UnsupportedSchemaVersion {
            found: wire_version,
            expected: HOST_SESSION_VERSION,
        });
    }

    // Verify CRC-32 over header + payload BEFORE allocating anything.
    let body_end = bytes.len() - TRAILER_LEN;
    let body = &bytes[..body_end];
    let expected_crc = u32::from_le_bytes([
        bytes[body_end],
        bytes[body_end + 1],
        bytes[body_end + 2],
        bytes[body_end + 3],
    ]);
    let actual_crc = crc32_ieee(body);
    if actual_crc != expected_crc {
        return Err(SaveError::ChecksumMismatch {
            expected: expected_crc,
            actual: actual_crc,
        });
    }

    let mut cur = DecoderCursor::new(&body[HEADER_LEN..]);

    let save_slot_id = cur.read_u32("save_slot_id")?;
    let schema_version = cur.read_u32("schema_version")?;
    if schema_version != HOST_SESSION_VERSION {
        return Err(SaveError::UnsupportedSchemaVersion {
            found: schema_version,
            expected: HOST_SESSION_VERSION,
        });
    }

    // Character identity.
    let character = SaveCharacterIdentity {
        character_class: cur.read_string("character.character_class")?,
        character_name: cur.read_string("character.character_name")?,
        level: cur.read_u32("character.level")?,
        experience: cur.read_i64("character.experience")?,
        skill_points_unspent: cur.read_u32("character.skill_points_unspent")?,
        head_customization: cur.read_string("character.head_customization")?,
        skin_customization: cur.read_string("character.skin_customization")?,
    };

    // Wallet.
    let wallet = SaveWallet {
        money: cur.read_u32("wallet.money")?,
        eridium: cur.read_u32("wallet.eridium")?,
        seraph_crystals: cur.read_u32("wallet.seraph_crystals")?,
        torgue_tokens: cur.read_u32("wallet.torgue_tokens")?,
    };

    // Ammo pools (min serialized entry size: 4B key len + 4B current + 4B max + 1B sdu = 13B).
    let ammo_count = cur.read_bounded_count("ammo_pools", MAX_AMMO_POOLS, 13)?;
    let mut ammo_pools = Vec::with_capacity(ammo_count);
    for _ in 0..ammo_count {
        let pool_key = cur.read_string("ammo_pools[].pool_key")?;
        let current = cur.read_u32("ammo_pools[].current")?;
        let max = cur.read_u32("ammo_pools[].max")?;
        let sdu_level = cur.read_u8("ammo_pools[].sdu_level")?;
        ammo_pools.push(SaveAmmoPool {
            pool_key,
            current,
            max,
            sdu_level,
        });
    }

    // Skills (min serialized entry size: 4B path len + 1B grade = 5B).
    let skill_count = cur.read_bounded_count("skills", MAX_SKILLS, 5)?;
    let mut skills = Vec::with_capacity(skill_count);
    for _ in 0..skill_count {
        let skill_path = cur.read_string("skills[].skill_path")?;
        let grade = cur.read_u8("skills[].grade")?;
        skills.push(SaveSkillAllocation { skill_path, grade });
    }

    // Weapons (min serialized entry size: 5*4B str lens + 1B family + 4B level + 4B value +
    // 4B parts count + 1B slot tag + 1B mark = 35B).
    let weapon_count = cur.read_bounded_count("weapons", MAX_WEAPONS, 35)?;
    let mut weapons = Vec::with_capacity(weapon_count);
    for _ in 0..weapon_count {
        let balance_path = cur.read_string("weapons[].balance_path")?;
        let definition_path = cur.read_string("weapons[].definition_path")?;
        let manufacturer = cur.read_string("weapons[].manufacturer")?;
        let title = cur.read_string("weapons[].title")?;
        let weapon_family = cur.read_u8("weapons[].weapon_family")?;
        let level = cur.read_u32("weapons[].level")?;
        let rarity_name = cur.read_string("weapons[].rarity_name")?;
        let monetary_value = cur.read_i32("weapons[].monetary_value")?;
        let part_count = cur.read_bounded_count("weapons[].part_paths", MAX_PARTS_PER_ITEM, 4)?;
        let mut part_paths = Vec::with_capacity(part_count);
        for _ in 0..part_count {
            part_paths.push(cur.read_string("weapons[].part_paths[]")?);
        }
        let equipped_slot = match cur.read_u8("weapons[].equipped_slot.tag")? {
            0 => None,
            1 => Some(cur.read_u8("weapons[].equipped_slot.value")?),
            value => {
                return Err(SaveError::InvalidTag {
                    field: "weapons[].equipped_slot",
                    value,
                });
            }
        };
        let mark = SaveItemMark::from_u8(cur.read_u8("weapons[].mark")?, "weapons[].mark")?;
        weapons.push(SaveWeaponRecord {
            balance_path,
            definition_path,
            manufacturer,
            title,
            weapon_family,
            level,
            rarity_name,
            monetary_value,
            part_paths,
            equipped_slot,
            mark,
            detail: None,
        });
    }

    // Gear (min serialized entry size: 1B kind + 5*4B str lens + 4B level + 4B value +
    // 4B parts count + 1B equipped + 1B mark = 35B).
    let gear_count = cur.read_bounded_count("gear", MAX_GEAR, 35)?;
    let mut gear = Vec::with_capacity(gear_count);
    for _ in 0..gear_count {
        let slot_kind =
            SaveGearSlotKind::from_u8(cur.read_u8("gear[].slot_kind")?, "gear[].slot_kind")?;
        let balance_path = cur.read_string("gear[].balance_path")?;
        let definition_path = cur.read_string("gear[].definition_path")?;
        let manufacturer = cur.read_string("gear[].manufacturer")?;
        let title = cur.read_string("gear[].title")?;
        let level = cur.read_u32("gear[].level")?;
        let rarity_name = cur.read_string("gear[].rarity_name")?;
        let monetary_value = cur.read_i32("gear[].monetary_value")?;
        let part_count = cur.read_bounded_count("gear[].part_paths", MAX_PARTS_PER_ITEM, 4)?;
        let mut part_paths = Vec::with_capacity(part_count);
        for _ in 0..part_count {
            part_paths.push(cur.read_string("gear[].part_paths[]")?);
        }
        let equipped = cur.read_bool("gear[].equipped")?;
        let mark = SaveItemMark::from_u8(cur.read_u8("gear[].mark")?, "gear[].mark")?;
        gear.push(SaveGearRecord {
            slot_kind,
            balance_path,
            definition_path,
            manufacturer,
            title,
            level,
            rarity_name,
            monetary_value,
            part_paths,
            equipped,
            mark,
            detail: None,
        });
    }

    // Missions (min serialized entry size: 4B path len + 1B status + 4B progress count +
    // 1B tracked = 10B).
    let mission_count = cur.read_bounded_count("missions", MAX_MISSIONS, 10)?;
    let mut missions = Vec::with_capacity(mission_count);
    for _ in 0..mission_count {
        let mission_path = cur.read_string("missions[].mission_path")?;
        let status = SaveMissionStatus::from_u8(
            cur.read_u8("missions[].status")?,
            "missions[].status",
        )?;
        let obj_count = cur.read_bounded_count(
            "missions[].objective_progress",
            MAX_OBJECTIVES_PER_MISSION,
            4,
        )?;
        let mut objective_progress = Vec::with_capacity(obj_count);
        for _ in 0..obj_count {
            objective_progress.push(cur.read_i32("missions[].objective_progress[]")?);
        }
        let active_tracked = cur.read_bool("missions[].active_tracked")?;
        missions.push(SaveMissionRecord {
            mission_path,
            status,
            objective_progress,
            active_tracked,
        });
    }

    // World state.
    let last_map_name = cur.read_string("world.last_map_name")?;
    let last_travel_station = cur.read_string("world.last_travel_station")?;
    let teleporter_count =
        cur.read_bounded_count("world.visited_teleporters", MAX_TELEPORTERS, 4)?;
    let mut visited_teleporters = Vec::with_capacity(teleporter_count);
    for _ in 0..teleporter_count {
        visited_teleporters.push(cur.read_string("world.visited_teleporters[]")?);
    }
    let playthrough_index = cur.read_u8("world.playthrough_index")?;
    let backpack_capacity = cur.read_u32("world.backpack_capacity")?;
    let active_weapon_slot = cur.read_u8("world.active_weapon_slot")?;
    let raw_play_time_seconds = f64::from_bits(cur.read_u64("world.play_time_seconds")?);
    let play_time_seconds = if raw_play_time_seconds == 0.0 {
        0.0
    } else {
        raw_play_time_seconds
    };
    let badass_rank = cur.read_u32("world.badass_rank")?;
    let badass_tokens = cur.read_u32("world.badass_tokens")?;

    // Optional additive extension sections (`OWCM` campaign KV, `OWHD` host details, `OWBK`
    // bank/stash items, `OWCH` challenge progress). Legacy `OWSV` v1/`OWHD` v1/v2 files end cleanly
    // here; each optional section may appear at most once in any order, and duplicates or unknown
    // trailing bytes are strictly rejected.
    let mut campaign_opt: Option<CampaignSaveState> = None;
    let mut saw_host_detail = false;
    let mut saw_bank_section = false;
    let mut saw_challenge_section = false;
    let mut backpack_sdu_level: u8 = 0;
    let mut bank_sdu_level: u8 = 0;
    let mut badass_bonuses_enabled = true;
    let mut badass_stat_bonuses_pct = [0.0_f32; BADASS_STAT_COUNT];
    let mut bank_items: Vec<HostStoredItem> = Vec::new();
    let mut stash_items: Vec<HostStoredItem> = Vec::new();
    let mut challenge_progress: Vec<SavedChallengeProgress> = Vec::new();

    while let Some(tag) = cur.peek_magic() {
        if tag == CAMPAIGN_SECTION_MAGIC && campaign_opt.is_none() {
            let _ = cur.read_exact(4, "campaign.magic")?;
            let kv_len_u32 = cur.read_u32("campaign.len")?;
            let kv_len = usize::try_from(kv_len_u32).map_err(|_| {
                SaveError::InvalidCampaign(CampaignCodecError::PayloadTooLarge {
                    size: usize::MAX,
                    max: MAX_CAMPAIGN_KV_BYTES,
                })
            })?;
            if kv_len > MAX_CAMPAIGN_KV_BYTES {
                return Err(SaveError::InvalidCampaign(
                    CampaignCodecError::PayloadTooLarge {
                        size: kv_len,
                        max: MAX_CAMPAIGN_KV_BYTES,
                    },
                ));
            }
            let raw_kv = cur.read_exact(kv_len, "campaign.kv")?;
            let kv_text = std::str::from_utf8(raw_kv).map_err(|_| SaveError::InvalidUtf8 {
                field: "campaign.kv",
            })?;
            campaign_opt = Some(decode_campaign_kv(kv_text).map_err(SaveError::InvalidCampaign)?);
        } else if tag == HOST_DETAIL_SECTION_MAGIC && !saw_host_detail {
            let _ = cur.read_exact(4, "host_detail.magic")?;
            let sec_version = cur.read_u32("host_detail.version")?;
            if sec_version != LEGACY_HOST_DETAIL_SECTION_VERSION
                && sec_version != HOST_DETAIL_SECTION_VERSION
            {
                return Err(SaveError::UnsupportedSchemaVersion {
                    found: sec_version,
                    expected: HOST_DETAIL_SECTION_VERSION,
                });
            }
            let sec_len_u32 = cur.read_u32("host_detail.len")?;
            let sec_len = usize::try_from(sec_len_u32).map_err(|_| SaveError::PayloadTooLarge {
                size: usize::MAX,
                max: MAX_SESSION_BYTES,
            })?;
            if sec_len > MAX_SESSION_BYTES {
                return Err(SaveError::PayloadTooLarge {
                    size: sec_len,
                    max: MAX_SESSION_BYTES,
                });
            }
            let raw_sec = cur.read_exact(sec_len, "host_detail.body")?;
            decode_host_detail_section(
                raw_sec,
                sec_version,
                &mut weapons,
                &mut gear,
                &mut backpack_sdu_level,
                &mut bank_sdu_level,
                &mut badass_bonuses_enabled,
                &mut badass_stat_bonuses_pct,
            )?;
            saw_host_detail = true;
        } else if tag == BANK_SECTION_MAGIC && !saw_bank_section {
            let _ = cur.read_exact(4, "bank.magic")?;
            let sec_version = cur.read_u32("bank.version")?;
            if sec_version != BANK_SECTION_VERSION {
                return Err(SaveError::UnsupportedSchemaVersion {
                    found: sec_version,
                    expected: BANK_SECTION_VERSION,
                });
            }
            let sec_len_u32 = cur.read_u32("bank.len")?;
            let sec_len = usize::try_from(sec_len_u32).map_err(|_| SaveError::PayloadTooLarge {
                size: usize::MAX,
                max: MAX_SESSION_BYTES,
            })?;
            if sec_len > MAX_SESSION_BYTES {
                return Err(SaveError::PayloadTooLarge {
                    size: sec_len,
                    max: MAX_SESSION_BYTES,
                });
            }
            let raw_sec = cur.read_exact(sec_len, "bank.body")?;
            let (decoded_bank, decoded_stash) = decode_bank_section(raw_sec)?;
            bank_items = decoded_bank;
            stash_items = decoded_stash;
            saw_bank_section = true;
        } else if tag == CHALLENGE_SECTION_MAGIC && !saw_challenge_section {
            let _ = cur.read_exact(4, "challenges.magic")?;
            let sec_version = cur.read_u32("challenges.version")?;
            if sec_version != CHALLENGE_SECTION_VERSION {
                return Err(SaveError::UnsupportedSchemaVersion {
                    found: sec_version,
                    expected: CHALLENGE_SECTION_VERSION,
                });
            }
            let sec_len_u32 = cur.read_u32("challenges.len")?;
            let sec_len = usize::try_from(sec_len_u32).map_err(|_| SaveError::PayloadTooLarge {
                size: usize::MAX,
                max: MAX_SESSION_BYTES,
            })?;
            if sec_len > MAX_SESSION_BYTES {
                return Err(SaveError::PayloadTooLarge {
                    size: sec_len,
                    max: MAX_SESSION_BYTES,
                });
            }
            let raw_sec = cur.read_exact(sec_len, "challenges.body")?;
            challenge_progress = decode_challenge_section(raw_sec)?;
            saw_challenge_section = true;
        } else {
            break;
        }
    }
    let campaign = campaign_opt.unwrap_or_default();

    if cur.remaining() != 0 {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    }

    let save = PlayerSaveGame {
        save_slot_id,
        schema_version,
        character,
        wallet,
        ammo_pools,
        skills,
        weapons,
        gear,
        missions,
        world: SaveWorldState {
            last_map_name,
            last_travel_station,
            visited_teleporters,
            playthrough_index,
            backpack_capacity,
            active_weapon_slot,
            play_time_seconds,
            badass_rank,
            badass_tokens,
            backpack_sdu_level,
            bank_sdu_level,
            badass_bonuses_enabled,
            badass_stat_bonuses_pct,
        },
        campaign,
        bank_items,
        stash_items,
        challenge_progress,
    };
    save.validate()?;
    Ok(save)
}

/// Recovery status reported when loading a host save or profile file with backup fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoadRecovery {
    /// The primary file decoded and validated cleanly.
    Primary,
    /// The primary file was missing, truncated, or corrupted; recovered from the clean `.bak` copy.
    RecoveredFromBackup,
}

/// Return the sibling backup path for `path` by appending `.bak` to its filename (e.g.,
/// `slot_01.owsv` -> `slot_01.owsv.bak`, `profile.owpf` -> `profile.owpf.bak`).
pub fn backup_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

pub(crate) fn read_file_bounded(
    path: &Path,
    max_bytes: usize,
    open_op: &'static str,
    stat_op: &'static str,
    read_op: &'static str,
) -> Result<Vec<u8>, SaveError> {
    let file = File::open(path).map_err(|source| SaveError::Io {
        operation: open_op,
        source,
    })?;
    let meta = file.metadata().map_err(|source| SaveError::Io {
        operation: stat_op,
        source,
    })?;
    if !meta.is_file() {
        return Err(SaveError::Io {
            operation: stat_op,
            source: io::Error::new(io::ErrorKind::InvalidInput, "path is not a regular file"),
        });
    }
    if meta.len() > max_bytes as u64 {
        return Err(SaveError::PayloadTooLarge {
            size: usize::try_from(meta.len()).unwrap_or(usize::MAX),
            max: max_bytes,
        });
    }

    let cap = usize::try_from(meta.len())
        .unwrap_or(max_bytes)
        .min(max_bytes);
    let mut bytes = Vec::with_capacity(cap);
    let limit = (max_bytes as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|source| SaveError::Io {
            operation: read_op,
            source,
        })?;
    if bytes.len() > max_bytes {
        return Err(SaveError::PayloadTooLarge {
            size: bytes.len(),
            max: max_bytes,
        });
    }
    Ok(bytes)
}

pub(crate) fn write_bytes_with_temp_file(
    target: &Path,
    bytes: &[u8],
    create_op: &'static str,
    write_op: &'static str,
    sync_op: &'static str,
) -> Result<PathBuf, SaveError> {
    let tmp_path = sibling_temp_path(target);
    let write_result = (|| -> Result<(), SaveError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|source| SaveError::Io {
                operation: create_op,
                source,
            })?;
        file.write_all(bytes).map_err(|source| SaveError::Io {
            operation: write_op,
            source,
        })?;
        file.sync_all().map_err(|source| SaveError::Io {
            operation: sync_op,
            source,
        })?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(tmp_path)
}

pub(crate) fn write_file_with_backup_rotation<F>(
    path: &Path,
    encoded: &[u8],
    max_bytes: usize,
    validate_existing: F,
    label: &'static str,
) -> Result<(), SaveError>
where
    F: FnOnce(&[u8]) -> bool,
{
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| SaveError::Io {
            operation: "create_dir_all",
            source,
        })?;
    }

    // Write the new payload to a sibling temp file and sync it before touching either primary or
    // backup so any write/sync failure leaves existing files byte-identical.
    let tmp_path = write_bytes_with_temp_file(
        path,
        encoded,
        if label == "profile" {
            "create temp profile file"
        } else {
            "create temp session file"
        },
        if label == "profile" {
            "write temp profile file"
        } else {
            "write temp session file"
        },
        if label == "profile" {
            "sync temp profile file"
        } else {
            "sync temp session file"
        },
    )?;

    // Only rotate `path` -> `path.bak` when the existing primary is a valid regular file; never
    // overwrite a clean backup with a truncated or corrupted primary.
    let existing_valid_bytes = read_file_bounded(
        path,
        max_bytes,
        "open existing file for backup",
        "stat existing file for backup",
        "read existing file for backup",
    )
    .ok()
    .filter(|bytes| validate_existing(bytes));

    if let Some(old_bytes) = existing_valid_bytes {
        let bak_path = backup_path(path);
        let bak_tmp = match write_bytes_with_temp_file(
            &bak_path,
            &old_bytes,
            "create temp backup file",
            "write temp backup file",
            "sync temp backup file",
        ) {
            Ok(p) => p,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        };
        if let Err(source) = fs::rename(&bak_tmp, &bak_path) {
            let _ = fs::remove_file(&bak_tmp);
            let _ = fs::remove_file(&tmp_path);
            return Err(SaveError::Io {
                operation: "rename temp backup file",
                source,
            });
        }
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SaveError::Io {
            operation: if label == "profile" {
                "rename temp profile file"
            } else {
                "rename temp session file"
            },
            source,
        });
    }

    Ok(())
}

/// Atomically persist `save` in the `OWSV` v1 host-session format by writing to a unique sibling
/// temporary file, flushing it to disk, rotating a clean `.bak` copy when the existing primary
/// file validates cleanly, and renaming the new file into place.
///
/// Validates and encodes `save` before touching the filesystem, so an invalid save never modifies
/// an existing file or backup on disk. A truncated or corrupted primary never overwrites a clean
/// `.bak` copy.
pub fn write_host_session_file(path: &Path, save: &PlayerSaveGame) -> Result<(), SaveError> {
    let encoded = save.encode_host_session()?;
    write_file_with_backup_rotation(
        path,
        &encoded,
        MAX_SESSION_BYTES,
        |existing| decode_host_session(existing).is_ok(),
        "session",
    )
}

/// Read, size-check, and decode an `OWSV` v1 host-session snapshot from `path`.
///
/// Enforces `MAX_SESSION_BYTES` both via file metadata and via a bounded reader so an oversized
/// file is rejected without unbounded memory allocation.
pub fn read_host_session_file(path: &Path) -> Result<PlayerSaveGame, SaveError> {
    let bytes = read_file_bounded(
        path,
        MAX_SESSION_BYTES,
        "open session file",
        "stat session file",
        "read session file",
    )?;
    decode_host_session(&bytes)
}

/// Read an `OWSV` v1 host-session snapshot from `path`, cleanly falling back to its sibling
/// `.bak` copy if the primary file is missing, truncated, or corrupted.
///
/// Strictly non-mutating: never overwrites or deletes files on disk. When recovery falls back to
/// `.bak`, returns `Ok((save, LoadRecovery::RecoveredFromBackup))`. If both primary and backup fail,
/// returns the primary file's [`SaveError`].
pub fn read_host_session_file_with_backup_fallback(
    path: &Path,
) -> Result<(PlayerSaveGame, LoadRecovery), SaveError> {
    match read_host_session_file(path) {
        Ok(save) => Ok((save, LoadRecovery::Primary)),
        Err(primary_err) => {
            let bak = backup_path(path);
            match read_host_session_file(&bak) {
                Ok(save) => Ok((save, LoadRecovery::RecoveredFromBackup)),
                Err(_) => Err(primary_err),
            }
        }
    }
}

/// Convenience alias for [`read_host_session_file_with_backup_fallback`].
pub fn load_with_backup_fallback(path: &Path) -> Result<(PlayerSaveGame, LoadRecovery), SaveError> {
    read_host_session_file_with_backup_fallback(path)
}

pub(crate) fn sibling_temp_path(target: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("session");
    let tmp_name = format!(".{file_name}.tmp.{pid}.{seq}");
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

pub(crate) fn check_str_len_max(field: &'static str, value: &str, max: usize) -> Result<(), SaveError> {
    if value.len() > max {
        return Err(SaveError::StringTooLong {
            field,
            len: value.len(),
            max,
        });
    }
    Ok(())
}

fn check_str_len(field: &'static str, value: &str) -> Result<(), SaveError> {
    check_str_len_max(field, value, MAX_STR_LEN)
}

pub(crate) fn check_collection_len(field: &'static str, count: usize, max: usize) -> Result<(), SaveError> {
    if count > max {
        return Err(SaveError::CollectionTooLarge { field, count, max });
    }
    Ok(())
}

fn check_finite_f64(field: &'static str, value: f64) -> Result<(), SaveError> {
    if !value.is_finite() {
        return Err(SaveError::InvalidFloat { field });
    }
    Ok(())
}

fn check_finite_f32(field: &'static str, value: f32) -> Result<(), SaveError> {
    if !value.is_finite() {
        return Err(SaveError::InvalidFloat { field });
    }
    Ok(())
}

fn check_non_neg_finite_f64(field: &'static str, value: f64) -> Result<(), SaveError> {
    if !value.is_finite() || value < 0.0 {
        return Err(SaveError::InvalidFloat { field });
    }
    Ok(())
}

fn check_non_neg_finite_f32(field: &'static str, value: f32) -> Result<(), SaveError> {
    if !value.is_finite() || value < 0.0 {
        return Err(SaveError::InvalidFloat { field });
    }
    Ok(())
}

fn canonical_f32(value: f32) -> f32 {
    if value == 0.0 { 0.0 } else { value }
}

fn canonical_f64(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn sanitize_non_neg_f64(value: f64, fallback: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        canonical_f64(value)
    } else {
        fallback
    }
}

fn sanitize_finite_f64(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        canonical_f64(value)
    } else {
        fallback
    }
}

fn validate_weapon_detail(detail: &SaveWeaponDetail) -> Result<(), SaveError> {
    check_non_neg_finite_f64("weapons[].detail.damage", detail.damage)?;
    check_non_neg_finite_f64("weapons[].detail.fire_interval", detail.fire_interval)?;
    if let Some(p) = detail.projectiles {
        check_non_neg_finite_f64("weapons[].detail.projectiles", p)?;
    }
    if let Some(r) = detail.range {
        check_non_neg_finite_f64("weapons[].detail.range", r)?;
    }
    check_non_neg_finite_f64("weapons[].detail.burst_interval", detail.burst_interval)?;
    check_non_neg_finite_f64("weapons[].detail.spread_degrees", detail.spread_degrees)?;
    if let Some(rt) = detail.reload_time {
        check_non_neg_finite_f64("weapons[].detail.reload_time", rt)?;
    }
    if !detail.reload_complete_percent.is_finite()
        || !(0.0..=1.0).contains(&detail.reload_complete_percent)
    {
        return Err(SaveError::InvalidFloat {
            field: "weapons[].detail.reload_complete_percent",
        });
    }
    if let Some(ref elem) = detail.card_element {
        check_str_len("weapons[].detail.card_element", elem)?;
    }
    if let Some(dps) = detail.card_status_dps {
        check_non_neg_finite_f32("weapons[].detail.card_status_dps", dps)?;
    }
    if let Some(ch) = detail.card_status_chance {
        check_non_neg_finite_f32("weapons[].detail.card_status_chance", ch)?;
    }
    if let Some(acc) = detail.card_accuracy {
        check_non_neg_finite_f32("weapons[].detail.card_accuracy", acc)?;
    }
    check_collection_len(
        "weapons[].detail.card_text_lines",
        detail.card_text_lines.len(),
        MAX_CARD_TEXT_LINES,
    )?;
    for line in &detail.card_text_lines {
        check_str_len("weapons[].detail.card_text_lines[]", line)?;
    }
    if let Some(ref markup) = detail.card_fun_stats_markup {
        check_str_len_max(
            "weapons[].detail.card_fun_stats_markup",
            markup,
            MAX_MARKUP_LEN,
        )?;
    }
    if let Some(ref path) = detail.gestalt_def_path {
        check_str_len("weapons[].detail.gestalt_def_path", path)?;
    }
    check_collection_len(
        "weapons[].detail.nongestalt_meshes",
        detail.nongestalt_meshes.len(),
        MAX_PARTS_PER_ITEM,
    )?;
    for mesh in &detail.nongestalt_meshes {
        check_str_len("weapons[].detail.nongestalt_meshes[]", mesh)?;
    }
    if let Some(ref path) = detail.skin_material_path {
        check_str_len("weapons[].detail.skin_material_path", path)?;
    }
    check_collection_len(
        "weapons[].detail.part_vector_overrides",
        detail.part_vector_overrides.len(),
        MAX_VECTOR_OVERRIDES,
    )?;
    for (name, rgba) in &detail.part_vector_overrides {
        check_str_len("weapons[].detail.part_vector_overrides[].name", name)?;
        for &c in rgba {
            check_finite_f32("weapons[].detail.part_vector_overrides[].rgba", c)?;
        }
    }
    if detail.fire_kind > 3 {
        return Err(SaveError::InvalidTag {
            field: "weapons[].detail.fire_kind",
            value: detail.fire_kind,
        });
    }
    check_non_neg_finite_f64("weapons[].detail.speed_uu_s", detail.speed_uu_s)?;
    check_finite_f64("weapons[].detail.air_friction", detail.air_friction)?;
    check_finite_f64("weapons[].detail.gravity_scale", detail.gravity_scale)?;
    check_non_neg_finite_f64("weapons[].detail.trace_extent_uu", detail.trace_extent_uu)?;
    check_non_neg_finite_f64("weapons[].detail.max_lifetime_s", detail.max_lifetime_s)?;
    check_non_neg_finite_f64(
        "weapons[].detail.zoom_fire_interval_scale",
        detail.zoom_fire_interval_scale,
    )?;
    check_non_neg_finite_f64(
        "weapons[].detail.zoom_spread_scale",
        detail.zoom_spread_scale,
    )?;
    check_non_neg_finite_f64(
        "weapons[].detail.zoomed_recoil_anim_scale",
        detail.zoomed_recoil_anim_scale,
    )?;
    if let Some(sr) = detail.splash_radius {
        check_non_neg_finite_f64("weapons[].detail.splash_radius", sr)?;
    }
    check_non_neg_finite_f64(
        "weapons[].detail.splash_damage_scale",
        detail.splash_damage_scale,
    )?;
    Ok(())
}

fn validate_gear_detail(detail: &SaveGearDetail) -> Result<(), SaveError> {
    check_collection_len("gear[].detail.stats", detail.stats.len(), MAX_GEAR_STATS)?;
    for row in &detail.stats {
        check_str_len("gear[].detail.stats[].key", &row.key)?;
        check_str_len("gear[].detail.stats[].label", &row.label)?;
        check_finite_f32("gear[].detail.stats[].value", row.value)?;
        check_str_len("gear[].detail.stats[].display", &row.display)?;
    }
    if let Some(ref flavor) = detail.flavor {
        check_str_len("gear[].detail.flavor", flavor)?;
    }
    if let Some(ref elem) = detail.element {
        check_str_len("gear[].detail.element", elem)?;
    }
    if let Some(ref markup) = detail.fun_stats_markup {
        check_str_len_max("gear[].detail.fun_stats_markup", markup, MAX_MARKUP_LEN)?;
    }
    if let Some(ref path) = detail.gestalt_def_path {
        check_str_len("gear[].detail.gestalt_def_path", path)?;
    }
    if let Some(ref path) = detail.gestalt_mesh_path {
        check_str_len("gear[].detail.gestalt_mesh_path", path)?;
    }
    if let Some(ref path) = detail.skeletal_mesh_path {
        check_str_len("gear[].detail.skeletal_mesh_path", path)?;
    }
    if let Some(ref path) = detail.material_path {
        check_str_len("gear[].detail.material_path", path)?;
    }
    Ok(())
}

fn canonicalize_weapon_detail(detail: &mut SaveWeaponDetail) {
    detail.damage = sanitize_non_neg_f64(detail.damage, 10.0);
    detail.fire_interval = sanitize_non_neg_f64(detail.fire_interval, 0.25);
    detail.projectiles = detail
        .projectiles
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f64);
    detail.range = detail
        .range
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f64);
    detail.burst_interval = sanitize_non_neg_f64(detail.burst_interval, 0.0);
    detail.spread_degrees = sanitize_non_neg_f64(detail.spread_degrees, 0.0);
    detail.reload_time = detail
        .reload_time
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f64);
    detail.reload_complete_percent = if detail.reload_complete_percent.is_finite() {
        canonical_f64(detail.reload_complete_percent.clamp(0.0, 1.0))
    } else {
        0.75
    };
    detail.card_status_dps = detail
        .card_status_dps
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f32);
    detail.card_status_chance = detail
        .card_status_chance
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f32);
    detail.card_accuracy = detail
        .card_accuracy
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f32);
    for (_, rgba) in &mut detail.part_vector_overrides {
        for c in rgba.iter_mut() {
            *c = if c.is_finite() {
                canonical_f32(*c)
            } else {
                0.0
            };
        }
    }
    if detail.fire_kind > 3 {
        detail.fire_kind = 0;
    }
    detail.speed_uu_s = sanitize_non_neg_f64(detail.speed_uu_s, 0.0);
    detail.air_friction = sanitize_finite_f64(detail.air_friction, 0.0);
    detail.gravity_scale = sanitize_finite_f64(detail.gravity_scale, 0.0);
    detail.trace_extent_uu = sanitize_non_neg_f64(detail.trace_extent_uu, 0.0);
    detail.max_lifetime_s = sanitize_non_neg_f64(detail.max_lifetime_s, 5.0);
    detail.zoom_fire_interval_scale = sanitize_non_neg_f64(detail.zoom_fire_interval_scale, 1.0);
    detail.zoom_spread_scale = sanitize_non_neg_f64(detail.zoom_spread_scale, 1.0);
    detail.zoomed_recoil_anim_scale = sanitize_non_neg_f64(detail.zoomed_recoil_anim_scale, 0.1);
    detail.splash_radius = detail
        .splash_radius
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(canonical_f64);
    detail.splash_damage_scale = sanitize_non_neg_f64(detail.splash_damage_scale, 1.0);
}

fn canonicalize_gear_detail(detail: &mut SaveGearDetail) {
    for row in &mut detail.stats {
        row.value = if row.value.is_finite() {
            canonical_f32(row.value)
        } else {
            0.0
        };
    }
}

fn write_f32(out: &mut Vec<u8>, value: f32) {
    write_u32(out, canonical_f32(value).to_bits());
}

fn write_f64(out: &mut Vec<u8>, value: f64) {
    write_u64(out, canonical_f64(value).to_bits());
}

fn write_opt_f32(out: &mut Vec<u8>, value: Option<f32>) {
    match value {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            write_f32(out, v);
        }
    }
}

fn write_opt_f64(out: &mut Vec<u8>, value: Option<f64>) {
    match value {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            write_f64(out, v);
        }
    }
}

fn write_opt_i32(out: &mut Vec<u8>, value: Option<i32>) {
    match value {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            write_i32(out, v);
        }
    }
}

fn write_opt_bool(out: &mut Vec<u8>, value: Option<bool>) {
    match value {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            out.push(u8::from(v));
        }
    }
}

fn write_opt_str(out: &mut Vec<u8>, value: Option<&str>) -> Result<(), SaveError> {
    match value {
        None => out.push(0),
        Some(s) => {
            out.push(1);
            write_str(out, s)?;
        }
    }
    Ok(())
}

fn encode_host_detail_section(save: &PlayerSaveGame) -> Result<Vec<u8>, SaveError> {
    let mut out = Vec::with_capacity(128);
    out.push(save.world.backpack_sdu_level);
    out.push(save.world.bank_sdu_level);
    out.push(u8::from(save.world.badass_bonuses_enabled));
    for &pct in &save.world.badass_stat_bonuses_pct {
        write_f32(&mut out, pct);
    }

    write_len(&mut out, save.weapons.len())?;
    for weapon in &save.weapons {
        match weapon.detail.as_ref() {
            None => out.push(0),
            Some(d) => {
                out.push(1);
                write_weapon_detail_body(&mut out, d)?;
            }
        }
    }

    write_len(&mut out, save.gear.len())?;
    for item in &save.gear {
        match item.detail.as_ref() {
            None => out.push(0),
            Some(d) => {
                out.push(1);
                write_gear_detail_body(&mut out, d)?;
            }
        }
    }

    Ok(out)
}

fn write_weapon_detail_body(out: &mut Vec<u8>, d: &SaveWeaponDetail) -> Result<(), SaveError> {
    write_f64(out, d.damage);
    write_f64(out, d.fire_interval);
    write_opt_f64(out, d.projectiles);
    write_opt_f64(out, d.range);
    write_i32(out, d.automatic_burst_count);
    write_f64(out, d.burst_interval);
    write_f64(out, d.spread_degrees);
    write_opt_i32(out, d.clip_size);
    write_i32(out, d.shot_cost);
    write_opt_f64(out, d.reload_time);
    write_f64(out, d.reload_complete_percent);
    write_opt_i32(out, d.in_clip);
    write_opt_str(out, d.card_element.as_deref())?;
    write_opt_f32(out, d.card_status_dps);
    write_opt_f32(out, d.card_status_chance);
    write_opt_f32(out, d.card_accuracy);
    write_len(out, d.card_text_lines.len())?;
    for line in &d.card_text_lines {
        write_str(out, line)?;
    }
    write_opt_str(out, d.card_fun_stats_markup.as_deref())?;
    out.push(u8::from(d.mission_weapon));
    write_i32(out, d.grade_index);
    write_opt_str(out, d.gestalt_def_path.as_deref())?;
    write_len(out, d.nongestalt_meshes.len())?;
    for mesh in &d.nongestalt_meshes {
        write_str(out, mesh)?;
    }
    write_opt_str(out, d.skin_material_path.as_deref())?;
    write_len(out, d.part_vector_overrides.len())?;
    for (name, rgba) in &d.part_vector_overrides {
        write_str(out, name)?;
        for &c in rgba {
            write_f32(out, c);
        }
    }
    out.push(d.fire_kind);
    write_f64(out, d.speed_uu_s);
    write_f64(out, d.air_friction);
    write_f64(out, d.gravity_scale);
    write_f64(out, d.trace_extent_uu);
    write_f64(out, d.max_lifetime_s);
    write_f64(out, d.zoom_fire_interval_scale);
    write_f64(out, d.zoom_spread_scale);
    write_f64(out, d.zoomed_recoil_anim_scale);
    write_opt_f64(out, d.splash_radius);
    write_f64(out, d.splash_damage_scale);
    out.push(u8::from(d.splash_full_damage));
    Ok(())
}

fn write_gear_detail_body(out: &mut Vec<u8>, d: &SaveGearDetail) -> Result<(), SaveError> {
    write_len(out, d.stats.len())?;
    for row in &d.stats {
        write_str(out, &row.key)?;
        write_str(out, &row.label)?;
        write_f32(out, row.value);
        write_str(out, &row.display)?;
        out.push(row.decimals);
        write_opt_bool(out, row.higher_is_better);
    }
    write_opt_str(out, d.flavor.as_deref())?;
    write_i32(out, d.grade_index);
    write_opt_str(out, d.element.as_deref())?;
    write_opt_str(out, d.fun_stats_markup.as_deref())?;
    write_opt_str(out, d.gestalt_def_path.as_deref())?;
    write_opt_str(out, d.gestalt_mesh_path.as_deref())?;
    write_opt_str(out, d.skeletal_mesh_path.as_deref())?;
    write_opt_str(out, d.material_path.as_deref())?;
    Ok(())
}

fn decode_host_detail_section(
    raw: &[u8],
    sec_version: u32,
    weapons: &mut [SaveWeaponRecord],
    gear: &mut [SaveGearRecord],
    backpack_sdu_level: &mut u8,
    bank_sdu_level: &mut u8,
    badass_bonuses_enabled: &mut bool,
    badass_stat_bonuses_pct: &mut [f32; BADASS_STAT_COUNT],
) -> Result<(), SaveError> {
    let stat_count = match sec_version {
        LEGACY_HOST_DETAIL_SECTION_VERSION => LEGACY_BADASS_STAT_COUNT,
        HOST_DETAIL_SECTION_VERSION => BADASS_STAT_COUNT,
        _ => {
            return Err(SaveError::UnsupportedSchemaVersion {
                found: sec_version,
                expected: HOST_DETAIL_SECTION_VERSION,
            });
        }
    };
    let mut cur = DecoderCursor::new(raw);
    *backpack_sdu_level = cur.read_u8("host_detail.backpack_sdu_level")?;
    *bank_sdu_level = cur.read_u8("host_detail.bank_sdu_level")?;
    *badass_bonuses_enabled = cur.read_bool("host_detail.badass_bonuses_enabled")?;
    *badass_stat_bonuses_pct = [0.0_f32; BADASS_STAT_COUNT];
    for slot in badass_stat_bonuses_pct.iter_mut().take(stat_count) {
        let raw_val = f32::from_bits(cur.read_u32("host_detail.badass_stat_bonuses_pct[]")?);
        *slot = if raw_val.is_finite() && raw_val > 0.0 {
            canonical_f32(raw_val)
        } else {
            0.0
        };
    }

    let weapon_detail_count = cur.read_bounded_count("host_detail.weapons", MAX_WEAPONS, 1)?;
    if weapon_detail_count != weapons.len() {
        return Err(SaveError::SectionMismatch {
            field: "host_detail.weapons",
            expected: weapons.len(),
            actual: weapon_detail_count,
        });
    }
    for weapon in weapons.iter_mut() {
        match cur.read_u8("host_detail.weapons[].present")? {
            0 => weapon.detail = None,
            1 => {
                weapon.detail = Some(read_weapon_detail_body(&mut cur)?);
            }
            value => {
                return Err(SaveError::InvalidTag {
                    field: "host_detail.weapons[].present",
                    value,
                });
            }
        }
    }

    let gear_detail_count = cur.read_bounded_count("host_detail.gear", MAX_GEAR, 1)?;
    if gear_detail_count != gear.len() {
        return Err(SaveError::SectionMismatch {
            field: "host_detail.gear",
            expected: gear.len(),
            actual: gear_detail_count,
        });
    }
    for item in gear.iter_mut() {
        match cur.read_u8("host_detail.gear[].present")? {
            0 => item.detail = None,
            1 => {
                item.detail = Some(read_gear_detail_body(&mut cur)?);
            }
            value => {
                return Err(SaveError::InvalidTag {
                    field: "host_detail.gear[].present",
                    value,
                });
            }
        }
    }

    if cur.remaining() != 0 {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    }
    Ok(())
}

fn read_weapon_detail_body(cur: &mut DecoderCursor<'_>) -> Result<SaveWeaponDetail, SaveError> {
    let damage = cur.read_f64("weapons[].detail.damage")?;
    let fire_interval = cur.read_f64("weapons[].detail.fire_interval")?;
    let projectiles = cur.read_opt_f64("weapons[].detail.projectiles")?;
    let range = cur.read_opt_f64("weapons[].detail.range")?;
    let automatic_burst_count = cur.read_i32("weapons[].detail.automatic_burst_count")?;
    let burst_interval = cur.read_f64("weapons[].detail.burst_interval")?;
    let spread_degrees = cur.read_f64("weapons[].detail.spread_degrees")?;
    let clip_size = cur.read_opt_i32("weapons[].detail.clip_size")?;
    let shot_cost = cur.read_i32("weapons[].detail.shot_cost")?;
    let reload_time = cur.read_opt_f64("weapons[].detail.reload_time")?;
    let reload_complete_percent = cur.read_f64("weapons[].detail.reload_complete_percent")?;
    let in_clip = cur.read_opt_i32("weapons[].detail.in_clip")?;
    let card_element = cur.read_opt_string("weapons[].detail.card_element")?;
    let card_status_dps = cur.read_opt_f32("weapons[].detail.card_status_dps")?;
    let card_status_chance = cur.read_opt_f32("weapons[].detail.card_status_chance")?;
    let card_accuracy = cur.read_opt_f32("weapons[].detail.card_accuracy")?;
    let line_count =
        cur.read_bounded_count("weapons[].detail.card_text_lines", MAX_CARD_TEXT_LINES, 4)?;
    let mut card_text_lines = Vec::with_capacity(line_count);
    for _ in 0..line_count {
        card_text_lines.push(cur.read_string("weapons[].detail.card_text_lines[]")?);
    }
    let card_fun_stats_markup =
        cur.read_opt_string_capped("weapons[].detail.card_fun_stats_markup", MAX_MARKUP_LEN)?;
    let mission_weapon = cur.read_bool("weapons[].detail.mission_weapon")?;
    let grade_index = cur.read_i32("weapons[].detail.grade_index")?;
    let gestalt_def_path = cur.read_opt_string("weapons[].detail.gestalt_def_path")?;
    let ng_count =
        cur.read_bounded_count("weapons[].detail.nongestalt_meshes", MAX_PARTS_PER_ITEM, 4)?;
    let mut nongestalt_meshes = Vec::with_capacity(ng_count);
    for _ in 0..ng_count {
        nongestalt_meshes.push(cur.read_string("weapons[].detail.nongestalt_meshes[]")?);
    }
    let skin_material_path = cur.read_opt_string("weapons[].detail.skin_material_path")?;
    let ov_count = cur.read_bounded_count(
        "weapons[].detail.part_vector_overrides",
        MAX_VECTOR_OVERRIDES,
        20,
    )?;
    let mut part_vector_overrides = Vec::with_capacity(ov_count);
    for _ in 0..ov_count {
        let name = cur.read_string("weapons[].detail.part_vector_overrides[].name")?;
        let r = cur.read_f32("weapons[].detail.part_vector_overrides[].r")?;
        let g = cur.read_f32("weapons[].detail.part_vector_overrides[].g")?;
        let b = cur.read_f32("weapons[].detail.part_vector_overrides[].b")?;
        let a = cur.read_f32("weapons[].detail.part_vector_overrides[].a")?;
        part_vector_overrides.push((name, [r, g, b, a]));
    }
    let fire_kind = cur.read_u8("weapons[].detail.fire_kind")?;
    let speed_uu_s = cur.read_f64("weapons[].detail.speed_uu_s")?;
    let air_friction = cur.read_f64("weapons[].detail.air_friction")?;
    let gravity_scale = cur.read_f64("weapons[].detail.gravity_scale")?;
    let trace_extent_uu = cur.read_f64("weapons[].detail.trace_extent_uu")?;
    let max_lifetime_s = cur.read_f64("weapons[].detail.max_lifetime_s")?;
    let zoom_fire_interval_scale = cur.read_f64("weapons[].detail.zoom_fire_interval_scale")?;
    let zoom_spread_scale = cur.read_f64("weapons[].detail.zoom_spread_scale")?;
    let zoomed_recoil_anim_scale = cur.read_f64("weapons[].detail.zoomed_recoil_anim_scale")?;
    let splash_radius = cur.read_opt_f64("weapons[].detail.splash_radius")?;
    let splash_damage_scale = cur.read_f64("weapons[].detail.splash_damage_scale")?;
    let splash_full_damage = cur.read_bool("weapons[].detail.splash_full_damage")?;
    Ok(SaveWeaponDetail {
        damage,
        fire_interval,
        projectiles,
        range,
        automatic_burst_count,
        burst_interval,
        spread_degrees,
        clip_size,
        shot_cost,
        reload_time,
        reload_complete_percent,
        in_clip,
        card_element,
        card_status_dps,
        card_status_chance,
        card_accuracy,
        card_text_lines,
        card_fun_stats_markup,
        mission_weapon,
        grade_index,
        gestalt_def_path,
        nongestalt_meshes,
        skin_material_path,
        part_vector_overrides,
        fire_kind,
        speed_uu_s,
        air_friction,
        gravity_scale,
        trace_extent_uu,
        max_lifetime_s,
        zoom_fire_interval_scale,
        zoom_spread_scale,
        zoomed_recoil_anim_scale,
        splash_radius,
        splash_damage_scale,
        splash_full_damage,
    })
}

fn read_gear_detail_body(cur: &mut DecoderCursor<'_>) -> Result<SaveGearDetail, SaveError> {
    // Min stat row size: 3*4B str lens + 4B f32 + 1B decimals + 1B opt_bool tag = 18B.
    let stat_count = cur.read_bounded_count("gear[].detail.stats", MAX_GEAR_STATS, 18)?;
    let mut stats = Vec::with_capacity(stat_count);
    for _ in 0..stat_count {
        let key = cur.read_string("gear[].detail.stats[].key")?;
        let label = cur.read_string("gear[].detail.stats[].label")?;
        let value = cur.read_f32("gear[].detail.stats[].value")?;
        let display = cur.read_string("gear[].detail.stats[].display")?;
        let decimals = cur.read_u8("gear[].detail.stats[].decimals")?;
        let higher_is_better = cur.read_opt_bool("gear[].detail.stats[].higher_is_better")?;
        stats.push(SaveGearStatRow {
            key,
            label,
            value,
            display,
            decimals,
            higher_is_better,
        });
    }
    let flavor = cur.read_opt_string("gear[].detail.flavor")?;
    let grade_index = cur.read_i32("gear[].detail.grade_index")?;
    let element = cur.read_opt_string("gear[].detail.element")?;
    let fun_stats_markup =
        cur.read_opt_string_capped("gear[].detail.fun_stats_markup", MAX_MARKUP_LEN)?;
    let gestalt_def_path = cur.read_opt_string("gear[].detail.gestalt_def_path")?;
    let gestalt_mesh_path = cur.read_opt_string("gear[].detail.gestalt_mesh_path")?;
    let skeletal_mesh_path = cur.read_opt_string("gear[].detail.skeletal_mesh_path")?;
    let material_path = cur.read_opt_string("gear[].detail.material_path")?;
    Ok(SaveGearDetail {
        stats,
        flavor,
        grade_index,
        element,
        fun_stats_markup,
        gestalt_def_path,
        gestalt_mesh_path,
        skeletal_mesh_path,
        material_path,
    })
}

pub(crate) fn validate_stored_item(field: &'static str, item: &HostStoredItem) -> Result<(), SaveError> {
    match item {
        HostStoredItem::Weapon(weapon) => {
            check_str_len(field, &weapon.balance_path)?;
            check_str_len(field, &weapon.definition_path)?;
            check_str_len(field, &weapon.manufacturer)?;
            check_str_len(field, &weapon.title)?;
            check_str_len(field, &weapon.rarity_name)?;
            if !(MIN_LEVEL..=MAX_LEVEL).contains(&weapon.level) {
                return Err(SaveError::InvalidLevel {
                    level: weapon.level,
                    min: MIN_LEVEL,
                    max: MAX_LEVEL,
                });
            }
            check_collection_len(field, weapon.part_paths.len(), MAX_PARTS_PER_ITEM)?;
            for part in &weapon.part_paths {
                check_str_len(field, part)?;
            }
            if let Some(ref detail) = weapon.detail {
                validate_weapon_detail(detail)?;
            }
        }
        HostStoredItem::Gear(gear) => {
            check_str_len(field, &gear.balance_path)?;
            check_str_len(field, &gear.definition_path)?;
            check_str_len(field, &gear.manufacturer)?;
            check_str_len(field, &gear.title)?;
            check_str_len(field, &gear.rarity_name)?;
            if !(MIN_LEVEL..=MAX_LEVEL).contains(&gear.level) {
                return Err(SaveError::InvalidLevel {
                    level: gear.level,
                    min: MIN_LEVEL,
                    max: MAX_LEVEL,
                });
            }
            check_collection_len(field, gear.part_paths.len(), MAX_PARTS_PER_ITEM)?;
            for part in &gear.part_paths {
                check_str_len(field, part)?;
            }
            if let Some(ref detail) = gear.detail {
                validate_gear_detail(detail)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn canonicalize_stored_item(item: &mut HostStoredItem) {
    match item {
        HostStoredItem::Weapon(weapon) => {
            weapon.level = weapon.level.clamp(MIN_LEVEL, MAX_LEVEL);
            weapon.equipped_slot = None;
            if let Some(ref mut detail) = weapon.detail {
                canonicalize_weapon_detail(detail);
            }
        }
        HostStoredItem::Gear(gear) => {
            gear.level = gear.level.clamp(MIN_LEVEL, MAX_LEVEL);
            gear.equipped = false;
            if let Some(ref mut detail) = gear.detail {
                canonicalize_gear_detail(detail);
            }
        }
    }
}

pub(crate) fn write_stored_item(out: &mut Vec<u8>, item: &HostStoredItem) -> Result<(), SaveError> {
    out.push(item.tag());
    match item {
        HostStoredItem::Weapon(weapon) => {
            write_str(out, &weapon.balance_path)?;
            write_str(out, &weapon.definition_path)?;
            write_str(out, &weapon.manufacturer)?;
            write_str(out, &weapon.title)?;
            out.push(weapon.weapon_family);
            write_u32(out, weapon.level);
            write_str(out, &weapon.rarity_name)?;
            write_i32(out, weapon.monetary_value);
            write_len(out, weapon.part_paths.len())?;
            for part in &weapon.part_paths {
                write_str(out, part)?;
            }
            out.push(weapon.mark.to_u8());
            match weapon.detail.as_ref() {
                None => out.push(0),
                Some(d) => {
                    out.push(1);
                    write_weapon_detail_body(out, d)?;
                }
            }
        }
        HostStoredItem::Gear(gear) => {
            out.push(gear.slot_kind.to_u8());
            write_str(out, &gear.balance_path)?;
            write_str(out, &gear.definition_path)?;
            write_str(out, &gear.manufacturer)?;
            write_str(out, &gear.title)?;
            write_u32(out, gear.level);
            write_str(out, &gear.rarity_name)?;
            write_i32(out, gear.monetary_value);
            write_len(out, gear.part_paths.len())?;
            for part in &gear.part_paths {
                write_str(out, part)?;
            }
            out.push(gear.mark.to_u8());
            match gear.detail.as_ref() {
                None => out.push(0),
                Some(d) => {
                    out.push(1);
                    write_gear_detail_body(out, d)?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn read_stored_item(
    cur: &mut DecoderCursor<'_>,
    field: &'static str,
) -> Result<HostStoredItem, SaveError> {
    match cur.read_u8(field)? {
        0 => {
            let balance_path = cur.read_string("bank.weapon.balance_path")?;
            let definition_path = cur.read_string("bank.weapon.definition_path")?;
            let manufacturer = cur.read_string("bank.weapon.manufacturer")?;
            let title = cur.read_string("bank.weapon.title")?;
            let weapon_family = cur.read_u8("bank.weapon.weapon_family")?;
            let level = cur.read_u32("bank.weapon.level")?;
            let rarity_name = cur.read_string("bank.weapon.rarity_name")?;
            let monetary_value = cur.read_i32("bank.weapon.monetary_value")?;
            let part_count =
                cur.read_bounded_count("bank.weapon.part_paths", MAX_PARTS_PER_ITEM, 4)?;
            let mut part_paths = Vec::with_capacity(part_count);
            for _ in 0..part_count {
                part_paths.push(cur.read_string("bank.weapon.part_paths[]")?);
            }
            let mark = SaveItemMark::from_u8(cur.read_u8("bank.weapon.mark")?, "bank.weapon.mark")?;
            let detail = match cur.read_u8("bank.weapon.detail.present")? {
                0 => None,
                1 => Some(read_weapon_detail_body(cur)?),
                value => {
                    return Err(SaveError::InvalidTag {
                        field: "bank.weapon.detail.present",
                        value,
                    });
                }
            };
            Ok(HostStoredItem::Weapon(SaveWeaponRecord {
                balance_path,
                definition_path,
                manufacturer,
                title,
                weapon_family,
                level,
                rarity_name,
                monetary_value,
                part_paths,
                equipped_slot: None,
                mark,
                detail,
            }))
        }
        1 => {
            let slot_kind = SaveGearSlotKind::from_u8(
                cur.read_u8("bank.gear.slot_kind")?,
                "bank.gear.slot_kind",
            )?;
            let balance_path = cur.read_string("bank.gear.balance_path")?;
            let definition_path = cur.read_string("bank.gear.definition_path")?;
            let manufacturer = cur.read_string("bank.gear.manufacturer")?;
            let title = cur.read_string("bank.gear.title")?;
            let level = cur.read_u32("bank.gear.level")?;
            let rarity_name = cur.read_string("bank.gear.rarity_name")?;
            let monetary_value = cur.read_i32("bank.gear.monetary_value")?;
            let part_count =
                cur.read_bounded_count("bank.gear.part_paths", MAX_PARTS_PER_ITEM, 4)?;
            let mut part_paths = Vec::with_capacity(part_count);
            for _ in 0..part_count {
                part_paths.push(cur.read_string("bank.gear.part_paths[]")?);
            }
            let mark = SaveItemMark::from_u8(cur.read_u8("bank.gear.mark")?, "bank.gear.mark")?;
            let detail = match cur.read_u8("bank.gear.detail.present")? {
                0 => None,
                1 => Some(read_gear_detail_body(cur)?),
                value => {
                    return Err(SaveError::InvalidTag {
                        field: "bank.gear.detail.present",
                        value,
                    });
                }
            };
            Ok(HostStoredItem::Gear(SaveGearRecord {
                slot_kind,
                balance_path,
                definition_path,
                manufacturer,
                title,
                level,
                rarity_name,
                monetary_value,
                part_paths,
                equipped: false,
                mark,
                detail,
            }))
        }
        value => Err(SaveError::InvalidTag { field, value }),
    }
}

fn encode_bank_section(
    bank_items: &[HostStoredItem],
    stash_items: &[HostStoredItem],
) -> Result<Vec<u8>, SaveError> {
    let mut out = Vec::with_capacity(64);
    write_len(&mut out, bank_items.len())?;
    for item in bank_items {
        write_stored_item(&mut out, item)?;
    }
    write_len(&mut out, stash_items.len())?;
    for item in stash_items {
        write_stored_item(&mut out, item)?;
    }
    Ok(out)
}

fn decode_bank_section(
    raw: &[u8],
) -> Result<(Vec<HostStoredItem>, Vec<HostStoredItem>), SaveError> {
    let mut cur = DecoderCursor::new(raw);
    // Min serialized stored item size: 1B tag + 5*4B str lens + 1B fam/kind + 4B lvl + 4B val +
    // 4B parts count + 1B mark + 1B detail present = 36B.
    let bank_count = cur.read_bounded_count("bank_items", MAX_BANK_ITEMS, 36)?;
    let mut bank_items = Vec::with_capacity(bank_count);
    for _ in 0..bank_count {
        bank_items.push(read_stored_item(&mut cur, "bank_items[].tag")?);
    }
    let stash_count = cur.read_bounded_count("stash_items", MAX_STASH_ITEMS, 36)?;
    let mut stash_items = Vec::with_capacity(stash_count);
    for _ in 0..stash_count {
        stash_items.push(read_stored_item(&mut cur, "stash_items[].tag")?);
    }
    if cur.remaining() != 0 {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    }
    Ok((bank_items, stash_items))
}

fn encode_challenge_section(challenges: &[SavedChallengeProgress]) -> Result<Vec<u8>, SaveError> {
    let mut out = Vec::with_capacity(challenges.len().saturating_mul(24).saturating_add(16));
    write_len(&mut out, challenges.len())?;
    for ch in challenges {
        write_str_capped(&mut out, &ch.id, MAX_CHALLENGE_ID_LEN, "challenge_progress[].id")?;
        write_u64(&mut out, ch.current_value);
        out.push(ch.completed_tier);
    }
    Ok(out)
}

fn decode_challenge_section(raw: &[u8]) -> Result<Vec<SavedChallengeProgress>, SaveError> {
    let mut cur = DecoderCursor::new(raw);
    // Min serialized challenge record size: 4B id len + 8B current_value + 1B completed_tier = 13B.
    let count = cur.read_bounded_count("challenge_progress", MAX_SAVED_CHALLENGES, 13)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = cur.read_string_capped("challenge_progress[].id", MAX_CHALLENGE_ID_LEN)?;
        let current_value = cur.read_u64("challenge_progress[].current_value")?;
        let completed_tier = cur.read_u8("challenge_progress[].completed_tier")?;
        if completed_tier > MAX_CHALLENGE_TIER {
            return Err(SaveError::InvalidTag {
                field: "challenge_progress[].completed_tier",
                value: completed_tier,
            });
        }
        out.push(SavedChallengeProgress {
            id,
            current_value,
            completed_tier,
        });
    }
    if cur.remaining() != 0 {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    }
    Ok(out)
}

pub(crate) fn write_str_capped(
    out: &mut Vec<u8>,
    value: &str,
    max: usize,
    field: &'static str,
) -> Result<(), SaveError> {
    check_str_len_max(field, value, max)?;
    write_len(out, value.len())?;
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

pub(crate) fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub(crate) fn write_len(out: &mut Vec<u8>, len: usize) -> Result<(), SaveError> {
    let len_u32 = u32::try_from(len).map_err(|_| SaveError::PayloadTooLarge {
        size: len,
        max: MAX_SESSION_BYTES,
    })?;
    write_u32(out, len_u32);
    Ok(())
}

fn write_str(out: &mut Vec<u8>, s: &str) -> Result<(), SaveError> {
    write_len(out, s.len())?;
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

pub(crate) struct DecoderCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> DecoderCursor<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub(crate) fn peek_magic(&self) -> Option<[u8; 4]> {
        let end = self.pos.checked_add(4)?;
        let slice = self.buf.get(self.pos..end)?;
        Some([slice[0], slice[1], slice[2], slice[3]])
    }

    fn read_exact(&mut self, len: usize, context: &'static str) -> Result<&'a [u8], SaveError> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|&end| end <= self.buf.len())
            .ok_or(SaveError::UnexpectedEof { context })?;
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(crate) fn read_u8(&mut self, context: &'static str) -> Result<u8, SaveError> {
        let bytes = self.read_exact(1, context)?;
        Ok(bytes[0])
    }

    pub(crate) fn read_bool(&mut self, field: &'static str) -> Result<bool, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(SaveError::InvalidBool { field, value }),
        }
    }

    pub(crate) fn read_u32(&mut self, context: &'static str) -> Result<u32, SaveError> {
        let bytes = self.read_exact(4, context)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_i32(&mut self, context: &'static str) -> Result<i32, SaveError> {
        let bytes = self.read_exact(4, context)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub(crate) fn read_u64(&mut self, context: &'static str) -> Result<u64, SaveError> {
        let bytes = self.read_exact(8, context)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn read_i64(&mut self, context: &'static str) -> Result<i64, SaveError> {
        let bytes = self.read_exact(8, context)?;
        Ok(i64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn read_f32(&mut self, field: &'static str) -> Result<f32, SaveError> {
        let val = f32::from_bits(self.read_u32(field)?);
        if !val.is_finite() {
            return Err(SaveError::InvalidFloat { field });
        }
        Ok(canonical_f32(val))
    }

    fn read_f64(&mut self, field: &'static str) -> Result<f64, SaveError> {
        let val = f64::from_bits(self.read_u64(field)?);
        if !val.is_finite() {
            return Err(SaveError::InvalidFloat { field });
        }
        Ok(canonical_f64(val))
    }

    fn read_opt_f32(&mut self, field: &'static str) -> Result<Option<f32>, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(None),
            1 => Ok(Some(self.read_f32(field)?)),
            value => Err(SaveError::InvalidTag { field, value }),
        }
    }

    fn read_opt_f64(&mut self, field: &'static str) -> Result<Option<f64>, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(None),
            1 => Ok(Some(self.read_f64(field)?)),
            value => Err(SaveError::InvalidTag { field, value }),
        }
    }

    fn read_opt_i32(&mut self, field: &'static str) -> Result<Option<i32>, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(None),
            1 => Ok(Some(self.read_i32(field)?)),
            value => Err(SaveError::InvalidTag { field, value }),
        }
    }

    fn read_opt_bool(&mut self, field: &'static str) -> Result<Option<bool>, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(None),
            1 => Ok(Some(self.read_bool(field)?)),
            value => Err(SaveError::InvalidTag { field, value }),
        }
    }

    pub(crate) fn read_string_capped(&mut self, field: &'static str, max: usize) -> Result<String, SaveError> {
        let len_u32 = self.read_u32(field)?;
        let len = usize::try_from(len_u32).map_err(|_| SaveError::StringTooLong {
            field,
            len: usize::MAX,
            max,
        })?;
        if len > max {
            return Err(SaveError::StringTooLong { field, len, max });
        }
        let raw = self.read_exact(len, field)?;
        let text = std::str::from_utf8(raw).map_err(|_| SaveError::InvalidUtf8 { field })?;
        Ok(text.to_owned())
    }

    fn read_string(&mut self, field: &'static str) -> Result<String, SaveError> {
        self.read_string_capped(field, MAX_STR_LEN)
    }

    fn read_opt_string(&mut self, field: &'static str) -> Result<Option<String>, SaveError> {
        self.read_opt_string_capped(field, MAX_STR_LEN)
    }

    fn read_opt_string_capped(
        &mut self,
        field: &'static str,
        max: usize,
    ) -> Result<Option<String>, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(None),
            1 => Ok(Some(self.read_string_capped(field, max)?)),
            value => Err(SaveError::InvalidTag { field, value }),
        }
    }

    pub(crate) fn read_bounded_count(
        &mut self,
        field: &'static str,
        max: usize,
        min_elem_bytes: usize,
    ) -> Result<usize, SaveError> {
        let count_u32 = self.read_u32(field)?;
        let count = usize::try_from(count_u32).map_err(|_| SaveError::CollectionTooLarge {
            field,
            count: usize::MAX,
            max,
        })?;
        if count > max {
            return Err(SaveError::CollectionTooLarge { field, count, max });
        }
        let min_required = count
            .checked_mul(min_elem_bytes)
            .ok_or(SaveError::UnexpectedEof { context: field })?;
        if min_required > self.remaining() {
            return Err(SaveError::UnexpectedEof { context: field });
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a rich synthetic save fixture covering every field of `PlayerSaveGame`.
    /// All strings, paths, and numbers are invented test values (AGENTS.md rule 9).
    fn synthetic_full_save() -> PlayerSaveGame {
        PlayerSaveGame {
            save_slot_id: 7,
            schema_version: HOST_SESSION_VERSION,
            character: SaveCharacterIdentity {
                character_class: "Synth_Class_Siren".to_owned(),
                character_name: "Synth_Maya".to_owned(),
                level: 14,
                experience: 142_500,
                skill_points_unspent: 3,
                head_customization: "Synth_Head_01".to_owned(),
                skin_customization: "Synth_Skin_02".to_owned(),
            },
            wallet: SaveWallet {
                money: 12_345,
                eridium: 42,
                seraph_crystals: 15,
                torgue_tokens: 88,
            },
            ammo_pools: vec![
                SaveAmmoPool::new("Ammo_Pistol", 180, 210, 1),
                SaveAmmoPool::new("Ammo_SMG", 240, 360, 2),
                SaveAmmoPool::new("Ammo_Grenade", 3, 4, 1),
            ],
            skills: vec![
                SaveSkillAllocation::new("Synth_Skills.ActionSkill", 1),
                SaveSkillAllocation::new("Synth_Skills.Motion.Ward", 5),
                SaveSkillAllocation::new("Synth_Skills.Cataclysm.Flicker", 2),
            ],
            weapons: vec![
                SaveWeaponRecord {
                    balance_path: "Synth_Weap.Balance.Pistol_01".to_owned(),
                    definition_path: "Synth_Weap.Def.Pistol_01".to_owned(),
                    manufacturer: "SynthMfg_A".to_owned(),
                    title: "Synthetic Repeater".to_owned(),
                    weapon_family: 1,
                    level: 12,
                    rarity_name: "Blue".to_owned(),
                    monetary_value: 950,
                    part_paths: vec![
                        "Synth_Part.Body_A".to_owned(),
                        "Synth_Part.Barrel_B".to_owned(),
                        "Synth_Part.Grip_C".to_owned(),
                    ],
                    equipped_slot: Some(0),
                    mark: SaveItemMark::Favorite,
                    detail: None,
                },
                SaveWeaponRecord {
                    balance_path: "Synth_Weap.Balance.SMG_02".to_owned(),
                    definition_path: "Synth_Weap.Def.SMG_02".to_owned(),
                    manufacturer: "SynthMfg_B".to_owned(),
                    title: "Synthetic Submachine".to_owned(),
                    weapon_family: 2,
                    level: 14,
                    rarity_name: "Purple".to_owned(),
                    monetary_value: 1_820,
                    part_paths: vec!["Synth_Part.SMG_Body".to_owned()],
                    equipped_slot: Some(2),
                    mark: SaveItemMark::None,
                    detail: None,
                },
                SaveWeaponRecord {
                    balance_path: "Synth_Weap.Balance.Shotgun_03".to_owned(),
                    definition_path: "Synth_Weap.Def.Shotgun_03".to_owned(),
                    manufacturer: "SynthMfg_C".to_owned(),
                    title: "Synthetic Scatter".to_owned(),
                    weapon_family: 3,
                    level: 10,
                    rarity_name: "Green".to_owned(),
                    monetary_value: 410,
                    part_paths: Vec::new(),
                    equipped_slot: None,
                    mark: SaveItemMark::Junk,
                    detail: None,
                },
            ],
            gear: vec![
                SaveGearRecord {
                    slot_kind: SaveGearSlotKind::Shield,
                    balance_path: "Synth_Gear.Balance.Shield_01".to_owned(),
                    definition_path: "Synth_Gear.Def.Shield_01".to_owned(),
                    manufacturer: "SynthMfg_S".to_owned(),
                    title: "Synthetic Nova Shield".to_owned(),
                    level: 13,
                    rarity_name: "Blue".to_owned(),
                    monetary_value: 1_100,
                    part_paths: vec!["Synth_Shield.Battery".to_owned()],
                    equipped: true,
                    mark: SaveItemMark::Favorite,
                    detail: None,
                },
                SaveGearRecord {
                    slot_kind: SaveGearSlotKind::GrenadeMod,
                    balance_path: "Synth_Gear.Balance.Grenade_01".to_owned(),
                    definition_path: "Synth_Gear.Def.Grenade_01".to_owned(),
                    manufacturer: "SynthMfg_G".to_owned(),
                    title: "Synthetic Lobbed Mod".to_owned(),
                    level: 12,
                    rarity_name: "Green".to_owned(),
                    monetary_value: 520,
                    part_paths: vec!["Synth_Grenade.Payload".to_owned()],
                    equipped: true,
                    mark: SaveItemMark::None,
                    detail: None,
                },
                SaveGearRecord {
                    slot_kind: SaveGearSlotKind::ClassMod,
                    balance_path: "Synth_Gear.Balance.ClassMod_01".to_owned(),
                    definition_path: "Synth_Gear.Def.ClassMod_01".to_owned(),
                    manufacturer: "SynthMfg_C".to_owned(),
                    title: "Synthetic Binder".to_owned(),
                    level: 14,
                    rarity_name: "Purple".to_owned(),
                    monetary_value: 1_340,
                    part_paths: Vec::new(),
                    equipped: true,
                    mark: SaveItemMark::None,
                    detail: None,
                },
                SaveGearRecord {
                    slot_kind: SaveGearSlotKind::Relic,
                    balance_path: "Synth_Gear.Balance.Relic_01".to_owned(),
                    definition_path: "Synth_Gear.Def.Relic_01".to_owned(),
                    manufacturer: "SynthMfg_R".to_owned(),
                    title: "Synthetic Proficiency".to_owned(),
                    level: 14,
                    rarity_name: "Blue".to_owned(),
                    monetary_value: 760,
                    part_paths: Vec::new(),
                    equipped: false,
                    mark: SaveItemMark::Junk,
                    detail: None,
                },
            ],
            missions: vec![
                SaveMissionRecord {
                    mission_path: "Synth_Missions.Intro_01".to_owned(),
                    status: SaveMissionStatus::Complete,
                    objective_progress: vec![1, 1],
                    active_tracked: false,
                },
                SaveMissionRecord {
                    mission_path: "Synth_Missions.Town_02".to_owned(),
                    status: SaveMissionStatus::Active,
                    objective_progress: vec![3, 0, 1],
                    active_tracked: true,
                },
                SaveMissionRecord {
                    mission_path: "Synth_Missions.Side_03".to_owned(),
                    status: SaveMissionStatus::ReadyToTurnIn,
                    objective_progress: vec![5],
                    active_tracked: false,
                },
                SaveMissionRecord {
                    mission_path: "Synth_Missions.Future_04".to_owned(),
                    status: SaveMissionStatus::NotStarted,
                    objective_progress: Vec::new(),
                    active_tracked: false,
                },
            ],
            world: SaveWorldState {
                last_map_name: "Synth_Hub_P".to_owned(),
                last_travel_station: "Synth_Station_Hub".to_owned(),
                visited_teleporters: vec![
                    "Synth_Station_Start".to_owned(),
                    "Synth_Station_Hub".to_owned(),
                ],
                playthrough_index: 0,
                backpack_capacity: 27,
                active_weapon_slot: 2,
                play_time_seconds: 3_672.5,
                badass_rank: 420,
                badass_tokens: 4,
                backpack_sdu_level: 0,
                bank_sdu_level: 0,
                badass_bonuses_enabled: true,
                badass_stat_bonuses_pct: [0.0; BADASS_STAT_COUNT],
            },
            campaign: CampaignSaveState::default(),
            bank_items: Vec::new(),
            stash_items: Vec::new(),
            challenge_progress: Vec::new(),
        }
    }

    fn resign_crc(buf: &mut [u8]) {
        assert!(buf.len() >= HEADER_LEN + TRAILER_LEN);
        let body_end = buf.len() - TRAILER_LEN;
        let crc = crc32_ieee(&buf[..body_end]);
        buf[body_end..].copy_from_slice(&crc.to_le_bytes());
    }

    fn make_raw_with_valid_crc(payload: &[u8]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(HEADER_LEN + payload.len() + TRAILER_LEN);
        buf.extend_from_slice(&HOST_SESSION_MAGIC);
        write_u32(&mut buf, HOST_SESSION_VERSION);
        buf.extend_from_slice(payload);
        let crc = crc32_ieee(&buf);
        write_u32(&mut buf, crc);
        buf
    }

    #[test]
    fn model_types_are_send_sync_clone_partial_eq() {
        fn assert_traits<T: Send + Sync + Clone + PartialEq>() {}
        assert_traits::<SaveCharacterIdentity>();
        assert_traits::<SaveWallet>();
        assert_traits::<SaveAmmoPool>();
        assert_traits::<SaveSkillAllocation>();
        assert_traits::<SaveItemMark>();
        assert_traits::<SaveWeaponRecord>();
        assert_traits::<SaveWeaponDetail>();
        assert_traits::<SaveGearSlotKind>();
        assert_traits::<SaveGearRecord>();
        assert_traits::<SaveGearDetail>();
        assert_traits::<SaveGearStatRow>();
        assert_traits::<SaveMissionStatus>();
        assert_traits::<SaveMissionRecord>();
        assert_traits::<SaveWorldState>();
        assert_traits::<PlayerSaveGame>();
        assert_traits::<SaveTriggerKind>();
        assert_traits::<LoadStage>();
    }

    #[test]
    fn crc32_ieee_matches_standard_test_vectors() {
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn full_round_trip_and_determinism() {
        let save = synthetic_full_save();
        let encoded_a = save.encode_host_session().expect("encode first");
        let encoded_b = save.encode_host_session().expect("encode second");
        assert_eq!(encoded_a, encoded_b, "encoding must be deterministic");
        assert_eq!(&encoded_a[..4], b"OWSV");

        let decoded = decode_host_session(&encoded_a).expect("decode");
        assert_eq!(decoded, save);

        let decoded_via_method =
            PlayerSaveGame::decode_host_session(&encoded_a).expect("decode method");
        assert_eq!(decoded_via_method, save);
    }

    #[test]
    fn bit_flip_anywhere_fails_crc_check() {
        let save = synthetic_full_save();
        let encoded = save.encode_host_session().expect("encode");

        // Flip a bit in the payload body.
        let mut flipped_payload = encoded.clone();
        let mid = encoded.len() / 2;
        flipped_payload[mid] ^= 0x01;
        assert!(matches!(
            decode_host_session(&flipped_payload),
            Err(SaveError::ChecksumMismatch { .. })
        ));

        // Flip a bit in the CRC trailer itself.
        let mut flipped_crc = encoded.clone();
        let last = flipped_crc.len() - 1;
        flipped_crc[last] ^= 0x80;
        assert!(matches!(
            decode_host_session(&flipped_crc),
            Err(SaveError::ChecksumMismatch { .. })
        ));
    }

    #[test]
    fn truncated_buffers_are_rejected() {
        let save = synthetic_full_save();
        let encoded = save.encode_host_session().expect("encode");

        assert!(matches!(
            decode_host_session(&[]),
            Err(SaveError::UnexpectedEof { .. })
        ));
        assert!(matches!(
            decode_host_session(&encoded[..HEADER_LEN]),
            Err(SaveError::UnexpectedEof { .. })
        ));

        // Truncated payload even with a recomputed valid CRC must fail cleanly with UnexpectedEof.
        let half_payload = &encoded[HEADER_LEN..(encoded.len() / 2)];
        let truncated_valid_crc = make_raw_with_valid_crc(half_payload);
        assert!(matches!(
            decode_host_session(&truncated_valid_crc),
            Err(SaveError::UnexpectedEof { .. })
        ));
    }

    #[test]
    fn trailing_garbage_rejected_even_with_valid_crc() {
        let save = synthetic_full_save();
        let encoded = save.encode_host_session().expect("encode");
        let body_end = encoded.len() - TRAILER_LEN;
        let mut payload = encoded[HEADER_LEN..body_end].to_vec();
        payload.extend_from_slice(&[0xDE, 0xAD, 0xBE]);
        let with_trailing = make_raw_with_valid_crc(&payload);

        assert!(matches!(
            decode_host_session(&with_trailing),
            Err(SaveError::TrailingBytes { remaining: 3 })
        ));
    }

    #[test]
    fn bad_magic_and_bad_version_rejected() {
        let save = synthetic_full_save();
        let encoded = save.encode_host_session().expect("encode");

        let mut bad_magic = encoded.clone();
        bad_magic[0] = b'X';
        resign_crc(&mut bad_magic);
        assert!(matches!(
            decode_host_session(&bad_magic),
            Err(SaveError::InvalidMagic { found: [b'X', b'W', b'S', b'V'] })
        ));

        let mut bad_version = encoded.clone();
        bad_version[4..8].copy_from_slice(&99u32.to_le_bytes());
        resign_crc(&mut bad_version);
        assert!(matches!(
            decode_host_session(&bad_version),
            Err(SaveError::UnsupportedSchemaVersion {
                found: 99,
                expected: HOST_SESSION_VERSION
            })
        ));
    }

    #[test]
    fn oversized_payload_and_length_prefix_dos_rejected_without_oom() {
        // Total size cap check before CRC/parsing.
        let oversized = vec![0u8; MAX_SESSION_BYTES + 1];
        assert!(matches!(
            decode_host_session(&oversized),
            Err(SaveError::PayloadTooLarge { .. })
        ));

        // Malicious u32::MAX string length prefix with a valid CRC must fail immediately without
        // attempting to allocate.
        let mut bad_str_len = Vec::new();
        write_u32(&mut bad_str_len, 1); // save_slot_id
        write_u32(&mut bad_str_len, HOST_SESSION_VERSION); // schema_version
        write_u32(&mut bad_str_len, u32::MAX); // character_class length DoS
        let framed = make_raw_with_valid_crc(&bad_str_len);
        assert!(matches!(
            decode_host_session(&framed),
            Err(SaveError::StringTooLong {
                field: "character.character_class",
                ..
            })
        ));

        // String length <= MAX_STR_LEN but larger than remaining buffer fails with UnexpectedEof.
        let mut eof_str_len = Vec::new();
        write_u32(&mut eof_str_len, 1);
        write_u32(&mut eof_str_len, HOST_SESSION_VERSION);
        write_u32(&mut eof_str_len, 400);
        let framed_eof = make_raw_with_valid_crc(&eof_str_len);
        assert!(matches!(
            decode_host_session(&framed_eof),
            Err(SaveError::UnexpectedEof {
                context: "character.character_class"
            })
        ));

        // Malicious collection count above cap (ammo_pools = u32::MAX) fails with CollectionTooLarge.
        let mut bad_count = Vec::new();
        write_u32(&mut bad_count, 1); // save_slot_id
        write_u32(&mut bad_count, HOST_SESSION_VERSION); // schema_version
        write_str(&mut bad_count, "").expect("str"); // class
        write_str(&mut bad_count, "").expect("str"); // name
        write_u32(&mut bad_count, 1); // level
        write_i64(&mut bad_count, 0); // xp
        write_u32(&mut bad_count, 0); // skill_points
        write_str(&mut bad_count, "").expect("str"); // head
        write_str(&mut bad_count, "").expect("str"); // skin
        write_u32(&mut bad_count, 0); // money
        write_u32(&mut bad_count, 0); // eridium
        write_u32(&mut bad_count, 0); // seraph
        write_u32(&mut bad_count, 0); // torgue
        write_u32(&mut bad_count, u32::MAX); // ammo_pools count DoS
        let framed_count = make_raw_with_valid_crc(&bad_count);
        assert!(matches!(
            decode_host_session(&framed_count),
            Err(SaveError::CollectionTooLarge {
                field: "ammo_pools",
                ..
            })
        ));

        // Collection count within cap (50 <= MAX_AMMO_POOLS) but insufficient remaining bytes
        // fails BEFORE Vec::with_capacity with UnexpectedEof.
        let mut short_count = bad_count;
        let len = short_count.len();
        short_count[len - 4..].copy_from_slice(&50u32.to_le_bytes());
        let framed_short = make_raw_with_valid_crc(&short_count);
        assert!(matches!(
            decode_host_session(&framed_short),
            Err(SaveError::UnexpectedEof {
                context: "ammo_pools"
            })
        ));
    }

    #[test]
    fn bad_utf8_rejected_with_valid_crc() {
        let mut payload = Vec::new();
        write_u32(&mut payload, 1); // save_slot_id
        write_u32(&mut payload, HOST_SESSION_VERSION); // schema_version
        write_u32(&mut payload, 2); // character_class len = 2
        payload.extend_from_slice(&[0xFF, 0xFE]); // invalid UTF-8
        let framed = make_raw_with_valid_crc(&payload);
        assert!(matches!(
            decode_host_session(&framed),
            Err(SaveError::InvalidUtf8 {
                field: "character.character_class"
            })
        ));
    }

    #[test]
    fn validation_rejects_invalid_level_playtime_slots_and_caps() {
        // Level bounds: 0 and 81 rejected, 1 and 80 accepted.
        let mut save = PlayerSaveGame::new(1);
        save.character.level = 0;
        assert!(matches!(
            save.validate(),
            Err(SaveError::InvalidLevel { level: 0, .. })
        ));
        save.character.level = MAX_LEVEL + 1;
        assert!(matches!(
            save.validate(),
            Err(SaveError::InvalidLevel { level: 81, .. })
        ));
        save.character.level = MAX_LEVEL;
        assert!(save.validate().is_ok());

        // Negative experience rejected.
        save.character.experience = -1;
        assert!(matches!(
            save.validate(),
            Err(SaveError::NegativeExperience { experience: -1 })
        ));
        save.character.experience = 0;

        // NaN, infinity, and negative play_time_seconds rejected.
        for bad_time in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.01] {
            save.world.play_time_seconds = bad_time;
            assert!(matches!(
                save.validate(),
                Err(SaveError::InvalidPlayTime { .. })
            ));
            assert!(matches!(
                save.encode_host_session(),
                Err(SaveError::InvalidPlayTime { .. })
            ));
        }
        save.world.play_time_seconds = 0.0;

        // Invalid equipped weapon slot >= 4.
        save.weapons.push(SaveWeaponRecord {
            equipped_slot: Some(4),
            ..SaveWeaponRecord::default()
        });
        assert!(matches!(
            save.validate(),
            Err(SaveError::InvalidWeaponSlot {
                slot: 4,
                max_slots: 4
            })
        ));

        // Duplicate equipped weapon slot.
        save.weapons[0].equipped_slot = Some(1);
        save.weapons.push(SaveWeaponRecord {
            equipped_slot: Some(1),
            ..SaveWeaponRecord::default()
        });
        assert!(matches!(
            save.validate(),
            Err(SaveError::DuplicateEquippedWeaponSlot { slot: 1 })
        ));
        save.weapons.clear();

        // Duplicate equipped gear slot kind.
        save.gear.push(SaveGearRecord {
            slot_kind: SaveGearSlotKind::Shield,
            equipped: true,
            ..SaveGearRecord::default()
        });
        save.gear.push(SaveGearRecord {
            slot_kind: SaveGearSlotKind::Shield,
            equipped: true,
            ..SaveGearRecord::default()
        });
        assert!(matches!(
            save.validate(),
            Err(SaveError::DuplicateEquippedGearSlot {
                slot_kind: SaveGearSlotKind::Shield
            })
        ));
        // Unequipped duplicate slot kind in backpack is allowed.
        save.gear[1].equipped = false;
        assert!(save.validate().is_ok());

        // Oversized string rejected.
        save.character.character_name = "a".repeat(MAX_STR_LEN + 1);
        assert!(matches!(
            save.validate(),
            Err(SaveError::StringTooLong {
                field: "character.character_name",
                ..
            })
        ));
        save.character.character_name.clear();

        // Oversized parts list rejected.
        save.weapons.push(SaveWeaponRecord {
            part_paths: vec!["p".to_owned(); MAX_PARTS_PER_ITEM + 1],
            ..SaveWeaponRecord::default()
        });
        assert!(matches!(
            save.validate(),
            Err(SaveError::CollectionTooLarge {
                field: "weapons[].part_paths",
                ..
            })
        ));
        save.weapons.clear();

        // Oversized teleporters list rejected.
        save.world.visited_teleporters = vec!["S".to_owned(); MAX_TELEPORTERS + 1];
        assert!(matches!(
            save.validate(),
            Err(SaveError::CollectionTooLarge {
                field: "world.visited_teleporters",
                ..
            })
        ));
    }

    #[test]
    fn canonical_load_order_and_normalize_for_load_invariants() {
        assert_eq!(
            PlayerSaveGame::canonical_load_order(),
            &[
                LoadStage::IdentityAndLevel,
                LoadStage::WalletAndSdu,
                LoadStage::Skills,
                LoadStage::EquippedAndBackpackItems,
                LoadStage::AmmoPools,
                LoadStage::MissionsAndObjectives,
                LoadStage::WorldAndTeleporters,
            ]
        );

        assert!(SaveTriggerKind::ManualSaveAndQuit.is_documented_game_trigger());
        assert!(SaveTriggerKind::FastTravel.is_documented_game_trigger());
        assert!(SaveTriggerKind::NewUCheckpoint.is_documented_game_trigger());
        assert!(!SaveTriggerKind::MissionUpdate.is_documented_game_trigger());
        assert!(!SaveTriggerKind::VendorTransaction.is_documented_game_trigger());
        assert!(!SaveTriggerKind::LevelUp.is_documented_game_trigger());

        let mut save = synthetic_full_save();
        save.ammo_pools[0].current = 999; // exceeds max 210
        save.world.active_weapon_slot = 9; // out of 0..4
        save.world.visited_teleporters = vec![
            "Station_B".to_owned(),
            "Station_A".to_owned(),
            "Station_B".to_owned(),
            "Station_C".to_owned(),
            "Station_A".to_owned(),
        ];
        save.missions[0].active_tracked = true;
        save.missions[1].active_tracked = true;
        save.missions[2].active_tracked = true;

        save.normalize_for_load();

        assert_eq!(save.ammo_pools[0].current, save.ammo_pools[0].max);
        assert!(save.world.active_weapon_slot < MAX_WEAPON_SLOTS);
        assert_eq!(save.world.active_weapon_slot, 0);
        assert_eq!(
            save.world.visited_teleporters,
            vec!["Station_B", "Station_A", "Station_C"]
        );
        let tracked_count = save.missions.iter().filter(|m| m.active_tracked).count();
        assert_eq!(tracked_count, 1);
        assert!(save.missions[0].active_tracked);
        assert!(!save.missions[1].active_tracked);
        assert!(!save.missions[2].active_tracked);
    }

    #[test]
    fn invalid_tags_and_bool_bytes_rejected_with_valid_crc() {
        // Build a minimal valid save with one weapon and one gear item, then corrupt tag bytes.
        let mut save = PlayerSaveGame::new(3);
        save.weapons.push(SaveWeaponRecord {
            equipped_slot: Some(0),
            mark: SaveItemMark::Favorite,
            ..SaveWeaponRecord::default()
        });
        save.gear.push(SaveGearRecord {
            slot_kind: SaveGearSlotKind::Relic,
            equipped: true,
            mark: SaveItemMark::Junk,
            ..SaveGearRecord::default()
        });
        let encoded = save.encode_host_session().expect("encode");

        // Locate the weapon's mark byte right after equipped_slot (tag=1, slot=0, mark=1).
        // For an empty-string weapon at index 0, compute its exact offset deterministically.
        let mut payload = Vec::new();
        write_u32(&mut payload, 3); // save_slot_id
        write_u32(&mut payload, HOST_SESSION_VERSION); // schema_version
        // character (4 empty strs + level + xp + unspent)
        write_str(&mut payload, "").expect("str");
        write_str(&mut payload, "").expect("str");
        write_u32(&mut payload, 1);
        write_i64(&mut payload, 0);
        write_u32(&mut payload, 0);
        write_str(&mut payload, "").expect("str");
        write_str(&mut payload, "").expect("str");
        // wallet (4 * u32)
        for _ in 0..4 {
            write_u32(&mut payload, 0);
        }
        write_u32(&mut payload, 0); // ammo_pools
        write_u32(&mut payload, 0); // skills
        write_u32(&mut payload, 1); // 1 weapon
        for _ in 0..4 {
            write_str(&mut payload, "").expect("str");
        }
        payload.push(0); // weapon_family
        write_u32(&mut payload, 1); // level
        write_str(&mut payload, "").expect("str"); // rarity
        write_i32(&mut payload, 0); // value
        write_u32(&mut payload, 0); // part_paths
        payload.push(9); // invalid equipped_slot Option tag (must be 0 or 1)
        payload.push(0); // mark
        let bad_slot_tag = make_raw_with_valid_crc(&payload);
        assert!(matches!(
            decode_host_session(&bad_slot_tag),
            Err(SaveError::InvalidTag {
                field: "weapons[].equipped_slot",
                value: 9
            })
        ));

        // Now fix equipped_slot tag to 0 (None) and corrupt weapon mark to 7.
        let len = payload.len();
        payload[len - 2] = 0;
        payload[len - 1] = 7;
        let bad_mark_tag = make_raw_with_valid_crc(&payload);
        assert!(matches!(
            decode_host_session(&bad_mark_tag),
            Err(SaveError::InvalidTag {
                field: "weapons[].mark",
                value: 7
            })
        ));

        // Fix weapon mark to 0, append a gear record with invalid bool byte (2) for equipped.
        payload[len - 1] = 0;
        write_u32(&mut payload, 1); // 1 gear item
        payload.push(0); // Shield
        for _ in 0..4 {
            write_str(&mut payload, "").expect("str");
        }
        write_u32(&mut payload, 1); // level
        write_str(&mut payload, "").expect("str"); // rarity
        write_i32(&mut payload, 0); // value
        write_u32(&mut payload, 0); // part_paths
        payload.push(2); // invalid bool for equipped
        payload.push(0); // mark
        let bad_bool = make_raw_with_valid_crc(&payload);
        assert!(matches!(
            decode_host_session(&bad_bool),
            Err(SaveError::InvalidBool {
                field: "gear[].equipped",
                value: 2
            })
        ));

        // Ensure original valid encoded buffer still decodes cleanly.
        assert_eq!(decode_host_session(&encoded).expect("valid decode"), save);
    }

    #[test]
    fn atomic_file_write_read_and_overwrite_round_trip() {
        let unique_dir = std::env::temp_dir().join(format!(
            "ow_save_model_test_{}_{}",
            std::process::id(),
            TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let save_path = unique_dir.join("slot_07.owsv");

        let first = synthetic_full_save();
        write_host_session_file(&save_path, &first).expect("write initial session");
        let loaded_first = read_host_session_file(&save_path).expect("read initial session");
        assert_eq!(loaded_first, first);

        // Overwrite existing file cleanly via atomic sibling rename.
        let mut updated = first.clone();
        updated.wallet.money += 5_000;
        updated.world.play_time_seconds += 120.25;
        write_host_session_file(&save_path, &updated).expect("overwrite session");
        let loaded_updated = read_host_session_file(&save_path).expect("read updated session");
        assert_eq!(loaded_updated, updated);

        // Attempt to write an invalid save must fail without corrupting the existing file.
        let mut invalid = updated.clone();
        invalid.world.play_time_seconds = f64::NAN;
        assert!(matches!(
            write_host_session_file(&save_path, &invalid),
            Err(SaveError::InvalidPlayTime { .. })
        ));
        let still_valid = read_host_session_file(&save_path).expect("existing file intact");
        assert_eq!(still_valid, updated);

        // Primary and rotated backup exist; zero stray temporary files should remain.
        let mut entry_names: Vec<String> = fs::read_dir(&unique_dir)
            .expect("read test dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        entry_names.sort();
        assert_eq!(entry_names, vec!["slot_07.owsv", "slot_07.owsv.bak"]);
        let bak_loaded = read_host_session_file(&backup_path(&save_path)).expect("read backup");
        assert_eq!(bak_loaded, first);

        let _ = fs::remove_dir_all(&unique_dir);
    }

    #[test]
    fn host_detail_extension_round_trip_with_campaign_and_legacy_omission() {
        // Default legacy save must omit OWHD bytes completely.
        let legacy = synthetic_full_save();
        assert!(!legacy.has_host_detail_extension());
        let legacy_bytes = legacy.encode_host_session().expect("encode legacy");
        assert!(
            !legacy_bytes
                .windows(HOST_DETAIL_SECTION_MAGIC.len())
                .any(|w| w == HOST_DETAIL_SECTION_MAGIC),
            "default save must omit OWHD section for legacy v1 compatibility"
        );
        assert_eq!(
            decode_host_session(&legacy_bytes).expect("decode legacy"),
            legacy
        );

        // Rich save with weapon details, gear details, SDU tiers, Badass bonuses, and OWCM campaign.
        let mut rich = synthetic_full_save();
        rich.campaign = CampaignSaveState::new_game_opening();
        rich.world.backpack_sdu_level = 3;
        rich.world.bank_sdu_level = 2;
        rich.world.badass_bonuses_enabled = false;
        rich.world.badass_stat_bonuses_pct = [
            4.2, 2.8, 1.5, 5.0, 3.3, 6.1, 2.0, 1.0, 3.7, 4.9, 2.4, 3.1, 1.8, 5.6,
        ];
        rich.weapons[0].detail = Some(SaveWeaponDetail {
            damage: 138.5,
            fire_interval: 0.125,
            projectiles: Some(2.0),
            range: Some(12_000.0),
            automatic_burst_count: 3,
            burst_interval: 0.35,
            spread_degrees: 1.8,
            clip_size: Some(24),
            shot_cost: 2,
            reload_time: Some(1.65),
            reload_complete_percent: 0.72,
            in_clip: Some(14),
            card_element: Some("fire".to_owned()),
            card_status_dps: Some(44.5),
            card_status_chance: Some(18.2),
            card_accuracy: Some(92.4),
            card_text_lines: vec![
                "+50% Critical Hit Damage".to_owned(),
                "2.2x Weapon Zoom".to_owned(),
            ],
            card_fun_stats_markup: Some("<font color=\"#FF3300\">Synth Flavor</font>".to_owned()),
            mission_weapon: false,
            grade_index: 4,
            gestalt_def_path: Some("Synth_Weap.GestaltDef_Pistol".to_owned()),
            nongestalt_meshes: vec!["Synth_Weap.Mesh.ExtraBarrel".to_owned()],
            skin_material_path: Some("Synth_Weap.Mat.Pistol_Blue".to_owned()),
            part_vector_overrides: vec![("p_EmissiveColor".to_owned(), [1.0, 0.35, 0.05, 1.0])],
            fire_kind: 1,
            speed_uu_s: 5200.0,
            air_friction: -6.0,
            gravity_scale: 0.0,
            trace_extent_uu: 4.0,
            max_lifetime_s: 4.5,
            zoom_fire_interval_scale: 0.9,
            zoom_spread_scale: 0.4,
            zoomed_recoil_anim_scale: 0.9,
            splash_radius: Some(180.0),
            splash_damage_scale: 0.8,
            splash_full_damage: true,
        });
        rich.gear[0].detail = Some(SaveGearDetail {
            stats: vec![
                SaveGearStatRow {
                    key: "Capacity".to_owned(),
                    label: "Capacity".to_owned(),
                    value: 640.0,
                    display: "640".to_owned(),
                    decimals: 0,
                    higher_is_better: Some(true),
                },
                SaveGearStatRow {
                    key: "RechargeDelay".to_owned(),
                    label: "Recharge Delay".to_owned(),
                    value: 2.1,
                    display: "2.1".to_owned(),
                    decimals: 1,
                    higher_is_better: Some(false),
                },
            ],
            flavor: Some("Synth Shield Flavor".to_owned()),
            grade_index: 3,
            element: Some("shock".to_owned()),
            fun_stats_markup: Some("<font color=\"#44AAFF\">Nova Burst</font>".to_owned()),
            gestalt_def_path: Some("Synth_Gear.GestaltDef_Shield".to_owned()),
            gestalt_mesh_path: Some("Synth_Gear.GestaltMesh_Shield".to_owned()),
            skeletal_mesh_path: None,
            material_path: Some("Synth_Gear.Mat.Shield_01".to_owned()),
        });

        assert!(rich.has_host_detail_extension());
        let encoded_a = rich.encode_host_session().expect("encode rich");
        let encoded_b = rich.encode_host_session().expect("encode deterministic");
        assert_eq!(encoded_a, encoded_b);
        assert!(
            encoded_a
                .windows(HOST_DETAIL_SECTION_MAGIC.len())
                .any(|w| w == HOST_DETAIL_SECTION_MAGIC)
        );
        let decoded = decode_host_session(&encoded_a).expect("decode rich");
        assert_eq!(decoded, rich);
    }

    #[test]
    fn host_detail_extension_rejects_nan_bad_version_count_mismatch_and_trailing_bytes() {
        // 1. NaN in weapon detail or badass stats fails validation and encode.
        let mut bad_nan = synthetic_full_save();
        bad_nan.world.badass_stat_bonuses_pct[0] = f32::NAN;
        assert!(matches!(
            bad_nan.encode_host_session(),
            Err(SaveError::InvalidFloat {
                field: "world.badass_stat_bonuses_pct[]"
            })
        ));

        let mut bad_weap = synthetic_full_save();
        bad_weap.weapons[0].detail = Some(SaveWeaponDetail {
            damage: f64::INFINITY,
            ..SaveWeaponDetail::default()
        });
        assert!(matches!(
            bad_weap.encode_host_session(),
            Err(SaveError::InvalidFloat {
                field: "weapons[].detail.damage"
            })
        ));

        // 2. Corrupted OWHD wire payloads: bad version, weapon count mismatch, trailing bytes.
        let base = synthetic_full_save();
        let base_bytes = base.encode_host_session().expect("encode base");
        let base_payload = &base_bytes[HEADER_LEN..base_bytes.len() - TRAILER_LEN];

        let mut bad_ver = base_payload.to_vec();
        bad_ver.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
        write_u32(&mut bad_ver, 99); // bad OWHD version
        write_u32(&mut bad_ver, 0);
        let framed_ver = make_raw_with_valid_crc(&bad_ver);
        assert!(matches!(
            decode_host_session(&framed_ver),
            Err(SaveError::UnsupportedSchemaVersion {
                found: 99,
                expected: HOST_DETAIL_SECTION_VERSION
            })
        ));

        let mut zero_ver = base_payload.to_vec();
        zero_ver.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
        write_u32(&mut zero_ver, 0); // unsupported OWHD version 0
        write_u32(&mut zero_ver, 0);
        let framed_zero_ver = make_raw_with_valid_crc(&zero_ver);
        assert!(matches!(
            decode_host_session(&framed_zero_ver),
            Err(SaveError::UnsupportedSchemaVersion {
                found: 0,
                expected: HOST_DETAIL_SECTION_VERSION
            })
        ));

        let mut mismatch_body = Vec::new();
        mismatch_body.push(1); // backpack_sdu_level
        mismatch_body.push(0); // bank_sdu_level
        mismatch_body.push(1); // badass_bonuses_enabled
        for _ in 0..BADASS_STAT_COUNT {
            write_f32(&mut mismatch_body, 0.0);
        }
        write_u32(&mut mismatch_body, 0); // 0 weapon details when base has 3 weapons!
        let mut mismatch_payload = base_payload.to_vec();
        mismatch_payload.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
        write_u32(&mut mismatch_payload, HOST_DETAIL_SECTION_VERSION);
        write_len(&mut mismatch_payload, mismatch_body.len()).expect("len");
        mismatch_payload.extend_from_slice(&mismatch_body);
        let framed_mismatch = make_raw_with_valid_crc(&mismatch_payload);
        assert!(matches!(
            decode_host_session(&framed_mismatch),
            Err(SaveError::SectionMismatch {
                field: "host_detail.weapons",
                expected: 3,
                actual: 0
            })
        ));

        // 3. Valid OWHD followed by trailing garbage fails with TrailingBytes.
        let mut valid_ext = synthetic_full_save();
        valid_ext.world.backpack_sdu_level = 2;
        let ext_bytes = valid_ext.encode_host_session().expect("encode ext");
        let mut with_tail = ext_bytes[HEADER_LEN..ext_bytes.len() - TRAILER_LEN].to_vec();
        with_tail.extend_from_slice(&[0xCA, 0xFE]);
        let framed_tail = make_raw_with_valid_crc(&with_tail);
        assert!(matches!(
            decode_host_session(&framed_tail),
            Err(SaveError::TrailingBytes { remaining: 2 })
        ));
    }

    #[test]
    fn fresh_windshear_station_guard_map_normalization_and_bounds_hardening() {
        // 1. Fresh Windshear Waste save must NEVER retain leaked later-chapter stations (such as
        //    default "Sanctuary" or "LiarsBerg") after `normalize_for_load()`, and normalizes
        //    mixed/lowercase first-hour map stems & case-duplicate teleporters.
        let mut fresh = PlayerSaveGame::new(1);
        fresh.campaign = CampaignSaveState::new_game_opening();
        fresh.campaign.current_map = "  glacial_p.upk ".to_owned();
        fresh.world.last_map_name = "GLACIAL_P".to_owned();
        fresh.world.last_travel_station = "Sanctuary".to_owned();
        fresh.world.visited_teleporters = vec![
            "Sanctuary".to_owned(),
            "Station_LiarsBerg".to_owned(),
            "IceEast".to_owned(),
            "None".to_owned(),
            "  ".to_owned(),
            "Glacial_P".to_owned(),
            "glacial_p".to_owned(),
        ];
        fresh.normalize_for_load();
        assert_eq!(fresh.world.last_map_name, "Glacial_P");
        assert_eq!(fresh.campaign.current_map, "Glacial_P");
        assert_eq!(fresh.world.last_travel_station, "");
        assert_eq!(fresh.world.visited_teleporters, vec!["Glacial_P"]);
        assert!(fresh.validate().is_ok());

        // 2. Progressed Southern Shelf / Sanctuary saves keep all legitimate unlocked stations.
        let mut progressed = PlayerSaveGame::new(2);
        progressed.campaign = CampaignSaveState::new_game_opening();
        progressed.campaign.set_chapter_and_map(
            CampaignChapter::SouthernShelf,
            "southernshelf_p.upk",
            Some("Spawn_LiarsBerg"),
        );
        progressed.campaign.unlock_fast_travel("Station_LiarsBerg");
        progressed.world.last_map_name = "southernshelf_p".to_owned();
        progressed.world.last_travel_station = "LiarsBerg".to_owned();
        progressed.world.visited_teleporters = vec![
            "Glacial_P".to_owned(),
            "LiarsBerg".to_owned(),
            "liarsberg".to_owned(),
        ];
        progressed.normalize_for_load();
        assert_eq!(progressed.world.last_map_name, "SouthernShelf_P");
        assert_eq!(progressed.campaign.current_map, "SouthernShelf_P");
        assert_eq!(progressed.world.last_travel_station, "LiarsBerg");
        assert_eq!(
            progressed.world.visited_teleporters,
            vec!["Glacial_P", "LiarsBerg"]
        );

        // 3. Strict validation rejects invalid active_weapon_slot, invalid item level, and
        //    negative SaveWeaponDetail floats; normalize_for_load() repairs them cleanly.
        let mut dirty = synthetic_full_save();
        dirty.world.active_weapon_slot = 7;
        assert!(matches!(
            dirty.validate(),
            Err(SaveError::InvalidWeaponSlot {
                slot: 7,
                max_slots: MAX_WEAPON_SLOTS
            })
        ));
        dirty.weapons[0].level = 0;
        dirty.world.active_weapon_slot = 0;
        assert!(matches!(
            dirty.validate(),
            Err(SaveError::InvalidLevel { level: 0, .. })
        ));
        dirty.weapons[0].level = 10;
        dirty.gear[0].level = MAX_LEVEL + 5;
        assert!(matches!(
            dirty.validate(),
            Err(SaveError::InvalidLevel { level: 85, .. })
        ));
        dirty.gear[0].level = 10;
        dirty.weapons[0].detail = Some(SaveWeaponDetail {
            damage: -12.0,
            reload_complete_percent: 1.5,
            ..SaveWeaponDetail::default()
        });
        assert!(matches!(
            dirty.validate(),
            Err(SaveError::InvalidFloat {
                field: "weapons[].detail.damage"
            })
        ));

        dirty.character.level = 0;
        dirty.character.experience = -500;
        dirty.world.play_time_seconds = f64::NAN;
        dirty.world.badass_stat_bonuses_pct[0] = f32::INFINITY;
        dirty.world.active_weapon_slot = 9;
        dirty.weapons[0].equipped_slot = Some(1);
        dirty.weapons[1].equipped_slot = Some(1); // duplicate slot
        dirty.gear[0].equipped = true;
        dirty.gear[1].slot_kind = SaveGearSlotKind::Shield;
        dirty.gear[1].equipped = true; // duplicate equipped shield

        dirty.normalize_for_load();
        dirty.validate().expect("normalized save must validate cleanly");
        assert_eq!(dirty.character.level, MIN_LEVEL);
        assert_eq!(dirty.character.experience, 0);
        assert_eq!(dirty.world.play_time_seconds, 0.0);
        assert_eq!(dirty.world.badass_stat_bonuses_pct[0], 0.0);
        assert_eq!(dirty.world.active_weapon_slot, 1);
        assert_eq!(dirty.weapons[1].equipped_slot, None);
        assert!(!dirty.gear[1].equipped);
        assert!(dirty.encode_host_session().is_ok());

        // 4. Optional OWHD + OWCM sections decode in reverse order, while duplicates are rejected.
        let mut both = synthetic_full_save();
        both.campaign = CampaignSaveState::new_game_opening();
        both.world.backpack_sdu_level = 2;
        let canonical = both.encode_host_session().expect("encode both");
        let base_only = {
            let mut stripped = both.clone();
            stripped.campaign = CampaignSaveState::default();
            stripped.world.backpack_sdu_level = 0;
            let b = stripped.encode_host_session().expect("encode base");
            b[HEADER_LEN..b.len() - TRAILER_LEN].to_vec()
        };
        let kv = encode_campaign_kv(&both.campaign);
        let detail_bytes = encode_host_detail_section(&both).expect("encode owhd");
        let mut reversed = base_only.clone();
        reversed.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
        write_u32(&mut reversed, HOST_DETAIL_SECTION_VERSION);
        write_len(&mut reversed, detail_bytes.len()).expect("len");
        reversed.extend_from_slice(&detail_bytes);
        reversed.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        write_len(&mut reversed, kv.len()).expect("len");
        reversed.extend_from_slice(kv.as_bytes());
        let decoded_rev = decode_host_session(&make_raw_with_valid_crc(&reversed))
            .expect("OWHD before OWCM must decode cleanly");
        assert_eq!(decoded_rev, decode_host_session(&canonical).expect("canonical"));

        // Duplicate OWCM section rejected with TrailingBytes.
        let mut dup_owcm = reversed;
        dup_owcm.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        write_len(&mut dup_owcm, kv.len()).expect("len");
        dup_owcm.extend_from_slice(kv.as_bytes());
        assert!(matches!(
            decode_host_session(&make_raw_with_valid_crc(&dup_owcm)),
            Err(SaveError::TrailingBytes { .. })
        ));
    }

    #[test]
    fn host_detail_v1_decodes_legacy_10_stats_and_zero_fills_new_4() {
        let base = synthetic_full_save();
        let base_bytes = base.encode_host_session().expect("encode base");
        let base_payload = &base_bytes[HEADER_LEN..base_bytes.len() - TRAILER_LEN];

        let legacy_stats: [f32; LEGACY_BADASS_STAT_COUNT] =
            [4.2, 2.8, 1.5, 5.0, 3.3, 6.1, 2.0, 1.0, 3.7, 4.9];

        let mut v1_body = Vec::new();
        v1_body.push(2); // backpack_sdu_level
        v1_body.push(1); // bank_sdu_level
        v1_body.push(0); // badass_bonuses_enabled = false
        for &pct in &legacy_stats {
            write_f32(&mut v1_body, pct);
        }
        write_len(&mut v1_body, base.weapons.len()).expect("weapon count");
        for _ in &base.weapons {
            v1_body.push(0); // no per-weapon detail
        }
        write_len(&mut v1_body, base.gear.len()).expect("gear count");
        for _ in &base.gear {
            v1_body.push(0); // no per-gear detail
        }

        let mut payload = base_payload.to_vec();
        payload.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
        write_u32(&mut payload, LEGACY_HOST_DETAIL_SECTION_VERSION);
        write_len(&mut payload, v1_body.len()).expect("len");
        payload.extend_from_slice(&v1_body);

        let decoded =
            decode_host_session(&make_raw_with_valid_crc(&payload)).expect("decode OWHD v1");
        assert_eq!(decoded.world.backpack_sdu_level, 2);
        assert_eq!(decoded.world.bank_sdu_level, 1);
        assert!(!decoded.world.badass_bonuses_enabled);
        assert_eq!(
            &decoded.world.badass_stat_bonuses_pct[..LEGACY_BADASS_STAT_COUNT],
            &legacy_stats[..]
        );
        assert_eq!(
            &decoded.world.badass_stat_bonuses_pct[LEGACY_BADASS_STAT_COUNT..],
            &[0.0, 0.0, 0.0, 0.0]
        );

        // Re-encoding upgrades cleanly to OWHD v2 with 14 stats.
        let reencoded = decoded.encode_host_session().expect("reencode as v2");
        let redecoded = decode_host_session(&reencoded).expect("decode v2");
        assert_eq!(redecoded, decoded);
    }

    #[test]
    fn host_detail_v2_sanitizes_non_finite_and_negative_badass_floats_on_decode() {
        let base = synthetic_full_save();
        let base_bytes = base.encode_host_session().expect("encode base");
        let base_payload = &base_bytes[HEADER_LEN..base_bytes.len() - TRAILER_LEN];

        let mut v2_body = Vec::new();
        v2_body.push(0); // backpack_sdu_level
        v2_body.push(0); // bank_sdu_level
        v2_body.push(1); // badass_bonuses_enabled = true
        let raw_stats: [f32; BADASS_STAT_COUNT] = [
            f32::NAN,
            -3.5,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1.2,
            0.0,
            2.5,
            3.0,
            4.0,
            5.0,
            1.7,
            2.3,
            0.9,
            6.4,
        ];
        for &pct in &raw_stats {
            write_f32(&mut v2_body, pct);
        }
        write_len(&mut v2_body, base.weapons.len()).expect("weapon count");
        for _ in &base.weapons {
            v2_body.push(0);
        }
        write_len(&mut v2_body, base.gear.len()).expect("gear count");
        for _ in &base.gear {
            v2_body.push(0);
        }

        let mut payload = base_payload.to_vec();
        payload.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
        write_u32(&mut payload, HOST_DETAIL_SECTION_VERSION);
        write_len(&mut payload, v2_body.len()).expect("len");
        payload.extend_from_slice(&v2_body);

        let decoded =
            decode_host_session(&make_raw_with_valid_crc(&payload)).expect("decode sanitized v2");
        assert_eq!(
            decoded.world.badass_stat_bonuses_pct,
            [0.0, 0.0, 0.0, 0.0, 1.2, 0.0, 2.5, 3.0, 4.0, 5.0, 1.7, 2.3, 0.9, 6.4]
        );
    }
}
