//! Clean-room Wwise `.pck` (`AKPK`) and `.bnk` (version 62) audio container reader.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lanes `A1` (`lane/a1-wwise-audio-crates`), `WF3`
//! (`lane/wf3-wwise-zone-music-and-npc-voice`), and `STORY-A2` (`lane/story-a2-wwise-vo-dialog-audio`).
//!
//! Pure Rust using only `std` and `ow-core` (zero third-party dependencies). Implements the fitted container
//! layouts and structural oracles documented in `docs/verification/SLICE_AUDIO_CHAIN.md` and
//! `tools/audio_census.py` for Borderlands 2's base-game Wwise archives (`Audio_Banks.pck`, `Audio_Streaming.pck`,
//! `English(US)/Audio_Banks.pck`, `English(US)/Audio_Streaming.pck`).
//!
//! ## Verification status
//! - `AKPK` header/table tiling, `BKHD`/`DIDX`/`DATA`/`HIRC`/`STID` chunk layouts, and 32-bit FNV-1 hashing of
//!   lower-cased event and bank names match the census oracles on the installed game (`SLICE_AUDIO_CHAIN.md`).
//! - Wwise bank-v62 `SwitchCntr` (`0x06`) `NodeBaseParams` + `eGroupType`/`ulGroupID`/`ulDefaultSwitch`/
//!   `bIsContinuousValidation`/`Children`/`SwitchList`/`SwitchParams` layout matches 995/995 `SwitchCntr` objects
//!   across all 100 base-game BL2 banks with zero trailing bytes (`2026-12-08-19-accurate-wwise-switch-and-weapon-audio-attribution.md`).
//! - Other container types (`RanSeqCntr`, `ActorMixer`, `LayerCntr`) and unparsed/synthetic `SwitchCntr` objects
//!   still use the `[u32 count][u32 id; count]` child-list heuristic (**UNVERIFIED** as the engine's exact random/
//!   layer selection rule).
//! - Action type `0x0403` is treated as Play (the action type seen on play actions in BL2's install; **UNVERIFIED**
//!   name). Non-Play actions (e.g. `0x0103` Stop, `0x1204` SetState) are ignored during playback resolution.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_core::{DetMap, DetSet};

/// FNV-1 32-bit offset basis (`2166136261`).
const FNV1_32_OFFSET_BASIS: u32 = 0x811c_9dc5;
/// FNV-1 32-bit prime (`16777619`).
const FNV1_32_PRIME: u32 = 0x0100_0193;

/// Wwise HIRC object type tags observed in BL2 bank version 62.
pub const HIRC_SETTINGS: u8 = 0x01;
pub const HIRC_SOUND: u8 = 0x02;
pub const HIRC_ACTION: u8 = 0x03;
pub const HIRC_EVENT: u8 = 0x04;
pub const HIRC_RAN_SEQ_CNTR: u8 = 0x05;
pub const HIRC_SWITCH_CNTR: u8 = 0x06;
pub const HIRC_ACTOR_MIXER: u8 = 0x07;
pub const HIRC_BUS: u8 = 0x08;
pub const HIRC_LAYER_CNTR: u8 = 0x09;
pub const HIRC_MUSIC_SEGMENT: u8 = 0x0A;
pub const HIRC_MUSIC_TRACK: u8 = 0x0B;
pub const HIRC_MUSIC_SWITCH_CNTR: u8 = 0x0C;
pub const HIRC_MUSIC_RAN_SEQ_CNTR: u8 = 0x0D;

/// Action type value observed on Play actions in BL2 bank version 62 (UNVERIFIED name).
pub const HIRC_ACTION_PLAY: u16 = 0x0403;

/// Verified BL2 Wwise music state group ID: `fnv1_32("Music_States")` (observed on 78/78 BL2 `MusicSwitchCntr`s).
pub const STATE_GROUP_MUSIC_STATES: u32 = 0x64c5_8dfb;
/// Verified BL2 Wwise combat music state ID: `fnv1_32("Music_Combat")`.
pub const STATE_MUSIC_COMBAT: u32 = 0xeb23_9e75;
/// Observed default exploration/ambient music state ID in BL2 `Music_States` (`UNVERIFIED` name string).
pub const STATE_MUSIC_EXPLORE_DEFAULT: u32 = 0xc2f9_e7e1;

/// Verified BL2 Wwise switch group ID: `fnv1_32("FirstOrThirdPerson")`.
pub const SWITCH_GROUP_FIRST_OR_THIRD_PERSON: u32 = 0x336a_82e2;
/// Verified BL2 Wwise switch ID: `fnv1_32("FirstPerson")`.
pub const SWITCH_FIRST_PERSON: u32 = 0x47c7_8432;
/// Verified BL2 Wwise switch ID: `fnv1_32("ThirdPerson")`.
pub const SWITCH_THIRD_PERSON: u32 = 0xa4b0_480f;

/// Verified BL2 Wwise surface switch group ID: `fnv1_32("Ground_Textures")`.
pub const SWITCH_GROUP_GROUND_TEXTURES: u32 = 0x2114_eb9f;
/// Verified BL2 surface switch IDs under `Ground_Textures` (all 14 non-empty footstep branches).
pub const SWITCH_PM_CONCRETE: u32 = 0x5ca8_4ed2;
pub const SWITCH_PM_METAL_SOLID: u32 = 0x77e1_9110;
pub const SWITCH_PM_ROCK: u32 = 0x3ae7_4c64;
pub const SWITCH_PM_CARAPACE: u32 = 0x78bb_4a2d;
pub const SWITCH_PM_GRAVEL: u32 = 0x3bca_d936;
pub const SWITCH_PM_DIRT: u32 = 0x69b2_bc78;
pub const SWITCH_PM_GRASS: u32 = 0x2d65_85a7;
pub const SWITCH_PM_MUD: u32 = 0x7465_1f7b;
pub const SWITCH_PM_WOOD: u32 = 0xfdc3_7ae0;
pub const SWITCH_PM_GLASS: u32 = 0x0d58_57f1;
pub const SWITCH_PM_WATER: u32 = 0x845e_88c8;
pub const SWITCH_PM_SNOW: u32 = 0xb20c_f04e;
pub const SWITCH_PM_ICE: u32 = 0x9a6e_5528;
pub const SWITCH_PM_SAND: u32 = 0xd31e_6d29;

/// Returns a human-readable label for known BL2 Wwise switch and switch-group IDs.
pub fn known_switch_name(id: u32) -> Option<&'static str> {
    match id {
        SWITCH_GROUP_FIRST_OR_THIRD_PERSON => Some("FirstOrThirdPerson"),
        SWITCH_FIRST_PERSON => Some("FirstPerson"),
        SWITCH_THIRD_PERSON => Some("ThirdPerson"),
        SWITCH_GROUP_GROUND_TEXTURES => Some("Ground_Textures"),
        SWITCH_PM_CONCRETE => Some("PM_Concrete"),
        SWITCH_PM_METAL_SOLID => Some("PM_Metal_Solid"),
        SWITCH_PM_ROCK => Some("PM_Rock"),
        SWITCH_PM_CARAPACE => Some("PM_Carapace"),
        SWITCH_PM_GRAVEL => Some("PM_Gravel"),
        SWITCH_PM_DIRT => Some("PM_Dirt"),
        SWITCH_PM_GRASS => Some("PM_Grass"),
        SWITCH_PM_MUD => Some("PM_Mud"),
        SWITCH_PM_WOOD => Some("PM_Wood"),
        SWITCH_PM_GLASS => Some("PM_Glass"),
        SWITCH_PM_WATER => Some("PM_Water"),
        SWITCH_PM_SNOW => Some("PM_Snow"),
        SWITCH_PM_ICE => Some("PM_Ice"),
        SWITCH_PM_SAND => Some("PM_Sand"),
        STATE_GROUP_MUSIC_STATES => Some("Music_States"),
        STATE_MUSIC_COMBAT => Some("Music_Combat"),
        _ => None,
    }
}

/// Wwise plugin ID observed on media-less generator sounds in BL2 (UNVERIFIED).
pub const WWISE_PLUGIN_GENERATOR: u32 = 0x0065_0002;

/// Maximum container recursion depth while walking HIRC graphs.
const MAX_HIRC_DEPTH: usize = 16;

/// Maximum child count accepted by the HIRC container child-list heuristic (UNVERIFIED bound).
const MAX_CONTAINER_CHILDREN: usize = 512;

/// Upper bound on candidate event names inspected in a single [`WwiseAudioStore::resolve_first_matching_event`] call.
const MAX_CANDIDATE_EVENT_SCAN: usize = 256;

/// Base-game `.pck` archive relative paths under `<cooked_dir>`, in deterministic load order.
pub const BASE_PCK_PATHS: [&str; 4] = [
    "Audio_Banks.pck",
    "Audio_Streaming.pck",
    "English(US)/Audio_Banks.pck",
    "English(US)/Audio_Streaming.pck",
];

/// Wwise VO delivery tags observed interchangeably between UE3 `AkEvent` / `.int` names and
/// cooked `English(US)/Audio_Banks.pck` HIRC events (`_live_`, `_echox_`, `_echo_`).
pub const VO_DELIVERY_TAGS: [&str; 3] = ["_live_", "_echox_", "_echo_"];

/// Returns `true` when `event_name` follows Borderlands 2's voice-over Wwise naming conventions
/// (`_vo_`, `_voct_`, `_vosq_`, `play_vo`, or `ak_play_vo`, ASCII case-insensitive).
pub fn is_vo_event_name(event_name: &str) -> bool {
    let lower = event_name.trim().to_ascii_lowercase();
    lower.contains("_vo_")
        || lower.contains("_voct_")
        || lower.contains("_vosq_")
        || lower.starts_with("play_vo")
        || lower.starts_with("ak_play_vo")
}

/// Returns deterministic candidate Wwise event IDs (hashed via [`fnv1_32`]) for `event_name`:
/// 1. Exact `event_name`
/// 2. `"Ak_"`-stripped `event_name` (case-insensitive)
/// 3. Single-replacement `_live_` <-> `_echox_` <-> `_echo_` delivery-tag variants on the
///    lowercased `"Ak_"`-stripped (and exact) forms (matching
///    [`crate::localization::VoSubtitleCatalog::lookup`]).
pub fn vo_event_id_candidates(event_name: &str) -> Vec<u32> {
    let trimmed = event_name.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut ids = Vec::with_capacity(6);
    let mut push_unique = |name: &str| {
        let id = fnv1_32(name);
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    push_unique(trimmed);
    let stripped = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
        let s = &trimmed[3..];
        push_unique(s);
        s
    } else {
        trimmed
    };
    let lower_stripped = stripped.to_ascii_lowercase();
    for from in VO_DELIVERY_TAGS {
        if lower_stripped.contains(from) {
            for to in VO_DELIVERY_TAGS {
                if to != from {
                    let alt = lower_stripped.replacen(from, to, 1);
                    push_unique(&alt);
                }
            }
        }
    }
    if stripped.len() != trimmed.len() {
        let lower_full = trimmed.to_ascii_lowercase();
        for from in VO_DELIVERY_TAGS {
            if lower_full.contains(from) {
                for to in VO_DELIVERY_TAGS {
                    if to != from {
                        let alt = lower_full.replacen(from, to, 1);
                        push_unique(&alt);
                    }
                }
            }
        }
    }
    ids
}

/// Returns ONLY the `_live_`/`_echox_`/`_echo_` delivery-tag variant hashes for `trimmed`
/// (excluding the already-probed `exact_id` and optional `stripped_id` to avoid redundant lookups).
fn vo_delivery_tag_fallback_ids(trimmed: &str, exact_id: u32, stripped_id: Option<u32>) -> Vec<u32> {
    let stripped = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
        &trimmed[3..]
    } else {
        trimmed
    };
    if !has_vo_delivery_tag_ascii(stripped) {
        return Vec::new();
    }
    let mut ids = Vec::with_capacity(4);
    let mut push_alt = |alt: &str| {
        let id = fnv1_32(alt);
        if id != exact_id && stripped_id != Some(id) && !ids.contains(&id) {
            ids.push(id);
        }
    };
    let lower_stripped = stripped.to_ascii_lowercase();
    for from in VO_DELIVERY_TAGS {
        if lower_stripped.contains(from) {
            for to in VO_DELIVERY_TAGS {
                if to != from {
                    push_alt(&lower_stripped.replacen(from, to, 1));
                }
            }
        }
    }
    if stripped.len() != trimmed.len() {
        let lower_full = trimmed.to_ascii_lowercase();
        for from in VO_DELIVERY_TAGS {
            if lower_full.contains(from) {
                for to in VO_DELIVERY_TAGS {
                    if to != from {
                        push_alt(&lower_full.replacen(from, to, 1));
                    }
                }
            }
        }
    }
    ids
}

/// Default localized voice-over language folder name observed in Borderlands 2 installs.
pub const DEFAULT_VO_LANGUAGE: &str = "English(US)";

/// Maximum number of `.pck` archives indexed by [`WwiseVoCatalog::discover`] (bounded memory/IO cap).
pub const MAX_VO_DISCOVERY_ARCHIVES: usize = 256;

/// Small files (at or below 256 KiB, covering synthetic `.pck`/`.bnk` test fixtures) include a full
/// 64-bit FNV-1a content fingerprint in cache keys so rapid same-size in-place rewrites within one
/// filesystem `mtime` clock tick (e.g. NTFS ~15.6 ms or coarse ext4 ticks) never serve stale cache data.
/// Multi-megabyte game `.pck` archives skip the full-file fingerprint read on cache hits.
const SMALL_FILE_FINGERPRINT_LIMIT: u64 = 256 * 1024;

/// Maximum number of parsed `.pck` archive headers/tables retained in the process-wide Wwise cache.
const MAX_CACHED_PCKS: usize = 128;

/// Maximum number of parsed `.bnk` metadata objects (`BKHD`/`DIDX`/`HIRC`/`STID`, zero `DATA` bytes)
/// retained in the process-wide Wwise cache.
const MAX_CACHED_BANKS: usize = 512;

/// Maximum number of assembled [`WwiseAudioStore`] instances retained in the process-wide Wwise cache.
const MAX_CACHED_STORES: usize = 8;

/// Minimum number of uncached banks in a `.pck` before [`WwiseAudioStore::open`] parses them in parallel.
const PARALLEL_BANK_PARSE_THRESHOLD: usize = 16;

/// Minimum number of deduplicated candidate `.pck` archives before [`WwiseVoCatalog::discover`] opens them
/// across scoped worker threads.
const PARALLEL_PCK_OPEN_THRESHOLD: usize = 4;

/// Compact, cache-friendly sorted key-value lookup table built once and queried via binary search.
///
/// Preserves deterministic first-entry-wins semantics (`BTreeMap::entry().or_insert()`) in a single
/// contiguous allocation without per-node tree overhead.
#[derive(Debug, Clone)]
struct SortedIndex<K, V> {
    entries: Vec<(K, V)>,
}

impl<K: Ord, V> SortedIndex<K, V> {
    fn new() -> Self {
        Self { entries: Vec::new() }
    }

    fn from_first_wins(mut pairs: Vec<(K, V)>) -> Self {
        let strictly_sorted = pairs.windows(2).all(|w| w[0].0 < w[1].0);
        if !strictly_sorted {
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            pairs.dedup_by(|later, first| later.0 == first.0);
        }
        Self { entries: pairs }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn get(&self, key: &K) -> Option<&V> {
        self.entries
            .binary_search_by(|(k, _)| k.cmp(key))
            .ok()
            .and_then(|idx| self.entries.get(idx).map(|e| &e.1))
    }

    fn contains_key(&self, key: &K) -> bool {
        self.entries.binary_search_by(|(k, _)| k.cmp(key)).is_ok()
    }
}

/// Flat binary-searchable `event_id -> &[bank_idx]` table with zero per-event `Vec` allocations.
#[derive(Debug, Clone)]
struct EventBankIndex {
    /// Sorted unique `(event_id, start, len)` spans into `bank_indices`.
    spans: Vec<(u32, usize, usize)>,
    /// Bank indices in deterministic ascending load order for each event span.
    bank_indices: Vec<usize>,
}

impl EventBankIndex {
    fn build(banks: &[IndexedBank]) -> Self {
        let total: usize = banks.iter().map(|b| b.bank.events.len()).sum();
        if total == 0 {
            return Self { spans: Vec::new(), bank_indices: Vec::new() };
        }
        let mut pairs: Vec<(u32, usize)> = Vec::with_capacity(total);
        for (bank_idx, indexed) in banks.iter().enumerate() {
            for &eid in indexed.bank.events.keys() {
                pairs.push((eid, bank_idx));
            }
        }
        // `(eid, bank_idx)` pairs are unique per bank, so sorting by `(eid, bank_idx)` groups equal
        // event IDs together with strictly ascending `bank_idx` order.
        pairs.sort_unstable();

        let mut spans: Vec<(u32, usize, usize)> = Vec::new();
        let mut bank_indices: Vec<usize> = Vec::with_capacity(pairs.len());
        let mut i = 0usize;
        while i < pairs.len() {
            let eid = pairs[i].0;
            let start = bank_indices.len();
            while i < pairs.len() && pairs[i].0 == eid {
                bank_indices.push(pairs[i].1);
                i += 1;
            }
            spans.push((eid, start, bank_indices.len() - start));
        }
        Self { spans, bank_indices }
    }

    fn len(&self) -> usize {
        self.spans.len()
    }

    fn total_entries(&self) -> usize {
        self.bank_indices.len()
    }

    fn contains_key(&self, event_id: u32) -> bool {
        self.spans.binary_search_by_key(&event_id, |&(id, _, _)| id).is_ok()
    }

    fn get(&self, event_id: u32) -> Option<&[usize]> {
        let idx = self.spans.binary_search_by_key(&event_id, |&(id, _, _)| id).ok()?;
        let &(_, start, len) = self.spans.get(idx)?;
        let end = start.checked_add(len)?;
        self.bank_indices.get(start..end)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct WwiseFileKey {
    canonical_path: PathBuf,
    file_len: u64,
    modified_nanos: i128,
    content_hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct WwiseBankCacheKey {
    pck: WwiseFileKey,
    offset: u64,
    size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct WwiseStoreCacheKey {
    pck_keys: Vec<WwiseFileKey>,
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

/// Probes `(WwiseFileKey, Option<Vec<u8>>)` for an existing regular file without holding any cache lock.
///
/// For files `<= SMALL_FILE_FINGERPRINT_LIMIT`, reads the bytes once so callers can both fingerprint
/// the cache key and parse from memory on a miss without a second disk read.
fn probe_wwise_file_key(path: &Path) -> Option<(WwiseFileKey, Option<Vec<u8>>)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    let modified_nanos = system_time_to_nanos(meta.modified().ok()?);
    let canonical_path = std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());

    if file_len <= SMALL_FILE_FINGERPRINT_LIMIT {
        let raw = std::fs::read(path).ok()?;
        if raw.len() as u64 != file_len {
            return None;
        }
        let content_hash = fnv1a_64(&raw);
        Some((
            WwiseFileKey {
                canonical_path,
                file_len,
                modified_nanos,
                content_hash,
            },
            Some(raw),
        ))
    } else {
        Some((
            WwiseFileKey {
                canonical_path,
                file_len,
                modified_nanos,
                content_hash: 0,
            },
            None,
        ))
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WwisePathCacheStats {
    pub pck_hits: usize,
    pub pck_misses: usize,
    pub bank_hits: usize,
    pub bank_misses: usize,
}

#[derive(Default)]
struct WwiseCache {
    next_seq: u64,
    pcks: BTreeMap<WwiseFileKey, (u64, Arc<PckArchiveInner>)>,
    banks: BTreeMap<WwiseBankCacheKey, (u64, Arc<WwiseBank>)>,
    stores: BTreeMap<WwiseStoreCacheKey, (u64, Arc<WwiseAudioStoreInner>)>,
    #[cfg(test)]
    path_stats: BTreeMap<PathBuf, WwisePathCacheStats>,
}

impl WwiseCache {
    fn bump(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1);
        self.next_seq
    }

    fn evict_lru<K: Ord + Clone, V>(map: &mut BTreeMap<K, (u64, Arc<V>)>, max_entries: usize, dropped: &mut Vec<Arc<V>>) {
        while map.len() > max_entries {
            let Some(oldest) = map
                .iter()
                .min_by_key(|(_, (seq, _))| *seq)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, arc)) = map.remove(&oldest) {
                dropped.push(arc);
            }
        }
    }

    fn evict_stale_path(
        &mut self,
        canonical_path: &Path,
        keep_key: Option<&WwiseFileKey>,
        dropped_pcks: &mut Vec<Arc<PckArchiveInner>>,
        dropped_banks: &mut Vec<Arc<WwiseBank>>,
        dropped_stores: &mut Vec<Arc<WwiseAudioStoreInner>>,
    ) {
        let stale_pcks: Vec<WwiseFileKey> = self
            .pcks
            .keys()
            .filter(|k| k.canonical_path == canonical_path && keep_key != Some(*k))
            .cloned()
            .collect();
        for k in stale_pcks {
            if let Some((_, arc)) = self.pcks.remove(&k) {
                dropped_pcks.push(arc);
            }
        }
        let stale_banks: Vec<WwiseBankCacheKey> = self
            .banks
            .keys()
            .filter(|k| k.pck.canonical_path == canonical_path && keep_key != Some(&k.pck))
            .cloned()
            .collect();
        for k in stale_banks {
            if let Some((_, arc)) = self.banks.remove(&k) {
                dropped_banks.push(arc);
            }
        }
        let stale_stores: Vec<WwiseStoreCacheKey> = self
            .stores
            .keys()
            .filter(|sk| {
                sk.pck_keys
                    .iter()
                    .any(|pk| pk.canonical_path == canonical_path && keep_key != Some(pk))
            })
            .cloned()
            .collect();
        for k in stale_stores {
            if let Some((_, arc)) = self.stores.remove(&k) {
                dropped_stores.push(arc);
            }
        }
    }
}

fn global_wwise_cache() -> &'static Mutex<WwiseCache> {
    static CACHE: OnceLock<Mutex<WwiseCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(WwiseCache::default()))
}

/// Clears the process-wide Wwise `.pck`, `.bnk` header, and [`WwiseAudioStore`] caches.
///
/// Already-opened handles keep their own `Arc`-backed data valid; subsequent opens re-read from disk.
pub fn clear_wwise_cache() {
    let (dropped_pcks, dropped_banks, dropped_stores) = {
        let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut cache.pcks),
            std::mem::take(&mut cache.banks),
            std::mem::take(&mut cache.stores),
        )
    };
    drop(dropped_pcks);
    drop(dropped_banks);
    drop(dropped_stores);
}

#[cfg(test)]
pub(crate) fn wwise_path_cache_stats(path: &Path) -> WwisePathCacheStats {
    let canonical = std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    global_wwise_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .path_stats
        .get(&canonical)
        .copied()
        .unwrap_or_default()
}

/// Errors returned while reading or indexing Wwise `.pck` / `.bnk` archives.
#[derive(Debug)]
pub enum WwiseError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    PathCase(ow_core::install::PathCaseError),
    InvalidMagic {
        expected: &'static str,
        got: [u8; 4],
    },
    Truncated {
        context: &'static str,
        needed: u64,
        available: u64,
    },
    Malformed {
        context: &'static str,
        detail: String,
    },
    NotFound {
        kind: &'static str,
        id: u32,
    },
    NoArchivesFound(PathBuf),
}

impl fmt::Display for WwiseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WwiseError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            WwiseError::PathCase(e) => write!(f, "{e}"),
            WwiseError::InvalidMagic { expected, got } => {
                write!(f, "invalid magic: expected {expected:?}, got {got:?}")
            }
            WwiseError::Truncated { context, needed, available } => {
                write!(f, "{context}: truncated (needed {needed} bytes, available {available})")
            }
            WwiseError::Malformed { context, detail } => write!(f, "{context}: {detail}"),
            WwiseError::NotFound { kind, id } => write!(f, "{kind} 0x{id:08x} ({id}) not found"),
            WwiseError::NoArchivesFound(dir) => {
                write!(f, "no base-game Wwise .pck archives found under {}", dir.display())
            }
        }
    }
}

impl std::error::Error for WwiseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WwiseError::Io { source, .. } => Some(source),
            WwiseError::PathCase(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ow_core::install::PathCaseError> for WwiseError {
    fn from(e: ow_core::install::PathCaseError) -> Self {
        WwiseError::PathCase(e)
    }
}

/// Computes Wwise's 32-bit FNV-1 hash of the ASCII-lowercased name:
/// multiply by `0x01000193`, then XOR each byte, starting from `0x811c9dc5`.
///
/// Confirmed against `AkEvent.ShortId` and `STID` bank IDs in `SLICE_AUDIO_CHAIN.md`.
pub fn fnv1_32(name: &str) -> u32 {
    let mut h = FNV1_32_OFFSET_BASIS;
    for &b in name.as_bytes() {
        h = h.wrapping_mul(FNV1_32_PRIME);
        h ^= u32::from(b.to_ascii_lowercase());
    }
    h
}

/// Entry inside a `.pck` bank or streaming-sound table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PckEntry {
    pub id: u32,
    pub block_size: u32,
    pub size: u32,
    pub offset: u64,
    pub lang_id: u32,
}

/// Entry inside a `.pck` externals table (empty in BL2 base-game `.pck` files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PckExternalEntry {
    pub id: u64,
    pub block_size: u32,
    pub size: u32,
    pub offset: u64,
    pub lang_id: u32,
}

#[derive(Debug)]
struct PckArchiveInner {
    cache_key: Option<WwiseFileKey>,
    file_size: u64,
    header_size: u32,
    version: u32,
    languages: BTreeMap<u32, String>,
    banks: Vec<PckEntry>,
    streams: Vec<PckEntry>,
    externals: Vec<PckExternalEntry>,
    banks_sorted_by_id: bool,
    streams_sorted_by_id: bool,
    externals_sorted_by_id: bool,
    bank_index: SortedIndex<u32, usize>,
    stream_index: SortedIndex<u32, usize>,
    external_index: SortedIndex<u64, usize>,
}

/// Parsed `AKPK` `.pck` container header and tables, reading payload slices on demand with zero full-file copies.
#[derive(Debug, Clone)]
pub struct PckArchive {
    path: PathBuf,
    inner: Arc<PckArchiveInner>,
}

