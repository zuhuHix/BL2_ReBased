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
    CampaignCodecError, CampaignSaveState, MAX_CAMPAIGN_KV_BYTES, decode_campaign_kv,
    encode_campaign_kv,
};

/// Four-byte magic prefix for the OpenWillow host-session snapshot format (`UNVERIFIED` host
/// stand-in, NOT the native BL2 `.sav` format).
pub const HOST_SESSION_MAGIC: [u8; 4] = *b"OWSV";

/// Four-byte section tag introducing the optional additive UTF-8 `[campaign]` KV extension inside
/// an `OWSV` v1 host-session snapshot before the trailing CRC-32 (lane STORY-D1, `UNVERIFIED`).
pub const CAMPAIGN_SECTION_MAGIC: [u8; 4] = *b"OWCM";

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

/// Clean-room weapon entry in a player's equipped quick-slots or backpack.
///
/// Corresponds to `WeaponData` in `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the
/// running game). Mission-lent weapons (`CanBeSaved == false`) are intentionally excluded from
/// saves and re-granted by mission tracker restoration.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Clean-room non-weapon gear entry (shield, grenade mod, class mod, or relic).
///
/// Corresponds to `ItemData` in `docs/verification/NATIVE_SAVE_LOAD.md` (`UNVERIFIED` in the
/// running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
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
        if !self.world.play_time_seconds.is_finite() || self.world.play_time_seconds < 0.0 {
            return Err(SaveError::InvalidPlayTime {
                seconds: self.world.play_time_seconds,
            });
        }

        self.campaign
            .validate()
            .map_err(SaveError::InvalidCampaign)?;

        Ok(())
    }

    /// Normalize soft load-time invariants before applying a save to the host session
    /// (`UNVERIFIED` host stand-in):
    ///
    /// 1. Clamp every ammo pool's `current` to `<= max`.
    /// 2. Ensure `world.active_weapon_slot < 4` (falling back to the lowest valid equipped weapon
    ///    slot, or `0` if none).
    /// 3. Deduplicate `world.visited_teleporters` while preserving first-seen order.
    /// 4. Ensure at most one mission has `active_tracked == true` (keeping the first tracked
    ///    mission in slice order).
    /// 5. Canonicalize `-0.0` play time to `+0.0`.
    pub fn normalize_for_load(&mut self) {
        for pool in &mut self.ammo_pools {
            if pool.current > pool.max {
                pool.current = pool.max;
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

        let mut seen_teleporters = BTreeSet::new();
        self.world
            .visited_teleporters
            .retain(|station| seen_teleporters.insert(station.clone()));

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

        if self.world.play_time_seconds == 0.0 {
            self.world.play_time_seconds = 0.0;
        }

        self.campaign.sanitize();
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
        write_str(&mut out, &self.character.character_class);
        write_str(&mut out, &self.character.character_name);
        write_u32(&mut out, self.character.level);
        write_i64(&mut out, self.character.experience);
        write_u32(&mut out, self.character.skill_points_unspent);
        write_str(&mut out, &self.character.head_customization);
        write_str(&mut out, &self.character.skin_customization);

        // Wallet.
        write_u32(&mut out, self.wallet.money);
        write_u32(&mut out, self.wallet.eridium);
        write_u32(&mut out, self.wallet.seraph_crystals);
        write_u32(&mut out, self.wallet.torgue_tokens);

        // Ammo pools.
        write_len(&mut out, self.ammo_pools.len());
        for pool in &self.ammo_pools {
            write_str(&mut out, &pool.pool_key);
            write_u32(&mut out, pool.current);
            write_u32(&mut out, pool.max);
            out.push(pool.sdu_level);
        }

        // Skills.
        write_len(&mut out, self.skills.len());
        for skill in &self.skills {
            write_str(&mut out, &skill.skill_path);
            out.push(skill.grade);
        }

        // Weapons.
        write_len(&mut out, self.weapons.len());
        for weapon in &self.weapons {
            write_str(&mut out, &weapon.balance_path);
            write_str(&mut out, &weapon.definition_path);
            write_str(&mut out, &weapon.manufacturer);
            write_str(&mut out, &weapon.title);
            out.push(weapon.weapon_family);
            write_u32(&mut out, weapon.level);
            write_str(&mut out, &weapon.rarity_name);
            write_i32(&mut out, weapon.monetary_value);
            write_len(&mut out, weapon.part_paths.len());
            for part in &weapon.part_paths {
                write_str(&mut out, part);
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
        write_len(&mut out, self.gear.len());
        for item in &self.gear {
            out.push(item.slot_kind.to_u8());
            write_str(&mut out, &item.balance_path);
            write_str(&mut out, &item.definition_path);
            write_str(&mut out, &item.manufacturer);
            write_str(&mut out, &item.title);
            write_u32(&mut out, item.level);
            write_str(&mut out, &item.rarity_name);
            write_i32(&mut out, item.monetary_value);
            write_len(&mut out, item.part_paths.len());
            for part in &item.part_paths {
                write_str(&mut out, part);
            }
            out.push(u8::from(item.equipped));
            out.push(item.mark.to_u8());
        }

        // Missions.
        write_len(&mut out, self.missions.len());
        for mission in &self.missions {
            write_str(&mut out, &mission.mission_path);
            out.push(mission.status.to_u8());
            write_len(&mut out, mission.objective_progress.len());
            for &progress in &mission.objective_progress {
                write_i32(&mut out, progress);
            }
            out.push(u8::from(mission.active_tracked));
        }

        // World state.
        write_str(&mut out, &self.world.last_map_name);
        write_str(&mut out, &self.world.last_travel_station);
        write_len(&mut out, self.world.visited_teleporters.len());
        for station in &self.world.visited_teleporters {
            write_str(&mut out, station);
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
            write_len(&mut out, campaign_kv.len());
            out.extend_from_slice(campaign_kv.as_bytes());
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
    let play_time_seconds = f64::from_bits(cur.read_u64("world.play_time_seconds")?);
    let badass_rank = cur.read_u32("world.badass_rank")?;
    let badass_tokens = cur.read_u32("world.badass_tokens")?;

    // Optional additive campaign progression section (`OWCM`, lane STORY-D1, UNVERIFIED).
    // Legacy `OWSV` v1 files end cleanly here and decode with `CampaignSaveState::default()`.
    let campaign = if cur.remaining() == 0 {
        CampaignSaveState::default()
    } else if cur.peek_magic() == Some(CAMPAIGN_SECTION_MAGIC) {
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
        decode_campaign_kv(kv_text).map_err(SaveError::InvalidCampaign)?
    } else {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    };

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
        },
        campaign,
    };
    save.validate()?;
    Ok(save)
}

/// Atomically persist `save` in the `OWSV` v1 host-session format by writing to a unique sibling
/// temporary file, flushing it to disk, and renaming it into place.
///
/// Validates and encodes `save` before touching the filesystem, so an invalid save never modifies
/// an existing file on disk.
pub fn write_host_session_file(path: &Path, save: &PlayerSaveGame) -> Result<(), SaveError> {
    let encoded = save.encode_host_session()?;

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| SaveError::Io {
            operation: "create_dir_all",
            source,
        })?;
    }

    let tmp_path = sibling_temp_path(path);
    let write_result = (|| -> Result<(), SaveError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|source| SaveError::Io {
                operation: "create temp session file",
                source,
            })?;
        file.write_all(&encoded).map_err(|source| SaveError::Io {
            operation: "write temp session file",
            source,
        })?;
        file.sync_all().map_err(|source| SaveError::Io {
            operation: "sync temp session file",
            source,
        })?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SaveError::Io {
            operation: "rename temp session file",
            source,
        });
    }

    Ok(())
}

