//! Cross-character OpenWillow profile store (`OWPF` v1, `profile.owpf`).
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! ## Verification & Format Boundaries
//!
//! - **Native BL2 `profile.bin` format**: NOT implemented here. This module contains zero native
//!   BL2 profile binary offsets and never reads or writes real Borderlands 2 profile files.
//! - **OpenWillow profile codec (`OWPF` v1)**: explicitly an **`UNVERIFIED` OpenWillow host
//!   stand-in** format for cross-character persistence of Golden Keys, Claptrap's 4-slot Secret
//!   Stash, account-wide Badass Rank / unspent tokens / bonuses toggle / 14-stat bonus tenths, and
//!   unlocked Head & Skin cosmetic identifiers.
//!
//! ## Wire Format (`OWPF` v1, little-endian)
//!
//! ```text
//! [0..4]      magic: "OWPF" (4 bytes)
//! [4..8]      version: u32 LE (1)
//! payload:
//!   golden_keys: u16 LE (0..=MAX_GOLDEN_KEYS)
//!   badass_rank: u64 LE
//!   badass_tokens_unspent: u32 LE
//!   badass_bonuses_enabled: u8 (0 or 1)
//!   badass_stat_bonus_tenths: [u32 LE; 14]
//!   secret_stash_count: u32 LE (0..=SECRET_STASH_SLOTS)
//!   secret_stash: [HostStoredItem; secret_stash_count]
//!   unlocked_cosmetics_count: u32 LE (0..=MAX_UNLOCKED_COSMETICS)
//!   unlocked_cosmetics: [u32 len + UTF-8 bytes; unlocked_cosmetics_count]
//! trailer:
//!   crc32: u32 LE (IEEE 802.3 CRC-32 over header + payload)
//! ```

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use crate::model::{
    BADASS_STAT_COUNT, DecoderCursor, HostStoredItem, SaveError, canonicalize_stored_item,
    check_collection_len, check_str_len_max, crc32_ieee, read_stored_item, sibling_temp_path,
    validate_stored_item, write_len, write_stored_item, write_str_capped, write_u32, write_u64,
};

/// Four-byte magic prefix for the OpenWillow cross-character profile format (`UNVERIFIED` host
/// stand-in, NOT the native BL2 `profile.bin` format).
pub const PROFILE_MAGIC: [u8; 4] = *b"OWPF";

/// Current schema and wire version of the OpenWillow profile codec (`OWPF` v1, `UNVERIFIED`).
pub const PROFILE_VERSION: u32 = 1;

/// Maximum serialized size of an `OWPF` v1 profile file (512 KiB, `UNVERIFIED` host stand-in cap),
/// checked before allocation.
pub const MAX_PROFILE_BYTES: usize = 512 * 1024;

/// Maximum Golden Keys stored in a profile (`0..=255`, `UNVERIFIED` host stand-in cap matching
/// the Golden Chest interaction cap).
pub const MAX_GOLDEN_KEYS: u16 = 255;

/// Capacity of Claptrap's shared Secret Stash transfer vault across characters (`4` slots).
pub const SECRET_STASH_SLOTS: usize = 4;

/// Maximum number of unlocked Head & Skin cosmetic identifiers persisted per profile (`UNVERIFIED`
/// host stand-in cap).
pub const MAX_UNLOCKED_COSMETICS: usize = 256;

/// Maximum UTF-8 byte length of a single cosmetic identifier (`UNVERIFIED` host stand-in cap).
pub const MAX_COSMETIC_ID_LEN: usize = 128;

/// Number of account-wide Badass Rank stat bonus slots persisted in `OWPF` v1 (14 canonical stats;
/// `UNVERIFIED`).
pub const PROFILE_BADASS_STAT_COUNT: usize = BADASS_STAT_COUNT;

/// Header size: 4-byte magic + 4-byte little-endian version.
const HEADER_LEN: usize = 8;

/// Trailer size: 4-byte little-endian IEEE 802.3 CRC-32.
const TRAILER_LEN: usize = 4;