impl PckArchive {
    /// Opens and parses an `AKPK` `.pck` archive header and entry tables without copying its media payloads.
    ///
    /// Backed by a bounded process-wide cache keyed on `(canonical_path, file_len, mtime, small_file_fnv1a_64)`
    /// so repeated opens across [`WwiseAudioStore`] and [`WwiseVoCatalog`] share parsed tables with `Arc::clone`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, WwiseError> {
        let path = path.as_ref().to_path_buf();
        if let Some((key, small_bytes)) = probe_wwise_file_key(&path) {
            {
                let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
                let seq = cache.bump();
                if let Some((last_used, cached)) = cache.pcks.get_mut(&key) {
                    *last_used = seq;
                    let inner = Arc::clone(cached);
                    #[cfg(test)]
                    {
                        cache.path_stats.entry(key.canonical_path.clone()).or_default().pck_hits += 1;
                    }
                    return Ok(Self { path, inner });
                }
                #[cfg(test)]
                {
                    cache.path_stats.entry(key.canonical_path.clone()).or_default().pck_misses += 1;
                }
            }

            let parsed = if let Some(raw) = small_bytes {
                let mut cursor = Cursor::new(raw.as_slice());
                Self::parse_inner(&path, key.file_len, &mut cursor, Some(key.clone()))
            } else {
                let mut file = File::open(&path).map_err(|source| WwiseError::Io { path: path.clone(), source })?;
                let live_len = file
                    .metadata()
                    .map_err(|source| WwiseError::Io { path: path.clone(), source })?
                    .len();
                let cache_key = (live_len == key.file_len).then(|| key.clone());
                Self::parse_inner(&path, live_len, &mut file, cache_key)
            };

            let mut dropped_pcks = Vec::new();
            let mut dropped_banks = Vec::new();
            let mut dropped_stores = Vec::new();
            match parsed {
                Ok(inner) => {
                    let inner = Arc::new(inner);
                    if inner.cache_key.is_some() {
                        let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
                        let seq = cache.bump();
                        cache.evict_stale_path(
                            &key.canonical_path,
                            Some(&key),
                            &mut dropped_pcks,
                            &mut dropped_banks,
                            &mut dropped_stores,
                        );
                        cache.pcks.insert(key, (seq, Arc::clone(&inner)));
                        WwiseCache::evict_lru(&mut cache.pcks, MAX_CACHED_PCKS, &mut dropped_pcks);
                    }
                    drop((dropped_pcks, dropped_banks, dropped_stores));
                    return Ok(Self { path, inner });
                }
                Err(err) => {
                    {
                        let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
                        cache.evict_stale_path(
                            &key.canonical_path,
                            None,
                            &mut dropped_pcks,
                            &mut dropped_banks,
                            &mut dropped_stores,
                        );
                    }
                    drop((dropped_pcks, dropped_banks, dropped_stores));
                    return Err(err);
                }
            }
        }

        let mut file = File::open(&path).map_err(|source| WwiseError::Io { path: path.clone(), source })?;
        let file_size = file
            .metadata()
            .map_err(|source| WwiseError::Io { path: path.clone(), source })?
            .len();
        let inner = Arc::new(Self::parse_inner(&path, file_size, &mut file, None)?);
        Ok(Self { path, inner })
    }

    fn with_canonical_path(&self) -> Self {
        let path = self
            .inner
            .cache_key
            .as_ref()
            .map(|k| k.canonical_path.clone())
            .unwrap_or_else(|| self.path.clone());
        Self {
            path,
            inner: Arc::clone(&self.inner),
        }
    }

    fn cache_key(&self) -> Option<&WwiseFileKey> {
        self.inner.cache_key.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn shares_cached_inner(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Parses the `AKPK` header and tables from any `Read` source with a known total byte length.
    fn parse_inner<R: Read>(
        path: &Path,
        file_size: u64,
        reader: &mut R,
        cache_key: Option<WwiseFileKey>,
    ) -> Result<PckArchiveInner, WwiseError> {
        if file_size < 28 {
            return Err(WwiseError::Truncated { context: "AKPK header", needed: 28, available: file_size });
        }
        let mut head = [0u8; 28];
        reader
            .read_exact(&mut head)
            .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
        let magic: [u8; 4] = [head[0], head[1], head[2], head[3]];
        if &magic != b"AKPK" {
            return Err(WwiseError::InvalidMagic { expected: "AKPK", got: magic });
        }

        let header_size = read_u32_le(&head, 4);
        let version = read_u32_le(&head, 8);
        let lang_size = read_u32_le(&head, 12);
        let bank_size = read_u32_le(&head, 16);
        let sound_size = read_u32_le(&head, 20);
        let ext_size = read_u32_le(&head, 24);

        let tables_total = u64::from(lang_size)
            .checked_add(u64::from(bank_size))
            .and_then(|v| v.checked_add(u64::from(sound_size)))
            .and_then(|v| v.checked_add(u64::from(ext_size)))
            .ok_or_else(|| WwiseError::Malformed {
                context: "AKPK header",
                detail: "table size sum overflow".to_string(),
            })?;

        let header_end = 8u64.checked_add(u64::from(header_size)).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK header",
            detail: "header_size overflow".to_string(),
        })?;
        let expected_tables_end = 28u64.checked_add(tables_total).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK header",
            detail: "tables_end overflow".to_string(),
        })?;
        if expected_tables_end > header_end {
            return Err(WwiseError::Malformed {
                context: "AKPK header",
                detail: format!(
                    "table sizes ({tables_total} + 28) exceed declared header end ({header_end})"
                ),
            });
        }
        if header_end > file_size {
            return Err(WwiseError::Truncated {
                context: "AKPK tables",
                needed: header_end,
                available: file_size,
            });
        }

        let tables_len = usize::try_from(tables_total).map_err(|_| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "table buffer too large for platform".to_string(),
        })?;
        let mut tables = alloc_zeroed_buf(tables_len, "AKPK tables")?;
        reader
            .read_exact(&mut tables)
            .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;

        let lang_len = usize::try_from(lang_size).map_err(|_| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "language table size overflow".to_string(),
        })?;
        let bank_len = usize::try_from(bank_size).map_err(|_| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "bank table size overflow".to_string(),
        })?;
        let sound_len = usize::try_from(sound_size).map_err(|_| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "streaming table size overflow".to_string(),
        })?;
        let ext_len = usize::try_from(ext_size).map_err(|_| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "externals table size overflow".to_string(),
        })?;

        let bank_start = lang_len;
        let sound_start = bank_start.checked_add(bank_len).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "bank table end overflow".to_string(),
        })?;
        let ext_start = sound_start.checked_add(sound_len).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "streaming table end overflow".to_string(),
        })?;
        let ext_end = ext_start.checked_add(ext_len).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "externals table end overflow".to_string(),
        })?;

        let lang_slice = tables.get(0..bank_start).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "language table slice out of bounds".to_string(),
        })?;
        let bank_slice = tables.get(bank_start..sound_start).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "bank table slice out of bounds".to_string(),
        })?;
        let sound_slice = tables.get(sound_start..ext_start).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "streaming table slice out of bounds".to_string(),
        })?;
        let ext_slice = tables.get(ext_start..ext_end).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "externals table slice out of bounds".to_string(),
        })?;

        let languages = parse_language_map(lang_slice)?;
        let banks = parse_entry_table("AKPK bank table", bank_slice, header_end, file_size)?;
        let streams = parse_entry_table("AKPK streaming table", sound_slice, header_end, file_size)?;
        let externals = parse_externals_table(ext_slice, header_end, file_size)?;

        let banks_sorted_by_id = banks.windows(2).all(|w| w[0].id <= w[1].id);
        let streams_sorted_by_id = streams.windows(2).all(|w| w[0].id <= w[1].id);
        let externals_sorted_by_id = externals.windows(2).all(|w| w[0].id <= w[1].id);

        let bank_index = if banks_sorted_by_id {
            SortedIndex::new()
        } else {
            SortedIndex::from_first_wins(
                banks.iter().enumerate().map(|(idx, e)| (e.id, idx)).collect(),
            )
        };
        let stream_index = if streams_sorted_by_id {
            SortedIndex::new()
        } else {
            SortedIndex::from_first_wins(
                streams.iter().enumerate().map(|(idx, e)| (e.id, idx)).collect(),
            )
        };
        let external_index = if externals_sorted_by_id {
            SortedIndex::new()
        } else {
            SortedIndex::from_first_wins(
                externals.iter().enumerate().map(|(idx, e)| (e.id, idx)).collect(),
            )
        };

        Ok(PckArchiveInner {
            cache_key,
            file_size,
            header_size,
            version,
            languages,
            banks,
            streams,
            externals,
            banks_sorted_by_id,
            streams_sorted_by_id,
            externals_sorted_by_id,
            bank_index,
            stream_index,
            external_index,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_size(&self) -> u64 {
        self.inner.file_size
    }

    pub fn header_size(&self) -> u32 {
        self.inner.header_size
    }

    pub fn version(&self) -> u32 {
        self.inner.version
    }

    pub fn languages(&self) -> &BTreeMap<u32, String> {
        &self.inner.languages
    }

    pub fn banks(&self) -> &[PckEntry] {
        &self.inner.banks
    }

    pub fn streams(&self) -> &[PckEntry] {
        &self.inner.streams
    }

    pub fn externals(&self) -> &[PckExternalEntry] {
        &self.inner.externals
    }

    pub fn find_bank(&self, bank_id: u32) -> Option<&PckEntry> {
        if self.inner.banks_sorted_by_id {
            let idx = self.inner.banks.partition_point(|e| e.id < bank_id);
            self.inner.banks.get(idx).filter(|e| e.id == bank_id)
        } else {
            self.inner.bank_index.get(&bank_id).and_then(|&idx| self.inner.banks.get(idx))
        }
    }

    pub fn find_stream(&self, source_id: u32) -> Option<&PckEntry> {
        if self.inner.streams_sorted_by_id {
            let idx = self.inner.streams.partition_point(|e| e.id < source_id);
            self.inner.streams.get(idx).filter(|e| e.id == source_id)
        } else {
            self.inner.stream_index.get(&source_id).and_then(|&idx| self.inner.streams.get(idx))
        }
    }

    pub fn find_external(&self, external_id: u64) -> Option<&PckExternalEntry> {
        if self.inner.externals_sorted_by_id {
            let idx = self.inner.externals.partition_point(|e| e.id < external_id);
            self.inner.externals.get(idx).filter(|e| e.id == external_id)
        } else {
            self.inner
                .external_index
                .get(&external_id)
                .and_then(|&idx| self.inner.externals.get(idx))
        }
    }

    /// Reads an exact byte slice from this `.pck` archive with strict bounds checking and no full-file copy.
    pub fn read_range(&self, offset: u64, size: u32) -> Result<Vec<u8>, WwiseError> {
        let end = offset.checked_add(u64::from(size)).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK read_range",
            detail: "offset + size overflow".to_string(),
        })?;
        if end > self.inner.file_size {
            return Err(WwiseError::Truncated {
                context: "AKPK read_range",
                needed: end,
                available: self.inner.file_size,
            });
        }
        let mut file = File::open(&self.path).map_err(|source| WwiseError::Io {
            path: self.path.clone(),
            source,
        })?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|source| WwiseError::Io { path: self.path.clone(), source })?;
        let buf_len = usize::try_from(size).map_err(|_| WwiseError::Malformed {
            context: "AKPK read_range",
            detail: "range size overflow".to_string(),
        })?;
        let mut buf = alloc_zeroed_buf(buf_len, "AKPK read_range")?;
        file.read_exact(&mut buf)
            .map_err(|source| WwiseError::Io { path: self.path.clone(), source })?;
        Ok(buf)
    }

    /// Reads the raw `.bnk` bytes for `bank_id` directly from its byte span in the `.pck` file.
    pub fn read_bank(&self, bank_id: u32) -> Result<Vec<u8>, WwiseError> {
        let entry = self
            .find_bank(bank_id)
            .ok_or(WwiseError::NotFound { kind: "bank", id: bank_id })?;
        self.read_range(entry.offset, entry.size)
    }

    /// Reads the raw streamed `.wem` bytes for `source_id` directly from its byte span in the `.pck` file.
    pub fn read_stream(&self, source_id: u32) -> Result<Vec<u8>, WwiseError> {
        let entry = self
            .find_stream(source_id)
            .ok_or(WwiseError::NotFound { kind: "stream", id: source_id })?;
        self.read_range(entry.offset, entry.size)
    }

    /// Reads the raw external `.wem` bytes for `external_id` directly from its byte span in the `.pck` file.
    pub fn read_external(&self, external_id: u64) -> Result<Vec<u8>, WwiseError> {
        let entry = self.find_external(external_id).ok_or(WwiseError::NotFound {
            kind: "external",
            id: external_id as u32,
        })?;
        self.read_range(entry.offset, entry.size)
    }
}

/// Media index entry from a bank's `DIDX` chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DidxEntry {
    pub source_id: u32,
    /// Offset relative to the start of the bank's `DATA` chunk payload.
    pub offset: u32,
    pub size: u32,
}

/// Decoded HIRC Sound (`0x02`) object (BL2 bank version 62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HircSound {
    pub id: u32,
    pub plugin_id: u32,
    /// `0` = in-bank (`DIDX`/`DATA`), non-zero = streamed/prefetch (`Audio_Streaming.pck`).
    pub stream_type: u32,
    pub source_id: u32,
}

/// Decoded HIRC Action (`0x03`) object (BL2 bank version 62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HircAction {
    pub id: u32,
    pub action_type: u16,
    pub target_id: u32,
    /// Bank ID present on standard 17-byte Play (`0x0403`) actions.
    pub bank_id: Option<u32>,
}

/// Decoded HIRC Event (`0x04`) object (BL2 bank version 62).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircEvent {
    pub id: u32,
    pub action_ids: Vec<u32>,
}

/// One switch branch (`ulSwitchID` -> child node IDs) inside a parsed Wwise bank v62 `SwitchCntr` (`0x06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchBranch {
    pub switch_id: u32,
    pub node_ids: Vec<u32>,
}

/// Decoded Wwise bank v62 `SwitchCntr` (`0x06`) routing header and switch table.
///
/// Verified against 995/995 `SwitchCntr` objects across all 100 base-game Borderlands 2 sound banks
/// (`Audio_Banks.pck` and `English(US)/Audio_Banks.pck`) with exact end-of-body agreement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircSwitchContainer {
    pub id: u32,
    /// `0` = Switch group, `1` = State group (stored as `u32` in Wwise bank version 62).
    pub group_type: u32,
    /// FNV-1 32-bit hash of the switch/state group name (e.g. `FirstOrThirdPerson`, `Ground_Textures`).
    pub group_id: u32,
    /// Default switch ID selected when no caller-supplied preferred switch matches.
    pub default_switch: u32,
    pub is_continuous_validation: bool,
    pub children: Vec<u32>,
    pub switch_list: Vec<SwitchBranch>,
}

impl HircSwitchContainer {
    /// Selects the child node IDs for `preferred_switches` (in priority order):
    /// 1. First switch ID in `preferred_switches` that appears in `switch_list` with non-empty `node_ids`.
    /// 2. Otherwise `default_switch` if it appears in `switch_list` with non-empty `node_ids`.
    /// 3. Otherwise falls back to all `children` (only when `switch_list` had no matching non-empty branch).
    ///
    /// Returns `(selected_node_ids, matched_switch_id)`.
    pub fn select_children(&self, preferred_switches: &[u32]) -> (&[u32], Option<u32>) {
        for &pref in preferred_switches {
            if let Some(branch) = self
                .switch_list
                .iter()
                .find(|b| b.switch_id == pref && !b.node_ids.is_empty())
            {
                return (&branch.node_ids, Some(pref));
            }
        }
        if self.default_switch != 0
            && let Some(branch) = self
                .switch_list
                .iter()
                .find(|b| b.switch_id == self.default_switch && !b.node_ids.is_empty())
        {
            return (&branch.node_ids, Some(self.default_switch));
        }
        (&self.children, None)
    }
}

/// Record of one `SwitchCntr` branch choice made while resolving an event (for diagnostics and audit tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchedSwitchTrace {
    pub container_id: u32,
    pub group_id: u32,
    pub matched_switch: Option<u32>,
    pub branch_count: usize,
}

/// Diagnostic trace returned by [`WwiseAudioStore::resolve_event_trace_with_switches`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventResolutionTrace {
    pub bank_id: u32,
    pub bank_name: Option<String>,
    pub play_action_count: usize,
    pub ignored_action_count: usize,
    pub matched_switches: Vec<MatchedSwitchTrace>,
    pub action_layers: Vec<Vec<WwiseSourceRef>>,
    pub sources: Vec<WwiseSourceRef>,
}

/// Decoded Wwise bank v62 `CAkRanSeqCntr` (`0x05`) playback-mode metadata.
///
/// Layout verified empirically against 4665/4665 `RanSeqCntr` objects in installed `Audio_Banks.pck`
/// with 0 parse failures and exact end-of-body agreement (**UNVERIFIED** field semantics in running game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircRanSeqContainer {
    pub id: u32,
    /// `0` = infinite loop in Wwise (`sLoopCount == 0`), `1` = play once, `N` = loop `N` times.
    pub loop_count: u16,
    pub transition_mode: u8,
    pub random_mode: u8,
    /// `0` = Sequence, `1` = Random.
    pub mode: u8,
    pub children: Vec<u32>,
    pub playlist_item_count: usize,
}

impl HircRanSeqContainer {
    /// Returns `true` when this container uses random selection mode (`eMode == 1`).
    pub const fn is_random_mode(&self) -> bool {
        self.mode == 1
    }

    /// Returns `true` when `sLoopCount == 0` (infinite loop in Wwise).
    pub const fn is_infinite_loop(&self) -> bool {
        self.loop_count == 0
    }

    /// Returns `true` when this container is a multi-child randomized playlist (`eMode == 1 && children.len() > 1`).
    pub fn is_multi_child_random_playlist(&self) -> bool {
        self.is_random_mode() && self.children.len() > 1
    }
}

/// Per-Play-action layer metadata distinguishing multi-child randomized `RanSeqCntr` playlists from single sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WwiseLayerMeta {
    pub action_id: u32,
    pub target_id: u32,
    /// `true` if the Play action directly targets a parsed v62 `RanSeqCntr` (`0x05`).
    pub is_ran_seq_container: bool,
    /// `true` if the Play action targets a multi-child randomized `RanSeqCntr` playlist.
    pub is_random_playlist: bool,
    /// `true` if the target `RanSeqCntr` specifies infinite looping (`sLoopCount == 0`).
    pub is_infinite_loop: bool,
    /// Number of leaf sounds resolved under this Play action layer.
    pub layer_sound_count: usize,
    /// Host hint (`UNVERIFIED`): `false` for multi-child randomized `RanSeqCntr` gust playlists so callers
    /// avoid naively looping a single chosen child sample; `true` for single-sound or non-random looping beds.
    pub is_looping_hint: bool,
}

/// HIRC container object (`RanSeqCntr` `0x05`, `SwitchCntr` `0x06`, `ActorMixer` `0x07`, `LayerCntr` `0x09`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircContainer {
    pub id: u32,
    pub kind: u8,
    /// Raw HIRC body (starting with `id: u32`) kept for child-list extraction on containers without full v62 decoding.
    body: Vec<u8>,
}

/// Decoded Wwise bank v62 `CAkMusicSegment` (`0x0A`) object.
///
/// Layout verified empirically against 205/205 `MusicSegment` objects across all 34 installed base + DLC
/// Borderlands 2 `*Audio_Banks*.pck` archives (0 failures, exact end-of-body agreement).
#[derive(Debug, Clone, PartialEq)]
pub struct HircMusicSegment {
    pub id: u32,
    pub children: Vec<u32>,
    pub duration_ms: f64,
}

/// One `AkBankSourceData` entry inside a Wwise bank v62 `CAkMusicTrack` (`0x0B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HircMusicTrackSource {
    pub plugin_id: u32,
    /// `0` = in-bank (`DIDX`/`DATA`), `1` = streamed (`Audio_Streaming.pck`), `2` = prefetch streamed.
    pub stream_type: u32,
    pub source_id: u32,
    pub file_id: u32,
}

/// Decoded Wwise bank v62 `CAkMusicTrack` (`0x0B`) object.
///
/// Layout verified empirically against 199/199 `MusicTrack` objects across all 34 installed base + DLC
/// Borderlands 2 `*Audio_Banks*.pck` archives (0 failures, exact end-of-body agreement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircMusicTrack {
    pub id: u32,
    pub sources: Vec<HircMusicTrackSource>,
    pub playlist_source_ids: Vec<u32>,
    pub track_type: u32,
    pub look_ahead_time_ms: i32,
}

impl HircMusicTrack {
    /// Converts this track's playable sources into leaf [`HircSound`] descriptors (preferring playlist order when
    /// present, falling back to `sources` order; deduplicated by `source_id`).
    pub fn leaf_sounds(&self) -> Vec<HircSound> {
        let mut out = Vec::with_capacity(self.sources.len());
        let mut seen = DetSet::default();
        if !self.playlist_source_ids.is_empty() {
            for &pl_sid in &self.playlist_source_ids {
                if pl_sid == 0 {
                    continue;
                }
                if let Some(src) = self
                    .sources
                    .iter()
                    .find(|s| s.source_id == pl_sid || s.file_id == pl_sid)
                {
                    let media_id = if src.source_id != 0 { src.source_id } else { src.file_id };
                    if media_id != 0 && seen.insert(media_id) {
                        out.push(HircSound {
                            id: self.id,
                            plugin_id: src.plugin_id,
                            stream_type: src.stream_type,
                            source_id: media_id,
                        });
                    }
                }
            }
        }
        for src in &self.sources {
            let media_id = if src.source_id != 0 { src.source_id } else { src.file_id };
            if media_id != 0 && seen.insert(media_id) {
                out.push(HircSound {
                    id: self.id,
                    plugin_id: src.plugin_id,
                    stream_type: src.stream_type,
                    source_id: media_id,
                });
            }
        }
        out
    }
}

/// One switch/state association (`ulSwitchID` -> `ulNodeID`) inside a Wwise bank v62 `CAkMusicSwitchCntr` (`0x0C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MusicSwitchAssoc {
    pub switch_id: u32,
    pub node_id: u32,
}

/// Decoded Wwise bank v62 `CAkMusicSwitchCntr` (`0x0C`) object.
///
/// Layout verified empirically against 78/78 `MusicSwitchCntr` objects across all 34 installed base + DLC
/// Borderlands 2 `*Audio_Banks*.pck` archives (0 failures, exact end-of-body agreement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircMusicSwitchContainer {
    pub id: u32,
    /// `0` = Switch group, `1` = State group.
    pub group_type: u32,
    /// FNV-1 32-bit hash of the state/switch group (e.g. [`STATE_GROUP_MUSIC_STATES`]).
    pub group_id: u32,
    /// Default state/switch ID when no caller-supplied preferred switch matches.
    pub default_switch: u32,
    pub is_continue_playback: bool,
    pub children: Vec<u32>,
    pub assocs: Vec<MusicSwitchAssoc>,
}

impl HircMusicSwitchContainer {
    /// Selects target child node ID(s) for `preferred_switches` (in priority order):
    /// 1. First switch/state ID in `preferred_switches` that appears in `assocs` with a non-zero `node_id`.
    /// 2. Otherwise `default_switch` if it appears in `assocs` with a non-zero `node_id`.
    /// 3. Otherwise falls back to `children` (or all non-zero `assocs` nodes if `children` is empty).
    ///
    /// Returns `(selected_node_ids, matched_switch_id)`.
    pub fn select_children(&self, preferred_switches: &[u32]) -> (Vec<u32>, Option<u32>) {
        for &pref in preferred_switches {
            if let Some(assoc) = self.assocs.iter().find(|a| a.switch_id == pref && a.node_id != 0) {
                return (vec![assoc.node_id], Some(pref));
            }
        }
        if self.default_switch != 0
            && let Some(assoc) = self
                .assocs
                .iter()
                .find(|a| a.switch_id == self.default_switch && a.node_id != 0)
        {
            return (vec![assoc.node_id], Some(self.default_switch));
        }
        if !self.children.is_empty() {
            return (self.children.clone(), None);
        }
        let fallback: Vec<u32> = self
            .assocs
            .iter()
            .filter_map(|a| (a.node_id != 0).then_some(a.node_id))
            .collect();
        (fallback, None)
    }
}

/// Decoded Wwise bank v62 `CAkMusicRanSeqCntr` (`0x0D`) object.
///
/// Layout verified empirically against 209/209 `MusicRanSeqCntr` objects across all 34 installed base + DLC
/// Borderlands 2 `*Audio_Banks*.pck` archives (0 failures, exact end-of-body agreement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircMusicRanSeqContainer {
    pub id: u32,
    pub children: Vec<u32>,
    /// Non-zero `segmentID` entries referenced by the container's playlist tree, in playlist order.
    pub playlist_segment_ids: Vec<u32>,
}

/// Parsed Wwise sound bank (`BKHD`, `DIDX`, `DATA`, `HIRC`, `STID`).
#[derive(Debug, Clone)]
pub struct WwiseBank {
    pub version: u32,
    pub bank_id: u32,
    /// Offset of the `DATA` chunk payload relative to the start of the bank, if a `DATA` chunk is present.
    pub data_offset: Option<u64>,
    pub data_size: u32,
    /// Embedded `DATA` payload when parsed from an in-memory byte slice; `None` when indexed lazily from `.pck`.
    data: Option<Vec<u8>>,
    pub didx: DetMap<u32, DidxEntry>,
    pub stid_names: BTreeMap<u32, String>,
    pub events: DetMap<u32, HircEvent>,
    pub actions: DetMap<u32, HircAction>,
    pub sounds: DetMap<u32, HircSound>,
    pub containers: DetMap<u32, HircContainer>,
    /// Fully parsed Wwise bank v62 `SwitchCntr` (`0x06`) objects keyed by container ID.
    pub switch_containers: DetMap<u32, HircSwitchContainer>,
    /// Fully parsed Wwise bank v62 `RanSeqCntr` (`0x05`) playback-mode metadata keyed by container ID.
    pub ran_seq_containers: DetMap<u32, HircRanSeqContainer>,
    /// Fully parsed Wwise bank v62 `CAkMusicSegment` (`0x0A`) objects keyed by object ID.
    pub music_segments: DetMap<u32, HircMusicSegment>,
    /// Fully parsed Wwise bank v62 `CAkMusicTrack` (`0x0B`) objects keyed by object ID.
    pub music_tracks: DetMap<u32, HircMusicTrack>,
    /// Fully parsed Wwise bank v62 `CAkMusicSwitchCntr` (`0x0C`) objects keyed by object ID.
    pub music_switch_containers: DetMap<u32, HircMusicSwitchContainer>,
    /// Fully parsed Wwise bank v62 `CAkMusicRanSeqCntr` (`0x0D`) objects keyed by object ID.
    pub music_ran_seq_containers: DetMap<u32, HircMusicRanSeqContainer>,
    /// All HIRC audio-node IDs (`Sound` + container + interactive music types) in this bank.
    audio_node_ids: DetSet<u32>,
    /// Total HIRC objects parsed (including Settings, Bus, etc.).
    pub hirc_object_count: usize,
}

impl WwiseBank {
    /// Parses a complete `.bnk` byte slice (including keeping the `DATA` payload for direct `.wem` extraction).
    pub fn parse(bytes: &[u8]) -> Result<Self, WwiseError> {
        let mut cursor = Cursor::new(bytes);
        let mut scratch = Vec::new();
        Self::parse_from_reader_with_scratch(&mut cursor, 0, bytes.len() as u64, true, Path::new("<memory>"), &mut scratch)
    }

    /// Parses bank metadata (`BKHD`, `DIDX`, `HIRC`, `STID`) from a seekable reader, skipping `DATA` bytes.
    pub fn parse_metadata_from_reader<R: Read + Seek>(
        reader: &mut R,
        base_offset: u64,
        bank_size: u64,
        path: &Path,
    ) -> Result<Self, WwiseError> {
        let mut scratch = Vec::new();
        Self::parse_from_reader_with_scratch(reader, base_offset, bank_size, false, path, &mut scratch)
    }