/// Read, size-check, and decode an `OWSV` v1 host-session snapshot from `path`.
///
/// Enforces `MAX_SESSION_BYTES` both via file metadata and via a bounded reader so an oversized
/// file is rejected without unbounded memory allocation.
pub fn read_host_session_file(path: &Path) -> Result<PlayerSaveGame, SaveError> {
    let file = File::open(path).map_err(|source| SaveError::Io {
        operation: "open session file",
        source,
    })?;
    let meta = file.metadata().map_err(|source| SaveError::Io {
        operation: "stat session file",
        source,
    })?;
    if meta.len() > MAX_SESSION_BYTES as u64 {
        return Err(SaveError::PayloadTooLarge {
            size: usize::try_from(meta.len()).unwrap_or(usize::MAX),
            max: MAX_SESSION_BYTES,
        });
    }

    let cap = usize::try_from(meta.len())
        .unwrap_or(MAX_SESSION_BYTES)
        .min(MAX_SESSION_BYTES);
    let mut bytes = Vec::with_capacity(cap);
    let limit = (MAX_SESSION_BYTES as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|source| SaveError::Io {
            operation: "read session file",
            source,
        })?;
    if bytes.len() > MAX_SESSION_BYTES {
        return Err(SaveError::PayloadTooLarge {
            size: bytes.len(),
            max: MAX_SESSION_BYTES,
        });
    }

    decode_host_session(&bytes)
}

