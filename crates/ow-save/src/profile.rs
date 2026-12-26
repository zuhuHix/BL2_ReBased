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
//!   optional trailing extension (omitted when `user_options` is empty for legacy `OWPF` v1 parity):
//!     magic: "OWOP" (4 bytes)
//!     version: u32 LE (1)
//!     entry_count: u32 LE (0..=MAX_PROFILE_OPTION_ENTRIES)
//!     entries: [(key: u32 len + UTF-8, val: u32 len + UTF-8); entry_count] (sorted by key)
//! trailer:
//!   crc32: u32 LE (IEEE 802.3 CRC-32 over header + payload)
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::model::{
    BADASS_STAT_COUNT, DecoderCursor, HOST_SESSION_VERSION, HostStoredItem, LoadRecovery,
    MAX_STASH_ITEMS, PlayerSaveGame, SaveError, backup_path, canonicalize_stored_item,
    check_collection_len, check_str_len_max, crc32_ieee, read_file_bounded, read_stored_item,
    validate_stored_item, write_file_with_backup_rotation, write_len, write_stored_item,
    write_str_capped, write_u32, write_u64,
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

/// Four-byte magic introducing the optional `OWOP` user-options extension section appended inside
/// `OWPF` v1 profiles when non-empty (`UNVERIFIED` host stand-in).
pub const PROFILE_OPTIONS_SECTION_MAGIC: [u8; 4] = *b"OWOP";

/// Wire version of the optional `OWOP` user-options section (`UNVERIFIED` host stand-in).
pub const PROFILE_OPTIONS_SECTION_VERSION: u32 = 1;

/// Maximum number of persisted user-option key/value entries inside `OWOP` (`UNVERIFIED`).
pub const MAX_PROFILE_OPTION_ENTRIES: usize = 64;

/// Maximum UTF-8 byte length of one `OWOP` option key (`UNVERIFIED`).
pub const MAX_PROFILE_OPTION_KEY_LEN: usize = 64;

/// Maximum UTF-8 byte length of one `OWOP` option value (`UNVERIFIED`).
pub const MAX_PROFILE_OPTION_VAL_LEN: usize = 128;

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
    /// Optional sorted key/value snapshot of host user options persisted inside the `OWOP`
    /// extension section (`UNVERIFIED` host stand-in; omitted when empty for legacy v1 parity).
    pub user_options: BTreeMap<String, String>,
}