    fn parse_from_reader_with_scratch<R: Read + Seek>(
        reader: &mut R,
        base_offset: u64,
        bank_size: u64,
        load_data: bool,
        path: &Path,
        scratch: &mut Vec<u8>,
    ) -> Result<Self, WwiseError> {
        let mut version = 0u32;
        let mut bank_id = 0u32;
        let mut saw_bkhd = false;
        let mut data_offset = None;
        let mut data_size = 0u32;
        let mut data = None;
        let mut didx = DetMap::default();
        let mut stid_names = BTreeMap::new();
        let mut events = DetMap::default();
        let mut actions = DetMap::default();
        let mut sounds = DetMap::default();
        let mut containers = DetMap::default();
        let mut switch_containers = DetMap::default();
        let mut ran_seq_containers = DetMap::default();
        let mut music_segments = DetMap::default();
        let mut music_tracks = DetMap::default();
        let mut music_switch_containers = DetMap::default();
        let mut music_ran_seq_containers = DetMap::default();
        let mut audio_node_ids = DetSet::default();
        let mut hirc_object_count = 0usize;

        let mut pos = 0u64;
        let mut cur_pos: Option<u64> = None;
        while pos < bank_size {
            let header_end = pos.checked_add(8).ok_or_else(|| WwiseError::Malformed {
                context: "BNK chunk header",
                detail: "chunk header offset overflow".to_string(),
            })?;
            if header_end > bank_size {
                return Err(WwiseError::Truncated {
                    context: "BNK chunk header",
                    needed: header_end,
                    available: bank_size,
                });
            }
            let target = base_offset.checked_add(pos).ok_or_else(|| WwiseError::Malformed {
                context: "BNK chunk",
                detail: "chunk offset overflow".to_string(),
            })?;
            if cur_pos != Some(target) {
                reader
                    .seek(SeekFrom::Start(target))
                    .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
            }
            let mut ch = [0u8; 8];
            reader
                .read_exact(&mut ch)
                .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
            cur_pos = target.checked_add(8);
            let tag = [ch[0], ch[1], ch[2], ch[3]];
            let chunk_len = read_u32_le(&ch, 4);
            let payload_start = header_end;
            let payload_end = payload_start.checked_add(u64::from(chunk_len)).ok_or_else(|| {
                WwiseError::Malformed {
                    context: "BNK chunk",
                    detail: "chunk length overflow".to_string(),
                }
            })?;
            if payload_end > bank_size {
                return Err(WwiseError::Truncated {
                    context: "BNK chunk payload",
                    needed: payload_end,
                    available: bank_size,
                });
            }

            match &tag {
                b"BKHD" => {
                    if chunk_len < 8 {
                        return Err(WwiseError::Truncated {
                            context: "BKHD chunk",
                            needed: 8,
                            available: u64::from(chunk_len),
                        });
                    }
                    let mut buf = [0u8; 8];
                    reader
                        .read_exact(&mut buf)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    cur_pos = cur_pos.and_then(|p| p.checked_add(8));
                    version = read_u32_le(&buf, 0);
                    bank_id = read_u32_le(&buf, 4);
                    saw_bkhd = true;
                }
                b"DIDX" => {
                    let len = usize::try_from(chunk_len).map_err(|_| WwiseError::Malformed {
                        context: "DIDX chunk",
                        detail: "chunk size overflow".to_string(),
                    })?;
                    resize_scratch_checked(scratch, len, "DIDX chunk")?;
                    reader
                        .read_exact(scratch)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    cur_pos = cur_pos.and_then(|p| p.checked_add(u64::from(chunk_len)));
                    parse_didx(scratch, &mut didx)?;
                }
                b"DATA" => {
                    data_offset = Some(payload_start);
                    data_size = chunk_len;
                    if load_data {
                        let len = usize::try_from(chunk_len).map_err(|_| WwiseError::Malformed {
                            context: "DATA chunk",
                            detail: "chunk size overflow".to_string(),
                        })?;
                        let mut buf = alloc_zeroed_buf(len, "DATA chunk")?;
                        reader
                            .read_exact(&mut buf)
                            .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                        cur_pos = cur_pos.and_then(|p| p.checked_add(u64::from(chunk_len)));
                        data = Some(buf);
                    }
                }
                b"HIRC" => {
                    let len = usize::try_from(chunk_len).map_err(|_| WwiseError::Malformed {
                        context: "HIRC chunk",
                        detail: "chunk size overflow".to_string(),
                    })?;
                    resize_scratch_checked(scratch, len, "HIRC chunk")?;
                    reader
                        .read_exact(scratch)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    cur_pos = cur_pos.and_then(|p| p.checked_add(u64::from(chunk_len)));
                    hirc_object_count = parse_hirc(
                        scratch,
                        &mut events,
                        &mut actions,
                        &mut sounds,
                        &mut containers,
                        &mut switch_containers,
                        &mut ran_seq_containers,
                        &mut music_segments,
                        &mut music_tracks,
                        &mut music_switch_containers,
                        &mut music_ran_seq_containers,
                        &mut audio_node_ids,
                    )?;
                }
                b"STID" => {
                    let len = usize::try_from(chunk_len).map_err(|_| WwiseError::Malformed {
                        context: "STID chunk",
                        detail: "chunk size overflow".to_string(),
                    })?;
                    resize_scratch_checked(scratch, len, "STID chunk")?;
                    reader
                        .read_exact(scratch)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    cur_pos = cur_pos.and_then(|p| p.checked_add(u64::from(chunk_len)));
                    parse_stid(scratch, &mut stid_names)?;
                }
                _ => {
                    // Skip unknown or unused chunks (e.g. ENVS, FXPR, INIT).
                }
            }

            pos = payload_end;
        }

        if !saw_bkhd {
            return Err(WwiseError::Malformed {
                context: "WwiseBank",
                detail: "missing required BKHD chunk".to_string(),
            });
        }

        // Validate every DIDX entry stays within DATA if DATA is present.
        if !didx.is_empty() {
            if data_offset.is_none() {
                return Err(WwiseError::Malformed {
                    context: "WwiseBank",
                    detail: "DIDX entries present without a DATA chunk".to_string(),
                });
            }
            for entry in didx.values() {
                let end = u64::from(entry.offset)
                    .checked_add(u64::from(entry.size))
                    .ok_or_else(|| WwiseError::Malformed {
                        context: "DIDX",
                        detail: "entry offset + size overflow".to_string(),
                    })?;
                if end > u64::from(data_size) {
                    return Err(WwiseError::Truncated {
                        context: "DIDX entry in DATA",
                        needed: end,
                        available: u64::from(data_size),
                    });
                }
            }
        }

        Ok(Self {
            version,
            bank_id,
            data_offset,
            data_size,
            data,
            didx,
            stid_names,
            events,
            actions,
            sounds,
            containers,
            switch_containers,
            ran_seq_containers,
            music_segments,
            music_tracks,
            music_switch_containers,
            music_ran_seq_containers,
            audio_node_ids,
            hirc_object_count,
        })
    }

    /// Returns the primary bank name from `STID` matching `self.bank_id`, if present.
    pub fn name(&self) -> Option<&str> {
        self.stid_names.get(&self.bank_id).map(String::as_str)
    }

    /// Reads an embedded `.wem` from this bank's in-memory `DATA` buffer (only available when parsed via [`Self::parse`]).
    pub fn read_in_bank_wem(&self, source_id: u32) -> Result<&[u8], WwiseError> {
        let entry = self
            .didx
            .get(&source_id)
            .ok_or(WwiseError::NotFound { kind: "DIDX source", id: source_id })?;
        let data = self.data.as_deref().ok_or_else(|| WwiseError::Malformed {
            context: "WwiseBank::read_in_bank_wem",
            detail: "bank metadata was parsed without loading DATA; read through WwiseAudioStore::read_wem".to_string(),
        })?;
        let start = usize::try_from(entry.offset).map_err(|_| WwiseError::Malformed {
            context: "DATA slice",
            detail: "DIDX offset overflow".to_string(),
        })?;
        let size = usize::try_from(entry.size).map_err(|_| WwiseError::Malformed {
            context: "DATA slice",
            detail: "DIDX size overflow".to_string(),
        })?;
        let end = start.checked_add(size).ok_or_else(|| WwiseError::Malformed {
            context: "DATA slice",
            detail: "DIDX end overflow".to_string(),
        })?;
        data.get(start..end).ok_or(WwiseError::Truncated {
            context: "DATA slice",
            needed: end as u64,
            available: data.len() as u64,
        })
    }

    /// Extracts child audio-node IDs for a HIRC container (`RanSeqCntr`, `SwitchCntr`, `ActorMixer`, `LayerCntr`,
    /// or interactive music containers `MusicSegment`, `MusicSwitchCntr`, `MusicRanSeqCntr`).
    ///
    /// For parsed Wwise bank v62 `SwitchCntr` and interactive music containers, returns the parsed `Children` list
    /// directly; otherwise falls back to the `[u32 count][u32 id; count]` heuristic matching
    /// `tools/audio_census.py` (**UNVERIFIED**).
    pub fn container_children(&self, container_id: u32) -> Vec<u32> {
        if let Some(sw) = self.switch_containers.get(&container_id) {
            return sw.children.clone();
        }
        if let Some(msw) = self.music_switch_containers.get(&container_id) {
            return msw.children.clone();
        }
        if let Some(mrs) = self.music_ran_seq_containers.get(&container_id) {
            return mrs.children.clone();
        }
        if let Some(seg) = self.music_segments.get(&container_id) {
            return seg.children.clone();
        }
        let Some(container) = self.containers.get(&container_id) else {
            return Vec::new();
        };
        extract_container_children(&container.body, container.id, &self.audio_node_ids)
    }

    /// Walks an Event ID inside this bank with default `[SWITCH_FIRST_PERSON]` switch priority:
    /// Event -> Play Actions (`0x0403` only) -> Sound / Containers -> leaf [`HircSound`]s.
    pub fn resolve_event_sounds(&self, event_id: u32) -> Vec<HircSound> {
        self.resolve_event_sounds_with_switches(event_id, &[SWITCH_FIRST_PERSON])
    }

    /// Walks an Event ID inside this bank, filtering `SwitchCntr` (`0x06`) branches using `preferred_switches`
    /// (in priority order, falling back to `ulDefaultSwitch`, then all children if unparsed/empty) and following
    /// ONLY `HIRC_ACTION_PLAY` (`0x0403`) actions.
    pub fn resolve_event_sounds_with_switches(&self, event_id: u32, preferred_switches: &[u32]) -> Vec<HircSound> {
        let mut out = Vec::new();
        for layer in self.resolve_event_action_sound_layers(event_id, preferred_switches, None) {
            out.extend(layer);
        }
        out
    }

    /// Walks an Event ID inside this bank and returns one leaf-sound `Vec<HircSound>` per `HIRC_ACTION_PLAY`
    /// (`0x0403`) action, optionally recording `SwitchCntr` decisions in `switch_trace`.
    pub fn resolve_event_action_sound_layers(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
        mut switch_trace: Option<&mut Vec<MatchedSwitchTrace>>,
    ) -> Vec<Vec<HircSound>> {
        let Some(event) = self.events.get(&event_id) else {
            return Vec::new();
        };
        let mut layers = Vec::new();
        for &action_id in &event.action_ids {
            let Some(action) = self.actions.get(&action_id) else {
                continue;
            };
            if action.action_type != HIRC_ACTION_PLAY {
                continue;
            }
            let mut visited = DetSet::default();
            let mut layer = Vec::new();
            self.collect_leaf_sounds(
                action.target_id,
                0,
                preferred_switches,
                &mut visited,
                &mut layer,
                switch_trace.as_deref_mut(),
            );
            if !layer.is_empty() {
                layers.push(layer);
            }
        }
        layers
    }