fn sibling_temp_path(target: &Path) -> PathBuf {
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

fn check_str_len(field: &'static str, value: &str) -> Result<(), SaveError> {
    if value.len() > MAX_STR_LEN {
        return Err(SaveError::StringTooLong {
            field,
            len: value.len(),
            max: MAX_STR_LEN,
        });
    }
    Ok(())
}

fn check_collection_len(field: &'static str, count: usize, max: usize) -> Result<(), SaveError> {
    if count > max {
        return Err(SaveError::CollectionTooLarge { field, count, max });
    }
    Ok(())
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_len(out: &mut Vec<u8>, len: usize) {
    let len_u32 = u32::try_from(len).expect("validated save length fits in u32");
    write_u32(out, len_u32);
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_len(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

struct DecoderCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> DecoderCursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn peek_magic(&self) -> Option<[u8; 4]> {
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

    fn read_u8(&mut self, context: &'static str) -> Result<u8, SaveError> {
        let bytes = self.read_exact(1, context)?;
        Ok(bytes[0])
    }

    fn read_bool(&mut self, field: &'static str) -> Result<bool, SaveError> {
        match self.read_u8(field)? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(SaveError::InvalidBool { field, value }),
        }
    }

    fn read_u32(&mut self, context: &'static str) -> Result<u32, SaveError> {
        let bytes = self.read_exact(4, context)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_i32(&mut self, context: &'static str) -> Result<i32, SaveError> {
        let bytes = self.read_exact(4, context)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_u64(&mut self, context: &'static str) -> Result<u64, SaveError> {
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

    fn read_string(&mut self, field: &'static str) -> Result<String, SaveError> {
        let len_u32 = self.read_u32(field)?;
        let len = usize::try_from(len_u32).map_err(|_| SaveError::StringTooLong {
            field,
            len: usize::MAX,
            max: MAX_STR_LEN,
        })?;
        if len > MAX_STR_LEN {
            return Err(SaveError::StringTooLong {
                field,
                len,
                max: MAX_STR_LEN,
            });
        }
        let raw = self.read_exact(len, field)?;
        let text = std::str::from_utf8(raw).map_err(|_| SaveError::InvalidUtf8 { field })?;
        Ok(text.to_owned())
    }

    fn read_bounded_count(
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
            },
            campaign: CampaignSaveState::default(),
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
        assert_traits::<SaveGearSlotKind>();
        assert_traits::<SaveGearRecord>();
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
        write_str(&mut bad_count, ""); // class
        write_str(&mut bad_count, ""); // name
        write_u32(&mut bad_count, 1); // level
        write_i64(&mut bad_count, 0); // xp
        write_u32(&mut bad_count, 0); // skill_points
        write_str(&mut bad_count, ""); // head
        write_str(&mut bad_count, ""); // skin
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
        write_str(&mut payload, "");
        write_str(&mut payload, "");
        write_u32(&mut payload, 1);
        write_i64(&mut payload, 0);
        write_u32(&mut payload, 0);
        write_str(&mut payload, "");
        write_str(&mut payload, "");
        // wallet (4 * u32)
        for _ in 0..4 {
            write_u32(&mut payload, 0);
        }
        write_u32(&mut payload, 0); // ammo_pools
        write_u32(&mut payload, 0); // skills
        write_u32(&mut payload, 1); // 1 weapon
        for _ in 0..4 {
            write_str(&mut payload, "");
        }
        payload.push(0); // weapon_family
        write_u32(&mut payload, 1); // level
        write_str(&mut payload, ""); // rarity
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
            write_str(&mut payload, "");
        }
        write_u32(&mut payload, 1); // level
        write_str(&mut payload, ""); // rarity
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

        // No stray temporary files should remain in the directory.
        let remaining_entries: Vec<_> = fs::read_dir(&unique_dir)
            .expect("read test dir")
            .filter_map(Result::ok)
            .collect();
        assert_eq!(remaining_entries.len(), 1);

        let _ = fs::remove_dir_all(&unique_dir);
    }
}