/// Minimum payload size before variable-length collections:
/// `golden_keys(2) + badass_rank(8) + badass_tokens_unspent(4) + badass_bonuses_enabled(1)
///  + badass_stat_bonus_tenths(14 * 4 = 56) + secret_stash_count(4) + unlocked_cosmetics_count(4)`.
const MIN_PAYLOAD_LEN: usize = 2 + 8 + 4 + 1 + (PROFILE_BADASS_STAT_COUNT * 4) + 4 + 4;

/// Cross-character OpenWillow player profile (`UNVERIFIED` host stand-in model).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerProfile {
    pub schema_version: u32,
    pub golden_keys: u16,
    pub secret_stash: Vec<HostStoredItem>,
    pub badass_rank: u64,
    pub badass_tokens_unspent: u32,
    pub badass_bonuses_enabled: bool,
    pub badass_stat_bonus_tenths: [u32; PROFILE_BADASS_STAT_COUNT],
    pub unlocked_cosmetics: Vec<String>,
}

impl Default for PlayerProfile {
    fn default() -> Self {
        Self {
            schema_version: PROFILE_VERSION,
            golden_keys: 0,
            secret_stash: Vec::new(),
            badass_rank: 0,
            badass_tokens_unspent: 0,
            badass_bonuses_enabled: true,
            badass_stat_bonus_tenths: [0; PROFILE_BADASS_STAT_COUNT],
            unlocked_cosmetics: Vec::new(),
        }
    }
}

impl PlayerProfile {
    /// Construct a new empty cross-character profile at `PROFILE_VERSION`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `delta` Golden Keys with saturation at `MAX_GOLDEN_KEYS` (`255`).
    /// Returns the updated Golden Key count.
    pub fn add_golden_keys(&mut self, delta: u16) -> u16 {
        self.golden_keys = self.golden_keys.saturating_add(delta).min(MAX_GOLDEN_KEYS);
        self.golden_keys
    }

    /// Spend a single Golden Key if at least one is available.
    /// Returns `true` if a key was spent, `false` otherwise.
    pub fn spend_golden_key(&mut self) -> bool {
        self.spend_golden_keys(1)
    }

    /// Spend `amount` Golden Keys if available.
    /// Returns `true` if the keys were spent, `false` otherwise (leaving the count unchanged).
    pub fn spend_golden_keys(&mut self, amount: u16) -> bool {
        if self.golden_keys >= amount {
            self.golden_keys -= amount;
            true
        } else {
            false
        }
    }

    /// Deposit an item into Claptrap's 4-slot shared Secret Stash.
    ///
    /// Rejects deposits when the stash already holds `SECRET_STASH_SLOTS` items or if the item
    /// fails validation. Equipped markers on the stored copy are cleared.
    pub fn deposit_stash_item(&mut self, mut item: HostStoredItem) -> Result<(), SaveError> {
        if self.secret_stash.len() >= SECRET_STASH_SLOTS {
            return Err(SaveError::CollectionTooLarge {
                field: "profile.secret_stash",
                count: self.secret_stash.len().saturating_add(1),
                max: SECRET_STASH_SLOTS,
            });
        }
        validate_stored_item("profile.secret_stash[]", &item)?;
        canonicalize_stored_item(&mut item);
        self.secret_stash.push(item);
        Ok(())
    }

    /// Withdraw and remove the item at `index` from Claptrap's Secret Stash.
    /// Returns `None` if `index` is out of bounds.
    pub fn withdraw_stash_item(&mut self, index: usize) -> Option<HostStoredItem> {
        if index < self.secret_stash.len() {
            Some(self.secret_stash.remove(index))
        } else {
            None
        }
    }

    /// Enable or disable account-wide Badass Rank stat bonuses.
    pub fn set_badass_bonuses_enabled(&mut self, enabled: bool) {
        self.badass_bonuses_enabled = enabled;
    }

    /// Toggle account-wide Badass Rank stat bonuses and return the new state.
    pub fn toggle_badass_bonuses(&mut self) -> bool {
        self.badass_bonuses_enabled = !self.badass_bonuses_enabled;
        self.badass_bonuses_enabled
    }

    /// Add `rank_delta` Badass Rank and `token_delta` unspent Badass Tokens using saturating math.
    pub fn add_badass_rank(&mut self, rank_delta: u64, token_delta: u32) {
        self.badass_rank = self.badass_rank.saturating_add(rank_delta);
        self.badass_tokens_unspent = self.badass_tokens_unspent.saturating_add(token_delta);
    }