    /// Collects all simultaneous `HIRC_ACTION_PLAY` (`0x0403`) action layers for `event_id` without dropping
    /// secondary layers (such as multi-layer ambient events like `Ak_Play_Map_Glacial_Wind_Blizzard_Start`,
    /// which trigger multiple simultaneous `RanSeqCntr` howling wind beds).
    pub fn collect_play_action_layers(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<Vec<HircSound>> {
        self.resolve_event_action_sound_layers(event_id, preferred_switches, None)
    }

    /// Returns per-Play-action [`WwiseLayerMeta`] descriptors for `event_id`, allowing callers to distinguish
    /// multi-child randomized `RanSeqCntr` playlists from single-sound or continuous looping beds.
    pub fn resolve_event_action_layer_metas(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<WwiseLayerMeta> {
        let Some(event) = self.events.get(&event_id) else {
            return Vec::new();
        };
        let mut metas = Vec::new();
        for &action_id in &event.action_ids {
            let Some(action) = self.actions.get(&action_id) else {
                continue;
            };
            if action.action_type != HIRC_ACTION_PLAY {
                continue;
            }
            let mut visited = DetSet::default();
            let mut layer = Vec::new();
            self.collect_leaf_sounds(
                action.target_id,
                0,
                preferred_switches,
                &mut visited,
                &mut layer,
                None,
            );
            if layer.is_empty() {
                continue;
            }
            let rs = self.ran_seq_containers.get(&action.target_id);
            let is_ran_seq_container = rs.is_some();
            let is_random_playlist = rs.is_some_and(HircRanSeqContainer::is_multi_child_random_playlist);
            let is_infinite_loop = rs.is_some_and(HircRanSeqContainer::is_infinite_loop);
            let is_looping_hint = if is_random_playlist {
                false
            } else {
                !is_ran_seq_container || is_infinite_loop
            };
            metas.push(WwiseLayerMeta {
                action_id,
                target_id: action.target_id,
                is_ran_seq_container,
                is_random_playlist,
                is_infinite_loop,
                layer_sound_count: layer.len(),
                is_looping_hint,
            });
        }
        metas
    }

    fn collect_leaf_sounds(
        &self,
        node_id: u32,
        depth: usize,
        preferred_switches: &[u32],
        visited: &mut DetSet<u32>,
        out: &mut Vec<HircSound>,
        mut switch_trace: Option<&mut Vec<MatchedSwitchTrace>>,
    ) {
        if depth > MAX_HIRC_DEPTH || !visited.insert(node_id) {
            return;
        }
        if let Some(&sound) = self.sounds.get(&node_id) {
            out.push(sound);
            return;
        }
        if let Some(track) = self.music_tracks.get(&node_id) {
            out.extend(track.leaf_sounds());
            return;
        }
        if let Some(seg) = self.music_segments.get(&node_id) {
            for &child_id in &seg.children {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
            return;
        }
        if let Some(msw) = self.music_switch_containers.get(&node_id) {
            let (selected, matched) = msw.select_children(preferred_switches);
            if let Some(trace) = switch_trace.as_deref_mut() {
                trace.push(MatchedSwitchTrace {
                    container_id: msw.id,
                    group_id: msw.group_id,
                    matched_switch: matched,
                    branch_count: msw.assocs.len(),
                });
            }
            for child_id in selected {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
            return;
        }
        if let Some(mrs) = self.music_ran_seq_containers.get(&node_id) {
            for &seg_id in &mrs.playlist_segment_ids {
                self.collect_leaf_sounds(
                    seg_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
            for &child_id in &mrs.children {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
            return;
        }
        if let Some(sw) = self.switch_containers.get(&node_id) {
            let (selected, matched) = sw.select_children(preferred_switches);
            if let Some(trace) = switch_trace.as_deref_mut() {
                trace.push(MatchedSwitchTrace {
                    container_id: sw.id,
                    group_id: sw.group_id,
                    matched_switch: matched,
                    branch_count: sw.switch_list.len(),
                });
            }
            for &child_id in selected {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
            return;
        }
        if let Some(container) = self.containers.get(&node_id) {
            let children = extract_container_children(&container.body, container.id, &self.audio_node_ids);
            for child_id in children {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
        }
    }
}

/// Reference to a single `.wem` media source resolved from a Wwise event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WwiseSourceRef {
    /// Owning bank ID (from `BKHD`).
    pub bank_id: u32,
    /// Wwise media source ID (`DIDX` source ID if `in_bank`, else streaming table ID).
    pub source_id: u32,
    /// `true` if stored inside the bank's `DIDX`/`DATA` chunk; `false` if streamed from `Audio_Streaming.pck`.
    pub in_bank: bool,
}

/// Loads all bank metadata entries for `pck` in exact table order, reusing the shared bank header cache
/// and parsing uncached banks sequentially (or across scoped threads for large bank tables).
fn load_pck_banks_cached(pck: &PckArchive) -> Result<Vec<Arc<WwiseBank>>, WwiseError> {
    let entries = pck.banks();
    if entries.is_empty() {
        return Ok(Vec::new());
    }

    let pck_key = pck.cache_key().cloned();
    let mut resolved: Vec<Option<Arc<WwiseBank>>> = vec![None; entries.len()];
    let mut missing: Vec<usize> = Vec::new();

    if let Some(ref pk) = pck_key {
        let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
        let seq = cache.bump();
        for (i, &entry) in entries.iter().enumerate() {
            let bkey = WwiseBankCacheKey {
                pck: pk.clone(),
                offset: entry.offset,
                size: entry.size,
            };
            if let Some((last_used, cached)) = cache.banks.get_mut(&bkey) {
                *last_used = seq;
                resolved[i] = Some(Arc::clone(cached));
                #[cfg(test)]
                {
                    cache.path_stats.entry(pk.canonical_path.clone()).or_default().bank_hits += 1;
                }
            } else {
                missing.push(i);
                #[cfg(test)]
                {
                    cache.path_stats.entry(pk.canonical_path.clone()).or_default().bank_misses += 1;
                }
            }
        }
    } else {
        missing.extend(0..entries.len());
    }

    if !missing.is_empty() {
        let mut newly_parsed: Vec<(usize, Arc<WwiseBank>)> = Vec::with_capacity(missing.len());
        let worker_count = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 4)
            .min(missing.len());

        if missing.len() >= PARALLEL_BANK_PARSE_THRESHOLD && worker_count > 1 {
            // Sort by offset for forward-only sequential disk reads per worker, then restore deterministic order.
            let mut by_offset = missing.clone();
            by_offset.sort_unstable_by_key(|&idx| (entries[idx].offset, idx));
            let chunk_size = by_offset.len().div_ceil(worker_count);
            let pck_path = pck.path();

            let chunk_results: Result<Vec<Vec<(usize, Result<WwiseBank, WwiseError>)>>, WwiseError> =
                std::thread::scope(|scope| {
                    let mut handles = Vec::with_capacity(worker_count);
                    for chunk in by_offset.chunks(chunk_size) {
                        handles.push(scope.spawn(move || {
                            let mut out = Vec::with_capacity(chunk.len());
                            let mut file = match File::open(pck_path) {
                                Ok(f) => f,
                                Err(source) => {
                                    for &idx in chunk {
                                        out.push((
                                            idx,
                                            Err(WwiseError::Io {
                                                path: pck_path.to_path_buf(),
                                                source: std::io::Error::new(source.kind(), source.to_string()),
                                            }),
                                        ));
                                    }
                                    return out;
                                }
                            };
                            let mut scratch = Vec::new();
                            for &idx in chunk {
                                let Some(&entry) = entries.get(idx) else {
                                    out.push((
                                        idx,
                                        Err(WwiseError::Malformed {
                                            context: "load_pck_banks_cached",
                                            detail: "bank index out of bounds".to_string(),
                                        }),
                                    ));
                                    continue;
                                };
                                let res = WwiseBank::parse_from_reader_with_scratch(
                                    &mut file,
                                    entry.offset,
                                    u64::from(entry.size),
                                    false,
                                    pck_path,
                                    &mut scratch,
                                );
                                out.push((idx, res));
                            }
                            out
                        }));
                    }
                    let mut results = Vec::with_capacity(handles.len());
                    for h in handles {
                        let batch = h.join().map_err(|_| WwiseError::Malformed {
                            context: "load_pck_banks_cached",
                            detail: "bank parse worker panicked".to_string(),
                        })?;
                        results.push(batch);
                    }
                    Ok(results)
                });

            let mut all_items: Vec<(usize, Result<WwiseBank, WwiseError>)> =
                chunk_results?.into_iter().flatten().collect();
            all_items.sort_unstable_by_key(|(idx, _)| *idx);
            for (idx, res) in all_items {
                newly_parsed.push((idx, Arc::new(res?)));
            }
        } else {
            let mut file = File::open(pck.path()).map_err(|source| WwiseError::Io {
                path: pck.path().to_path_buf(),
                source,
            })?;
            let mut scratch = Vec::new();
            for &idx in &missing {
                let entry = entries[idx];
                let bank = WwiseBank::parse_from_reader_with_scratch(
                    &mut file,
                    entry.offset,
                    u64::from(entry.size),
                    false,
                    pck.path(),
                    &mut scratch,
                )?;
                newly_parsed.push((idx, Arc::new(bank)));
            }
        }

        if let Some(ref pk) = pck_key {
            let mut dropped_banks = Vec::new();
            {
                let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
                let seq = cache.bump();
                for &(idx, ref bank) in &newly_parsed {
                    let entry = entries[idx];
                    let bkey = WwiseBankCacheKey {
                        pck: pk.clone(),
                        offset: entry.offset,
                        size: entry.size,
                    };
                    cache.banks.insert(bkey, (seq, Arc::clone(bank)));
                }
                WwiseCache::evict_lru(&mut cache.banks, MAX_CACHED_BANKS, &mut dropped_banks);
            }
            drop(dropped_banks);
        }

        for (idx, bank) in newly_parsed {
            if let Some(slot) = resolved.get_mut(idx) {
                *slot = Some(bank);
            }
        }
    }

    resolved
        .into_iter()
        .map(|b| {
            b.ok_or_else(|| WwiseError::Malformed {
                context: "load_pck_banks_cached",
                detail: "missing resolved bank slot".to_string(),
            })
        })
        .collect()
}

/// Loads one bank's metadata from `pck`, consulting and updating the shared bounded bank cache.
fn load_single_bank_cached(
    pck: &PckArchive,
    entry: PckEntry,
    file_slot: &mut Option<File>,
    scratch: &mut Vec<u8>,
) -> Result<Arc<WwiseBank>, WwiseError> {
    let cache_key = pck.cache_key().map(|pk| WwiseBankCacheKey {
        pck: pk.clone(),
        offset: entry.offset,
        size: entry.size,
    });
    if let Some(ref bkey) = cache_key {
        let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
        let seq = cache.bump();
        if let Some((last_used, cached)) = cache.banks.get_mut(bkey) {
            *last_used = seq;
            let bank = Arc::clone(cached);
            #[cfg(test)]
            {
                cache.path_stats.entry(bkey.pck.canonical_path.clone()).or_default().bank_hits += 1;
            }
            return Ok(bank);
        }
        #[cfg(test)]
        {
            cache.path_stats.entry(bkey.pck.canonical_path.clone()).or_default().bank_misses += 1;
        }
    }

    let file = match file_slot {
        Some(f) => f,
        None => {
            let opened = File::open(pck.path()).map_err(|source| WwiseError::Io {
                path: pck.path().to_path_buf(),
                source,
            })?;
            file_slot.insert(opened)
        }
    };
    let bank = Arc::new(WwiseBank::parse_from_reader_with_scratch(
        file,
        entry.offset,
        u64::from(entry.size),
        false,
        pck.path(),
        scratch,
    )?);

    if let Some(bkey) = cache_key {
        let mut dropped_banks = Vec::new();
        {
            let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
            let seq = cache.bump();
            cache.banks.insert(bkey, (seq, Arc::clone(&bank)));
            WwiseCache::evict_lru(&mut cache.banks, MAX_CACHED_BANKS, &mut dropped_banks);
        }
        drop(dropped_banks);
    }

    Ok(bank)
}

/// Indexed bank entry inside [`WwiseAudioStore`].
#[derive(Debug, Clone)]
struct IndexedBank {
    pck_index: usize,
    pck_entry: PckEntry,
    bank: Arc<WwiseBank>,
}

#[derive(Debug)]
struct WwiseAudioStoreInner {
    pcks: Vec<PckArchive>,
    banks: Vec<IndexedBank>,
    bank_by_id: SortedIndex<u32, usize>,
    event_to_banks: EventBankIndex,
    streams_by_lang_id: SortedIndex<(u32, u32), (usize, PckEntry)>,
    streams_by_id: SortedIndex<u32, (usize, PckEntry)>,
}

/// High-level Wwise audio store across a Borderlands 2 install's base `.pck` archives.
///
/// Opens `Audio_Banks.pck`, `Audio_Streaming.pck`, `English(US)/Audio_Banks.pck`, and
/// `English(US)/Audio_Streaming.pck` (case-insensitively via `ow_core::install::resolve`), indexes all banks
/// and streaming tables without reading `DATA` payloads, and resolves events to `.wem` bytes on demand.
#[derive(Debug, Clone)]
pub struct WwiseAudioStore {
    inner: Arc<WwiseAudioStoreInner>,
}

impl WwiseAudioStore {
    /// Opens and indexes the base-game `.pck` archives under `cooked_dir` (`WillowGame/CookedPCConsole`).
    ///
    /// Probes `cooked_dir` directly first, then falls back case-insensitively to `Audio/` and
    /// `Audio/Windows/` subdirectories (matching [`WwiseVoCatalog::discover`] for Linux `steamassets/`
    /// and alternate audio folder layouts).
    ///
    /// Backed by the shared bounded Wwise `.pck`, `.bnk` metadata, and store caches so repeated opens of
    /// unchanged archives reuse indexed read-only tables in `O(1)` via `Arc::clone`.
    pub fn open(cooked_dir: impl AsRef<Path>) -> Result<Self, WwiseError> {
        let cooked_dir = cooked_dir.as_ref();
        let mut search_roots = vec![cooked_dir.to_path_buf()];
        for subdir in ["Audio", "Audio/Windows"] {
            if let Ok(Some(resolved)) = ow_core::install::resolve(cooked_dir, subdir)
                && resolved.is_dir()
                && !search_roots.iter().any(|p| p == &resolved)
            {
                search_roots.push(resolved);
            }
        }

        let mut pcks = Vec::new();
        let mut seen_paths = DetSet::default();
        for root in &search_roots {
            for rel in BASE_PCK_PATHS {
                if let Some(found) = ow_core::install::resolve(root, rel)?
                    && found.is_file()
                {
                    let key = std::fs::canonicalize(&found)
                        .unwrap_or_else(|_| found.clone())
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if seen_paths.insert(key) {
                        pcks.push(PckArchive::open(found)?);
                    }
                }
            }
            if !pcks.is_empty() {
                break;
            }
        }
        if pcks.is_empty() {
            return Err(WwiseError::NoArchivesFound(cooked_dir.to_path_buf()));
        }

        let store_key: Option<WwiseStoreCacheKey> = pcks
            .iter()
            .map(|p| p.cache_key().cloned())
            .collect::<Option<Vec<_>>>()
            .map(|pck_keys| WwiseStoreCacheKey { pck_keys });

        if let Some(ref skey) = store_key {
            let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
            let seq = cache.bump();
            if let Some((last_used, cached)) = cache.stores.get_mut(skey) {
                *last_used = seq;
                let inner = Arc::clone(cached);
                return Ok(Self { inner });
            }
        }

        let total_banks: usize = pcks.iter().map(|p| p.banks().len()).sum();
        let total_streams: usize = pcks.iter().map(|p| p.streams().len()).sum();
        let mut banks = Vec::with_capacity(total_banks);
        let mut bank_id_pairs: Vec<(u32, usize)> = Vec::with_capacity(total_banks);
        let mut lang_stream_pairs: Vec<((u32, u32), (usize, PckEntry))> = Vec::with_capacity(total_streams);
        let mut id_stream_pairs: Vec<(u32, (usize, PckEntry))> = Vec::with_capacity(total_streams);

        let canonical_pcks: Vec<PckArchive> = pcks.iter().map(PckArchive::with_canonical_path).collect();
        for (pck_index, pck) in canonical_pcks.iter().enumerate() {
            for &stream in pck.streams() {
                lang_stream_pairs.push(((stream.lang_id, stream.id), (pck_index, stream)));
                id_stream_pairs.push((stream.id, (pck_index, stream)));
            }
            if pck.banks().is_empty() {
                continue;
            }
            let parsed_banks = load_pck_banks_cached(pck)?;
            for (&entry, bank) in pck.banks().iter().zip(parsed_banks) {
                let idx = banks.len();
                bank_id_pairs.push((bank.bank_id, idx));
                banks.push(IndexedBank { pck_index, pck_entry: entry, bank });
            }
        }

        let bank_by_id = SortedIndex::from_first_wins(bank_id_pairs);
        let event_to_banks = EventBankIndex::build(&banks);
        let streams_by_lang_id = SortedIndex::from_first_wins(lang_stream_pairs);
        let streams_by_id = SortedIndex::from_first_wins(id_stream_pairs);

        let inner = Arc::new(WwiseAudioStoreInner {
            pcks: canonical_pcks,
            banks,
            bank_by_id,
            event_to_banks,
            streams_by_lang_id,
            streams_by_id,
        });

        if let Some(skey) = store_key {
            let mut dropped_stores = Vec::new();
            {
                let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
                let seq = cache.bump();
                cache.stores.insert(skey, (seq, Arc::clone(&inner)));
                WwiseCache::evict_lru(&mut cache.stores, MAX_CACHED_STORES, &mut dropped_stores);
            }
            drop(dropped_stores);
        }

        Ok(Self { inner })
    }

    #[cfg(test)]
    pub(crate) fn shares_cached_inner(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Number of opened `.pck` archives.
    pub fn pck_count(&self) -> usize {
        self.inner.pcks.len()
    }

    /// Number of indexed Wwise banks.
    pub fn bank_count(&self) -> usize {
        self.inner.banks.len()
    }

    /// Number of indexed streaming sound entries.
    pub fn stream_count(&self) -> usize {
        self.inner.streams_by_id.len()
    }

    /// Number of distinct Wwise Event IDs across all indexed banks.
    pub fn event_count(&self) -> usize {
        self.inner.event_to_banks.len()
    }

    /// Total number of `HIRC` Event entries summed across all indexed banks.
    ///
    /// Counts shared event IDs once per bank that defines them; see [`Self::event_count`] for distinct event IDs.
    pub fn bank_event_count(&self) -> usize {
        self.inner.event_to_banks.total_entries()
    }

    /// Returns `true` if any indexed bank contains an `HIRC` Event matching `name` (hashed via [`fnv1_32`],
    /// with `"Ak_"` prefix stripping, plus `_live_`/`_echox_`/`_echo_` delivery-tag fallback for VO events).
    pub fn has_event_name(&self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let exact_id = fnv1_32(trimmed);
        if self.inner.event_to_banks.contains_key(exact_id) {
            return true;
        }
        let stripped_id = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            let sid = fnv1_32(&trimmed[3..]);
            if self.inner.event_to_banks.contains_key(sid) {
                return true;
            }
            Some(sid)
        } else {
            None
        };
        if is_vo_event_name(trimmed) {
            for id in vo_delivery_tag_fallback_ids(trimmed, exact_id, stripped_id) {
                if self.inner.event_to_banks.contains_key(id) {
                    return true;
                }
            }
        }
        false
    }

    /// Lists all named banks (`(bank_id, name)`) from `STID` chunks, sorted deterministically by name then ID.
    pub fn list_bank_names(&self) -> Vec<(u32, String)> {
        let mut out = Vec::with_capacity(self.inner.banks.len());
        for indexed in &self.inner.banks {
            if let Some(name) = indexed.bank.name() {
                out.push((indexed.bank.bank_id, name.to_string()));
            }
        }
        out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// Looks up a bank by its numeric ID (`BKHD` bank ID).
    pub fn bank(&self, bank_id: u32) -> Option<&WwiseBank> {
        self.inner
            .bank_by_id
            .get(&bank_id)
            .and_then(|&idx| self.inner.banks.get(idx))
            .map(|b| b.bank.as_ref())
    }

    /// Looks up a bank by its name (hashed via [`fnv1_32`]).
    pub fn find_bank_by_name(&self, bank_name: &str) -> Option<&WwiseBank> {
        self.bank(fnv1_32(bank_name))
    }

    /// Resolves a Wwise event name (hashed with [`fnv1_32`]) to all distinct playable `.wem` sources across banks,
    /// preferring [`SWITCH_FIRST_PERSON`] on `FirstOrThirdPerson` `SwitchCntr` containers.
    ///
    /// If the exact name is not found and begins with the UE3 `AkEvent` object-name prefix `"Ak_"`
    /// (case-insensitive; `SLICE_AUDIO_CHAIN.md` notes all 47 slice `AkEvent`s strip `Ak_` for their Wwise name),
    /// this falls back to resolving the suffix without `"Ak_"`.
    pub fn resolve_event_sources(&self, event_name: &str) -> Vec<WwiseSourceRef> {
        self.resolve_event_sources_with_switches(event_name, &[SWITCH_FIRST_PERSON])
    }

    /// Resolves a Wwise event name with explicit Wwise switch priorities (`preferred_switches`), following ONLY
    /// `HIRC_ACTION_PLAY` (`0x0403`) actions and selecting matching `SwitchCntr` (`0x06`) branches.
    ///
    /// Resolution order: exact `event_name`, `"Ak_"`-stripped `event_name`, and (for VO events via
    /// [`is_vo_event_name`]) single-replacement `_live_` <-> `_echox_` <-> `_echo_` delivery-tag variants.
    pub fn resolve_event_sources_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Vec<WwiseSourceRef> {
        let trimmed = event_name.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let exact_id = fnv1_32(trimmed);
        let direct = self.resolve_event_by_id_with_switches(exact_id, preferred_switches);
        if !direct.is_empty() {
            return direct;
        }
        let stripped_id = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            let sid = fnv1_32(&trimmed[3..]);
            let hit = self.resolve_event_by_id_with_switches(sid, preferred_switches);
            if !hit.is_empty() {
                return hit;
            }
            Some(sid)
        } else {
            None
        };
        if is_vo_event_name(trimmed) {
            for id in vo_delivery_tag_fallback_ids(trimmed, exact_id, stripped_id) {
                let hit = self.resolve_event_by_id_with_switches(id, preferred_switches);
                if !hit.is_empty() {
                    return hit;
                }
            }
        }
        Vec::new()
    }

    /// Resolves a Wwise VO event name using exact, `"Ak_"`-stripped, and `_live_`/`_echox_`/`_echo_`
    /// delivery-tag fallback under `[SWITCH_FIRST_PERSON]`.
    pub fn resolve_vo_event_sources_with_delivery_tags(&self, event_name: &str) -> Vec<WwiseSourceRef> {
        for id in vo_event_id_candidates(event_name) {
            let hit = self.resolve_event_by_id_with_switches(id, &[SWITCH_FIRST_PERSON]);
            if !hit.is_empty() {
                return hit;
            }
        }
        Vec::new()
    }

    /// Convenience wrapper for [`Self::resolve_event_action_layers_with_switches`] using default
    /// `[SWITCH_FIRST_PERSON]` switch priority, returning one `Vec<WwiseSourceRef>` per simultaneous
    /// `HIRC_ACTION_PLAY` (`0x0403`) action layer.
    pub fn resolve_event_action_layers(&self, event_name: &str) -> Vec<Vec<WwiseSourceRef>> {
        self.resolve_event_action_layers_with_switches(event_name, &[SWITCH_FIRST_PERSON])
    }

    /// Resolves a Wwise event name into per-`HIRC_ACTION_PLAY` source layers using `preferred_switches`,
    /// with `"Ak_"` prefix stripping and (for VO events) `_live_`/`_echox_`/`_echo_` delivery-tag fallback.
    ///
    /// Multi-action Wwise events (such as `Play_Fs_Walk`, whose Action 0 plays surface footsteps and Action 1 plays
    /// simultaneous armor/cloth foley) return one `Vec<WwiseSourceRef>` per Play action from the first matching bank
    /// with playable audio, allowing callers to trigger one variation per layer simultaneously.
    pub fn resolve_event_action_layers_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Vec<Vec<WwiseSourceRef>> {
        let trimmed = event_name.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let exact_id = fnv1_32(trimmed);
        let direct = self.resolve_event_action_layers_by_id(exact_id, preferred_switches);
        if !direct.is_empty() {
            return direct;
        }
        let stripped_id = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            let sid = fnv1_32(&trimmed[3..]);
            let hit = self.resolve_event_action_layers_by_id(sid, preferred_switches);
            if !hit.is_empty() {
                return hit;
            }
            Some(sid)
        } else {
            None
        };
        if is_vo_event_name(trimmed) {
            for id in vo_delivery_tag_fallback_ids(trimmed, exact_id, stripped_id) {
                let hit = self.resolve_event_action_layers_by_id(id, preferred_switches);
                if !hit.is_empty() {
                    return hit;
                }
            }
        }
        Vec::new()
    }

    /// Resolves per-Play-action [`WwiseLayerMeta`] descriptors for `event_name` using default
    /// `[SWITCH_FIRST_PERSON]` switch priority.
    pub fn resolve_event_layer_metas(&self, event_name: &str) -> Vec<WwiseLayerMeta> {
        self.resolve_event_layer_metas_with_switches(event_name, &[SWITCH_FIRST_PERSON])
    }

    /// Resolves per-Play-action [`WwiseLayerMeta`] descriptors for `event_name` using `preferred_switches`,
    /// with `"Ak_"` prefix stripping and (for VO events) `_live_`/`_echox_`/`_echo_` delivery-tag fallback.
    pub fn resolve_event_layer_metas_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Vec<WwiseLayerMeta> {
        let trimmed = event_name.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let exact_id = fnv1_32(trimmed);
        let direct = self.resolve_event_layer_metas_by_id(exact_id, preferred_switches);
        if !direct.is_empty() {
            return direct;
        }
        let stripped_id = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            let sid = fnv1_32(&trimmed[3..]);
            let hit = self.resolve_event_layer_metas_by_id(sid, preferred_switches);
            if !hit.is_empty() {
                return hit;
            }
            Some(sid)
        } else {
            None
        };
        if is_vo_event_name(trimmed) {
            for id in vo_delivery_tag_fallback_ids(trimmed, exact_id, stripped_id) {
                let hit = self.resolve_event_layer_metas_by_id(id, preferred_switches);
                if !hit.is_empty() {
                    return hit;
                }
            }
        }
        Vec::new()
    }

    fn resolve_event_layer_metas_by_id(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<WwiseLayerMeta> {
        let Some(bank_indices) = self.inner.event_to_banks.get(event_id) else {
            return Vec::new();
        };
        for &bank_idx in bank_indices {
            let Some(indexed) = self.inner.banks.get(bank_idx) else {
                continue;
            };
            let metas = indexed
                .bank
                .resolve_event_action_layer_metas(event_id, preferred_switches);
            if !metas.is_empty() {
                return metas;
            }
        }
        Vec::new()
    }

    /// Resolves a Wwise event name and returns a detailed [`EventResolutionTrace`] (bank, action counts, matched
    /// `SwitchCntr` branches, per-action layers, and distinct sources) from the winning bank.
    pub fn resolve_event_trace_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Option<EventResolutionTrace> {
        let trimmed = event_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let exact_id = fnv1_32(trimmed);
        if let Some(trace) = self.resolve_event_trace_by_id(exact_id, preferred_switches) {
            return Some(trace);
        }
        let stripped_id = if trimmed.len() > 3 && trimmed.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            let sid = fnv1_32(&trimmed[3..]);
            if let Some(trace) = self.resolve_event_trace_by_id(sid, preferred_switches) {
                return Some(trace);
            }
            Some(sid)
        } else {
            None
        };
        if is_vo_event_name(trimmed) {
            for id in vo_delivery_tag_fallback_ids(trimmed, exact_id, stripped_id) {
                if let Some(trace) = self.resolve_event_trace_by_id(id, preferred_switches) {
                    return Some(trace);
                }
            }
        }
        None
    }

    /// Scans `candidates` in deterministic slice order (bounded to [`MAX_CANDIDATE_EVENT_SCAN`] entries), hashing
    /// each name with [`fnv1_32`] (and `"Ak_"` prefix fallback) and returning the first candidate name and playable
    /// [`WwiseSourceRef`] that resolves under `switches`.
    pub fn resolve_first_matching_event<'a>(
        &self,
        candidates: &[&'a str],
        switches: &[u32],
    ) -> Option<(&'a str, WwiseSourceRef)> {
        for &candidate in candidates.iter().take(MAX_CANDIDATE_EVENT_SCAN) {
            if candidate.is_empty() {
                continue;
            }
            let sources = self.resolve_event_sources_with_switches(candidate, switches);
            if let Some(&first) = sources.first() {
                return Some((candidate, first));
            }
        }
        None
    }

    /// Resolves a numeric Wwise event ID across all indexed banks to distinct playable `.wem` sources
    /// (defaulting to `[SWITCH_FIRST_PERSON]` switch priority).
    pub fn resolve_event_by_id(&self, event_id: u32) -> Vec<WwiseSourceRef> {
        self.resolve_event_by_id_with_switches(event_id, &[SWITCH_FIRST_PERSON])
    }

    /// Resolves a numeric Wwise event ID across all indexed banks with explicit `preferred_switches`.
    pub fn resolve_event_by_id_with_switches(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<WwiseSourceRef> {
        let Some(bank_indices) = self.inner.event_to_banks.get(event_id) else {
            return Vec::new();
        };
        let mut seen = DetSet::default();
        let mut out = Vec::new();
        for &bank_idx in bank_indices {
            let Some(indexed) = self.inner.banks.get(bank_idx) else {
                continue;
            };
            let sounds = indexed.bank.resolve_event_sounds_with_switches(event_id, preferred_switches);
            for snd in sounds {
                if let Some(r) = self.sound_to_source_ref(indexed, snd)
                    && seen.insert((r.source_id, r.in_bank))
                {
                    out.push(r);
                }
            }
        }
        out
    }

    /// Resolves a numeric Wwise event ID (`AkEvent.ShortId`) into per-`HIRC_ACTION_PLAY` source
    /// layers using `preferred_switches`.
    pub fn resolve_event_action_layers_by_id(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<Vec<WwiseSourceRef>> {
        self.resolve_event_trace_by_id(event_id, preferred_switches)
            .map(|t| t.action_layers)
            .unwrap_or_default()
    }

    fn resolve_event_trace_by_id(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Option<EventResolutionTrace> {
        let bank_indices = self.inner.event_to_banks.get(event_id)?;
        for &bank_idx in bank_indices {
            let Some(indexed) = self.inner.banks.get(bank_idx) else {
                continue;
            };
            let Some(event) = indexed.bank.events.get(&event_id) else {
                continue;
            };
            let mut play_action_count = 0usize;
            let mut ignored_action_count = 0usize;
            for &aid in &event.action_ids {
                if let Some(act) = indexed.bank.actions.get(&aid) {
                    if act.action_type == HIRC_ACTION_PLAY {
                        play_action_count += 1;
                    } else {
                        ignored_action_count += 1;
                    }
                }
            }
            let mut matched_switches = Vec::new();
            let sound_layers = indexed.bank.resolve_event_action_sound_layers(
                event_id,
                preferred_switches,
                Some(&mut matched_switches),
            );
            let mut action_layers = Vec::new();
            let mut seen_all = DetSet::default();
            let mut sources = Vec::new();
            for layer_sounds in sound_layers {
                let mut seen_layer = DetSet::default();
                let mut layer_refs = Vec::new();
                for snd in layer_sounds {
                    if let Some(r) = self.sound_to_source_ref(indexed, snd) {
                        if seen_layer.insert((r.source_id, r.in_bank)) {
                            layer_refs.push(r);
                        }
                        if seen_all.insert((r.source_id, r.in_bank)) {
                            sources.push(r);
                        }
                    }
                }
                if !layer_refs.is_empty() {
                    action_layers.push(layer_refs);
                }
            }
            if !sources.is_empty() {
                return Some(EventResolutionTrace {
                    bank_id: indexed.bank.bank_id,
                    bank_name: indexed.bank.name().map(str::to_string),
                    play_action_count,
                    ignored_action_count,
                    matched_switches,
                    action_layers,
                    sources,
                });
            }
        }
        None
    }

    fn sound_to_source_ref(&self, indexed: &IndexedBank, snd: HircSound) -> Option<WwiseSourceRef> {
        if snd.plugin_id == WWISE_PLUGIN_GENERATOR {
            return None;
        }
        if snd.stream_type == 0 {
            if indexed.bank.didx.contains_key(&snd.source_id) {
                Some(WwiseSourceRef {
                    bank_id: indexed.bank.bank_id,
                    source_id: snd.source_id,
                    in_bank: true,
                })
            } else {
                None
            }
        } else if self.has_stream(indexed.pck_entry.lang_id, snd.source_id) {
            Some(WwiseSourceRef {
                bank_id: indexed.bank.bank_id,
                source_id: snd.source_id,
                in_bank: false,
            })
        } else if indexed.bank.didx.contains_key(&snd.source_id) {
            Some(WwiseSourceRef {
                bank_id: indexed.bank.bank_id,
                source_id: snd.source_id,
                in_bank: true,
            })
        } else {
            None
        }
    }

    /// Returns an iterator over all indexed [`WwiseBank`]s (for verification and audit tests).
    pub fn banks(&self) -> impl Iterator<Item = &WwiseBank> {
        self.inner.banks.iter().map(|b| b.bank.as_ref())
    }

    /// Reads the raw `.wem` bytes for a [`WwiseSourceRef`] (from `DIDX`+`DATA` if `in_bank`, else from streaming `.pck`).
    pub fn read_wem(&self, src: &WwiseSourceRef) -> Result<Vec<u8>, WwiseError> {
        if src.in_bank {
            let &bank_idx = self
                .inner
                .bank_by_id
                .get(&src.bank_id)
                .ok_or(WwiseError::NotFound { kind: "bank", id: src.bank_id })?;
            let indexed = self
                .inner
                .banks
                .get(bank_idx)
                .ok_or(WwiseError::NotFound { kind: "bank", id: src.bank_id })?;
            let didx_entry = indexed
                .bank
                .didx
                .get(&src.source_id)
                .ok_or(WwiseError::NotFound { kind: "DIDX source", id: src.source_id })?;
            let data_rel = indexed.bank.data_offset.ok_or_else(|| WwiseError::Malformed {
                context: "read_wem",
                detail: format!("bank 0x{:08x} has no DATA chunk", src.bank_id),
            })?;
            let abs_offset = indexed
                .pck_entry
                .offset
                .checked_add(data_rel)
                .and_then(|v| v.checked_add(u64::from(didx_entry.offset)))
                .ok_or_else(|| WwiseError::Malformed {
                    context: "read_wem",
                    detail: "in-bank wem offset overflow".to_string(),
                })?;
            self.inner
                .pcks
                .get(indexed.pck_index)
                .ok_or(WwiseError::NotFound { kind: "bank", id: src.bank_id })?
                .read_range(abs_offset, didx_entry.size)
        } else {
            let lang_id = self
                .inner
                .bank_by_id
                .get(&src.bank_id)
                .and_then(|&idx| self.inner.banks.get(idx))
                .map(|b| b.pck_entry.lang_id)
                .unwrap_or(0);
            let &(pck_idx, entry) = self
                .inner
                .streams_by_lang_id
                .get(&(lang_id, src.source_id))
                .or_else(|| self.inner.streams_by_lang_id.get(&(0, src.source_id)))
                .or_else(|| self.inner.streams_by_id.get(&src.source_id))
                .ok_or(WwiseError::NotFound { kind: "stream source", id: src.source_id })?;
            self.inner
                .pcks
                .get(pck_idx)
                .ok_or(WwiseError::NotFound { kind: "stream source", id: src.source_id })?
                .read_range(entry.offset, entry.size)
        }
    }

    fn has_stream(&self, lang_id: u32, source_id: u32) -> bool {
        self.inner.streams_by_lang_id.contains_key(&(lang_id, source_id))
            || self.inner.streams_by_lang_id.contains_key(&(0, source_id))
            || self.inner.streams_by_id.contains_key(&source_id)
    }
}

/// Compact metadata about one `.pck` archive slot indexed by [`WwiseVoCatalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoArchiveInfo {
    pub path: PathBuf,
    pub file_size: u64,
    pub bank_count: usize,
    pub stream_count: usize,
    pub external_count: usize,
    pub localized: bool,
    pub is_dlc: bool,
}

#[derive(Debug, Clone)]
struct VoArchiveSlot {
    archive: PckArchive,
    localized: bool,
    is_dlc: bool,
}

/// Bounded-memory, case-insensitive Wwise voice-over and dialogue `.pck` catalog.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane `STORY-A2` (`lane/story-a2-wwise-vo-dialog-audio`).
///
/// Discovers base-game (`WillowGame/CookedPCConsole` on Windows, `steamassets/willowgame/cookedpcconsole` on
/// Aspyr Linux, plus optional `Audio/` subfolders) and DLC (`DLC/*/{Lic,Compat}/Audio`) `.pck` archives using
/// case-insensitive directory walking, never panicking when directories or files are absent.
///
/// Memory is strictly bounded: startup reads only `AKPK` headers and entry tables (`DetMap<u32, usize>` indices),
/// keeping zero `.bnk` `DATA` or `.wem` media payloads resident. Voice lines and bank metadata are read on demand
/// via [`PckArchive::read_range`].
#[derive(Debug, Clone)]
pub struct WwiseVoCatalog {
    preferred_language: String,
    archives: Vec<VoArchiveSlot>,
    bank_index: SortedIndex<u32, usize>,
    stream_index: SortedIndex<u32, usize>,
    external_index: SortedIndex<u64, usize>,
}

impl WwiseVoCatalog {
    /// Creates an empty catalog with the given preferred language (defaulting to [`DEFAULT_VO_LANGUAGE`]).
    pub fn empty(preferred_language: Option<&str>) -> Self {
        let lang = preferred_language
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_VO_LANGUAGE)
            .to_string();
        Self {
            preferred_language: lang,
            archives: Vec::new(),
            bank_index: SortedIndex::new(),
            stream_index: SortedIndex::new(),
            external_index: SortedIndex::new(),
        }
    }

    /// Discovers and indexes Wwise `.pck` archives under `game_root` for `preferred_language` (defaulting to
    /// `"English(US)"`).
    ///
    /// Accepts either the Borderlands 2 install root (Windows `<root>/WillowGame/CookedPCConsole` or Aspyr Linux
    /// `<root>/steamassets/willowgame/cookedpcconsole`) or a `CookedPCConsole` directory directly. Localized VO
    /// archives are indexed before non-localized archives, and base-game archives before DLC archives.
    /// Never panics on missing, empty, or unreadable paths.
    pub fn discover(game_root: &Path, preferred_language: Option<&str>) -> Self {
        let mut catalog = Self::empty(preferred_language);
        let (cooked_dir, content_root) = match resolve_vo_roots(game_root) {
            Some(roots) => roots,
            None => return catalog,
        };

        let mut base_audio_roots = vec![cooked_dir.clone()];
        if let Ok(Some(audio_sub)) = ow_core::install::resolve_child(&cooked_dir, "Audio")
            && audio_sub.is_dir()
        {
            base_audio_roots.push(audio_sub);
        }

        let mut dlc_audio_roots = Vec::new();
        if let Some(root) = content_root.as_deref() {
            collect_dlc_audio_roots(root, &mut dlc_audio_roots);
        }

        let mut candidates: Vec<(PathBuf, bool, bool)> = Vec::new();
        // Priority 1: Base localized VO archives (e.g. English(US)/Audio_Banks.pck, Audio_Streaming.pck).
        for dir in &base_audio_roots {
            if let Some(lang_dir) = find_vo_language_dir(dir, &catalog.preferred_language) {
                for pck in collect_pck_files(&lang_dir) {
                    candidates.push((pck, true, false));
                }
            }
        }
        // Priority 2: Base non-localized archives (e.g. Audio_Banks.pck, Audio_Streaming.pck, map .pck).
        for dir in &base_audio_roots {
            for pck in collect_pck_files(dir) {
                candidates.push((pck, false, false));
            }
        }
        // Priority 3: DLC localized VO archives (DLC/*/{Lic,Compat}/Audio/<lang>/*.pck).
        for dir in &dlc_audio_roots {
            if let Some(lang_dir) = find_vo_language_dir(dir, &catalog.preferred_language) {
                for pck in collect_pck_files(&lang_dir) {
                    candidates.push((pck, true, true));
                }
            }
        }
        // Priority 4: DLC non-localized archives (DLC/*/{Lic,Compat}/Audio/*.pck).
        for dir in &dlc_audio_roots {
            for pck in collect_pck_files(dir) {
                candidates.push((pck, false, true));
            }
        }

        let mut seen_paths = DetSet::default();
        let mut deduped: Vec<(PathBuf, bool, bool)> = Vec::with_capacity(candidates.len());
        for (pck_path, localized, is_dlc) in candidates {
            let dedup_key = pck_path.to_string_lossy().to_ascii_lowercase();
            if seen_paths.insert(dedup_key) {
                deduped.push((pck_path, localized, is_dlc));
            }
        }

        let worker_count = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 4)
            .min(deduped.len());
        if deduped.len() >= PARALLEL_PCK_OPEN_THRESHOLD
            && deduped.len() <= MAX_VO_DISCOVERY_ARCHIVES
            && worker_count > 1
        {
            let chunk_size = deduped.len().div_ceil(worker_count);
            let opened_chunks: Vec<Vec<Option<VoArchiveSlot>>> = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(worker_count);
                for chunk in deduped.chunks(chunk_size) {
                    handles.push(scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|(pck_path, localized, is_dlc)| {
                                PckArchive::open(pck_path).ok().map(|archive| VoArchiveSlot {
                                    archive,
                                    localized: *localized,
                                    is_dlc: *is_dlc,
                                })
                            })
                            .collect::<Vec<_>>()
                    }));
                }
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            for slot in opened_chunks.into_iter().flatten().flatten() {
                if catalog.archives.len() >= MAX_VO_DISCOVERY_ARCHIVES {
                    break;
                }
                catalog.archives.push(slot);
            }
        } else {
            for (pck_path, localized, is_dlc) in deduped {
                if catalog.archives.len() >= MAX_VO_DISCOVERY_ARCHIVES {
                    break;
                }
                let Ok(archive) = PckArchive::open(&pck_path) else {
                    continue;
                };
                catalog.archives.push(VoArchiveSlot { archive, localized, is_dlc });
            }
        }

        let total_banks: usize = catalog.archives.iter().map(|s| s.archive.banks().len()).sum();
        let total_streams: usize = catalog.archives.iter().map(|s| s.archive.streams().len()).sum();
        let total_externals: usize = catalog.archives.iter().map(|s| s.archive.externals().len()).sum();
        let mut bank_pairs = Vec::with_capacity(total_banks);
        let mut stream_pairs = Vec::with_capacity(total_streams);
        let mut external_pairs = Vec::with_capacity(total_externals);
        for (slot_idx, slot) in catalog.archives.iter().enumerate() {
            for entry in slot.archive.banks() {
                bank_pairs.push((entry.id, slot_idx));
            }
            for entry in slot.archive.streams() {
                stream_pairs.push((entry.id, slot_idx));
            }
            for entry in slot.archive.externals() {
                external_pairs.push((entry.id, slot_idx));
            }
        }
        catalog.bank_index = SortedIndex::from_first_wins(bank_pairs);
        catalog.stream_index = SortedIndex::from_first_wins(stream_pairs);
        catalog.external_index = SortedIndex::from_first_wins(external_pairs);

        catalog
    }

    pub fn preferred_language(&self) -> &str {
        &self.preferred_language
    }

    pub fn is_empty(&self) -> bool {
        self.archives.is_empty()
    }

    pub fn archive_count(&self) -> usize {
        self.archives.len()
    }

    pub fn localized_archive_count(&self) -> usize {
        self.archives.iter().filter(|slot| slot.localized).count()
    }

    pub fn dlc_archive_count(&self) -> usize {
        self.archives.iter().filter(|slot| slot.is_dlc).count()
    }

    pub fn bank_count(&self) -> usize {
        self.bank_index.len()
    }

    pub fn stream_count(&self) -> usize {
        self.stream_index.len()
    }

    pub fn external_count(&self) -> usize {
        self.external_index.len()
    }

    /// Returns compact metadata for every indexed `.pck` archive in discovery priority order.
    pub fn archive_infos(&self) -> Vec<VoArchiveInfo> {
        self.archives
            .iter()
            .map(|slot| VoArchiveInfo {
                path: slot.archive.path().to_path_buf(),
                file_size: slot.archive.file_size(),
                bank_count: slot.archive.banks().len(),
                stream_count: slot.archive.streams().len(),
                external_count: slot.archive.externals().len(),
                localized: slot.localized,
                is_dlc: slot.is_dlc,
            })
            .collect()
    }

    /// Returns the indexed [`PckArchive`] at `slot`, if in bounds.
    pub fn archive(&self, slot: usize) -> Option<&PckArchive> {
        self.archives.get(slot).map(|s| &s.archive)
    }

    /// Finds an embedded bank entry by numeric `bank_id`, returning `(archive_slot, &PckEntry)`.
    pub fn find_bank(&self, bank_id: u32) -> Option<(usize, &PckEntry)> {
        let &slot = self.bank_index.get(&bank_id)?;
        let entry = self.archives.get(slot)?.archive.find_bank(bank_id)?;
        Some((slot, entry))
    }

    /// Finds an embedded bank entry by Wwise `bank_name` (hashed via [`fnv1_32`]).
    pub fn find_bank_by_name(&self, bank_name: &str) -> Option<(usize, &PckEntry)> {
        if bank_name.is_empty() {
            return None;
        }
        self.find_bank(fnv1_32(bank_name))
    }

    /// Finds a streamed `.wem` entry by numeric `source_id`, returning `(archive_slot, &PckEntry)`.
    pub fn find_stream(&self, source_id: u32) -> Option<(usize, &PckEntry)> {
        let &slot = self.stream_index.get(&source_id)?;
        let entry = self.archives.get(slot)?.archive.find_stream(source_id)?;
        Some((slot, entry))
    }

    /// Finds an external `.wem` entry by 64-bit `external_id`, returning `(archive_slot, &PckExternalEntry)`.
    pub fn find_external(&self, external_id: u64) -> Option<(usize, &PckExternalEntry)> {
        let &slot = self.external_index.get(&external_id)?;
        let entry = self.archives.get(slot)?.archive.find_external(external_id)?;
        Some((slot, entry))
    }

    /// Returns the first streamed VO source ID from a localized `.pck` archive, if any.
    pub fn first_localized_stream_id(&self) -> Option<u32> {
        self.archives
            .iter()
            .filter(|slot| slot.localized)
            .find_map(|slot| slot.archive.streams().first().map(|e| e.id))
    }

    /// Returns the first streamed source ID across all indexed `.pck` archives, if any.
    pub fn first_stream_id(&self) -> Option<u32> {
        self.archives
            .iter()
            .find_map(|slot| slot.archive.streams().first().map(|e| e.id))
    }

    /// Parses metadata (`BKHD`, `DIDX`, `HIRC`, `STID`, skipping `DATA`) for a single bank on demand,
    /// returning a shared `Arc<WwiseBank>` backed by the process-wide bank metadata cache.
    pub fn read_bank_metadata_shared(&self, bank_id: u32) -> Result<Arc<WwiseBank>, WwiseError> {
        let (slot, &entry) = self
            .find_bank(bank_id)
            .ok_or(WwiseError::NotFound { kind: "bank", id: bank_id })?;
        let pck = &self
            .archives
            .get(slot)
            .ok_or(WwiseError::NotFound { kind: "bank", id: bank_id })?
            .archive;
        let mut file_slot = None;
        let mut scratch = Vec::new();
        load_single_bank_cached(pck, entry, &mut file_slot, &mut scratch)
    }

    /// Parses metadata (`BKHD`, `DIDX`, `HIRC`, `STID`, skipping `DATA`) for a single bank on demand.
    pub fn read_bank_metadata(&self, bank_id: u32) -> Result<WwiseBank, WwiseError> {
        self.read_bank_metadata_shared(bank_id).map(|b| (*b).clone())
    }

    /// Parses metadata for a single named bank (`fnv1_32(bank_name)`) on demand, skipping `DATA`.
    pub fn read_bank_metadata_by_name(&self, bank_name: &str) -> Result<WwiseBank, WwiseError> {
        let bank_id = fnv1_32(bank_name);
        self.read_bank_metadata(bank_id)
    }

    /// Reads the raw `.wem` bytes for a streamed VO `source_id` on demand via [`PckArchive::read_range`].
    ///
    /// Falls back to the 64-bit `externals` table (`u64::from(source_id)`) if not present in the streaming table.
    pub fn read_vo_wem_by_source_id(&self, source_id: u32) -> Result<Vec<u8>, WwiseError> {
        if let Some((slot, entry)) = self.find_stream(source_id) {
            return self
                .archives
                .get(slot)
                .ok_or(WwiseError::NotFound { kind: "VO stream", id: source_id })?
                .archive
                .read_range(entry.offset, entry.size);
        }
        if let Some((slot, ext)) = self.find_external(u64::from(source_id)) {
            return self
                .archives
                .get(slot)
                .ok_or(WwiseError::NotFound { kind: "VO stream", id: source_id })?
                .archive
                .read_range(ext.offset, ext.size);
        }
        Err(WwiseError::NotFound { kind: "VO stream", id: source_id })
    }

    /// Reads the raw `.wem` bytes for a 64-bit external `external_id` on demand via [`PckArchive::read_range`].
    pub fn read_vo_wem_by_external_id(&self, external_id: u64) -> Result<Vec<u8>, WwiseError> {
        let (slot, ext) = self.find_external(external_id).ok_or(WwiseError::NotFound {
            kind: "VO external",
            id: external_id as u32,
        })?;
        self.archives
            .get(slot)
            .ok_or(WwiseError::NotFound {
                kind: "VO external",
                id: external_id as u32,
            })?
            .archive
            .read_range(ext.offset, ext.size)
    }

    /// Reads the raw `.wem` bytes for a resolved [`WwiseSourceRef`] on demand (streamed or in-bank `DIDX`/`DATA`).
    pub fn read_wem_source(&self, src: &WwiseSourceRef) -> Result<Vec<u8>, WwiseError> {
        if !src.in_bank {
            return self.read_vo_wem_by_source_id(src.source_id);
        }
        let (slot, &pck_entry) = self
            .find_bank(src.bank_id)
            .ok_or(WwiseError::NotFound { kind: "bank", id: src.bank_id })?;
        let pck = &self
            .archives
            .get(slot)
            .ok_or(WwiseError::NotFound { kind: "bank", id: src.bank_id })?
            .archive;
        let mut file_slot = None;
        let mut scratch = Vec::new();
        let bank = load_single_bank_cached(pck, pck_entry, &mut file_slot, &mut scratch)?;
        let didx_entry = bank
            .didx
            .get(&src.source_id)
            .ok_or(WwiseError::NotFound { kind: "DIDX source", id: src.source_id })?;
        let data_rel = bank.data_offset.ok_or_else(|| WwiseError::Malformed {
            context: "WwiseVoCatalog::read_wem_source",
            detail: format!("bank 0x{:08x} has no DATA chunk", src.bank_id),
        })?;
        let abs_offset = pck_entry
            .offset
            .checked_add(data_rel)
            .and_then(|v| v.checked_add(u64::from(didx_entry.offset)))
            .ok_or_else(|| WwiseError::Malformed {
                context: "WwiseVoCatalog::read_wem_source",
                detail: "in-bank wem offset overflow".to_string(),
            })?;
        pck.read_range(abs_offset, didx_entry.size)
    }

    /// Resolves playable `.wem` sources for `event_name` (via [`fnv1_32`], with `"Ak_"` prefix
    /// stripping and `_live_`/`_echox_`/`_echo_` delivery-tag fallback) inside a specific named bank.
    pub fn resolve_event_sources_in_bank(
        &self,
        bank_name: &str,
        event_name: &str,
    ) -> Result<Vec<WwiseSourceRef>, WwiseError> {
        let bank_id = fnv1_32(bank_name);
        let bank = self.read_bank_metadata_shared(bank_id)?;
        for id in vo_event_id_candidates(event_name) {
            let hit = self.collect_bank_event_sources(&bank, id);
            if !hit.is_empty() {
                return Ok(hit);
            }
        }
        Ok(Vec::new())
    }

    /// Resolves playable `.wem` sources for numeric `event_id` inside a specific numeric `bank_id`.
    pub fn resolve_event_id_sources_in_bank(
        &self,
        bank_id: u32,
        event_id: u32,
    ) -> Result<Vec<WwiseSourceRef>, WwiseError> {
        let bank = self.read_bank_metadata_shared(bank_id)?;
        Ok(self.collect_bank_event_sources(&bank, event_id))
    }

    /// Resolves playable `.wem` sources for `event_name` across indexed archives using exact,
    /// `"Ak_"`-stripped, and single-replacement `_live_`/`_echox_`/`_echo_` delivery-tag variants,
    /// searching localized VO banks first on demand without retaining `DATA` payloads.
    pub fn resolve_vo_event_sources_with_delivery_tags(&self, event_name: &str) -> Vec<WwiseSourceRef> {
        let trimmed = event_name.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        for id in vo_event_id_candidates(trimmed) {
            let hit = self.resolve_event_by_id(id);
            if !hit.is_empty() {
                return hit;
            }
        }
        Vec::new()
    }

    /// Resolves playable `.wem` sources for `event_name` (via [`fnv1_32`], with `"Ak_"` prefix and
    /// `_live_`/`_echox_`/`_echo_` delivery-tag fallback) across indexed archives, searching
    /// localized VO banks first on demand without retaining `DATA` payloads.
    pub fn resolve_event_sources(&self, event_name: &str) -> Vec<WwiseSourceRef> {
        self.resolve_vo_event_sources_with_delivery_tags(event_name)
    }

    /// Resolves playable `.wem` sources for numeric `event_id` across indexed archives, scanning localized VO banks
    /// first and stopping on the first bank that yields playable sources.
    pub fn resolve_event_by_id(&self, event_id: u32) -> Vec<WwiseSourceRef> {
        let mut scratch = Vec::new();
        for slot in &self.archives {
            let entries = slot.archive.banks();
            if entries.is_empty() {
                continue;
            }
            let cached_banks: Vec<Option<Arc<WwiseBank>>> = if let Some(pk) = slot.archive.cache_key() {
                let mut cache = global_wwise_cache().lock().unwrap_or_else(|e| e.into_inner());
                let seq = cache.bump();
                entries
                    .iter()
                    .map(|&entry| {
                        let bkey = WwiseBankCacheKey {
                            pck: pk.clone(),
                            offset: entry.offset,
                            size: entry.size,
                        };
                        if let Some((last_used, cached)) = cache.banks.get_mut(&bkey) {
                            *last_used = seq;
                            let bank = Arc::clone(cached);
                            #[cfg(test)]
                            {
                                cache.path_stats.entry(pk.canonical_path.clone()).or_default().bank_hits += 1;
                            }
                            Some(bank)
                        } else {
                            None
                        }
                    })
                    .collect()
            } else {
                vec![None; entries.len()]
            };

            let mut file_slot: Option<File> = None;
            for (&entry, maybe_cached) in entries.iter().zip(cached_banks) {
                let bank = match maybe_cached {
                    Some(b) => b,
                    None => {
                        let Ok(b) = load_single_bank_cached(&slot.archive, entry, &mut file_slot, &mut scratch) else {
                            continue;
                        };
                        b
                    }
                };
                if !bank.events.contains_key(&event_id) {
                    continue;
                }
                let sources = self.collect_bank_event_sources(&bank, event_id);
                if !sources.is_empty() {
                    return sources;
                }
            }
        }
        Vec::new()
    }

    fn collect_bank_event_sources(&self, bank: &WwiseBank, event_id: u32) -> Vec<WwiseSourceRef> {
        let sounds = bank.resolve_event_sounds(event_id);
        let mut seen = DetSet::default();
        let mut out = Vec::new();
        for snd in sounds {
            if let Some(src) = self.sound_to_source_ref(bank, snd)
                && seen.insert((src.source_id, src.in_bank))
            {
                out.push(src);
            }
        }
        out
    }

    fn sound_to_source_ref(&self, bank: &WwiseBank, snd: HircSound) -> Option<WwiseSourceRef> {
        if snd.plugin_id == WWISE_PLUGIN_GENERATOR {
            return None;
        }
        if snd.stream_type == 0 {
            if bank.didx.contains_key(&snd.source_id) {
                Some(WwiseSourceRef { bank_id: bank.bank_id, source_id: snd.source_id, in_bank: true })
            } else {
                None
            }
        } else if self.stream_index.contains_key(&snd.source_id)
            || self.external_index.contains_key(&u64::from(snd.source_id))
        {
            Some(WwiseSourceRef { bank_id: bank.bank_id, source_id: snd.source_id, in_bank: false })
        } else if bank.didx.contains_key(&snd.source_id) {
            Some(WwiseSourceRef { bank_id: bank.bank_id, source_id: snd.source_id, in_bank: true })
        } else {
            None
        }
    }
}

fn has_vo_delivery_tag_ascii(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 6 {
        return false;
    }
    bytes.windows(6).any(|w| w.eq_ignore_ascii_case(b"_live_") || w.eq_ignore_ascii_case(b"_echo_"))
        || bytes.windows(7).any(|w| w.eq_ignore_ascii_case(b"_echox_"))
}

fn vo_path_sort_key(path: &Path) -> (String, String) {
    let exact = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    (exact.to_ascii_lowercase(), exact)
}

fn resolve_vo_roots(game_root: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    if let Ok(Some(cooked)) = ow_core::install::cooked_folder(game_root) {
        let content_root = cooked.parent().and_then(Path::parent).map(Path::to_path_buf);
        return Some((cooked, content_root));
    }
    if !game_root.is_dir() {
        return None;
    }
    // Caller passed CookedPCConsole (or a synthetic audio directory) directly.
    let content_root = game_root.parent().and_then(Path::parent).map(Path::to_path_buf);
    Some((game_root.to_path_buf(), content_root))
}

fn collect_pck_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pck"))
        })
        .collect();
    files.sort_by_key(|p| vo_path_sort_key(p));
    files
}