/// Metadata emitted by [`decode_profile_with_migration`] describing whether an older profile
/// payload was upgraded into the current [`PlayerProfile`] schema (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileMigrationReport {
    /// Wire version found in the source buffer header.
    pub source_version: u32,
    /// True when the profile was upgraded from an older version or lacked the optional `OWOP`
    /// extension section.
    pub migrated: bool,
    /// True when the source buffer carried an `OWOP` user-options extension section.
    pub had_options_section: bool,
    /// Number of user-option entries decoded from the source buffer.
    pub options_count: usize,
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
            user_options: BTreeMap::new(),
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

    /// True when at least one host user-option entry is stored on this profile.
    pub fn has_user_options(&self) -> bool {
        !self.user_options.is_empty()
    }

    /// Insert or update a host user option persisted inside the optional `OWOP` extension section.
    /// Returns `Ok(true)` if the key was newly added or its value changed.
    pub fn set_user_option(&mut self, key: &str, value: &str) -> Result<bool, SaveError> {
        let k = key.trim();
        let v = value.trim();
        validate_option_key(k)?;
        validate_option_value(v)?;
        if !self.user_options.contains_key(k)
            && self.user_options.len() >= MAX_PROFILE_OPTION_ENTRIES
        {
            return Err(SaveError::CollectionTooLarge {
                field: "profile.user_options",
                count: self.user_options.len().saturating_add(1),
                max: MAX_PROFILE_OPTION_ENTRIES,
            });
        }
        let changed = self.user_options.get(k).map(String::as_str) != Some(v);
        if changed {
            self.user_options.insert(k.to_owned(), v.to_owned());
        }
        Ok(changed)
    }

    /// Retrieve a stored host user option by exact trimmed key.
    pub fn get_user_option(&self, key: &str) -> Option<&str> {
        self.user_options.get(key.trim()).map(String::as_str)
    }

    /// Remove a stored host user option by exact trimmed key.
    pub fn remove_user_option(&mut self, key: &str) -> Option<String> {
        self.user_options.remove(key.trim())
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
        check_collection_len(
            "profile.user_options",
            self.user_options.len(),
            MAX_PROFILE_OPTION_ENTRIES,
        )?;
        for (key, value) in &self.user_options {
            validate_option_key(key)?;
            validate_option_value(value)?;
        }
        Ok(())
    }

    /// Canonicalize profile fields in place: reset schema version, clamp Golden Keys, truncate and
    /// canonicalize the 4-slot Secret Stash, trim/filter/deduplicate unlocked cosmetics, and
    /// sanitize/cap user option entries.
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

        let mut cleaned_options = BTreeMap::new();
        for (raw_k, raw_v) in std::mem::take(&mut self.user_options) {
            if cleaned_options.len() >= MAX_PROFILE_OPTION_ENTRIES {
                break;
            }
            let k: String = raw_k
                .trim()
                .chars()
                .filter(|ch| !ch.is_control() && !ch.is_whitespace())
                .collect();
            let v: String = raw_v
                .trim()
                .chars()
                .filter(|ch| !ch.is_control())
                .collect();
            if k.is_empty()
                || k.len() > MAX_PROFILE_OPTION_KEY_LEN
                || v.len() > MAX_PROFILE_OPTION_VAL_LEN
            {
                continue;
            }
            cleaned_options.insert(k, v);
        }
        self.user_options = cleaned_options;
    }

    /// Validate and encode this profile into an `OWPF` v1 binary buffer with trailing IEEE CRC-32.
    pub fn encode_profile(&self) -> Result<Vec<u8>, SaveError> {
        encode_profile(self)
    }

    /// Decode, CRC-check, and validate an `OWPF` v1 binary buffer into a `PlayerProfile`.
    pub fn decode_profile(bytes: &[u8]) -> Result<Self, SaveError> {
        decode_profile(bytes)
    }

    /// Read and decode an `OWPF` v1 profile from `path`, cleanly falling back to its sibling
    /// `.bak` copy if the primary file is missing, truncated, or corrupted.
    pub fn load_with_backup_fallback(path: &Path) -> Result<(Self, LoadRecovery), SaveError> {
        read_profile_file_with_backup_fallback(path)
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

    // Optional trailing OWOP section (omitted when empty so legacy OWPF v1 payloads remain
    // byte-identical).
    if !profile.user_options.is_empty() {
        out.extend_from_slice(&PROFILE_OPTIONS_SECTION_MAGIC);
        write_u32(&mut out, PROFILE_OPTIONS_SECTION_VERSION);
        write_len(&mut out, profile.user_options.len())?;
        for (key, value) in &profile.user_options {
            write_str_capped(
                &mut out,
                key,
                MAX_PROFILE_OPTION_KEY_LEN,
                "profile.user_options[].key",
            )?;
            write_str_capped(
                &mut out,
                value,
                MAX_PROFILE_OPTION_VAL_LEN,
                "profile.user_options[].value",
            )?;
        }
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
    let (profile, _report) = decode_profile_inner(bytes, false)?;
    Ok(profile)
}

/// Decode an `OWPF` profile buffer while migrating older `version == 0` payloads or legacy `OWPF`
/// v1 payloads lacking the optional `OWOP` user-options section into the current
/// [`PlayerProfile`] schema without losing any existing fields (`UNVERIFIED` host stand-in).
pub fn decode_profile_with_migration(
    bytes: &[u8],
) -> Result<(PlayerProfile, ProfileMigrationReport), SaveError> {
    decode_profile_inner(bytes, true)
}

fn decode_profile_inner(
    bytes: &[u8],
    allow_legacy_v0: bool,
) -> Result<(PlayerProfile, ProfileMigrationReport), SaveError> {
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
    let is_legacy_v0 = allow_legacy_v0 && version == 0;
    if version != PROFILE_VERSION && !is_legacy_v0 {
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

    // Min serialized stored item size: 1B tag + 5*4B str lens + 1B fam/kind + 4B lvl + 4B val +
    // 4B parts count + 1B mark + 1B detail present = 36B.
    let stash_count = cur.read_bounded_count("profile.secret_stash", SECRET_STASH_SLOTS, 36)?;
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

    let mut had_options_section = false;
    let mut user_options = BTreeMap::new();
    if !is_legacy_v0 && cur.peek_magic() == Some(PROFILE_OPTIONS_SECTION_MAGIC) {
        had_options_section = true;
        let _ = cur.read_u32("profile.options.magic")?;
        let opt_ver = cur.read_u32("profile.options.version")?;
        if opt_ver != PROFILE_OPTIONS_SECTION_VERSION {
            return Err(SaveError::UnsupportedSchemaVersion {
                found: opt_ver,
                expected: PROFILE_OPTIONS_SECTION_VERSION,
            });
        }
        // Min serialized option entry size: 4B key len + >=1B non-empty key + 4B val len = 9B.
        let opt_count =
            cur.read_bounded_count("profile.user_options", MAX_PROFILE_OPTION_ENTRIES, 9)?;
        for _ in 0..opt_count {
            let key =
                cur.read_string_capped("profile.user_options[].key", MAX_PROFILE_OPTION_KEY_LEN)?;
            let value =
                cur.read_string_capped("profile.user_options[].value", MAX_PROFILE_OPTION_VAL_LEN)?;
            validate_option_key(&key)?;
            validate_option_value(&value)?;
            if user_options.insert(key, value).is_some() {
                return Err(SaveError::InvalidTag {
                    field: "profile.user_options[].key",
                    value: 1,
                });
            }
        }
    }

    if cur.remaining() != 0 {
        return Err(SaveError::TrailingBytes {
            remaining: cur.remaining(),
        });
    }

    let options_count = user_options.len();
    let profile = PlayerProfile {
        schema_version: PROFILE_VERSION,
        golden_keys,
        secret_stash,
        badass_rank,
        badass_tokens_unspent,
        badass_bonuses_enabled,
        badass_stat_bonus_tenths,
        unlocked_cosmetics,
        user_options,
    };
    profile.validate()?;
    let report = ProfileMigrationReport {
        source_version: version,
        migrated: is_legacy_v0 || !had_options_section,
        had_options_section,
        options_count,
    };
    Ok((profile, report))
}

/// Atomically write an `OWPF` v1 cross-character profile to `path` via sibling temp file,
/// `sync_all()`, clean `.bak` rotation when the existing primary file validates cleanly, and
/// `fs::rename()`.
///
/// Validates and encodes `profile` before touching the filesystem so an invalid profile never
/// corrupts or replaces an existing file or backup on disk.
pub fn write_profile_file(path: &Path, profile: &PlayerProfile) -> Result<(), SaveError> {
    let encoded = encode_profile(profile)?;
    write_file_with_backup_rotation(
        path,
        &encoded,
        MAX_PROFILE_BYTES,
        |existing| decode_profile(existing).is_ok(),
        "profile",
    )
}

/// Read, size-check, and decode an `OWPF` v1 cross-character profile from `path`.
///
/// Enforces `MAX_PROFILE_BYTES` both via file metadata and via a bounded reader so an oversized
/// file is rejected without unbounded memory allocation.
pub fn read_profile_file(path: &Path) -> Result<PlayerProfile, SaveError> {
    let bytes = read_file_bounded(
        path,
        MAX_PROFILE_BYTES,
        "open profile file",
        "stat profile file",
        "read profile file",
    )?;
    decode_profile(&bytes)
}

/// Read an `OWPF` v1 cross-character profile from `path`, cleanly falling back to its sibling
/// `.bak` copy if the primary file is missing, truncated, or corrupted.
///
/// Strictly non-mutating: never overwrites or deletes files on disk. When recovery falls back to
/// `.bak`, returns `Ok((profile, LoadRecovery::RecoveredFromBackup))`. If both primary and backup
/// fail, returns the primary file's [`SaveError`].
pub fn read_profile_file_with_backup_fallback(
    path: &Path,
) -> Result<(PlayerProfile, LoadRecovery), SaveError> {
    match read_profile_file(path) {
        Ok(profile) => Ok((profile, LoadRecovery::Primary)),
        Err(primary_err) => {
            let bak = backup_path(path);
            match read_profile_file(&bak) {
                Ok(profile) => Ok((profile, LoadRecovery::RecoveredFromBackup)),
                Err(_) => Err(primary_err),
            }
        }
    }
}

/// Report emitted by [`reconcile_profile_and_save`] after synchronizing a cross-character
/// [`PlayerProfile`] (`profile.owpf`) with a character slot [`PlayerSaveGame`] (`slot_N.owsv`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileSyncReport {
    /// Verified Golden Key count on the profile (`0..=MAX_GOLDEN_KEYS`).
    pub golden_keys: u16,
    /// Number of unique Secret Stash items held on the profile after reconciliation
    /// (`0..=SECRET_STASH_SLOTS`).
    pub secret_stash_count: usize,
    /// Number of Secret Stash items newly promoted from the character save to the profile stash.
    pub stash_items_promoted: usize,
    /// Number of duplicate Secret Stash items skipped across profile and character save.
    pub stash_duplicates_skipped: usize,
    /// Number of unique Secret Stash items beyond the 4-slot profile cap retained on the
    /// character save's `stash_items` so no item is silently dropped.
    pub stash_overflow_retained: usize,
    /// Whether the profile or character save `badass_rank` was raised to the monotonic max.
    pub badass_rank_updated: bool,
    /// Whether the profile or character save unspent Badass tokens were raised to the monotonic max.
    pub badass_tokens_updated: bool,
    /// Whether the character save's Badass bonuses toggle was aligned to the profile.
    pub badass_toggle_synced: bool,
    /// Number of the 14 Badass stat bonus slots updated during reconciliation.
    pub badass_stats_synced: usize,
    /// Number of unlocked Head/Skin cosmetic identifiers newly added from the character save.
    pub cosmetics_unlocked_from_save: usize,
    /// Number of in-memory profile anomalies deduplicated during reconciliation.
    pub profile_duplicates_removed: usize,
}

/// Strictly validate that both `profile` and `save` satisfy all schema, bounds, finite-float,
/// and stored-item invariants prior to cross-slot synchronization.
pub fn validate_profile_sync(
    profile: &PlayerProfile,
    save: &PlayerSaveGame,
) -> Result<(), SaveError> {
    if profile.schema_version != PROFILE_VERSION {
        return Err(SaveError::UnsupportedSchemaVersion {
            found: profile.schema_version,
            expected: PROFILE_VERSION,
        });
    }
    if save.schema_version != HOST_SESSION_VERSION {
        return Err(SaveError::UnsupportedSchemaVersion {
            found: save.schema_version,
            expected: HOST_SESSION_VERSION,
        });
    }
    profile.validate()?;
    save.validate()?;
    for pct in &save.world.badass_stat_bonuses_pct {
        if !pct.is_finite() || *pct < 0.0 {
            return Err(SaveError::InvalidFloat {
                field: "world.badass_stat_bonuses_pct[]",
            });
        }
    }
    for ch in save
        .character
        .head_customization
        .chars()
        .chain(save.character.skin_customization.chars())
    {
        if ch.is_control() {
            return Err(SaveError::InvalidTag {
                field: "character.customization",
                value: u8::try_from(u32::from(ch)).unwrap_or(0xFF),
            });
        }
    }
    Ok(())
}

/// Transactionally reconcile a cross-character [`PlayerProfile`] (`profile.owpf`) with a
/// character slot [`PlayerSaveGame`] (`slot_N.owsv`) without duplicating items, overflowing
/// counters, or mutating wallet currencies.
///
/// Guarantees:
/// - **Transactional**: validates both inputs and checks post-merge collection caps before mutating
///   either `profile` or `save`.
/// - **Bounds & finiteness**: enforces `golden_keys <= 255`, `secret_stash <= 4`,
///   `save.stash_items <= MAX_STASH_ITEMS` (16), `unlocked_cosmetics <= 256`, and finite
///   non-negative 14-stat Badass bonus floats.
/// - **No duplication or overflow**: deduplicates canonicalized Secret Stash items, retains any
///   overflow past 4 slots on `save.stash_items`, uses monotonic `max` with saturation for Badass
///   Rank (`u64` on profile clamped to `u32::MAX` on save), unspent tokens, and 14-stat bonus
///   tenths, and leaves `save.wallet` untouched.
/// - **Profile-authoritative settings**: aligns `save.world.badass_bonuses_enabled` to
///   `profile.badass_bonuses_enabled`.
/// - **Idempotent**: calling again immediately yields zero promotions, updates, or unlocks.
///
/// Note on character cosmetics: trimmed non-empty `head_customization` / `skin_customization`
/// values (ignoring `"None"` case-insensitively and ignoring strings exceeding
/// `MAX_COSMETIC_ID_LEN` bytes) are unlocked in `profile.unlocked_cosmetics` with ASCII
/// case-insensitive deduplication.
pub fn reconcile_profile_and_save(
    profile: &mut PlayerProfile,
    save: &mut PlayerSaveGame,
) -> Result<ProfileSyncReport, SaveError> {
    validate_profile_sync(profile, save)?;

    let mut report = ProfileSyncReport {
        golden_keys: profile.golden_keys,
        ..ProfileSyncReport::default()
    };

    // 1. Reconcile Secret Stash items into a fresh canonical buffer without mutating inputs yet.
    let mut new_profile_stash: Vec<HostStoredItem> = Vec::with_capacity(SECRET_STASH_SLOTS);
    for raw in &profile.secret_stash {
        let mut canon = raw.clone();
        canonicalize_stored_item(&mut canon);
        if new_profile_stash.iter().any(|existing| existing == &canon) {
            report.stash_duplicates_skipped = report.stash_duplicates_skipped.saturating_add(1);
            report.profile_duplicates_removed = report.profile_duplicates_removed.saturating_add(1);
        } else {
            new_profile_stash.push(canon);
        }
    }

    let mut overflow_items: Vec<HostStoredItem> = Vec::new();
    for raw in &save.stash_items {
        let mut canon = raw.clone();
        canonicalize_stored_item(&mut canon);
        if new_profile_stash.iter().any(|existing| existing == &canon)
            || overflow_items.iter().any(|existing| existing == &canon)
        {
            report.stash_duplicates_skipped = report.stash_duplicates_skipped.saturating_add(1);
        } else if new_profile_stash.len() < SECRET_STASH_SLOTS {
            new_profile_stash.push(canon);
            report.stash_items_promoted = report.stash_items_promoted.saturating_add(1);
        } else {
            overflow_items.push(canon);
            report.stash_overflow_retained = report.stash_overflow_retained.saturating_add(1);
        }
    }

    let combined_save_stash_len = new_profile_stash
        .len()
        .saturating_add(overflow_items.len());
    if combined_save_stash_len > MAX_STASH_ITEMS {
        return Err(SaveError::CollectionTooLarge {
            field: "stash_items",
            count: combined_save_stash_len,
            max: MAX_STASH_ITEMS,
        });
    }

    // 2. Reconcile unlocked Head / Skin cosmetics into a fresh buffer, preserving order and
    //    checking `MAX_UNLOCKED_COSMETICS` before committing.
    let mut new_cosmetics: Vec<String> = Vec::with_capacity(profile.unlocked_cosmetics.len());
    let mut seen_cosmetics: BTreeSet<String> = BTreeSet::new();
    for existing in &profile.unlocked_cosmetics {
        let trimmed = existing.trim();
        let key = trimmed.to_ascii_lowercase();
        if seen_cosmetics.insert(key) {
            new_cosmetics.push(trimmed.to_owned());
        } else {
            report.profile_duplicates_removed = report.profile_duplicates_removed.saturating_add(1);
        }
    }

    for candidate in [
        save.character.head_customization.trim(),
        save.character.skin_customization.trim(),
    ] {
        if candidate.is_empty()
            || candidate.eq_ignore_ascii_case("none")
            || candidate.len() > MAX_COSMETIC_ID_LEN
        {
            continue;
        }
        let key = candidate.to_ascii_lowercase();
        if seen_cosmetics.contains(&key) {
            continue;
        }
        if new_cosmetics.len() >= MAX_UNLOCKED_COSMETICS {
            return Err(SaveError::CollectionTooLarge {
                field: "profile.unlocked_cosmetics",
                count: new_cosmetics.len().saturating_add(1),
                max: MAX_UNLOCKED_COSMETICS,
            });
        }
        seen_cosmetics.insert(key);
        new_cosmetics.push(candidate.to_owned());
        report.cosmetics_unlocked_from_save = report.cosmetics_unlocked_from_save.saturating_add(1);
    }

    // 3. Reconcile Badass Rank, unspent tokens, toggle, and 14-stat bonus slots without overflow.
    let target_rank_u64 = profile.badass_rank.max(u64::from(save.world.badass_rank));
    let target_rank_u32 = u32::try_from(target_rank_u64).unwrap_or(u32::MAX);
    if profile.badass_rank != target_rank_u64 || save.world.badass_rank != target_rank_u32 {
        report.badass_rank_updated = true;
    }

    let target_tokens = profile.badass_tokens_unspent.max(save.world.badass_tokens);
    if profile.badass_tokens_unspent != target_tokens || save.world.badass_tokens != target_tokens {
        report.badass_tokens_updated = true;
    }

    let target_enabled = profile.badass_bonuses_enabled;
    if save.world.badass_bonuses_enabled != target_enabled {
        report.badass_toggle_synced = true;
    }

    let mut new_tenths = profile.badass_stat_bonus_tenths;
    let mut new_pct = save.world.badass_stat_bonuses_pct;
    for i in 0..PROFILE_BADASS_STAT_COUNT {
        let save_tenths = pct_to_tenths_saturated(save.world.badass_stat_bonuses_pct[i]);
        let target_tenths = new_tenths[i].max(save_tenths);
        let target_pct = tenths_to_pct_finite(target_tenths);
        if new_tenths[i] != target_tenths || new_pct[i].to_bits() != target_pct.to_bits() {
            new_tenths[i] = target_tenths;
            new_pct[i] = target_pct;
            report.badass_stats_synced = report.badass_stats_synced.saturating_add(1);
        }
    }

    // 4. Commit all changes atomically in memory after every check has passed.
    let mut new_save_stash = Vec::with_capacity(combined_save_stash_len);
    new_save_stash.extend(new_profile_stash.iter().cloned());
    new_save_stash.extend(overflow_items);

    report.secret_stash_count = new_profile_stash.len();
    profile.secret_stash = new_profile_stash;
    save.stash_items = new_save_stash;
    profile.unlocked_cosmetics = new_cosmetics;
    profile.badass_rank = target_rank_u64;
    save.world.badass_rank = target_rank_u32;
    profile.badass_tokens_unspent = target_tokens;
    save.world.badass_tokens = target_tokens;
    save.world.badass_bonuses_enabled = target_enabled;
    profile.badass_stat_bonus_tenths = new_tenths;
    save.world.badass_stat_bonuses_pct = new_pct;

    Ok(report)
}

fn pct_to_tenths_saturated(pct: f32) -> u32 {
    if !pct.is_finite() || pct <= 0.0 {
        return 0;
    }
    let scaled = (f64::from(pct) * 10.0).round();
    if !scaled.is_finite() || scaled <= 0.0 {
        0
    } else if scaled >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        scaled as u32
    }
}