    /// Unlock a Head or Skin cosmetic ID with trimming and ASCII case-insensitive deduplication.
    ///
    /// Returns `Ok(true)` if the cosmetic was newly added, or `Ok(false)` if it was already
    /// unlocked. Rejects empty IDs, IDs containing control characters, IDs longer than
    /// `MAX_COSMETIC_ID_LEN`, and inserts past `MAX_UNLOCKED_COSMETICS`.
    pub fn unlock_cosmetic(&mut self, id: &str) -> Result<bool, SaveError> {
        let trimmed = id.trim();
        validate_cosmetic_id(trimmed)?;
        let key = trimmed.to_ascii_lowercase();
        if self
            .unlocked_cosmetics
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&key))
        {
            return Ok(false);
        }
        if self.unlocked_cosmetics.len() >= MAX_UNLOCKED_COSMETICS {
            return Err(SaveError::CollectionTooLarge {
                field: "profile.unlocked_cosmetics",
                count: self.unlocked_cosmetics.len().saturating_add(1),
                max: MAX_UNLOCKED_COSMETICS,
            });
        }
        self.unlocked_cosmetics.push(trimmed.to_owned());
        Ok(true)
    }

    /// Return `true` if `id` (trimmed, ASCII case-insensitive) is already unlocked.
    pub fn has_cosmetic(&self, id: &str) -> bool {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.unlocked_cosmetics
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    }

    /// Validate all fields, bounds, and item invariants before encoding or accepting a decoded
    /// profile.
    pub fn validate(&self) -> Result<(), SaveError> {
        if self.schema_version != PROFILE_VERSION {
            return Err(SaveError::UnsupportedSchemaVersion {
                found: self.schema_version,
                expected: PROFILE_VERSION,
            });
        }
        if self.golden_keys > MAX_GOLDEN_KEYS {
            return Err(SaveError::CollectionTooLarge {
                field: "profile.golden_keys",
                count: usize::from(self.golden_keys),
                max: usize::from(MAX_GOLDEN_KEYS),
            });
        }
        check_collection_len(
            "profile.secret_stash",
            self.secret_stash.len(),
            SECRET_STASH_SLOTS,
        )?;
        for item in &self.secret_stash {
            validate_stored_item("profile.secret_stash[]", item)?;
        }
        check_collection_len(
            "profile.unlocked_cosmetics",
            self.unlocked_cosmetics.len(),
            MAX_UNLOCKED_COSMETICS,
        )?;
        for cosmetic in &self.unlocked_cosmetics {
            validate_cosmetic_id(cosmetic)?;
        }
        Ok(())
    }

    /// Canonicalize profile fields in place: reset schema version, clamp Golden Keys, truncate and
    /// canonicalize the 4-slot Secret Stash, and trim/filter/deduplicate unlocked cosmetics.
    pub fn normalize_for_load(&mut self) {
        self.schema_version = PROFILE_VERSION;
        self.golden_keys = self.golden_keys.min(MAX_GOLDEN_KEYS);

        self.secret_stash.truncate(SECRET_STASH_SLOTS);
        for item in &mut self.secret_stash {
            canonicalize_stored_item(item);
        }

        let mut seen = BTreeSet::new();
        let mut deduped = Vec::with_capacity(self.unlocked_cosmetics.len().min(MAX_UNLOCKED_COSMETICS));
        for raw in self.unlocked_cosmetics.drain(..) {
            if deduped.len() >= MAX_UNLOCKED_COSMETICS {
                break;
            }
            let cleaned: String = raw
                .trim()
                .chars()
                .filter(|ch| !ch.is_control())
                .collect();
            if cleaned.is_empty() || cleaned.len() > MAX_COSMETIC_ID_LEN {
                continue;
            }
            let key = cleaned.to_ascii_lowercase();
            if seen.insert(key) {
                deduped.push(cleaned);
            }
        }
        self.unlocked_cosmetics = deduped;
    }

    /// Validate and encode this profile into an `OWPF` v1 binary buffer with trailing IEEE CRC-32.
    pub fn encode_profile(&self) -> Result<Vec<u8>, SaveError> {
        encode_profile(self)
    }

    /// Decode, CRC-check, and validate an `OWPF` v1 binary buffer into a `PlayerProfile`.
    pub fn decode_profile(bytes: &[u8]) -> Result<Self, SaveError> {
        decode_profile(bytes)
    }
}