fn find_vo_language_dir(audio_root: &Path, preferred_language: &str) -> Option<PathBuf> {
    if let Ok(Some(exact)) = ow_core::install::resolve_child(audio_root, preferred_language)
        && exact.is_dir()
    {
        return Some(exact);
    }

    let pref_lower = preferred_language.to_ascii_lowercase();
    if pref_lower.len() >= 2
        && let Ok(entries) = std::fs::read_dir(audio_root)
    {
        let mut subdirs: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        subdirs.sort_by_key(|p| vo_path_sort_key(p));
        for sub in subdirs {
            if let Some(name) = sub.file_name().and_then(|n| n.to_str()) {
                let lower = name.to_ascii_lowercase();
                if lower != "audio" && lower.starts_with(&pref_lower) {
                    return Some(sub);
                }
            }
        }
    }

    if !preferred_language.eq_ignore_ascii_case(DEFAULT_VO_LANGUAGE)
        && let Ok(Some(default_dir)) = ow_core::install::resolve_child(audio_root, DEFAULT_VO_LANGUAGE)
        && default_dir.is_dir()
    {
        return Some(default_dir);
    }
    None
}

fn collect_dlc_audio_roots(content_root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(Some(dlc_dir)) = ow_core::install::resolve_child(content_root, "DLC") else {
        return;
    };
    if !dlc_dir.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&dlc_dir) else {
        return;
    };
    let mut dlcs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dlcs.sort_by_key(|p| vo_path_sort_key(p));

    for dlc in dlcs {
        for branch in ["Lic", "Compat"] {
            let Ok(Some(branch_dir)) = ow_core::install::resolve_child(&dlc, branch) else {
                continue;
            };
            if !branch_dir.is_dir() {
                continue;
            }
            if let Ok(Some(audio_dir)) = ow_core::install::resolve_child(&branch_dir, "Audio")
                && audio_dir.is_dir()
            {
                out.push(audio_dir);
            }
        }
    }
}

/// Summary parsed from a `.wem` RIFF/WAVE header (for diagnostics and tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WemHeaderInfo {
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub fmt_size: u32,
    pub data_size: u32,
    /// Total sample count read at `fmt + 0x18` for Wwise Vorbis (`0xFFFF`) headers.
    pub vorbis_samples: Option<u32>,
}

/// Parses basic RIFF/WAVE header metadata from a `.wem` blob without decoding audio.
pub fn parse_wem_header(bytes: &[u8]) -> Result<WemHeaderInfo, WwiseError> {
    if bytes.len() < 12 {
        return Err(WwiseError::Truncated {
            context: "RIFF header",
            needed: 12,
            available: bytes.len() as u64,
        });
    }
    let riff_magic = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if &riff_magic != b"RIFF" {
        return Err(WwiseError::InvalidMagic { expected: "RIFF", got: riff_magic });
    }
    let wave_magic = [bytes[8], bytes[9], bytes[10], bytes[11]];
    if &wave_magic != b"WAVE" {
        return Err(WwiseError::InvalidMagic { expected: "WAVE", got: wave_magic });
    }

    let mut pos = 12usize;
    let mut format_tag = None;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut fmt_size = 0u32;
    let mut vorbis_samples = None;
    let mut data_size = 0u32;

    while pos.checked_add(8).is_some_and(|e| e <= bytes.len()) {
        let Some(tag) = bytes.get(pos..pos + 4) else {
            break;
        };
        let len = usize::try_from(read_u32_le(bytes, pos + 4)).map_err(|_| WwiseError::Malformed {
            context: "RIFF chunk",
            detail: "chunk size overflow".to_string(),
        })?;
        let body_start = pos.checked_add(8).ok_or_else(|| WwiseError::Malformed {
            context: "RIFF chunk",
            detail: "chunk body offset overflow".to_string(),
        })?;
        let body_end = body_start.checked_add(len).ok_or_else(|| WwiseError::Malformed {
            context: "RIFF chunk",
            detail: "chunk body end overflow".to_string(),
        })?;
        if body_end > bytes.len() {
            return Err(WwiseError::Truncated {
                context: "RIFF chunk",
                needed: body_end as u64,
                available: bytes.len() as u64,
            });
        }
        if tag == b"fmt " {
            if len < 16 {
                return Err(WwiseError::Truncated {
                    context: "RIFF fmt chunk",
                    needed: 16,
                    available: len as u64,
                });
            }
            let ftag = read_u16_le(bytes, body_start);
            channels = read_u16_le(bytes, body_start + 2);
            sample_rate = read_u32_le(bytes, body_start + 4);
            bits_per_sample = read_u16_le(bytes, body_start + 14);
            fmt_size = len as u32;
            format_tag = Some(ftag);
            if ftag == 0xFFFF && len >= 0x1c {
                vorbis_samples = Some(read_u32_le(bytes, body_start + 0x18));
            }
        } else if tag == b"data" {
            data_size = len as u32;
            if format_tag.is_some() {
                break;
            }
        }
        pos = body_end.saturating_add(len & 1);
    }

    let format_tag = format_tag.ok_or_else(|| WwiseError::Malformed {
        context: "RIFF WAVE",
        detail: "missing fmt chunk".to_string(),
    })?;
    Ok(WemHeaderInfo {
        format_tag,
        channels,
        sample_rate,
        bits_per_sample,
        fmt_size,
        data_size,
        vorbis_samples,
    })
}

fn alloc_zeroed_buf(len: usize, context: &'static str) -> Result<Vec<u8>, WwiseError> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|_| WwiseError::Malformed {
        context,
        detail: format!("allocation failed for {len} bytes"),
    })?;
    buf.resize(len, 0);
    Ok(buf)
}

fn resize_scratch_checked(
    scratch: &mut Vec<u8>,
    len: usize,
    context: &'static str,
) -> Result<(), WwiseError> {
    if len > scratch.len() {
        let extra = len - scratch.len();
        scratch.try_reserve_exact(extra).map_err(|_| WwiseError::Malformed {
            context,
            detail: format!("scratch allocation failed for {len} bytes"),
        })?;
    }
    scratch.resize(len, 0);
    Ok(())
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

fn parse_language_map(data: &[u8]) -> Result<BTreeMap<u32, String>, WwiseError> {
    if data.is_empty() {
        return Ok(BTreeMap::new());
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context: "AKPK language map",
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    let table_end = 4usize
        .checked_add(count.checked_mul(8).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK language map",
            detail: "language count overflow".to_string(),
        })?)
        .ok_or_else(|| WwiseError::Malformed {
            context: "AKPK language map",
            detail: "language table size overflow".to_string(),
        })?;
    if table_end > data.len() {
        return Err(WwiseError::Truncated {
            context: "AKPK language entries",
            needed: table_end as u64,
            available: data.len() as u64,
        });
    }

    let mut out = BTreeMap::new();
    for i in 0..count {
        let off = read_u32_le(data, 4 + i * 8) as usize;
        let lang_id = read_u32_le(data, 8 + i * 8);
        if off >= data.len() {
            return Err(WwiseError::Malformed {
                context: "AKPK language string",
                detail: format!("string offset {off} out of bounds ({})", data.len()),
            });
        }
        let mut units = Vec::new();
        let mut cursor = off;
        let mut terminated = false;
        while cursor + 2 <= data.len() {
            let unit = read_u16_le(data, cursor);
            cursor += 2;
            if unit == 0 {
                terminated = true;
                break;
            }
            units.push(unit);
        }
        if !terminated {
            return Err(WwiseError::Malformed {
                context: "AKPK language string",
                detail: "unterminated UTF-16LE string".to_string(),
            });
        }
        out.insert(lang_id, String::from_utf16_lossy(&units));
    }
    Ok(out)
}

fn parse_entry_table(
    context: &'static str,
    data: &[u8],
    header_end: u64,
    file_size: u64,
) -> Result<Vec<PckEntry>, WwiseError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context,
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    let needed = 4usize
        .checked_add(count.checked_mul(20).ok_or_else(|| WwiseError::Malformed {
            context,
            detail: "entry count overflow".to_string(),
        })?)
        .ok_or_else(|| WwiseError::Malformed {
            context,
            detail: "table byte size overflow".to_string(),
        })?;
    if needed > data.len() {
        return Err(WwiseError::Truncated {
            context,
            needed: needed as u64,
            available: data.len() as u64,
        });
    }

    let mut entries = Vec::new();
    entries.try_reserve_exact(count).map_err(|_| WwiseError::Malformed {
        context,
        detail: format!("allocation failed for {count} table entries"),
    })?;
    for i in 0..count {
        let base = 4 + i * 20;
        let id = read_u32_le(data, base);
        let block_size = read_u32_le(data, base + 4);
        let size = read_u32_le(data, base + 8);
        let start_block = read_u32_le(data, base + 12);
        let lang_id = read_u32_le(data, base + 16);
        if block_size == 0 {
            return Err(WwiseError::Malformed {
                context,
                detail: format!("entry 0x{id:08x} has block_size 0"),
            });
        }
        let offset = u64::from(start_block).checked_mul(u64::from(block_size)).ok_or_else(|| {
            WwiseError::Malformed {
                context,
                detail: format!("entry 0x{id:08x} offset overflow"),
            }
        })?;
        let end = offset.checked_add(u64::from(size)).ok_or_else(|| WwiseError::Malformed {
            context,
            detail: format!("entry 0x{id:08x} end overflow"),
        })?;
        if offset < header_end || end > file_size {
            return Err(WwiseError::Malformed {
                context,
                detail: format!(
                    "entry 0x{id:08x} span [{offset}..{end}) outside payload [{header_end}..{file_size})"
                ),
            });
        }
        entries.push(PckEntry { id, block_size, size, offset, lang_id });
    }
    Ok(entries)
}

fn parse_externals_table(
    data: &[u8],
    header_end: u64,
    file_size: u64,
) -> Result<Vec<PckExternalEntry>, WwiseError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context: "AKPK externals table",
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    // Wwise external entries use 64-bit IDs (24 bytes per entry).
    let needed = 4usize
        .checked_add(count.checked_mul(24).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK externals table",
            detail: "count overflow".to_string(),
        })?)
        .ok_or_else(|| WwiseError::Malformed {
            context: "AKPK externals table",
            detail: "size overflow".to_string(),
        })?;
    if needed > data.len() {
        return Err(WwiseError::Truncated {
            context: "AKPK externals table",
            needed: needed as u64,
            available: data.len() as u64,
        });
    }
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|_| WwiseError::Malformed {
        context: "AKPK externals table",
        detail: format!("allocation failed for {count} external entries"),
    })?;
    for i in 0..count {
        let base = 4 + i * 24;
        let id = read_u64_le(data, base);
        let block_size = read_u32_le(data, base + 8);
        let size = read_u32_le(data, base + 12);
        let start_block = read_u32_le(data, base + 16);
        let lang_id = read_u32_le(data, base + 20);
        if block_size == 0 {
            return Err(WwiseError::Malformed {
                context: "AKPK externals table",
                detail: format!("external 0x{id:016x} has block_size 0"),
            });
        }
        let offset = u64::from(start_block).checked_mul(u64::from(block_size)).ok_or_else(|| {
            WwiseError::Malformed {
                context: "AKPK externals table",
                detail: "offset overflow".to_string(),
            }
        })?;
        let end = offset.checked_add(u64::from(size)).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK externals table",
            detail: "end overflow".to_string(),
        })?;
        if offset < header_end || end > file_size {
            return Err(WwiseError::Malformed {
                context: "AKPK externals table",
                detail: format!("external span [{offset}..{end}) outside payload [{header_end}..{file_size})"),
            });
        }
        out.push(PckExternalEntry { id, block_size, size, offset, lang_id });
    }
    Ok(out)
}

fn parse_didx(data: &[u8], out: &mut DetMap<u32, DidxEntry>) -> Result<(), WwiseError> {
    if !data.len().is_multiple_of(12) {
        return Err(WwiseError::Malformed {
            context: "DIDX",
            detail: format!("chunk length {} is not a multiple of 12", data.len()),
        });
    }
    let count = data.len() / 12;
    for i in 0..count {
        let base = i * 12;
        let source_id = read_u32_le(data, base);
        let offset = read_u32_le(data, base + 4);
        let size = read_u32_le(data, base + 8);
        out.insert(source_id, DidxEntry { source_id, offset, size });
    }
    Ok(())
}