fn tenths_to_pct_finite(tenths: u32) -> f32 {
    let pct = (f64::from(tenths) / 10.0) as f32;
    if pct.is_finite() && pct > 0.0 {
        pct
    } else {
        0.0
    }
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

fn validate_option_key(key: &str) -> Result<(), SaveError> {
    check_str_len_max("profile.user_options[].key", key, MAX_PROFILE_OPTION_KEY_LEN)?;
    if key.is_empty() {
        return Err(SaveError::InvalidTag {
            field: "profile.user_options[].key",
            value: 0,
        });
    }
    if let Some(ch) = key.chars().find(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(SaveError::InvalidTag {
            field: "profile.user_options[].key",
            value: u8::try_from(u32::from(ch)).unwrap_or(0xFF),
        });
    }
    Ok(())
}

fn validate_option_value(value: &str) -> Result<(), SaveError> {
    check_str_len_max(
        "profile.user_options[].value",
        value,
        MAX_PROFILE_OPTION_VAL_LEN,
    )?;
    if let Some(ch) = value.chars().find(|ch| ch.is_control()) {
        return Err(SaveError::InvalidTag {
            field: "profile.user_options[].value",
            value: u8::try_from(u32::from(ch)).unwrap_or(0xFF),
        });
    }
    Ok(())
}