/// Validate and encode `profile` into the `OWPF` v1 binary format with trailing IEEE CRC-32.
pub fn encode_profile(profile: &PlayerProfile) -> Result<Vec<u8>, SaveError> {
    profile.validate()?;

    let mut out = Vec::with_capacity(HEADER_LEN + MIN_PAYLOAD_LEN + TRAILER_LEN);
    out.extend_from_slice(&PROFILE_MAGIC);
    write_u32(&mut out, PROFILE_VERSION);

    out.extend_from_slice(&profile.golden_keys.to_le_bytes());
    write_u64(&mut out, profile.badass_rank);
    write_u32(&mut out, profile.badass_tokens_unspent);
    out.push(u8::from(profile.badass_bonuses_enabled));
    for &tenths in &profile.badass_stat_bonus_tenths {
        write_u32(&mut out, tenths);
    }

    write_len(&mut out, profile.secret_stash.len())?;
    for item in &profile.secret_stash {
        write_stored_item(&mut out, item)?;
    }

    write_len(&mut out, profile.unlocked_cosmetics.len())?;
    for cosmetic in &profile.unlocked_cosmetics {
        write_str_capped(
            &mut out,
            cosmetic,
            MAX_COSMETIC_ID_LEN,
            "profile.unlocked_cosmetics[]",
        )?;
    }

    let total_with_trailer = out.len().saturating_add(TRAILER_LEN);
    if total_with_trailer > MAX_PROFILE_BYTES {
        return Err(SaveError::PayloadTooLarge {
            size: total_with_trailer,
            max: MAX_PROFILE_BYTES,
        });
    }

    let crc = crc32_ieee(&out);
    write_u32(&mut out, crc);
    Ok(out)
}

/// Decode, verify CRC-32, bounds-check, and validate an `OWPF` v1 binary profile buffer.
pub fn decode_profile(bytes: &[u8]) -> Result<PlayerProfile, SaveError> {
    if bytes.len() > MAX_PROFILE_BYTES {
        return Err(SaveError::PayloadTooLarge {
            size: bytes.len(),
            max: MAX_PROFILE_BYTES,
        });
    }
    if bytes.len() < HEADER_LEN + TRAILER_LEN {
        return Err(SaveError::UnexpectedEof {
            context: "profile.header_or_trailer",
        });
    }

    let magic = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if magic != PROFILE_MAGIC {
        return Err(SaveError::InvalidMagic { found: magic });
    }

    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != PROFILE_VERSION {
        return Err(SaveError::UnsupportedSchemaVersion {
            found: version,
            expected: PROFILE_VERSION,
        });
    }

    let body_end = bytes.len() - TRAILER_LEN;
    let expected_crc = u32::from_le_bytes([
        bytes[body_end],
        bytes[body_end + 1],
        bytes[body_end + 2],
        bytes[body_end + 3],
    ]);
    let actual_crc = crc32_ieee(&bytes[..body_end]);
    if expected_crc != actual_crc {
        return Err(SaveError::ChecksumMismatch {
            expected: expected_crc,
            actual: actual_crc,
        });
    }

    let mut cur = DecoderCursor::new(&bytes[HEADER_LEN..body_end]);
    if cur.remaining() < MIN_PAYLOAD_LEN {
        return Err(SaveError::UnexpectedEof {
            context: "profile.payload",
        });
    }

    let gk_lo = cur.read_u8("profile.golden_keys")?;
    let gk_hi = cur.read_u8("profile.golden_keys")?;
    let golden_keys = u16::from_le_bytes([gk_lo, gk_hi]);
    let badass_rank = cur.read_u64("profile.badass_rank")?;
    let badass_tokens_unspent = cur.read_u32("profile.badass_tokens_unspent")?;
    let badass_bonuses_enabled = cur.read_bool("profile.badass_bonuses_enabled")?;

    let mut badass_stat_bonus_tenths = [0u32; PROFILE_BADASS_STAT_COUNT];
    for slot in &mut badass_stat_bonus_tenths {
        *slot = cur.read_u32("profile.badass_stat_bonus_tenths[]")?;
    }

    let stash_count = cur.read_bounded_count("profile.secret_stash", SECRET_STASH_SLOTS, 1)?;
    let mut secret_stash = Vec::with_capacity(stash_count);
    for _ in 0..stash_count {
        secret_stash.push(read_stored_item(&mut cur, "profile.secret_stash[].tag")?);
    }

    let cosmetic_count =
        cur.read_bounded_count("profile.unlocked_cosmetics", MAX_UNLOCKED_COSMETICS, 4)?;
    let mut unlocked_cosmetics = Vec::with_capacity(cosmetic_count);
    for _ in 0..cosmetic_count {
        unlocked_cosmetics
            .push(cur.read_string_capped("profile.unlocked_cosmetics[]", MAX_COSMETIC_ID_LEN)?);
    }

    if cur.remaining() != 0 {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    }

    let profile = PlayerProfile {
        schema_version: version,
        golden_keys,
        secret_stash,
        badass_rank,
        badass_tokens_unspent,
        badass_bonuses_enabled,
        badass_stat_bonus_tenths,
        unlocked_cosmetics,
    };
    profile.validate()?;
    Ok(profile)
}