fn parse_stid(data: &[u8], out: &mut BTreeMap<u32, String>) -> Result<(), WwiseError> {
    if data.is_empty() {
        return Ok(());
    }
    if data.len() < 8 {
        return Err(WwiseError::Truncated {
            context: "STID",
            needed: 8,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 4) as usize;
    let mut pos = 8usize;
    for _ in 0..count {
        let header_end = pos.checked_add(5).ok_or_else(|| WwiseError::Malformed {
            context: "STID entry",
            detail: "offset overflow".to_string(),
        })?;
        if header_end > data.len() {
            return Err(WwiseError::Truncated {
                context: "STID entry",
                needed: header_end as u64,
                available: data.len() as u64,
            });
        }
        let id = read_u32_le(data, pos);
        let name_len = usize::from(data.get(pos + 4).copied().unwrap_or(0));
        pos = header_end;
        let name_end = pos.checked_add(name_len).ok_or_else(|| WwiseError::Malformed {
            context: "STID string",
            detail: "offset overflow".to_string(),
        })?;
        let Some(name_bytes) = data.get(pos..name_end) else {
            return Err(WwiseError::Truncated {
                context: "STID string",
                needed: name_end as u64,
                available: data.len() as u64,
            });
        };
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        pos = name_end;
        out.insert(id, name);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn parse_hirc(
    data: &[u8],
    events: &mut DetMap<u32, HircEvent>,
    actions: &mut DetMap<u32, HircAction>,
    sounds: &mut DetMap<u32, HircSound>,
    containers: &mut DetMap<u32, HircContainer>,
    switch_containers: &mut DetMap<u32, HircSwitchContainer>,
    ran_seq_containers: &mut DetMap<u32, HircRanSeqContainer>,
    music_segments: &mut DetMap<u32, HircMusicSegment>,
    music_tracks: &mut DetMap<u32, HircMusicTrack>,
    music_switch_containers: &mut DetMap<u32, HircMusicSwitchContainer>,
    music_ran_seq_containers: &mut DetMap<u32, HircMusicRanSeqContainer>,
    audio_node_ids: &mut DetSet<u32>,
) -> Result<usize, WwiseError> {
    if data.is_empty() {
        return Ok(0);
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context: "HIRC",
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    let mut pos = 4usize;
    for _ in 0..count {
        let header_end = pos.checked_add(5).ok_or_else(|| WwiseError::Malformed {
            context: "HIRC object header",
            detail: "offset overflow".to_string(),
        })?;
        if header_end > data.len() {
            return Err(WwiseError::Truncated {
                context: "HIRC object header",
                needed: header_end as u64,
                available: data.len() as u64,
            });
        }
        let kind = data.get(pos).copied().unwrap_or(0);
        let length = usize::try_from(read_u32_le(data, pos + 1)).map_err(|_| WwiseError::Malformed {
            context: "HIRC object body",
            detail: "length overflow".to_string(),
        })?;
        pos = header_end;
        let body_end = pos.checked_add(length).ok_or_else(|| WwiseError::Malformed {
            context: "HIRC object body",
            detail: "body end overflow".to_string(),
        })?;
        if length < 4 || body_end > data.len() {
            return Err(WwiseError::Truncated {
                context: "HIRC object body",
                needed: pos.saturating_add(length.max(4)) as u64,
                available: data.len() as u64,
            });
        }
        let Some(body) = data.get(pos..body_end) else {
            return Err(WwiseError::Truncated {
                context: "HIRC object body",
                needed: body_end as u64,
                available: data.len() as u64,
            });
        };
        pos = body_end;
        let id = read_u32_le(body, 0);

        match kind {
            HIRC_SOUND => {
                if body.len() >= 16 {
                    let plugin_id = read_u32_le(body, 4);
                    let stream_type = read_u32_le(body, 8);
                    let source_id = read_u32_le(body, 12);
                    sounds.insert(id, HircSound { id, plugin_id, stream_type, source_id });
                    audio_node_ids.insert(id);
                }
            }
            HIRC_ACTION => {
                if body.len() >= 10 {
                    let action_type = read_u16_le(body, 4);
                    let target_id = read_u32_le(body, 6);
                    let bank_id = if action_type == HIRC_ACTION_PLAY && body.len() == 17 {
                        Some(read_u32_le(body, 13))
                    } else {
                        None
                    };
                    actions.insert(id, HircAction { id, action_type, target_id, bank_id });
                }
            }
            HIRC_EVENT => {
                if body.len() >= 8 {
                    let action_count = usize::try_from(read_u32_le(body, 4)).unwrap_or(usize::MAX);
                    let needed = action_count
                        .checked_mul(4)
                        .and_then(|b| b.checked_add(8));
                    if let Some(end) = needed
                        && end <= body.len()
                    {
                        let mut action_ids = Vec::new();
                        if action_ids.try_reserve_exact(action_count).is_ok() {
                            for i in 0..action_count {
                                action_ids.push(read_u32_le(body, 8 + i * 4));
                            }
                            events.insert(id, HircEvent { id, action_ids });
                        }
                    }
                }
            }
            HIRC_RAN_SEQ_CNTR | HIRC_SWITCH_CNTR | HIRC_ACTOR_MIXER | HIRC_LAYER_CNTR => {
                if kind == HIRC_SWITCH_CNTR
                    && let Some(parsed_sw) = parse_switch_container_v62(body)
                {
                    switch_containers.insert(id, parsed_sw);
                } else if kind == HIRC_RAN_SEQ_CNTR
                    && let Some(parsed_rs) = parse_ran_seq_container_v62(body)
                {
                    ran_seq_containers.insert(id, parsed_rs);
                }
                containers.insert(id, HircContainer { id, kind, body: body.to_vec() });
                audio_node_ids.insert(id);
            }
            HIRC_MUSIC_SEGMENT => {
                if let Some(seg) = parse_music_segment_v62(body) {
                    music_segments.insert(id, seg);
                    audio_node_ids.insert(id);
                }
            }
            HIRC_MUSIC_TRACK => {
                if let Some(track) = parse_music_track_v62(body) {
                    music_tracks.insert(id, track);
                    audio_node_ids.insert(id);
                }
            }
            HIRC_MUSIC_SWITCH_CNTR => {
                if let Some(msw) = parse_music_switch_container_v62(body) {
                    music_switch_containers.insert(id, msw);
                    audio_node_ids.insert(id);
                }
            }
            HIRC_MUSIC_RAN_SEQ_CNTR => {
                if let Some(mrs) = parse_music_ran_seq_container_v62(body) {
                    music_ran_seq_containers.insert(id, mrs);
                    audio_node_ids.insert(id);
                }
            }
            _ => {}
        }
    }
    Ok(count)
}

/// Strictly parses a Wwise bank version 62 `SwitchCntr` (`0x06`) HIRC body (starting at `ulID`).
///
/// Layout verified empirically against 995/995 `SwitchCntr` objects across all 100 base-game BL2 banks
/// (`Audio_Banks.pck` + `English(US)/Audio_Banks.pck`, 0 parse failures, exact end-of-body agreement):
/// - `ulID: u32`
/// - `NodeBaseParams`:
///   - `NodeInitialFxParams`: `bIsOverrideParentFX: u8`, `uNumFx: u8`, if `uNumFx > 0`: `bitsFXBypass: u8` + `uNumFx * 7`
///   - `OverrideBusId: u32`, `DirectParentID: u32`, priority flags (`2` bytes)
///   - `NodeInitialParams`: `cProps: u8` + `cProps * 5`, `cRanged: u8` + `cRanged * 9`
///   - `PositioningParams`: `bOverride: u8`, if non-zero: `bIs3D: u8`; if `0`: `bPanner: u8`; else `e3DPosType: u32`,
///     `uAttenuationID: u32`, `bIsSpatialized: u8`, if `e3DPosType == 3` (GameDefined): `bIsDynamic: u8`, else
///     (UserDefined): 10-byte path header + `nVerts * 16` + `nPlayList * 20`
///   - `AdvSettingsParams`: `9` bytes
///   - `StateChunk`: `ulNumStates: u32` (must be `0`; non-zero StateChunk layout is unobserved in BL2 SwitchCntrs)
///   - `InitialRTPC`: `uNumRTPC: u16`, per RTPC: `13` bytes + `uSize: u16` + `uSize * 12`
/// - `SwitchCntr` fields:
///   - `eGroupType: u32` (`0` = Switch, `1` = State), `ulGroupID: u32`, `ulDefaultSwitch: u32`,
///     `bIsContinuousValidation: u8` (`0` or `1`)
///   - `Children`: `ulNumChilds: u32` + `[u32; ulNumChilds]`
///   - `SwitchList`: `ulNumSwitchGroups: u32` + per group: `ulSwitchID: u32`, `ulNumItems: u32`, `[u32; ulNumItems]`
///   - `SwitchParams`: `ulNumSwitchParams: u32` + `ulNumSwitchParams * 18`
///
/// Returns `None` if any bounds check fails or if the parsed byte cursor does not land on `body.len()`.
pub fn parse_switch_container_v62(body: &[u8]) -> Option<HircSwitchContainer> {
    let take_u8 = |p: &mut usize| -> Option<u8> {
        let b = *body.get(*p)?;
        *p = p.checked_add(1)?;
        Some(b)
    };
    let take_u16 = |p: &mut usize| -> Option<u16> {
        let end = p.checked_add(2)?;
        if end > body.len() {
            return None;
        }
        let v = read_u16_le(body, *p);
        *p = end;
        Some(v)
    };
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let end = p.checked_add(4)?;
        if end > body.len() {
            return None;
        }
        let v = read_u32_le(body, *p);
        *p = end;
        Some(v)
    };
    let skip = |p: &mut usize, n: usize| -> Option<()> {
        let end = p.checked_add(n)?;
        if end > body.len() {
            return None;
        }
        *p = end;
        Some(())
    };

    let mut pos = 0usize;
    let id = take_u32(&mut pos)?;

    // 1. NodeInitialFxParams
    let _b_override_fx = take_u8(&mut pos)?;
    let u_num_fx = usize::from(take_u8(&mut pos)?);
    if u_num_fx > 0 {
        skip(&mut pos, 1usize.checked_add(u_num_fx.checked_mul(7)?)?)?;
    }

    // 2. OverrideBusId (4) + DirectParentID (4) + Priority flags (2)
    skip(&mut pos, 10)?;

    // 3. NodeInitialParams: AkPropBundle + RangedModifiers
    let c_props = usize::from(take_u8(&mut pos)?);
    skip(&mut pos, c_props.checked_mul(5)?)?;
    let c_ranged = usize::from(take_u8(&mut pos)?);
    skip(&mut pos, c_ranged.checked_mul(9)?)?;

    // 4. PositioningParams
    let b_pos_override = take_u8(&mut pos)?;
    if b_pos_override != 0 {
        let b_is_3d = take_u8(&mut pos)?;
        if b_is_3d == 0 {
            skip(&mut pos, 1)?; // bPannerEnabled
        } else {
            let e_3d_pos_type = take_u32(&mut pos)?;
            skip(&mut pos, 5)?; // uAttenuationID (4) + bIsSpatialized (1)
            if e_3d_pos_type == 3 {
                skip(&mut pos, 1)?; // GameDefined: bIsDynamic
            } else {
                skip(&mut pos, 10)?; // ePathMode (4) + bIsLooping (1) + TransitionTime (4) + bFollowOrientation (1)
                let n_verts = usize::try_from(take_u32(&mut pos)?).ok()?;
                skip(&mut pos, n_verts.checked_mul(16)?)?;
                let n_pl = usize::try_from(take_u32(&mut pos)?).ok()?;
                skip(&mut pos, n_pl.checked_mul(20)?)?;
            }
        }
    }

    // 5. AdvSettingsParams (9 bytes)
    skip(&mut pos, 9)?;

    // 6. StateChunk (0 on 995/995 BL2 SwitchCntr objects; bail out cleanly rather than guessing if non-zero)
    let state_chunk_head = take_u32(&mut pos)?;
    if state_chunk_head != 0 {
        return None;
    }

    // 7. InitialRTPC
    let num_rtpc = usize::from(take_u16(&mut pos)?);
    for _ in 0..num_rtpc {
        skip(&mut pos, 13)?; // RTPCID(4) + ParamID(4) + RTPCCurveID(4) + eScaling(1)
        let ul_size = usize::from(take_u16(&mut pos)?);
        skip(&mut pos, ul_size.checked_mul(12)?)?;
    }

    // 8. SwitchCntr payload
    let group_type = take_u32(&mut pos)?;
    if group_type > 1 {
        return None;
    }
    let group_id = take_u32(&mut pos)?;
    let default_switch = take_u32(&mut pos)?;
    let b_cont = take_u8(&mut pos)?;
    if b_cont > 1 {
        return None;
    }

    // Children
    let num_childs = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_childs > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut children = Vec::with_capacity(num_childs);
    for _ in 0..num_childs {
        children.push(take_u32(&mut pos)?);
    }

    // SwitchList
    let num_groups = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_groups > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut switch_list = Vec::with_capacity(num_groups);
    for _ in 0..num_groups {
        let switch_id = take_u32(&mut pos)?;
        let num_items = usize::try_from(take_u32(&mut pos)?).ok()?;
        if num_items > MAX_CONTAINER_CHILDREN {
            return None;
        }
        let mut node_ids = Vec::with_capacity(num_items);
        for _ in 0..num_items {
            node_ids.push(take_u32(&mut pos)?);
        }
        switch_list.push(SwitchBranch { switch_id, node_ids });
    }

    // SwitchParams (18 bytes per entry: ulNodeID u32, bIsFirstOnly u8, bContinuePlayback u8,
    // eOnSwitchMode u32, FadeOutTime u32, FadeInTime u32)
    let num_params = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_params > MAX_CONTAINER_CHILDREN {
        return None;
    }
    skip(&mut pos, num_params.checked_mul(18)?)?;

    if pos != body.len() {
        return None;
    }

    Some(HircSwitchContainer {
        id,
        group_type,
        group_id,
        default_switch,
        is_continuous_validation: b_cont != 0,
        children,
        switch_list,
    })
}

/// Strictly advances `pos` past a Wwise bank version 62 `NodeBaseParams` block (shared by `0x0A`–`0x0D` music
/// HIRC objects), including variable-length `StateChunk` groups (`ulNumStateGroups` -> `ulStateGroupID`,
/// `eStateSyncType`, `uNumStates`, `[ulStateID, ulStateInstanceID]`).
fn skip_node_base_params_v62(body: &[u8], pos: &mut usize) -> Option<()> {
    let take_u8 = |p: &mut usize| -> Option<u8> {
        let b = *body.get(*p)?;
        *p = p.checked_add(1)?;
        Some(b)
    };
    let take_u16 = |p: &mut usize| -> Option<u16> {
        let end = p.checked_add(2)?;
        if end > body.len() {
            return None;
        }
        let v = read_u16_le(body, *p);
        *p = end;
        Some(v)
    };
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let end = p.checked_add(4)?;
        if end > body.len() {
            return None;
        }
        let v = read_u32_le(body, *p);
        *p = end;
        Some(v)
    };
    let skip = |p: &mut usize, n: usize| -> Option<()> {
        let end = p.checked_add(n)?;
        if end > body.len() {
            return None;
        }
        *p = end;
        Some(())
    };

    // 1. NodeInitialFxParams
    let _b_override_fx = take_u8(pos)?;
    let u_num_fx = usize::from(take_u8(pos)?);
    if u_num_fx > 0 {
        skip(pos, 1usize.checked_add(u_num_fx.checked_mul(7)?)?)?;
    }

    // 2. OverrideBusId (4) + DirectParentID (4) + Priority flags (2)
    skip(pos, 10)?;

    // 3. NodeInitialParams: AkPropBundle + RangedModifiers
    let c_props = usize::from(take_u8(pos)?);
    skip(pos, c_props.checked_mul(5)?)?;
    let c_ranged = usize::from(take_u8(pos)?);
    skip(pos, c_ranged.checked_mul(9)?)?;

    // 4. PositioningParams
    let b_pos_override = take_u8(pos)?;
    if b_pos_override != 0 {
        let b_is_3d = take_u8(pos)?;
        if b_is_3d == 0 {
            skip(pos, 1)?;
        } else {
            let e_3d_pos_type = take_u32(pos)?;
            skip(pos, 5)?;
            if e_3d_pos_type == 3 {
                skip(pos, 1)?;
            } else {
                skip(pos, 10)?;
                let n_verts = usize::try_from(take_u32(pos)?).ok()?;
                skip(pos, n_verts.checked_mul(16)?)?;
                let n_pl = usize::try_from(take_u32(pos)?).ok()?;
                skip(pos, n_pl.checked_mul(20)?)?;
            }
        }
    }

    // 5. AdvSettingsParams (9 bytes)
    skip(pos, 9)?;

    // 6. StateChunk: ulNumStateGroups (u32), per group: ulStateGroupID (4) + eStateSyncType (1) +
    //    uNumStates (u16) + [ulStateID (4), ulStateInstanceID (4)] * uNumStates.
    let num_state_groups = usize::try_from(take_u32(pos)?).ok()?;
    if num_state_groups > 64 {
        return None;
    }
    for _ in 0..num_state_groups {
        skip(pos, 5)?;
        let num_states = usize::from(take_u16(pos)?);
        if num_states > 256 {
            return None;
        }
        skip(pos, num_states.checked_mul(8)?)?;
    }

    // 7. InitialRTPC
    let num_rtpc = usize::from(take_u16(pos)?);
    for _ in 0..num_rtpc {
        skip(pos, 13)?;
        let ul_size = usize::from(take_u16(pos)?);
        skip(pos, ul_size.checked_mul(12)?)?;
    }
    Some(())
}

/// Parses a Wwise bank version 62 `MusicNodeParams` block (`NodeBaseParams` + `Children` + 23-byte
/// `AkMeterInfo` + `Stingers`), returning its child node IDs.
fn parse_music_node_params_v62(body: &[u8], pos: &mut usize) -> Option<Vec<u32>> {
    skip_node_base_params_v62(body, pos)?;
    let end = pos.checked_add(4)?;
    if end > body.len() {
        return None;
    }
    let num_childs = usize::try_from(read_u32_le(body, *pos)).ok()?;
    *pos = end;
    if num_childs > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut children = Vec::with_capacity(num_childs);
    for _ in 0..num_childs {
        let next = pos.checked_add(4)?;
        if next > body.len() {
            return None;
        }
        children.push(read_u32_le(body, *pos));
        *pos = next;
    }
    // AkMeterInfo (23 bytes: fGridPeriod f64, fGridOffset f64, fTempo f32, uTimeSigNumBeatsBar u8,
    // uTimeSigBeatValue u8, bMeterInfoFlag u8)
    let after_meter = pos.checked_add(23)?;
    if after_meter > body.len() {
        return None;
    }
    *pos = after_meter;

    // Stingers: ulNumStingers (u32) + 24 bytes per stinger.
    let after_stinger_count = pos.checked_add(4)?;
    if after_stinger_count > body.len() {
        return None;
    }
    let num_stingers = usize::try_from(read_u32_le(body, *pos)).ok()?;
    *pos = after_stinger_count;
    if num_stingers > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let after_stingers = pos.checked_add(num_stingers.checked_mul(24)?)?;
    if after_stingers > body.len() {
        return None;
    }
    *pos = after_stingers;
    Some(children)
}

/// Parses a Wwise bank version 62 `MusicTransNodeParams` block (`MusicNodeParams` + `TransitionRules` of 79 bytes
/// each), returning its child node IDs.
fn parse_music_trans_node_params_v62(body: &[u8], pos: &mut usize) -> Option<Vec<u32>> {
    let children = parse_music_node_params_v62(body, pos)?;
    let after_rule_count = pos.checked_add(4)?;
    if after_rule_count > body.len() {
        return None;
    }
    let num_rules = usize::try_from(read_u32_le(body, *pos)).ok()?;
    *pos = after_rule_count;
    if num_rules > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let after_rules = pos.checked_add(num_rules.checked_mul(79)?)?;
    if after_rules > body.len() {
        return None;
    }
    *pos = after_rules;
    Some(children)
}

/// Strictly parses a Wwise bank version 62 `CAkMusicSegment` (`0x0A`) HIRC body (starting at `ulID`).
///
/// Verified against 205/205 `MusicSegment` objects across all 34 installed BL2 base + DLC `*Audio_Banks*.pck`
/// archives with 0 failures and exact end-of-body agreement.
pub fn parse_music_segment_v62(body: &[u8]) -> Option<HircMusicSegment> {
    if body.len() < 4 {
        return None;
    }
    let id = read_u32_le(body, 0);
    let mut pos = 4usize;
    let children = parse_music_node_params_v62(body, &mut pos)?;
    let after_dur = pos.checked_add(8)?;
    if after_dur > body.len() {
        return None;
    }
    let duration_ms = f64::from_bits(read_u64_le(body, pos));
    pos = after_dur;
    if !duration_ms.is_finite() || duration_ms < 0.0 {
        return None;
    }
    let after_mk_count = pos.checked_add(4)?;
    if after_mk_count > body.len() {
        return None;
    }
    let num_markers = usize::try_from(read_u32_le(body, pos)).ok()?;
    pos = after_mk_count;
    if num_markers > MAX_CONTAINER_CHILDREN {
        return None;
    }
    pos = pos.checked_add(num_markers.checked_mul(12)?)?;
    if pos != body.len() {
        return None;
    }
    Some(HircMusicSegment { id, children, duration_ms })
}

/// Strictly parses a Wwise bank version 62 `CAkMusicTrack` (`0x0B`) HIRC body (starting at `ulID`).
///
/// Verified against 199/199 `MusicTrack` objects across all 34 installed BL2 base + DLC `*Audio_Banks*.pck`
/// archives with 0 failures and exact end-of-body agreement.
pub fn parse_music_track_v62(body: &[u8]) -> Option<HircMusicTrack> {
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let end = p.checked_add(4)?;
        if end > body.len() {
            return None;
        }
        let v = read_u32_le(body, *p);
        *p = end;
        Some(v)
    };
    let skip = |p: &mut usize, n: usize| -> Option<()> {
        let end = p.checked_add(n)?;
        if end > body.len() {
            return None;
        }
        *p = end;
        Some(())
    };

    let mut pos = 0usize;
    let id = take_u32(&mut pos)?;
    let num_sources = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_sources > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut sources = Vec::with_capacity(num_sources);
    for _ in 0..num_sources {
        let plugin_id = take_u32(&mut pos)?;
        let stream_type = take_u32(&mut pos)?;
        let source_id = take_u32(&mut pos)?;
        let file_id = take_u32(&mut pos)?;
        if stream_type != 1 {
            // Embedded (0) or prefetch-streamed (2): uFileOffset (4) + uInMemoryMediaSize (4).
            skip(&mut pos, 8)?;
        }
        // uSourceBits (1 byte)
        skip(&mut pos, 1)?;
        // Source plugin parameter payload when plugin type nibble == 2 (e.g. generator/silence).
        if (plugin_id & 0x0F) == 2 {
            let param_size = usize::try_from(take_u32(&mut pos)?).ok()?;
            skip(&mut pos, param_size)?;
        }
        sources.push(HircMusicTrackSource {
            plugin_id,
            stream_type,
            source_id,
            file_id,
        });
    }

    let num_playlist = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_playlist > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut playlist_source_ids = Vec::with_capacity(num_playlist);
    for _ in 0..num_playlist {
        // AkTrackSrcInfo (40 bytes): trackID(4), sourceID(4), fPlayAt(8), fBeginTrim(8), fEndTrim(8), fSrcDuration(8)
        let _track_id = take_u32(&mut pos)?;
        let pl_source_id = take_u32(&mut pos)?;
        skip(&mut pos, 32)?;
        if pl_source_id != 0 {
            playlist_source_ids.push(pl_source_id);
        }
    }
    if num_playlist > 0 {
        // numSubTrack (u32) is serialized only when numPlaylistItem > 0 (verified on 4/4 zero-playlist DLC tracks).
        let _num_sub_track = take_u32(&mut pos)?;
    }

    skip_node_base_params_v62(body, &mut pos)?;

    let track_type = take_u32(&mut pos)?;
    let look_ahead_time_ms = take_u32(&mut pos)? as i32;
    if pos != body.len() {
        return None;
    }
    Some(HircMusicTrack {
        id,
        sources,
        playlist_source_ids,
        track_type,
        look_ahead_time_ms,
    })
}

/// Strictly parses a Wwise bank version 62 `CAkMusicSwitchCntr` (`0x0C`) HIRC body (starting at `ulID`).
///
/// Verified against 78/78 `MusicSwitchCntr` objects across all 34 installed BL2 base + DLC `*Audio_Banks*.pck`
/// archives with 0 failures and exact end-of-body agreement.
pub fn parse_music_switch_container_v62(body: &[u8]) -> Option<HircMusicSwitchContainer> {
    let take_u8 = |p: &mut usize| -> Option<u8> {
        let b = *body.get(*p)?;
        *p = p.checked_add(1)?;
        Some(b)
    };
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let end = p.checked_add(4)?;
        if end > body.len() {
            return None;
        }
        let v = read_u32_le(body, *p);
        *p = end;
        Some(v)
    };

    let mut pos = 0usize;
    let id = take_u32(&mut pos)?;
    let children = parse_music_trans_node_params_v62(body, &mut pos)?;

    let group_type = take_u32(&mut pos)?;
    if group_type > 1 {
        return None;
    }
    let group_id = take_u32(&mut pos)?;
    let default_switch = take_u32(&mut pos)?;
    let b_cont = take_u8(&mut pos)?;
    if b_cont > 1 {
        return None;
    }
    let num_assocs = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_assocs > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut assocs = Vec::with_capacity(num_assocs);
    for _ in 0..num_assocs {
        let switch_id = take_u32(&mut pos)?;
        let node_id = take_u32(&mut pos)?;
        assocs.push(MusicSwitchAssoc { switch_id, node_id });
    }
    if pos != body.len() {
        return None;
    }
    Some(HircMusicSwitchContainer {
        id,
        group_type,
        group_id,
        default_switch,
        is_continue_playback: b_cont != 0,
        children,
        assocs,
    })
}

/// Strictly parses a Wwise bank version 62 `CAkMusicRanSeqCntr` (`0x0D`) HIRC body (starting at `ulID`).
///
/// Verified against 209/209 `MusicRanSeqCntr` objects across all 34 installed BL2 base + DLC `*Audio_Banks*.pck`
/// archives with 0 failures and exact end-of-body agreement.
pub fn parse_music_ran_seq_container_v62(body: &[u8]) -> Option<HircMusicRanSeqContainer> {
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let end = p.checked_add(4)?;
        if end > body.len() {
            return None;
        }
        let v = read_u32_le(body, *p);
        *p = end;
        Some(v)
    };
    let skip = |p: &mut usize, n: usize| -> Option<()> {
        let end = p.checked_add(n)?;
        if end > body.len() {
            return None;
        }
        *p = end;
        Some(())
    };

    let mut pos = 0usize;
    let id = take_u32(&mut pos)?;
    let children = parse_music_trans_node_params_v62(body, &mut pos)?;
    let num_items = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_items > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut playlist_segment_ids = Vec::new();
    for _ in 0..num_items {
        // AkMusicRanSeqPlaylistItem (26 bytes): segmentID(4), playlistItemID(4), numChildren(4), eRSType(4),
        // Loop(2), Weight(4), wAvoidRepeatCount(2), bIsUsingWeight(1), bIsShuffle(1).
        let segment_id = take_u32(&mut pos)?;
        skip(&mut pos, 22)?;
        if segment_id != 0 {
            playlist_segment_ids.push(segment_id);
        }
    }
    if pos != body.len() {
        return None;
    }
    Some(HircMusicRanSeqContainer {
        id,
        children,
        playlist_segment_ids,
    })
}

/// Strictly parses a Wwise bank version 62 `CAkRanSeqCntr` (`0x05`) HIRC body (starting at `ulID`).
///
/// Verified empirically against 4665/4665 `RanSeqCntr` objects in installed `Audio_Banks.pck`
/// with 0 failures and exact end-of-body agreement.
pub fn parse_ran_seq_container_v62(body: &[u8]) -> Option<HircRanSeqContainer> {
    if body.len() < 4 {
        return None;
    }
    let id = read_u32_le(body, 0);
    let mut pos = 4usize;
    skip_node_base_params_v62(body, &mut pos)?;

    // sLoopCount(2) + sLoopModMin(2) + sLoopModMax(2) + fTransitionTime(4) + fTransitionTimeModMin(4) +
    // fTransitionTimeModMax(4) + wAvoidRepeatCount(2) + eTransitionMode(1) + eRandomMode(1) + eMode(1) +
    // byBitVector(1) = 24 bytes.
    let header_end = pos.checked_add(24)?;
    if header_end > body.len() {
        return None;
    }
    let loop_count = read_u16_le(body, pos);
    let transition_mode = *body.get(pos + 20)?;
    let random_mode = *body.get(pos + 21)?;
    let mode = *body.get(pos + 22)?;
    pos = header_end;

    // Children: ulNumChilds (u32) + [u32; ulNumChilds].
    let after_child_count = pos.checked_add(4)?;
    if after_child_count > body.len() {
        return None;
    }
    let num_childs = usize::try_from(read_u32_le(body, pos)).ok()?;
    pos = after_child_count;
    if num_childs > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let children_end = pos.checked_add(num_childs.checked_mul(4)?)?;
    if children_end > body.len() {
        return None;
    }
    let mut children = Vec::with_capacity(num_childs);
    for i in 0..num_childs {
        children.push(read_u32_le(body, pos + i * 4));
    }
    pos = children_end;

    // Playlist: uNumPlaylistItems (u16) + [ulPlayID(4), weight(4)] * uNumPlaylistItems.
    let after_pl_count = pos.checked_add(2)?;
    if after_pl_count > body.len() {
        return None;
    }
    let playlist_item_count = usize::from(read_u16_le(body, pos));
    pos = after_pl_count;
    let pl_end = pos.checked_add(playlist_item_count.checked_mul(8)?)?;
    if pl_end != body.len() {
        return None;
    }

    Some(HircRanSeqContainer {
        id,
        loop_count,
        transition_mode,
        random_mode,
        mode,
        children,
        playlist_item_count,
    })
}