/// Atomically write an `OWPF` v1 cross-character profile to `path` via sibling temp file,
/// `sync_all()`, and `fs::rename()`.
///
/// Validates and encodes `profile` before touching the filesystem so an invalid profile never
/// corrupts or replaces an existing file on disk.
pub fn write_profile_file(path: &Path, profile: &PlayerProfile) -> Result<(), SaveError> {
    let encoded = encode_profile(profile)?;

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
                operation: "create temp profile file",
                source,
            })?;
        file.write_all(&encoded).map_err(|source| SaveError::Io {
            operation: "write temp profile file",
            source,
        })?;
        file.sync_all().map_err(|source| SaveError::Io {
            operation: "sync temp profile file",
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
            operation: "rename temp profile file",
            source,
        });
    }

    Ok(())
}

/// Read, size-check, and decode an `OWPF` v1 cross-character profile from `path`.
///
/// Enforces `MAX_PROFILE_BYTES` both via file metadata and via a bounded reader so an oversized
/// file is rejected without unbounded memory allocation.
pub fn read_profile_file(path: &Path) -> Result<PlayerProfile, SaveError> {
    let file = File::open(path).map_err(|source| SaveError::Io {
        operation: "open profile file",
        source,
    })?;
    let meta = file.metadata().map_err(|source| SaveError::Io {
        operation: "stat profile file",
        source,
    })?;
    if meta.len() > MAX_PROFILE_BYTES as u64 {
        return Err(SaveError::PayloadTooLarge {
            size: usize::try_from(meta.len()).unwrap_or(usize::MAX),
            max: MAX_PROFILE_BYTES,
        });
    }

    let cap = usize::try_from(meta.len())
        .unwrap_or(MAX_PROFILE_BYTES)
        .min(MAX_PROFILE_BYTES);
    let mut bytes = Vec::with_capacity(cap);
    let limit = (MAX_PROFILE_BYTES as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|source| SaveError::Io {
            operation: "read profile file",
            source,
        })?;
    if bytes.len() > MAX_PROFILE_BYTES {
        return Err(SaveError::PayloadTooLarge {
            size: bytes.len(),
            max: MAX_PROFILE_BYTES,
        });
    }

    decode_profile(&bytes)
}

fn validate_cosmetic_id(id: &str) -> Result<(), SaveError> {
    check_str_len_max("profile.unlocked_cosmetics[]", id, MAX_COSMETIC_ID_LEN)?;
    if id.is_empty() {
        return Err(SaveError::InvalidTag {
            field: "profile.unlocked_cosmetics[]",
            value: 0,
        });
    }
    if let Some(ch) = id.chars().find(|ch| ch.is_control()) {
        return Err(SaveError::InvalidTag {
            field: "profile.unlocked_cosmetics[]",
            value: u8::try_from(u32::from(ch)).unwrap_or(0xFF),
        });
    }
    Ok(())
}