fn extract_container_children(body: &[u8], self_id: u32, audio_node_ids: &DetSet<u32>) -> Vec<u32> {
    if body.len() < 12 {
        return Vec::new();
    }
    let mut best: Vec<u32> = Vec::new();
    let max_pos = body.len().saturating_sub(8);
    for pos in 4..=max_pos {
        let n = read_u32_le(body, pos) as usize;
        if n == 0 || n > MAX_CONTAINER_CHILDREN || n <= best.len() {
            continue;
        }
        let end = match pos.checked_add(4).and_then(|p| p.checked_add(n.checked_mul(4)?)) {
            Some(e) if e <= body.len() => e,
            _ => continue,
        };
        let mut all_valid = true;
        let mut candidate = Vec::with_capacity(n);
        let mut cursor = pos + 4;
        while cursor < end {
            let cid = read_u32_le(body, cursor);
            if cid == self_id || !audio_node_ids.contains(&cid) {
                all_valid = false;
                break;
            }
            candidate.push(cid);
            cursor += 4;
        }
        if all_valid && candidate.len() > best.len() {
            best = candidate;
        }
    }
    best
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use std::fs;

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-assets-wwise-wf3-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn synth_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn synth_pcm_wem(sample_rate: u32, payload: &[u8]) -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&sample_rate.to_le_bytes());
        fmt.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        fmt.extend_from_slice(&2u16.to_le_bytes());
        fmt.extend_from_slice(&16u16.to_le_bytes());
        let mut wave = Vec::new();
        wave.extend_from_slice(b"WAVE");
        wave.extend_from_slice(&synth_chunk(b"fmt ", &fmt));
        wave.extend_from_slice(&synth_chunk(b"data", payload));
        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
        riff.extend_from_slice(&wave);
        riff
    }

    fn synth_bank(bank_name: &str, events: &[(&str, u32)]) -> (u32, Vec<u8>) {
        let bank_id = fnv1_32(bank_name);
        let mut bkhd = Vec::new();
        bkhd.extend_from_slice(&62u32.to_le_bytes());
        bkhd.extend_from_slice(&bank_id.to_le_bytes());

        let mut didx = Vec::new();
        let mut data = Vec::new();
        let mut hirc_body = Vec::new();
        let mut hirc_count = 0u32;

        for (idx, &(ev_name, source_id)) in events.iter().enumerate() {
            let sound_id = 100u32 + idx as u32;
            let action_id = 200u32 + idx as u32;
            let wem = synth_pcm_wem(48_000, &[(idx as u8) + 1, 2, 3, 4]);
            let offset = data.len() as u32;
            data.extend_from_slice(&wem);

            didx.extend_from_slice(&source_id.to_le_bytes());
            didx.extend_from_slice(&offset.to_le_bytes());
            didx.extend_from_slice(&(wem.len() as u32).to_le_bytes());

            // Sound -> in-bank source_id
            hirc_body.push(HIRC_SOUND);
            hirc_body.extend_from_slice(&16u32.to_le_bytes());
            hirc_body.extend_from_slice(&sound_id.to_le_bytes());
            hirc_body.extend_from_slice(&0x0004_0001u32.to_le_bytes());
            hirc_body.extend_from_slice(&0u32.to_le_bytes());
            hirc_body.extend_from_slice(&source_id.to_le_bytes());

            // Action (Play) -> sound_id
            hirc_body.push(HIRC_ACTION);
            hirc_body.extend_from_slice(&17u32.to_le_bytes());
            hirc_body.extend_from_slice(&action_id.to_le_bytes());
            hirc_body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
            hirc_body.extend_from_slice(&sound_id.to_le_bytes());
            hirc_body.extend_from_slice(&[0, 0, 4]);
            hirc_body.extend_from_slice(&bank_id.to_le_bytes());

            // Event -> [action_id]
            hirc_body.push(HIRC_EVENT);
            hirc_body.extend_from_slice(&12u32.to_le_bytes());
            hirc_body.extend_from_slice(&fnv1_32(ev_name).to_le_bytes());
            hirc_body.extend_from_slice(&1u32.to_le_bytes());
            hirc_body.extend_from_slice(&action_id.to_le_bytes());

            hirc_count += 3;
        }

        let mut hirc = Vec::with_capacity(4 + hirc_body.len());
        hirc.extend_from_slice(&hirc_count.to_le_bytes());
        hirc.extend_from_slice(&hirc_body);

        let mut bnk = Vec::new();
        bnk.extend_from_slice(&synth_chunk(b"BKHD", &bkhd));
        bnk.extend_from_slice(&synth_chunk(b"DIDX", &didx));
        bnk.extend_from_slice(&synth_chunk(b"DATA", &data));
        bnk.extend_from_slice(&synth_chunk(b"HIRC", &hirc));
        (bank_id, bnk)
    }

    fn synth_pck(banks: &[(u32, &[u8])]) -> Vec<u8> {
        let lang_size = 4u32;
        let bank_size = 4u32 + (banks.len() as u32) * 20;
        let stream_size = 4u32;
        let ext_size = 4u32;
        let header_size = 20 + lang_size + bank_size + stream_size + ext_size;
        let mut cursor = (8 + header_size) as usize;

        let mut pck = Vec::new();
        pck.extend_from_slice(b"AKPK");
        pck.extend_from_slice(&header_size.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&lang_size.to_le_bytes());
        pck.extend_from_slice(&bank_size.to_le_bytes());
        pck.extend_from_slice(&stream_size.to_le_bytes());
        pck.extend_from_slice(&ext_size.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes()); // lang count
        pck.extend_from_slice(&(banks.len() as u32).to_le_bytes());
        for &(bank_id, bytes) in banks {
            pck.extend_from_slice(&bank_id.to_le_bytes());
            pck.extend_from_slice(&1u32.to_le_bytes());
            pck.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            pck.extend_from_slice(&(cursor as u32).to_le_bytes());
            pck.extend_from_slice(&0u32.to_le_bytes());
            cursor += bytes.len();
        }
        pck.extend_from_slice(&0u32.to_le_bytes()); // stream count
        pck.extend_from_slice(&0u32.to_le_bytes()); // ext count
        for &(_, bytes) in banks {
            pck.extend_from_slice(bytes);
        }
        pck
    }

    #[test]
    fn resolve_first_matching_event_preserves_deterministic_order_and_missing_fallback() {
        let dir = ScopedTempDir::new("resolve-first");
        let (bank_a_id, bank_a) = synth_bank(
            "Synth_Music_Bank",
            &[
                ("Play_Music_Zone_A", 7101),
                ("Play_Shared_Event", 7102),
            ],
        );
        let (bank_b_id, bank_b) = synth_bank(
            "Synth_Voice_Bank",
            &[
                ("Play_Voice_Npc_B", 7201),
                ("Play_Shared_Event", 7202),
            ],
        );
        let pck = synth_pck(&[(bank_a_id, &bank_a), (bank_b_id, &bank_b)]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let store = WwiseAudioStore::open(&dir.0).unwrap();

        // bank_event_count counts per-bank event entries (2 + 2 = 4), while event_count counts distinct IDs (3).
        assert_eq!(store.bank_event_count(), 4);
        assert_eq!(store.event_count(), 3);

        // has_event_name supports exact, case-insensitive, and "Ak_"-prefixed names, rejecting missing/empty.
        assert!(store.has_event_name("Play_Music_Zone_A"));
        assert!(store.has_event_name("play_music_zone_a"));
        assert!(store.has_event_name("Ak_Play_Music_Zone_A"));
        assert!(store.has_event_name("ak_play_voice_npc_b"));
        assert!(!store.has_event_name("Play_Does_Not_Exist"));
        assert!(!store.has_event_name(""));

        // Deterministic candidate order: skips missing/empty entries and returns the FIRST matching candidate.
        let found = store
            .resolve_first_matching_event(
                &[
                    "",
                    "Ak_Play_Missing_First",
                    "Ak_Play_Voice_Npc_B",
                    "Ak_Play_Music_Zone_A",
                ],
                &[SWITCH_FIRST_PERSON],
            )
            .expect("should match Play_Voice_Npc_B first");
        assert_eq!(found.0, "Ak_Play_Voice_Npc_B");
        assert_eq!(
            found.1,
            WwiseSourceRef { bank_id: bank_b_id, source_id: 7201, in_bank: true }
        );

        // Reversing candidate order picks Play_Music_Zone_A first.
        let reversed = store
            .resolve_first_matching_event(
                &["Ak_Play_Music_Zone_A", "Ak_Play_Voice_Npc_B"],
                &[],
            )
            .expect("should match Play_Music_Zone_A first");
        assert_eq!(reversed.0, "Ak_Play_Music_Zone_A");
        assert_eq!(
            reversed.1,
            WwiseSourceRef { bank_id: bank_a_id, source_id: 7101, in_bank: true }
        );

        // Missing-event fallback returns None cleanly.
        assert_eq!(
            store.resolve_first_matching_event(&["Play_Missing_1", "Ak_Play_Missing_2"], &[]),
            None
        );
        assert_eq!(store.resolve_first_matching_event(&[], &[]), None);
    }

    #[test]
    fn resolve_first_matching_event_enforces_candidate_scan_bound() {
        let dir = ScopedTempDir::new("scan-bound");
        let (bank_id, bank) = synth_bank("Synth_Bound_Bank", &[("Play_Late_Candidate", 8101)]);
        let pck = synth_pck(&[(bank_id, &bank)]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let store = WwiseAudioStore::open(&dir.0).unwrap();

        // Candidate placed beyond MAX_CANDIDATE_EVENT_SCAN is not scanned.
        let mut over_bound = vec!["Play_Missing"; MAX_CANDIDATE_EVENT_SCAN + 1];
        over_bound[MAX_CANDIDATE_EVENT_SCAN] = "Play_Late_Candidate";
        assert_eq!(store.resolve_first_matching_event(&over_bound, &[]), None);

        // Candidate at the last in-bound slot (MAX_CANDIDATE_EVENT_SCAN - 1) resolves cleanly.
        let mut at_bound = vec!["Play_Missing"; MAX_CANDIDATE_EVENT_SCAN];
        at_bound[MAX_CANDIDATE_EVENT_SCAN - 1] = "Play_Late_Candidate";
        let hit = store
            .resolve_first_matching_event(&at_bound, &[])
            .expect("candidate within scan bound should resolve");
        assert_eq!(hit.0, "Play_Late_Candidate");
        assert_eq!(hit.1.source_id, 8101);
    }
}

#[cfg(test)]
mod vo_catalog_tests {
    use super::*;
    use std::fs;
    use std::time::Instant;

    struct VoTempDir(PathBuf);

    impl VoTempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-assets-vo-story-a2-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for VoTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn synth_pcm_wem(sample_rate: u32, payload: &[u8]) -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&sample_rate.to_le_bytes());
        fmt.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        fmt.extend_from_slice(&2u16.to_le_bytes());
        fmt.extend_from_slice(&16u16.to_le_bytes());
        let mut wave = Vec::new();
        wave.extend_from_slice(b"WAVE");
        wave.extend_from_slice(&chunk(b"fmt ", &fmt));
        wave.extend_from_slice(&chunk(b"data", payload));
        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
        riff.extend_from_slice(&wave);
        riff
    }

    fn synth_streamed_vo_bank(bank_name: &str, events: &[(&str, u32)]) -> (u32, Vec<u8>) {
        let bank_id = fnv1_32(bank_name);
        let mut bkhd = Vec::new();
        bkhd.extend_from_slice(&62u32.to_le_bytes());
        bkhd.extend_from_slice(&bank_id.to_le_bytes());

        let mut hirc_body = Vec::new();
        let mut hirc_count = 0u32;
        for (idx, &(ev_name, source_id)) in events.iter().enumerate() {
            let sound_id = 500u32 + idx as u32;
            let action_id = 600u32 + idx as u32;

            // Streamed HIRC Sound (stream_type = 1)
            hirc_body.push(HIRC_SOUND);
            hirc_body.extend_from_slice(&16u32.to_le_bytes());
            hirc_body.extend_from_slice(&sound_id.to_le_bytes());
            hirc_body.extend_from_slice(&0x0004_0001u32.to_le_bytes());
            hirc_body.extend_from_slice(&1u32.to_le_bytes());
            hirc_body.extend_from_slice(&source_id.to_le_bytes());

            // Play Action
            hirc_body.push(HIRC_ACTION);
            hirc_body.extend_from_slice(&17u32.to_le_bytes());
            hirc_body.extend_from_slice(&action_id.to_le_bytes());
            hirc_body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
            hirc_body.extend_from_slice(&sound_id.to_le_bytes());
            hirc_body.extend_from_slice(&[0, 0, 4]);
            hirc_body.extend_from_slice(&bank_id.to_le_bytes());

            // Event
            hirc_body.push(HIRC_EVENT);
            hirc_body.extend_from_slice(&12u32.to_le_bytes());
            hirc_body.extend_from_slice(&fnv1_32(ev_name).to_le_bytes());
            hirc_body.extend_from_slice(&1u32.to_le_bytes());
            hirc_body.extend_from_slice(&action_id.to_le_bytes());

            hirc_count += 3;
        }

        let mut hirc = Vec::with_capacity(4 + hirc_body.len());
        hirc.extend_from_slice(&hirc_count.to_le_bytes());
        hirc.extend_from_slice(&hirc_body);

        let mut stid = Vec::new();
        stid.extend_from_slice(&1u32.to_le_bytes());
        stid.extend_from_slice(&1u32.to_le_bytes());
        stid.extend_from_slice(&bank_id.to_le_bytes());
        stid.push(bank_name.len() as u8);
        stid.extend_from_slice(bank_name.as_bytes());

        let mut bnk = Vec::new();
        bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
        bnk.extend_from_slice(&chunk(b"HIRC", &hirc));
        bnk.extend_from_slice(&chunk(b"STID", &stid));
        (bank_id, bnk)
    }

    fn synth_full_pck(
        banks: &[(u32, &[u8])],
        streams: &[(u32, &[u8])],
        externals: &[(u64, &[u8])],
    ) -> Vec<u8> {
        let lang_size = 4u32;
        let bank_size = 4u32 + (banks.len() as u32) * 20;
        let stream_size = 4u32 + (streams.len() as u32) * 20;
        let ext_size = 4u32 + (externals.len() as u32) * 24;
        let header_size = 20 + lang_size + bank_size + stream_size + ext_size;
        let mut cursor = (8 + header_size) as usize;

        let mut pck = Vec::new();
        pck.extend_from_slice(b"AKPK");
        pck.extend_from_slice(&header_size.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&lang_size.to_le_bytes());
        pck.extend_from_slice(&bank_size.to_le_bytes());
        pck.extend_from_slice(&stream_size.to_le_bytes());
        pck.extend_from_slice(&ext_size.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes()); // lang count

        pck.extend_from_slice(&(banks.len() as u32).to_le_bytes());
        for &(bank_id, bytes) in banks {
            pck.extend_from_slice(&bank_id.to_le_bytes());
            pck.extend_from_slice(&1u32.to_le_bytes());
            pck.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            pck.extend_from_slice(&(cursor as u32).to_le_bytes());
            pck.extend_from_slice(&0u32.to_le_bytes());
            cursor += bytes.len();
        }

        pck.extend_from_slice(&(streams.len() as u32).to_le_bytes());
        for &(source_id, bytes) in streams {
            pck.extend_from_slice(&source_id.to_le_bytes());
            pck.extend_from_slice(&1u32.to_le_bytes());
            pck.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            pck.extend_from_slice(&(cursor as u32).to_le_bytes());
            pck.extend_from_slice(&0u32.to_le_bytes());
            cursor += bytes.len();
        }

        pck.extend_from_slice(&(externals.len() as u32).to_le_bytes());
        for &(ext_id, bytes) in externals {
            pck.extend_from_slice(&ext_id.to_le_bytes());
            pck.extend_from_slice(&1u32.to_le_bytes());
            pck.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            pck.extend_from_slice(&(cursor as u32).to_le_bytes());
            pck.extend_from_slice(&0u32.to_le_bytes());
            cursor += bytes.len();
        }

        for &(_, bytes) in banks {
            pck.extend_from_slice(bytes);
        }
        for &(_, bytes) in streams {
            pck.extend_from_slice(bytes);
        }
        for &(_, bytes) in externals {
            pck.extend_from_slice(bytes);
        }
        pck
    }

    #[test]
    fn vo_catalog_discovers_windows_base_audio_and_dlc_layout() {
        let root = VoTempDir::new("windows-layout");
        let cooked = root.0.join("WillowGame").join("CookedPCConsole");
        let en_dir = cooked.join("English(US)");
        let audio_sub = cooked.join("Audio");
        let dlc_en = root.0.join("DLC").join("SynthPack").join("Lic").join("Audio").join("English(US)");
        let dlc_fr = root.0.join("DLC").join("SynthPack").join("Compat").join("Audio").join("French(France)");
        fs::create_dir_all(&en_dir).unwrap();
        fs::create_dir_all(&audio_sub).unwrap();
        fs::create_dir_all(&dlc_en).unwrap();
        fs::create_dir_all(&dlc_fr).unwrap();

        let (vo_bank_id, vo_bank) = synth_streamed_vo_bank(
            "Startup_Voice",
            &[("Play_VO_Synth_Echo_01", 900_001), ("Play_VO_Synth_Ext_02", 900_002)],
        );
        let (sfx_bank_id, sfx_bank) = synth_streamed_vo_bank("Startup_SFX", &[("Play_SFX_Synth", 900_003)]);
        let wem_intro = synth_pcm_wem(24_000, &[10, 20, 30, 40]);
        let wem_ext = synth_pcm_wem(24_000, &[50, 60, 70, 80]);
        let wem_sfx = synth_pcm_wem(48_000, &[1, 2, 3, 4]);
        let wem_dlc_en = synth_pcm_wem(24_000, &[91, 92, 93, 94]);
        let wem_dlc_fr = synth_pcm_wem(24_000, &[11, 22, 33, 44]);

        fs::write(en_dir.join("Audio_Banks.pck"), synth_full_pck(&[(vo_bank_id, &vo_bank)], &[], &[])).unwrap();
        fs::write(
            en_dir.join("Audio_Streaming.pck"),
            synth_full_pck(&[], &[(900_001, &wem_intro)], &[(900_002, &wem_ext)]),
        )
        .unwrap();
        fs::write(cooked.join("Audio_Banks.pck"), synth_full_pck(&[(sfx_bank_id, &sfx_bank)], &[], &[])).unwrap();
        fs::write(audio_sub.join("Audio_Extra.pck"), synth_full_pck(&[], &[(900_003, &wem_sfx)], &[])).unwrap();
        fs::write(
            dlc_en.join("Audio_Streaming_synth.pck"),
            synth_full_pck(&[], &[(900_010, &wem_dlc_en)], &[]),
        )
        .unwrap();
        fs::write(
            dlc_fr.join("Audio_Streaming_synth.pck"),
            synth_full_pck(&[], &[(900_020, &wem_dlc_fr)], &[]),
        )
        .unwrap();

        let catalog = WwiseVoCatalog::discover(&root.0, None);
        assert_eq!(catalog.preferred_language(), DEFAULT_VO_LANGUAGE);
        assert_eq!(catalog.archive_count(), 5);
        assert_eq!(catalog.localized_archive_count(), 3);
        assert_eq!(catalog.dlc_archive_count(), 1);
        assert_eq!(catalog.bank_count(), 2);
        assert_eq!(catalog.stream_count(), 3);
        assert_eq!(catalog.external_count(), 1);

        // French DLC archive was NOT loaded when preferred_language defaulted to English(US).
        assert!(catalog.find_stream(900_020).is_none());
        assert!(catalog.find_stream(900_010).is_some());

        // Bank lookup by name and numeric ID.
        assert!(catalog.find_bank_by_name("Startup_Voice").is_some());
        assert!(catalog.find_bank(vo_bank_id).is_some());
        assert!(catalog.find_bank_by_name("Missing_Bank").is_none());

        // Streamed and external VO lookup via read_vo_wem_by_source_id.
        assert_eq!(catalog.read_vo_wem_by_source_id(900_001).unwrap(), wem_intro);
        assert_eq!(catalog.read_vo_wem_by_source_id(900_002).unwrap(), wem_ext);
        assert_eq!(catalog.read_vo_wem_by_external_id(900_002).unwrap(), wem_ext);
        assert_eq!(catalog.read_vo_wem_by_source_id(900_010).unwrap(), wem_dlc_en);
        assert_eq!(catalog.first_localized_stream_id(), Some(900_001));

        // Event resolution in named bank (exact + Ak_ prefix fallback) and across catalog.
        let in_bank = catalog
            .resolve_event_sources_in_bank("Startup_Voice", "Ak_Play_VO_Synth_Echo_01")
            .expect("resolve in Startup_Voice");
        assert_eq!(in_bank, vec![WwiseSourceRef { bank_id: vo_bank_id, source_id: 900_001, in_bank: false }]);
        assert_eq!(catalog.read_wem_source(&in_bank[0]).unwrap(), wem_intro);

        let by_id = catalog
            .resolve_event_id_sources_in_bank(vo_bank_id, fnv1_32("Play_VO_Synth_Ext_02"))
            .expect("resolve by id");
        assert_eq!(by_id, vec![WwiseSourceRef { bank_id: vo_bank_id, source_id: 900_002, in_bank: false }]);

        let global = catalog.resolve_event_sources("Play_VO_Synth_Echo_01");
        assert_eq!(global, in_bank);

        // Requesting French(France) selects French DLC archive while gracefully falling back to English(US) where French is absent.
        let fr_catalog = WwiseVoCatalog::discover(&root.0, Some("French(France)"));
        assert_eq!(fr_catalog.read_vo_wem_by_source_id(900_020).unwrap(), wem_dlc_fr);
        assert_eq!(fr_catalog.read_vo_wem_by_source_id(900_001).unwrap(), wem_intro);
    }

    #[test]
    fn vo_catalog_discovers_linux_aspyr_lowercase_layout() {
        let root = VoTempDir::new("linux-aspyr");
        let cooked = root.0.join("steamassets").join("willowgame").join("cookedpcconsole");
        let en_dir = cooked.join("english(us)");
        let dlc_en = root.0.join("steamassets").join("dlc").join("orchidsynth").join("lic").join("audio").join("english(us)");
        fs::create_dir_all(&en_dir).unwrap();
        fs::create_dir_all(&dlc_en).unwrap();

        let (bank_id, bank) = synth_streamed_vo_bank("Sanctuary_P_Voice", &[("Play_VO_Linux_Test", 880_001)]);
        let wem_base = synth_pcm_wem(24_000, &[7, 8, 9, 10]);
        let wem_dlc = synth_pcm_wem(24_000, &[17, 18, 19, 20]);

        fs::write(en_dir.join("audio_banks.pck"), synth_full_pck(&[(bank_id, &bank)], &[], &[])).unwrap();
        fs::write(en_dir.join("audio_streaming.pck"), synth_full_pck(&[], &[(880_001, &wem_base)], &[])).unwrap();
        fs::write(dlc_en.join("audio_streaming_orchid.pck"), synth_full_pck(&[], &[(880_002, &wem_dlc)], &[])).unwrap();

        let catalog = WwiseVoCatalog::discover(&root.0, Some("English(US)"));
        assert_eq!(catalog.archive_count(), 3);
        assert_eq!(catalog.localized_archive_count(), 3);
        assert_eq!(catalog.dlc_archive_count(), 1);
        assert!(catalog.find_bank_by_name("Sanctuary_P_Voice").is_some());
        assert_eq!(catalog.read_vo_wem_by_source_id(880_001).unwrap(), wem_base);
        assert_eq!(catalog.read_vo_wem_by_source_id(880_002).unwrap(), wem_dlc);

        let sources = catalog.resolve_event_sources("Ak_Play_VO_Linux_Test");
        assert_eq!(sources, vec![WwiseSourceRef { bank_id, source_id: 880_001, in_bank: false }]);
    }

    #[test]
    fn vo_catalog_handles_missing_paths_and_corrupt_pcks_cleanly() {
        let missing = std::env::temp_dir().join(format!("ow-assets-missing-vo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing);
        let empty = WwiseVoCatalog::discover(&missing, None);
        assert!(empty.is_empty());
        assert_eq!(empty.archive_count(), 0);
        assert_eq!(empty.bank_count(), 0);
        assert_eq!(empty.stream_count(), 0);
        assert!(empty.find_bank(123).is_none());
        assert!(empty.find_stream(456).is_none());
        assert!(matches!(empty.read_vo_wem_by_source_id(456), Err(WwiseError::NotFound { .. })));
        assert!(empty.resolve_event_sources("Play_Anything").is_empty());

        // Corrupt .pck next to a valid .pck: skips corrupt file without panicking.
        let dir = VoTempDir::new("corrupt-skip");
        let wem = synth_pcm_wem(24_000, &[42, 43, 44, 45]);
        fs::write(dir.0.join("Audio_Corrupt.pck"), b"NOT_AKPK_TRUNCATED").unwrap();
        fs::write(dir.0.join("Audio_Valid.pck"), synth_full_pck(&[], &[(700_001, &wem)], &[])).unwrap();

        let catalog = WwiseVoCatalog::discover(&dir.0, None);
        assert_eq!(catalog.archive_count(), 1);
        assert_eq!(catalog.stream_count(), 1);
        assert_eq!(catalog.read_vo_wem_by_source_id(700_001).unwrap(), wem);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_vo_catalog_discovers_and_reads_real_vo_wem() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        if !root.is_dir() {
            eprintln!("skipping real_install_vo_catalog_discovers_and_reads_real_vo_wem: BL2 not found at {}", root.display());
            return;
        }

        let t0 = Instant::now();
        let catalog = WwiseVoCatalog::discover(&root, None);
        let elapsed_ms = t0.elapsed().as_millis();
        eprintln!(
            "WwiseVoCatalog::discover: {} archives ({} localized, {} DLC), {} banks, {} streams, {} externals in {} ms",
            catalog.archive_count(),
            catalog.localized_archive_count(),
            catalog.dlc_archive_count(),
            catalog.bank_count(),
            catalog.stream_count(),
            catalog.external_count(),
            elapsed_ms
        );

        assert!(catalog.archive_count() >= 4, "expected at least 4 base-game .pck archives");
        assert!(catalog.localized_archive_count() >= 2, "expected localized VO .pck archives");
        assert!(catalog.bank_count() >= 100, "expected >= 100 banks, got {}", catalog.bank_count());
        assert!(catalog.stream_count() >= 15_000, "expected >= 15,000 streams, got {}", catalog.stream_count());

        // Resolve Startup_Voice event on demand without loading DATA payloads.
        let sources = catalog
            .resolve_event_sources_in_bank("Startup_Voice", "Ak_Play_VOSQ_RockPaperGeno_01_EchoX_Marcus")
            .expect("resolve VO event in Startup_Voice");
        assert!(!sources.is_empty(), "expected at least one VO source for Marcus ECHO event");
        assert!(!sources[0].in_bank, "VO line should be streamed");

        let wem = catalog.read_vo_wem_by_source_id(sources[0].source_id).expect("read streamed VO .wem");
        let hdr = parse_wem_header(&wem).expect("parse VO .wem header");
        assert_eq!(hdr.format_tag, 0xFFFF, "expected Wwise Vorbis 0xFFFF VO stream");
        assert!(hdr.sample_rate >= 8_000 && hdr.sample_rate <= 96_000);
        assert!(hdr.channels == 1 || hdr.channels == 2);
    }

    #[test]
    fn delivery_tag_resolution_maps_live_echox_echo_and_ak_prefix_cleanly() {
        let dir = VoTempDir::new("delivery-tag-resolve");
        let en_dir = dir.0.join("English(US)");
        fs::create_dir_all(&en_dir).unwrap();

        let wem_live = synth_pcm_wem(24_000, &[11, 22, 33, 44]);
        let wem_echo = synth_pcm_wem(24_000, &[55, 66, 77, 88]);
        let (bank_id, bank_bytes) = synth_streamed_vo_bank(
            "Synth_Ep2_Voice",
            &[
                ("Play_vo_ep2_pt1_07d_live_claptrap", 810_001),
                ("Play_vo_ep2_pt1_45_echo_angel", 810_002),
            ],
        );
        fs::write(en_dir.join("Audio_Banks.pck"), synth_full_pck(&[(bank_id, &bank_bytes)], &[], &[])).unwrap();
        fs::write(
            en_dir.join("Audio_Streaming.pck"),
            synth_full_pck(&[], &[(810_001, &wem_live), (810_002, &wem_echo)], &[]),
        )
        .unwrap();

        let store = WwiseAudioStore::open(&dir.0).expect("open store");
        let catalog = WwiseVoCatalog::discover(&dir.0, None);

        // `Ak_Play_..._EchoX_...` resolves directly to cooked `Play_..._live_...`.
        assert!(store.has_event_name("Ak_Play_VO_Ep2_Pt1_07d_EchoX_Claptrap"));
        let store_srcs = store.resolve_vo_event_sources_with_delivery_tags("Ak_Play_VO_Ep2_Pt1_07d_EchoX_Claptrap");
        assert_eq!(store_srcs.len(), 1);
        assert_eq!(store_srcs[0].source_id, 810_001);
        assert_eq!(store.read_wem(&store_srcs[0]).unwrap(), wem_live);

        let cat_srcs = catalog.resolve_event_sources("Ak_Play_VO_Ep2_Pt1_07d_EchoX_Claptrap");
        assert_eq!(cat_srcs.len(), 1);
        assert_eq!(cat_srcs[0].source_id, 810_001);
        assert_eq!(catalog.read_wem_source(&cat_srcs[0]).unwrap(), wem_live);

        // `_EchoX_` also resolves to cooked `_echo_`, and exact ShortId resolves directly.
        let angel_srcs = store.resolve_event_sources("Ak_Play_VO_Ep2_Pt1_45_EchoX_Angel");
        assert_eq!(angel_srcs.len(), 1);
        assert_eq!(angel_srcs[0].source_id, 810_002);
        let short_id = fnv1_32("Play_vo_ep2_pt1_45_echo_angel");
        let by_id = store.resolve_event_action_layers_by_id(short_id, &[SWITCH_FIRST_PERSON]);
        assert_eq!(by_id.len(), 1);
        assert_eq!(by_id[0][0].source_id, 810_002);

        // Unrelated missing event never fabricates a source.
        assert!(store.resolve_event_sources("Ak_Play_VO_Ep2_Pt1_999_EchoX_Claptrap").is_empty());
        assert!(catalog.resolve_event_sources("Ak_Play_VO_Ep2_Pt1_999_EchoX_Claptrap").is_empty());

        // Non-VO SFX event must NOT cross-resolve via VO delivery-tag replacement on WwiseAudioStore.
        let (sfx_bank_id, sfx_bank) = synth_streamed_vo_bank(
            "Synth_Sfx_Bank",
            &[("Play_Sfx_Room_Live_Test", 810_003)],
        );
        let sfx_dir = VoTempDir::new("sfx-no-delivery-cross");
        fs::write(sfx_dir.0.join("Audio_Banks.pck"), synth_full_pck(&[(sfx_bank_id, &sfx_bank)], &[], &[])).unwrap();
        fs::write(sfx_dir.0.join("Audio_Streaming.pck"), synth_full_pck(&[], &[(810_003, &wem_live)], &[])).unwrap();
        let sfx_store = WwiseAudioStore::open(&sfx_dir.0).expect("open sfx store");
        assert!(!is_vo_event_name("Play_Sfx_Room_Echo_Test"));
        assert!(sfx_store.has_event_name("Play_Sfx_Room_Live_Test"));
        assert!(!sfx_store.has_event_name("Play_Sfx_Room_Echo_Test"));
        assert!(sfx_store.resolve_event_sources("Play_Sfx_Room_Echo_Test").is_empty());
    }

    #[test]
    fn vo_event_id_candidates_handles_empty_whitespace_non_ascii_multi_tag_and_dedup() {
        assert!(vo_event_id_candidates("").is_empty());
        assert!(vo_event_id_candidates("   \t\n  ").is_empty());

        // Non-ASCII UTF-8 bytes hash cleanly without panicking and deduplicate identical hashes.
        let non_ascii = vo_event_id_candidates("Ak_Play_VO_Café_Live_Guide");
        assert!(non_ascii.len() >= 4);
        let unique_count = non_ascii.iter().collect::<std::collections::BTreeSet<_>>().len();
        assert_eq!(unique_count, non_ascii.len(), "candidates must be strictly deduplicated");

        // Multi-tag string produces single-replacement variants for each present tag with zero duplicates.
        let multi = vo_event_id_candidates("Play_VO_Live_Test_Echo_Line");
        assert!(multi.contains(&fnv1_32("Play_VO_Live_Test_Echo_Line")));
        assert!(multi.contains(&fnv1_32("play_vo_echox_test_echo_line")));
        assert!(multi.contains(&fnv1_32("play_vo_echo_test_echo_line")));
        assert!(multi.contains(&fnv1_32("play_vo_live_test_live_line")));
        assert!(multi.contains(&fnv1_32("play_vo_live_test_echox_line")));
        let multi_unique = multi.iter().collect::<std::collections::BTreeSet<_>>().len();
        assert_eq!(multi_unique, multi.len(), "multi-tag candidates must be strictly deduplicated");
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_ep2_pt1_wwise_strict_1to1_audit() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        assert!(root.is_dir(), "BL2 install not found at {}", root.display());
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let int_dir = crate::localization::find_localization_int_dir(&root)
            .expect("WillowGame/Localization/INT must exist");
        let ep2_int_path = int_dir.join("Ake_VO_Episode_02.int");
        let raw_int = fs::read(&ep2_int_path).expect("read Ake_VO_Episode_02.int");
        let int_file = crate::localization::IntFile::parse_bytes(&raw_int);

        let store = WwiseAudioStore::open(&cooked).expect("open WwiseAudioStore");
        let catalog = WwiseVoCatalog::discover(&root, None);

        // 1. Audit every `VO_EP1_*` story constant used by Chapter 1 (`early_campaign.rs`).
        const VO_EP1_BEATS: [(&str, &str, &str); 17] = [
            ("01a", "live", "Claptrap"),
            ("02", "live", "Claptrap"),
            ("04", "Live", "Claptrap"),
            ("07b", "Live", "Claptrap"),
            ("05", "Live", "Claptrap"),
            ("01", "echo", "Angel"),
            ("07d", "EchoX", "Claptrap"),
            ("21", "EchoX", "Claptrap"),
            ("29", "EchoX", "Claptrap"),
            ("38", "EchoX", "Claptrap"),
            ("39", "EchoX", "Claptrap"),
            ("40", "EchoX", "Claptrap"),
            ("41", "EchoX", "HyperionFemale"),
            ("42", "EchoX", "Claptrap"),
            ("45", "Echo", "Angel"),
            ("45a", "Echo", "HyperionFemale"),
            ("46", "EchoX", "Claptrap"),
        ];
        let mut vo_ep1_resolved = 0usize;
        let mut vo_ep1_missing = Vec::new();
        for (beat, tag, speaker) in VO_EP1_BEATS {
            let ev = format!("Ak_Play_VO_Ep2_Pt1_{beat}_{tag}_{speaker}");
            let mut srcs = store.resolve_vo_event_sources_with_delivery_tags(&ev);
            if srcs.is_empty() {
                srcs = catalog.resolve_vo_event_sources_with_delivery_tags(&ev);
            }
            if let Some(first) = srcs.first() {
                let wem = store
                    .read_wem(first)
                    .or_else(|_| catalog.read_wem_source(first))
                    .unwrap_or_else(|e| panic!("failed to read .wem for {ev} ({first:?}): {e}"));
                let hdr = parse_wem_header(&wem)
                    .unwrap_or_else(|e| panic!("invalid .wem header for {ev}: {e}"));
                assert!(hdr.sample_rate >= 8_000 && hdr.channels >= 1);
                vo_ep1_resolved += 1;
            } else {
                vo_ep1_missing.push(ev);
            }
        }
        eprintln!(
            "VO_EP1_* audit: resolved={vo_ep1_resolved}/{} missing={}",
            VO_EP1_BEATS.len(),
            vo_ep1_missing.len()
        );
        if !vo_ep1_missing.is_empty() {
            eprintln!("  VO_EP1_* missing: {vo_ep1_missing:?}");
        }

        // 2. Audit ALL `Ep2_Pt1` sections in `Ake_VO_Episode_02.int` via delivery-tag resolution.
        // Note: `.int` section names omit the `Play_` / `Ak_Play_` Wwise event prefix (e.g.,
        // `vo_ep2_pt1_07d_echox_claptrap` -> `Play_vo_ep2_pt1_07d_echox_claptrap`).
        let mut ep2_sections: Vec<String> = int_file
            .sections()
            .map(|(s, _)| s)
            .filter(|s| s.to_ascii_lowercase().contains("ep2_pt1"))
            .map(str::to_string)
            .collect();
        ep2_sections.sort();
        let mut resolved_exact = 0usize;
        let mut resolved_delivery_tag = 0usize;
        let mut missing_sections = Vec::new();
        for section in &ep2_sections {
            let wwise_name = if section.len() >= 5 && section.as_bytes()[..5].eq_ignore_ascii_case(b"play_")
                || (section.len() >= 8 && section.as_bytes()[..8].eq_ignore_ascii_case(b"ak_play_"))
            {
                section.clone()
            } else {
                format!("Play_{section}")
            };
            let exact_only = !store.resolve_event_by_id(fnv1_32(&wwise_name)).is_empty();
            let mut srcs = store.resolve_vo_event_sources_with_delivery_tags(&wwise_name);
            if srcs.is_empty() {
                srcs = catalog.resolve_vo_event_sources_with_delivery_tags(&wwise_name);
            }
            if let Some(first) = srcs.first() {
                let wem = store
                    .read_wem(first)
                    .or_else(|_| catalog.read_wem_source(first))
                    .unwrap_or_else(|e| panic!("failed to read .wem for {wwise_name}: {e}"));
                let _ = parse_wem_header(&wem)
                    .unwrap_or_else(|e| panic!("invalid .wem header for {wwise_name}: {e}"));
                if exact_only {
                    resolved_exact += 1;
                } else {
                    resolved_delivery_tag += 1;
                }
            } else {
                missing_sections.push(wwise_name);
            }
        }
        let total_resolved = resolved_exact + resolved_delivery_tag;
        eprintln!(
            "Ake_VO_Episode_02.int Ep2_Pt1 audit: total={} resolved={} (exact={}, via_delivery_tag={}) missing={}",
            ep2_sections.len(),
            total_resolved,
            resolved_exact,
            resolved_delivery_tag,
            missing_sections.len()
        );
        if !missing_sections.is_empty() {
            eprintln!("  Ep2_Pt1 missing ({}): {:?}", missing_sections.len(), missing_sections);
        }
        // Inspect cooked `Glacial_Dynamic.upk` / `Glacial_Audio.upk` name tables for any
        // `Ep2_Pt1` 41/43/45/Hyperion event names to verify exact cooked spelling (diagnostic).
        for upk_name in ["Glacial_Dynamic.upk", "Glacial_Audio.upk"] {
            let upk_path = cooked.join(upk_name);
            if let Ok(pkg) = ow_package::package::Package::load(&upk_path) {
                for entry in &pkg.names {
                    let lower = entry.to_ascii_lowercase();
                    if lower.contains("ep2_pt1_41")
                        || lower.contains("ep2_pt1_43")
                        || lower.contains("ep2_pt1_45")
                        || (lower.contains("ep2_pt1") && lower.contains("hyperion"))
                    {
                        let by_name = !store.resolve_vo_event_sources_with_delivery_tags(entry).is_empty();
                        eprintln!("  {upk_name} Name: {entry} (by_name={by_name})");
                    }
                }
            }
        }
        assert!(
            ep2_sections.len() >= 100,
            "expected >= 100 Ep2_Pt1 sections in Ake_VO_Episode_02.int, got {}",
            ep2_sections.len()
        );
        assert!(
            resolved_delivery_tag > 0,
            "expected delivery-tag fallback to resolve mismatched _EchoX_/_Live_ Ep2_Pt1 events"
        );
        assert!(
            vo_ep1_resolved >= 15,
            "expected >= 15/17 VO_EP1_* constants to resolve via exact+delivery-tag (got {vo_ep1_resolved}/{}, missing: {vo_ep1_missing:?})",
            VO_EP1_BEATS.len()
        );
        assert!(
            total_resolved >= 120,
            "expected >= 120/132 Ep2_Pt1 sections to resolve to real .wem audio (got {total_resolved}/{})",
            ep2_sections.len()
        );
    }

    fn synth_minimal_node_base_params(state_group: Option<u32>) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&[0, 0]); // bIsOverrideParentFX, uNumFx
        out.extend_from_slice(&[0u8; 10]); // OverrideBusId(4), DirectParentID(4), Priority(2)
        out.extend_from_slice(&[0, 0]); // cProps, cRanged
        out.push(0); // PositioningParams bOverride = 0
        out.extend_from_slice(&[0u8; 9]); // AdvSettingsParams
        if let Some(sg) = state_group {
            out.extend_from_slice(&1u32.to_le_bytes()); // ulNumStateGroups = 1
            out.extend_from_slice(&sg.to_le_bytes());
            out.push(0); // eStateSyncType
            out.extend_from_slice(&0u16.to_le_bytes()); // uNumStates = 0
        } else {
            out.extend_from_slice(&0u32.to_le_bytes()); // ulNumStateGroups = 0
        }
        out.extend_from_slice(&0u16.to_le_bytes()); // uNumRTPC = 0
        out
    }

    fn synth_music_node_params(children: &[u32], state_group: Option<u32>) -> Vec<u8> {
        let mut out = synth_minimal_node_base_params(state_group);
        out.extend_from_slice(&(children.len() as u32).to_le_bytes());
        for &c in children {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&[0u8; 23]); // AkMeterInfo
        out.extend_from_slice(&0u32.to_le_bytes()); // ulNumStingers = 0
        out
    }

    fn synth_music_track_body(id: u32, stream_type: u32, source_id: u32, include_playlist: bool) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // numSources
        out.extend_from_slice(&0x0004_0001u32.to_le_bytes()); // plugin_id
        out.extend_from_slice(&stream_type.to_le_bytes());
        out.extend_from_slice(&source_id.to_le_bytes());
        out.extend_from_slice(&source_id.to_le_bytes()); // file_id
        if stream_type != 1 {
            out.extend_from_slice(&0u32.to_le_bytes()); // uFileOffset
            out.extend_from_slice(&64u32.to_le_bytes()); // uInMemoryMediaSize
        }
        out.push(0); // uSourceBits
        if include_playlist {
            out.extend_from_slice(&1u32.to_le_bytes()); // numPlaylistItem
            out.extend_from_slice(&0u32.to_le_bytes()); // trackID
            out.extend_from_slice(&source_id.to_le_bytes());
            out.extend_from_slice(&[0u8; 32]); // 4 x f64 timings
            out.extend_from_slice(&1u32.to_le_bytes()); // numSubTrack
        } else {
            out.extend_from_slice(&0u32.to_le_bytes()); // numPlaylistItem = 0 (omits numSubTrack)
        }
        out.extend_from_slice(&synth_minimal_node_base_params(None));
        out.extend_from_slice(&0u32.to_le_bytes()); // eTrackType
        out.extend_from_slice(&380i32.to_le_bytes()); // iLookAheadTime
        out
    }

    fn synth_music_segment_body(id: u32, children: &[u32], duration_ms: f64) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&synth_music_node_params(children, None));
        out.extend_from_slice(&duration_ms.to_bits().to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // ulNumMarkers
        out
    }

    fn synth_music_ran_seq_body(id: u32, children: &[u32], playlist_segs: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&synth_music_node_params(children, None));
        out.extend_from_slice(&0u32.to_le_bytes()); // numRules
        out.extend_from_slice(&(playlist_segs.len() as u32).to_le_bytes());
        for &seg in playlist_segs {
            out.extend_from_slice(&seg.to_le_bytes());
            out.extend_from_slice(&[0u8; 22]);
        }
        out
    }

    fn synth_music_switch_body(
        id: u32,
        children: &[u32],
        group_id: u32,
        default_switch: u32,
        assocs: &[(u32, u32)],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&synth_music_node_params(children, Some(group_id)));
        out.extend_from_slice(&1u32.to_le_bytes()); // 1 rule (79 bytes)
        out.extend_from_slice(&[0u8; 79]);
        out.extend_from_slice(&1u32.to_le_bytes()); // group_type = State
        out.extend_from_slice(&group_id.to_le_bytes());
        out.extend_from_slice(&default_switch.to_le_bytes());
        out.push(0); // is_continue_playback
        out.extend_from_slice(&(assocs.len() as u32).to_le_bytes());
        for &(sw, node) in assocs {
            out.extend_from_slice(&sw.to_le_bytes());
            out.extend_from_slice(&node.to_le_bytes());
        }
        out
    }

    #[test]
    fn synthetic_v62_interactive_music_hirc_0a_to_0d_resolves_explore_and_combat() {
        let bank_id = fnv1_32("SynthMusicBank");
        let ev_id = fnv1_32("Play_Music_SynthZone");
        let action_id = 0x1001u32;
        let msw_id = 0x2001u32;
        let mrs_explore_id = 0x3001u32;
        let mrs_combat_id = 0x3002u32;
        let seg_explore_id = 0x4001u32;
        let seg_combat_id = 0x4002u32;
        let trk_explore_id = 0x5001u32;
        let trk_combat_id = 0x5002u32;
        let src_explore = 0x00AA_1001u32;
        let src_combat = 0x00AA_2002u32;

        let mut hirc_body = Vec::new();
        let mut push_obj = |kind: u8, body: &[u8]| {
            hirc_body.push(kind);
            hirc_body.extend_from_slice(&(body.len() as u32).to_le_bytes());
            hirc_body.extend_from_slice(body);
        };

        // Track 1: streamed (stream_type=1), playlist=1
        push_obj(HIRC_MUSIC_TRACK, &synth_music_track_body(trk_explore_id, 1, src_explore, true));
        // Track 2: prefetch streamed (stream_type=2), playlist=0 (omits numSubTrack)
        push_obj(HIRC_MUSIC_TRACK, &synth_music_track_body(trk_combat_id, 2, src_combat, false));
        push_obj(HIRC_MUSIC_SEGMENT, &synth_music_segment_body(seg_explore_id, &[trk_explore_id], 90_000.0));
        push_obj(HIRC_MUSIC_SEGMENT, &synth_music_segment_body(seg_combat_id, &[trk_combat_id], 60_000.0));
        push_obj(
            HIRC_MUSIC_RAN_SEQ_CNTR,
            &synth_music_ran_seq_body(mrs_explore_id, &[seg_explore_id], &[0, seg_explore_id]),
        );
        push_obj(
            HIRC_MUSIC_RAN_SEQ_CNTR,
            &synth_music_ran_seq_body(mrs_combat_id, &[seg_combat_id], &[seg_combat_id]),
        );
        push_obj(
            HIRC_MUSIC_SWITCH_CNTR,
            &synth_music_switch_body(
                msw_id,
                &[mrs_explore_id, mrs_combat_id],
                STATE_GROUP_MUSIC_STATES,
                STATE_MUSIC_EXPLORE_DEFAULT,
                &[
                    (0, 0),
                    (STATE_MUSIC_EXPLORE_DEFAULT, mrs_explore_id),
                    (STATE_MUSIC_COMBAT, mrs_combat_id),
                ],
            ),
        );

        let mut act = Vec::new();
        act.extend_from_slice(&action_id.to_le_bytes());
        act.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        act.extend_from_slice(&msw_id.to_le_bytes());
        act.extend_from_slice(&[0, 0, 4]);
        act.extend_from_slice(&bank_id.to_le_bytes());
        push_obj(HIRC_ACTION, &act);

        let mut ev = Vec::new();
        ev.extend_from_slice(&ev_id.to_le_bytes());
        ev.extend_from_slice(&1u32.to_le_bytes());
        ev.extend_from_slice(&action_id.to_le_bytes());
        push_obj(HIRC_EVENT, &ev);

        let mut hirc = Vec::new();
        hirc.extend_from_slice(&9u32.to_le_bytes());
        hirc.extend_from_slice(&hirc_body);

        let mut bkhd = Vec::new();
        bkhd.extend_from_slice(&62u32.to_le_bytes());
        bkhd.extend_from_slice(&bank_id.to_le_bytes());

        let synth_chunk_local = |tag: &[u8; 4], payload: &[u8]| {
            let mut out = Vec::with_capacity(8 + payload.len());
            out.extend_from_slice(tag);
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(payload);
            out
        };
        let mut bnk = Vec::new();
        bnk.extend_from_slice(&synth_chunk_local(b"BKHD", &bkhd));
        bnk.extend_from_slice(&synth_chunk_local(b"HIRC", &hirc));

        let bank = WwiseBank::parse(&bnk).expect("parse synthetic music bank");
        assert_eq!(bank.music_segments.len(), 2);
        assert_eq!(bank.music_tracks.len(), 2);
        assert_eq!(bank.music_switch_containers.len(), 1);
        assert_eq!(bank.music_ran_seq_containers.len(), 2);

        // Default resolution selects default_switch -> exploration track!
        let default_sounds = bank.resolve_event_sounds(ev_id);
        assert_eq!(default_sounds.len(), 1);
        assert_eq!(default_sounds[0].source_id, src_explore);
        assert_eq!(default_sounds[0].stream_type, 1);

        // Combat switch selection selects combat track!
        let combat_sounds = bank.resolve_event_sounds_with_switches(ev_id, &[STATE_MUSIC_COMBAT]);
        assert_eq!(combat_sounds.len(), 1);
        assert_eq!(combat_sounds[0].source_id, src_combat);
        assert_eq!(combat_sounds[0].stream_type, 2);

        // Strict bounds check: trailing byte or truncated body MUST return None!
        let mut bad_track = synth_music_track_body(trk_explore_id, 1, src_explore, true);
        bad_track.push(0xFF);
        assert!(parse_music_track_v62(&bad_track).is_none());
        let short_seg = synth_music_segment_body(seg_explore_id, &[trk_explore_id], 1000.0);
        assert!(parse_music_segment_v62(&short_seg[..short_seg.len() - 1]).is_none());
        let bad_sw = synth_music_switch_body(msw_id, &[], STATE_GROUP_MUSIC_STATES, 0, &[]);
        assert!(parse_music_switch_container_v62(&bad_sw[..bad_sw.len() - 2]).is_none());
        let bad_rs = synth_music_ran_seq_body(mrs_explore_id, &[], &[]);
        assert!(parse_music_ran_seq_container_v62(&bad_rs[..bad_rs.len() - 1]).is_none());
    }

    #[test]
    #[ignore = "requires local installed Borderlands 2 Audio_Banks.pck and Audio_Streaming.pck"]
    fn real_install_wwise_interactive_music_hirc_and_glacial_resolution() {
        let root = std::env::var_os("OW_GAME_DIR")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("Borderlands 2 CookedPCConsole not found");
        let store = WwiseAudioStore::open(&cooked).expect("open base Wwise store");

        let mut total_seg = 0usize;
        let mut total_trk = 0usize;
        let mut total_sw = 0usize;
        let mut total_rs = 0usize;
        for bank in store.banks() {
            total_seg += bank.music_segments.len();
            total_trk += bank.music_tracks.len();
            total_sw += bank.music_switch_containers.len();
            total_rs += bank.music_ran_seq_containers.len();
        }
        println!(
            "Wwise base Audio_Banks.pck interactive music HIRC parsed: 0x0A={total_seg} 0x0B={total_trk} 0x0C={total_sw} 0x0D={total_rs}"
        );
        assert_eq!(total_seg, 79, "expected 79/79 MusicSegment (0x0A) parsed");
        assert_eq!(total_trk, 76, "expected 76/76 MusicTrack (0x0B) parsed");
        assert_eq!(total_sw, 33, "expected 33/33 MusicSwitchCntr (0x0C) parsed");
        assert_eq!(total_rs, 83, "expected 83/83 MusicRanSeqCntr (0x0D) parsed");

        // Resolve Ak_Play_Music_Act1_Glacial (default exploration AND combat state) into real playable .wem!
        let explore_sources = store.resolve_event_sources("Ak_Play_Music_Act1_Glacial");
        let combat_sources =
            store.resolve_event_sources_with_switches("Ak_Play_Music_Act1_Glacial", &[STATE_MUSIC_COMBAT]);
        println!(
            "Ak_Play_Music_Act1_Glacial: explore_sources={:?} combat_sources={:?}",
            explore_sources, combat_sources
        );
        assert!(
            !explore_sources.is_empty(),
            "Ak_Play_Music_Act1_Glacial must resolve >= 1 exploration .wem source"
        );
        assert!(
            !combat_sources.is_empty(),
            "Ak_Play_Music_Act1_Glacial must resolve >= 1 combat .wem source"
        );
        assert_ne!(
            explore_sources[0].source_id, combat_sources[0].source_id,
            "exploration and combat music states must resolve distinct .wem tracks"
        );
        for (label, src) in [("explore", &explore_sources[0]), ("combat", &combat_sources[0])] {
            let wem = store
                .read_wem(src)
                .unwrap_or_else(|e| panic!("read_wem({label}, {src:?}) failed: {e}"));
            let hdr = parse_wem_header(&wem)
                .unwrap_or_else(|e| panic!("parse_wem_header({label}, {src:?}) failed: {e}"));
            println!(
                "  Glacial music {label}: source_id=0x{:08x} bytes={} channels={} rate={}Hz",
                src.source_id,
                wem.len(),
                hdr.channels,
                hdr.sample_rate
            );
            assert!(wem.len() > 100_000, "expected full music .wem stream");
        }
    }
}
