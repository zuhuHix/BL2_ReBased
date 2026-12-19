//! Runtime extraction of localized Borderlands 2 text directly from the user's installed
//! `WillowGame/Localization/INT/*.int` files and cooked `.upk` packages (`Startup.upk` and loaded
//! map packages).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Ships zero game-derived strings in the repository;
//! every mission title, objective description, VO subtitle, interaction prompt, world discovery
//! area name, mission item name, and station name is read at runtime from the player's own
//! Borderlands 2 installation. All host integration hooks are **UNVERIFIED** against a live
//! `Borderlands2.exe` session unless explicitly confirmed.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_core::{DetMap, install};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};

/// Safety cap per `.int` file read (4 MiB; largest base-game `.int` is < 200 KiB).
const MAX_INT_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Small `.int` files (at or below 256 KiB) include a full 64-bit FNV-1a content fingerprint in
/// cache keys so rapid same-size rewrites within one filesystem `mtime` clock tick never serve
/// stale cached data.
const SMALL_INT_FINGERPRINT_LIMIT: u64 = 256 * 1024;
/// Maximum number of parsed `.int` files retained in the process-wide localization cache.
const MAX_CACHED_INT_FILES: usize = 256;
/// Maximum number of assembled [`SubtitleCatalog`] snapshots retained in the localization cache.
const MAX_CACHED_SUBTITLE_CATALOGS: usize = 8;
/// Minimum number of `.int` files before directory catalog scanning fans out across scoped threads.
const PARALLEL_INT_SCAN_THRESHOLD: usize = 4;
/// Safety cap on subtitle lines joined from a single `.int` section.
const MAX_SUBTITLE_LINES_PER_EVENT: usize = 16;
/// Safety cap on `WorldDiscoveryArea` exports retained per map.
const MAX_WORLD_DISCOVERY_AREAS: usize = 64;
/// Prefix for cooked Borderlands 2 boss intro titlecard texture exports.
const TITLECARD_TEXTURE_PREFIX: &str = "Prop_TitleCard_02.Textures.";

/// Errors returned while reading or validating a UE3 `.int` localization file.
#[derive(Debug)]
pub enum IntFileError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    NotAFile(PathBuf),
    Empty(PathBuf),
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    TruncatedUtf16 {
        path: PathBuf,
        byte_len: usize,
    },
}

impl fmt::Display for IntFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IntFileError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            IntFileError::NotAFile(path) => write!(f, "{}: not a regular file", path.display()),
            IntFileError::Empty(path) => write!(f, "{}: empty .int file", path.display()),
            IntFileError::TooLarge { path, size, limit } => {
                write!(f, "{}: .int file size {size} exceeds limit {limit}", path.display())
            }
            IntFileError::TruncatedUtf16 { path, byte_len } => {
                write!(f, "{}: truncated UTF-16 .int payload ({byte_len} bytes)", path.display())
            }
        }
    }
}

impl std::error::Error for IntFileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            IntFileError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct LocFileKey {
    canonical_path: PathBuf,
    file_len: u64,
    modified_nanos: i128,
    content_hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct SubtitleCatalogCacheKey {
    files: Vec<LocFileKey>,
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

#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct IntPathCacheStats {
    pub int_hits: usize,
    pub int_misses: usize,
}

#[derive(Default)]
struct LocalizationCache {
    next_seq: u64,
    int_files: BTreeMap<LocFileKey, (u64, Arc<IntFile>)>,
    subtitle_catalogs: BTreeMap<SubtitleCatalogCacheKey, (u64, Arc<DetMap<String, String>>)>,
    #[cfg(test)]
    path_stats: BTreeMap<PathBuf, IntPathCacheStats>,
}

impl LocalizationCache {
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
        keep_key: Option<&LocFileKey>,
        dropped_files: &mut Vec<Arc<IntFile>>,
        dropped_catalogs: &mut Vec<Arc<DetMap<String, String>>>,
    ) {
        let stale_files: Vec<LocFileKey> = self
            .int_files
            .keys()
            .filter(|k| k.canonical_path == canonical_path && keep_key != Some(*k))
            .cloned()
            .collect();
        for k in stale_files {
            if let Some((_, arc)) = self.int_files.remove(&k) {
                dropped_files.push(arc);
            }
        }
        let stale_catalogs: Vec<SubtitleCatalogCacheKey> = self
            .subtitle_catalogs
            .keys()
            .filter(|ck| {
                ck.files
                    .iter()
                    .any(|fk| fk.canonical_path == canonical_path && keep_key != Some(fk))
            })
            .cloned()
            .collect();
        for k in stale_catalogs {
            if let Some((_, arc)) = self.subtitle_catalogs.remove(&k) {
                dropped_catalogs.push(arc);
            }
        }
    }
}

fn global_loc_cache() -> &'static Mutex<LocalizationCache> {
    static CACHE: OnceLock<Mutex<LocalizationCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LocalizationCache::default()))
}

/// Clears the process-wide `.int` file and [`SubtitleCatalog`] caches.
///
/// Already-returned `Arc<IntFile>` and [`SubtitleCatalog`] instances remain valid; subsequent loads
/// re-read and re-parse from disk.
pub fn clear_localization_cache() {
    let (dropped_files, dropped_catalogs) = {
        let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut cache.int_files),
            std::mem::take(&mut cache.subtitle_catalogs),
        )
    };
    drop(dropped_files);
    drop(dropped_catalogs);
}

#[cfg(test)]
pub(crate) fn int_path_cache_stats(path: &Path) -> IntPathCacheStats {
    let canonical = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    global_loc_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .path_stats
        .get(&canonical)
        .copied()
        .unwrap_or_default()
}

/// ASCII case-insensitive lookup in a lowercase-keyed [`DetMap`] without allocating when `key` is already lowercase.
fn get_ascii_ci<'a, V>(map: &'a DetMap<String, V>, key: &str) -> Option<&'a V> {
    if key.bytes().any(|b| b.is_ascii_uppercase()) {
        map.get(&key.to_ascii_lowercase())
    } else {
        map.get(key)
    }
}

fn find_ascii_ci(haystack: &str, needle_lower_ascii: &[u8]) -> Option<usize> {
    let bytes = haystack.as_bytes();
    if needle_lower_ascii.is_empty() || bytes.len() < needle_lower_ascii.len() {
        return None;
    }
    bytes
        .windows(needle_lower_ascii.len())
        .position(|w| w.eq_ignore_ascii_case(needle_lower_ascii))
}

fn validate_int_bytes(path: &Path, raw: &[u8]) -> Result<(), IntFileError> {
    if raw.is_empty() {
        return Err(IntFileError::Empty(path.to_path_buf()));
    }
    if raw.len() as u64 > MAX_INT_FILE_BYTES {
        return Err(IntFileError::TooLarge {
            path: path.to_path_buf(),
            size: raw.len() as u64,
            limit: MAX_INT_FILE_BYTES,
        });
    }
    let has_utf16_bom = raw.len() >= 2
        && ((raw[0] == 0xFF && raw[1] == 0xFE) || (raw[0] == 0xFE && raw[1] == 0xFF));
    if has_utf16_bom && !raw.len().is_multiple_of(2) {
        return Err(IntFileError::TruncatedUtf16 {
            path: path.to_path_buf(),
            byte_len: raw.len(),
        });
    }
    Ok(())
}

/// Probes `(LocFileKey, Option<Vec<u8>>)` for `path` without holding the localization cache lock.
///
/// For regular files `<= SMALL_INT_FINGERPRINT_LIMIT`, reads the file once so callers can fingerprint
/// the key and parse from memory on a miss without a second read.
fn probe_loc_file_key(path: &Path) -> Option<(LocFileKey, Option<Vec<u8>>)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    let modified_nanos = system_time_to_nanos(meta.modified().ok()?);
    let canonical_path = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    if file_len == 0 {
        return Some((
            LocFileKey {
                canonical_path,
                file_len: 0,
                modified_nanos,
                content_hash: fnv1a_64(&[]),
            },
            Some(Vec::new()),
        ));
    }
    if file_len <= SMALL_INT_FINGERPRINT_LIMIT {
        let raw = fs::read(path).ok()?;
        if raw.len() as u64 != file_len {
            return None;
        }
        let content_hash = fnv1a_64(&raw);
        Some((
            LocFileKey {
                canonical_path,
                file_len,
                modified_nanos,
                content_hash,
            },
            Some(raw),
        ))
    } else {
        Some((
            LocFileKey {
                canonical_path,
                file_len,
                modified_nanos,
                content_hash: 0,
            },
            None,
        ))
    }
}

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
    /// Reads, validates, and parses a `.int` file with process-wide bounded caching keyed by
    /// `(canonical_path, file_len, mtime, small_file_fnv1a_64)`.
    ///
    /// Rejects missing, non-regular, empty, oversized (`> 4 MiB`), and odd-length truncated UTF-16 files
    /// without caching failed reads.
    pub fn load_cached(path: impl AsRef<Path>) -> Result<Arc<Self>, IntFileError> {
        let path = path.as_ref();
        let probed = probe_loc_file_key(path);
        Self::load_preprobed(path, probed)
    }

    fn load_preprobed(
        path: &Path,
        probed: Option<(LocFileKey, Option<Vec<u8>>)>,
    ) -> Result<Arc<Self>, IntFileError> {
        if let Some((key, small_bytes)) = probed {
            if key.file_len == 0 {
                let mut dropped_files = Vec::new();
                let mut dropped_catalogs = Vec::new();
                {
                    let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
                    cache.evict_stale_path(&key.canonical_path, None, &mut dropped_files, &mut dropped_catalogs);
                }
                drop((dropped_files, dropped_catalogs));
                return Err(IntFileError::Empty(path.to_path_buf()));
            }
            if key.file_len > MAX_INT_FILE_BYTES {
                let mut dropped_files = Vec::new();
                let mut dropped_catalogs = Vec::new();
                {
                    let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
                    cache.evict_stale_path(&key.canonical_path, None, &mut dropped_files, &mut dropped_catalogs);
                }
                drop((dropped_files, dropped_catalogs));
                return Err(IntFileError::TooLarge {
                    path: path.to_path_buf(),
                    size: key.file_len,
                    limit: MAX_INT_FILE_BYTES,
                });
            }

            {
                let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
                let seq = cache.bump();
                if let Some((last_used, cached)) = cache.int_files.get_mut(&key) {
                    *last_used = seq;
                    let arc = Arc::clone(cached);
                    #[cfg(test)]
                    {
                        cache.path_stats.entry(key.canonical_path.clone()).or_default().int_hits += 1;
                    }
                    return Ok(arc);
                }
                #[cfg(test)]
                {
                    cache.path_stats.entry(key.canonical_path.clone()).or_default().int_misses += 1;
                }
            }

            let raw = match small_bytes {
                Some(bytes) => bytes,
                None => fs::read(path).map_err(|source| IntFileError::Io {
                    path: path.to_path_buf(),
                    source,
                })?,
            };
            if let Err(err) = validate_int_bytes(path, &raw) {
                let mut dropped_files = Vec::new();
                let mut dropped_catalogs = Vec::new();
                {
                    let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
                    cache.evict_stale_path(&key.canonical_path, None, &mut dropped_files, &mut dropped_catalogs);
                }
                drop((dropped_files, dropped_catalogs));
                return Err(err);
            }

            let parsed = Arc::new(Self::parse_bytes(&raw));
            if raw.len() as u64 == key.file_len {
                let mut dropped_files = Vec::new();
                let mut dropped_catalogs = Vec::new();
                {
                    let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
                    let seq = cache.bump();
                    cache.evict_stale_path(
                        &key.canonical_path,
                        Some(&key),
                        &mut dropped_files,
                        &mut dropped_catalogs,
                    );
                    cache.int_files.insert(key, (seq, Arc::clone(&parsed)));
                    LocalizationCache::evict_lru(&mut cache.int_files, MAX_CACHED_INT_FILES, &mut dropped_files);
                }
                drop((dropped_files, dropped_catalogs));
            }
            return Ok(parsed);
        }

        let meta = fs::metadata(path).map_err(|source| IntFileError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if !meta.is_file() {
            return Err(IntFileError::NotAFile(path.to_path_buf()));
        }
        let file_len = meta.len();
        if file_len == 0 {
            return Err(IntFileError::Empty(path.to_path_buf()));
        }
        if file_len > MAX_INT_FILE_BYTES {
            return Err(IntFileError::TooLarge {
                path: path.to_path_buf(),
                size: file_len,
                limit: MAX_INT_FILE_BYTES,
            });
        }
        let raw = fs::read(path).map_err(|source| IntFileError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        validate_int_bytes(path, &raw)?;
        Ok(Arc::new(Self::parse_bytes(&raw)))
    }

    /// Decodes UTF-16-LE/BE (BOM) or UTF-8/Latin-1 `.int` bytes into an [`IntFile`].
    pub fn parse_bytes(raw: &[u8]) -> Self {
        let text = decode_int_text(raw);
        Self::parse_str(&text)
    }

    /// Parses decoded `.int` text into section/key maps.
    pub fn parse_str(text: &str) -> Self {
        let mut sections: DetMap<String, DetMap<String, String>> = DetMap::new();
        let mut current: Option<(String, DetMap<String, String>)> = None;

        let flush = |sections: &mut DetMap<String, DetMap<String, String>>,
                     current: &mut Option<(String, DetMap<String, String>)>| {
            if let Some((sec, kv)) = current.take()
                && !kv.is_empty()
            {
                if let Some(existing) = sections.get_mut(&sec) {
                    existing.extend(kv);
                } else {
                    sections.insert(sec, kv);
                }
            }
        };

        for raw_line in text.lines() {
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with(';') || line.starts_with("//") {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') && line.len() >= 3 {
                let sec_raw = line[1..line.len() - 1].trim();
                if !sec_raw.is_empty() {
                    let sec = sec_raw.to_ascii_lowercase();
                    if current.as_ref().is_none_or(|(cur_name, _)| cur_name != &sec) {
                        flush(&mut sections, &mut current);
                        current = Some((sec, DetMap::new()));
                    }
                }
                continue;
            }
            if let Some((_, kv)) = &mut current
                && let Some((k, v)) = line.split_once('=')
            {
                let k_trimmed = k.trim();
                if !k_trimmed.is_empty() {
                    kv.insert(k_trimmed.to_ascii_lowercase(), v.trim().to_string());
                }
            }
        }
        flush(&mut sections, &mut current);
        Self { sections }
    }

    /// Looks up `key` inside `section` (both ASCII case-insensitive).
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let sec = get_ascii_ci(&self.sections, section)?;
        get_ascii_ci(sec, key).map(String::as_str)
    }

    /// Iterates `(section_lower, keys_map)` in deterministic order.
    pub fn sections(&self) -> impl Iterator<Item = (&str, &DetMap<String, String>)> {
        self.sections.iter().map(|(k, v)| (k.as_str(), v))
    }
}

fn decode_utf16_direct<const LE: bool>(bytes: &[u8]) -> String {
    let unit_bytes_len = bytes.len() & !1;
    let mut out = String::with_capacity(unit_bytes_len / 2);
    let mut i = 0usize;
    while i < unit_bytes_len {
        let u = if LE {
            u16::from_le_bytes([bytes[i], bytes[i + 1]])
        } else {
            u16::from_be_bytes([bytes[i], bytes[i + 1]])
        };
        i += 2;
        if u < 0x80 {
            out.push(u as u8 as char);
        } else if !(0xD800..=0xDFFF).contains(&u) {
            if let Some(ch) = char::from_u32(u32::from(u)) {
                out.push(ch);
            }
        } else if (0xD800..=0xDBFF).contains(&u) && i < unit_bytes_len {
            let next = if LE {
                u16::from_le_bytes([bytes[i], bytes[i + 1]])
            } else {
                u16::from_be_bytes([bytes[i], bytes[i + 1]])
            };
            if (0xDC00..=0xDFFF).contains(&next) {
                i += 2;
                let cp = 0x1_0000 + ((u32::from(u - 0xD800) << 10) | u32::from(next - 0xDC00));
                if let Some(ch) = char::from_u32(cp) {
                    out.push(ch);
                } else {
                    out.push(char::REPLACEMENT_CHARACTER);
                }
            } else {
                out.push(char::REPLACEMENT_CHARACTER);
            }
        } else {
            out.push(char::REPLACEMENT_CHARACTER);
        }
    }
    out
}

/// Decodes raw `.int` file bytes (UTF-16-LE BOM, UTF-16-BE BOM, UTF-8 BOM, UTF-8, or Latin-1).
pub fn decode_int_text(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        return decode_utf16_direct::<true>(&raw[2..]);
    }
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        return decode_utf16_direct::<false>(&raw[2..]);
    }
    let body = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &raw[3..]
    } else {
        raw
    };
    match std::str::from_utf8(body) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let mut out = String::with_capacity(body.len());
            for &b in body {
                out.push(char::from(b));
            }
            out
        }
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
    let key_pos = find_ascii_ci(raw, b"text=")?;
    let after_eq = &raw[key_pos + 5..];
    let after_eq = after_eq.trim_start();
    if !after_eq.starts_with('"') {
        return None;
    }
    let body = &after_eq[1..];
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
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
    if !input.as_bytes().contains(&b'[') {
        return input.to_string();
    }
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
    let t = tag.trim();
    let stem = t
        .strip_prefix('-')
        .or_else(|| t.strip_prefix('/'))
        .unwrap_or(t);
    stem.eq_ignore_ascii_case("place")
        || stem.eq_ignore_ascii_case("skill")
        || stem.eq_ignore_ascii_case("item")
        || stem.eq_ignore_ascii_case("mission")
        || stem.eq_ignore_ascii_case("npc")
        || stem.eq_ignore_ascii_case("enemy")
        || stem.eq_ignore_ascii_case("badass")
        || stem.eq_ignore_ascii_case("tip")
        || stem.eq_ignore_ascii_case("title")
        || stem.eq_ignore_ascii_case("color")
        || stem.eq_ignore_ascii_case("font")
        || stem.eq_ignore_ascii_case("highlight")
        || (stem.len() >= 6 && stem.as_bytes()[..6].eq_ignore_ascii_case(b"color="))
        || (stem.len() >= 5 && stem.as_bytes()[..5].eq_ignore_ascii_case(b"font="))
        || (stem.len() >= 4 && stem.as_bytes()[..4].eq_ignore_ascii_case(b"img="))
}

/// Normalizes a Wwise VO event name (`Ak_Play_VO_...`, `Play_VO_...`, or bare `vo_...`) into the
/// lowercase `.int` section key used by `WillowGame/Localization/INT/Ake_VO_*.int`.
pub fn normalize_vo_subtitle_key(event_name: &str) -> String {
    let trimmed = event_name.trim();
    let leaf = trimmed.rsplit('.').next().unwrap_or(trimmed);
    let stripped = if leaf.len() >= 8 && leaf.as_bytes()[..8].eq_ignore_ascii_case(b"ak_play_") {
        &leaf[8..]
    } else if leaf.len() >= 5 && leaf.as_bytes()[..5].eq_ignore_ascii_case(b"play_") {
        &leaf[5..]
    } else {
        leaf
    };
    stripped.to_ascii_lowercase()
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

fn read_int_file_bounded(path: &Path) -> Option<Arc<IntFile>> {
    IntFile::load_cached(path).ok()
}

fn ingest_int_file_into(entries: &mut DetMap<String, String>, int_file: &IntFile) {
    let mut indexed: Vec<(usize, String)> = Vec::new();
    for (sec_name, kv) in int_file.sections() {
        indexed.clear();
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
        let joined = if indexed.len() == 1 {
            indexed.pop().map(|(_, t)| t).unwrap_or_default()
        } else {
            indexed.sort_by_key(|(idx, _)| *idx);
            let total_len: usize = indexed
                .iter()
                .map(|(_, t)| t.len())
                .sum::<usize>()
                .saturating_add(indexed.len().saturating_sub(1));
            let mut buf = String::with_capacity(total_len);
            for (i, (_, text)) in indexed.drain(..).enumerate() {
                if i > 0 {
                    buf.push(' ');
                }
                buf.push_str(&text);
            }
            buf
        };
        if !joined.is_empty() {
            let key = normalize_vo_subtitle_key(sec_name);
            entries.insert(key, joined);
        }
    }
}

/// Runtime catalog of verbatim VO subtitles read from `WillowGame/Localization/INT/Ake_VO_*.int`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubtitleCatalog {
    /// Lowercase normalized event key (e.g. `vo_ep2_pt1_01a_live_claptrap`) -> verbatim subtitle.
    entries: Arc<DetMap<String, String>>,
}

impl SubtitleCatalog {
    /// Loads every `Ake_VO_*.int` file under the installed game's `Localization/INT` folder.
    ///
    /// Uses the process-wide bounded `.int`/catalog cache and fans out multi-file scans across
    /// `std::thread::scope` workers, folding per-chunk results in exact deterministic `BTreeMap` order.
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
        Self::load_from_int_paths(&paths)
    }

    fn load_from_int_paths(paths: &[PathBuf]) -> Self {
        if paths.is_empty() {
            return Self::default();
        }
        let worker_count = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 8)
            .min(paths.len());
        let use_parallel = paths.len() >= PARALLEL_INT_SCAN_THRESHOLD && worker_count > 1;

        let probed: Vec<Option<(LocFileKey, Option<Vec<u8>>)>> = if use_parallel {
            let chunk_size = paths.len().div_ceil(worker_count);
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(worker_count);
                for chunk in paths.chunks(chunk_size) {
                    handles.push(scope.spawn(move || {
                        chunk.iter().map(|p| probe_loc_file_key(p)).collect::<Vec<_>>()
                    }));
                }
                handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
            })
        } else {
            paths.iter().map(|p| probe_loc_file_key(p)).collect()
        };

        let catalog_key: Option<SubtitleCatalogCacheKey> = probed
            .iter()
            .map(|item| item.as_ref().map(|(k, _)| k.clone()))
            .collect::<Option<Vec<_>>>()
            .map(|files| SubtitleCatalogCacheKey { files });

        if let Some(ref ckey) = catalog_key {
            let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
            let seq = cache.bump();
            if let Some((last_used, cached)) = cache.subtitle_catalogs.get_mut(ckey) {
                *last_used = seq;
                let entries = Arc::clone(cached);
                return Self { entries };
            }
        }

        let entries = if use_parallel {
            let chunk_size = paths.len().div_ceil(worker_count);
            let mut paired: Vec<(&Path, Option<(LocFileKey, Option<Vec<u8>>)>)> = paths
                .iter()
                .map(PathBuf::as_path)
                .zip(probed)
                .collect();
            let mut chunks: Vec<Vec<(&Path, Option<(LocFileKey, Option<Vec<u8>>)>)>> =
                Vec::with_capacity(worker_count);
            while !paired.is_empty() {
                let take = chunk_size.min(paired.len());
                let rest = paired.split_off(take);
                chunks.push(paired);
                paired = rest;
            }
            let partials: Vec<DetMap<String, String>> = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(chunks.len());
                for chunk in chunks {
                    handles.push(scope.spawn(move || {
                        let mut local = DetMap::new();
                        for (path, item) in chunk {
                            if let Ok(int_file) = IntFile::load_preprobed(path, item) {
                                ingest_int_file_into(&mut local, &int_file);
                            }
                        }
                        local
                    }));
                }
                handles.into_iter().map(|h| h.join().unwrap()).collect()
            });
            let mut iter = partials.into_iter();
            let mut merged = iter.next().unwrap_or_default();
            for partial in iter {
                merged.extend(partial);
            }
            merged
        } else {
            let mut merged = DetMap::new();
            for (path, item) in paths.iter().zip(probed) {
                if let Ok(int_file) = IntFile::load_preprobed(path, item) {
                    ingest_int_file_into(&mut merged, &int_file);
                }
            }
            merged
        };

        let entries = Arc::new(entries);
        if let Some(ckey) = catalog_key {
            let mut dropped_catalogs = Vec::new();
            {
                let mut cache = global_loc_cache().lock().unwrap_or_else(|e| e.into_inner());
                let seq = cache.bump();
                cache.subtitle_catalogs.insert(ckey, (seq, Arc::clone(&entries)));
                LocalizationCache::evict_lru(
                    &mut cache.subtitle_catalogs,
                    MAX_CACHED_SUBTITLE_CATALOGS,
                    &mut dropped_catalogs,
                );
            }
            drop(dropped_catalogs);
        }
        Self { entries }
    }

    #[cfg(test)]
    pub(crate) fn shares_cached_entries(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.entries, &other.entries)
    }

    #[cfg(test)]
    fn load_from_int_paths_sequential_uncached(paths: &[PathBuf]) -> Self {
        let mut entries = DetMap::new();
        for path in paths {
            let Ok(meta) = fs::metadata(path) else { continue };
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INT_FILE_BYTES {
                continue;
            }
            let Ok(raw) = fs::read(path) else { continue };
            if validate_int_bytes(path, &raw).is_err() {
                continue;
            }
            let int_file = IntFile::parse_bytes(&raw);
            ingest_int_file_into(&mut entries, &int_file);
        }
        Self { entries: Arc::new(entries) }
    }

    /// Ingests all `Subtitles[N]` sections from a parsed [`IntFile`].
    pub fn ingest_int_file(&mut self, int_file: &IntFile) {
        ingest_int_file_into(Arc::make_mut(&mut self.entries), int_file);
    }

    /// Inserts a single subtitle entry (useful for unit tests).
    pub fn insert(&mut self, event_name: &str, text: impl Into<String>) {
        let key = normalize_vo_subtitle_key(event_name);
        Arc::make_mut(&mut self.entries).insert(key, text.into());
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

fn open_package_file(path: &Path) -> Option<Arc<Package>> {
    Package::load(path).ok()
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
        get_ascii_ci(&self.missions, mission_key)
    }

    /// Returns the cooked mission title (e.g. for `"M_Ep1_Champion"`).
    pub fn mission_name(&self, mission_key: &str) -> Option<&str> {
        let name = self.get(mission_key)?.mission_name.as_str();
        (!name.is_empty()).then_some(name)
    }

    /// Returns the cooked `ProgressMessage` for `(mission_key, objective_key)`.
    pub fn objective_text(&self, mission_key: &str, objective_key: &str) -> Option<&str> {
        let entry = self.get(mission_key)?;
        let msg = get_ascii_ci(&entry.objectives, objective_key)?.as_str();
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
        get_ascii_ci(&self.interaction_prompts, icon_leaf).map(String::as_str)
    }

    /// Returns the cooked `MissionItemDefinition.ItemName` for `item_leaf` (e.g. `"ID_ClaptrapsEye"`).
    pub fn mission_item_name(&self, item_leaf: &str) -> Option<&str> {
        get_ascii_ci(&self.mission_items, item_leaf).map(String::as_str)
    }

    /// Returns a station display name by station leaf (ASCII case-insensitive).
    pub fn station_name(&self, station_leaf: &str) -> Option<&str> {
        get_ascii_ci(&self.station_names, station_leaf).map(String::as_str)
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
        get_ascii_ci(&self.titlecard_textures, texture_leaf.trim()).map(String::as_str)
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
            .as_deref()
            .map(MissionTextCatalog::extract_from_package)
            .unwrap_or_else(|| MissionTextCatalog::load_from_cooked(cooked_dir));
        let mut opened: Vec<Arc<Package>> = Vec::with_capacity(map_pkg_paths.len() + 1);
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
        let refs: Vec<&Package> = opened.iter().map(Arc::as_ref).collect();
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

    struct LocTempDir(PathBuf);

    impl LocTempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-assets-loc-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for LocTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn encode_utf16le_bom(text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + text.len() * 2);
        out.extend_from_slice(&[0xFF, 0xFE]);
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    fn encode_utf16be_bom(text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + text.len() * 2);
        out.extend_from_slice(&[0xFE, 0xFF]);
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
        out
    }

    fn loc_cache_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn int_file_and_subtitle_catalog_cache_hits_reuse_parsed_data_and_clear_invalidates() {
        let _guard = loc_cache_test_guard();
        clear_localization_cache();

        let dir = LocTempDir::new("cache-hits");
        let int_dir = dir.0.join("WillowGame").join("Localization").join("INT");
        fs::create_dir_all(&int_dir).unwrap();

        let vo_path = int_dir.join("Ake_VO_SynthCache.int");
        let body = "[vo_synth_cache_01]\nSubtitles[0]=(Text=\"Cached line ready.\",Time=0)\n";
        fs::write(&vo_path, encode_utf16le_bom(body)).unwrap();

        // 1. IntFile::load_cached reuses the exact Arc<IntFile> on cache hits.
        let f1 = IntFile::load_cached(&vo_path).unwrap();
        let f2 = IntFile::load_cached(&vo_path).unwrap();
        assert!(Arc::ptr_eq(&f1, &f2));
        let s1 = int_path_cache_stats(&vo_path);
        assert_eq!(s1.int_misses, 1);
        assert_eq!(s1.int_hits, 1);

        // 2. SubtitleCatalog::load_from_game reuses cached IntFile on first catalog build, then hits catalog cache.
        let cat1 = SubtitleCatalog::load_from_game(&dir.0);
        assert_eq!(cat1.lookup("Ak_Play_VO_Synth_Cache_01"), Some("Cached line ready."));
        let s2 = int_path_cache_stats(&vo_path);
        assert_eq!(s2.int_misses, 1, "first catalog load must hit cached IntFile");
        assert_eq!(s2.int_hits, 2);

        let cat2 = SubtitleCatalog::load_from_game(&dir.0);
        assert!(cat1.shares_cached_entries(&cat2));
        let s3 = int_path_cache_stats(&vo_path);
        assert_eq!(s3.int_misses, 1);
        assert_eq!(s3.int_hits, 2, "second catalog load must hit catalog cache directly");

        // 3. clear_localization_cache() forces fresh parsing on subsequent loads.
        clear_localization_cache();
        let f3 = IntFile::load_cached(&vo_path).unwrap();
        assert!(!Arc::ptr_eq(&f1, &f3));
        let cat3 = SubtitleCatalog::load_from_game(&dir.0);
        assert!(!cat1.shares_cached_entries(&cat3));
        assert_eq!(cat3.lookup("Play_VO_Synth_Cache_01"), Some("Cached line ready."));
        let s4 = int_path_cache_stats(&vo_path);
        assert_eq!(s4.int_misses, 2);
    }

    #[test]
    fn same_size_int_rewrite_within_same_mtime_tick_invalidates_cache() {
        let _guard = loc_cache_test_guard();

        let dir = LocTempDir::new("same-size-rewrite");
        let int_dir = dir.0.join("WillowGame").join("Localization").join("INT");
        fs::create_dir_all(&int_dir).unwrap();

        let vo_path = int_dir.join("Ake_VO_Rewrite.int");
        let bytes_a = encode_utf16le_bom(
            "[vo_synth_rewrite_01]\nSubtitles[0]=(Text=\"Alpha line one!\",Time=0)\n",
        );
        let bytes_b = encode_utf16le_bom(
            "[vo_synth_rewrite_01]\nSubtitles[0]=(Text=\"Bravo line two!\",Time=0)\n",
        );
        assert_eq!(bytes_a.len(), bytes_b.len(), "test requires identical byte length");
        assert!((bytes_a.len() as u64) <= SMALL_INT_FINGERPRINT_LIMIT);

        fs::write(&vo_path, &bytes_a).unwrap();
        let f1 = IntFile::load_cached(&vo_path).unwrap();
        let cat1 = SubtitleCatalog::load_from_game(&dir.0);
        assert_eq!(cat1.lookup("Play_VO_Synth_Rewrite_01"), Some("Alpha line one!"));

        // Immediately rewrite in-place with identical byte count (no sleep; exercises small-file FNV-1a hash).
        fs::write(&vo_path, &bytes_b).unwrap();
        let f2 = IntFile::load_cached(&vo_path).unwrap();
        assert!(!Arc::ptr_eq(&f1, &f2), "same-size rewrite must invalidate IntFile cache");
        let cat2 = SubtitleCatalog::load_from_game(&dir.0);
        assert!(!cat1.shares_cached_entries(&cat2), "same-size rewrite must invalidate SubtitleCatalog cache");
        assert_eq!(cat2.lookup("Play_VO_Synth_Rewrite_01"), Some("Bravo line two!"));
    }

    #[test]
    fn corrupt_empty_oversized_and_truncated_utf16_int_files_return_exact_errors() {
        let _guard = loc_cache_test_guard();

        let dir = LocTempDir::new("corrupt-errors");

        // 1. Missing file -> Io.
        let missing = dir.0.join("Missing.int");
        assert!(matches!(IntFile::load_cached(&missing), Err(IntFileError::Io { .. })));

        // 2. Directory path -> NotAFile.
        assert!(matches!(IntFile::load_cached(&dir.0), Err(IntFileError::NotAFile(_))));

        // 3. Empty 0-byte file -> Empty.
        let empty = dir.0.join("Empty.int");
        fs::write(&empty, b"").unwrap();
        assert!(matches!(IntFile::load_cached(&empty), Err(IntFileError::Empty(_))));

        // 4. Oversized file (> MAX_INT_FILE_BYTES) -> TooLarge.
        let huge = dir.0.join("Oversized.int");
        fs::write(&huge, vec![b' '; (MAX_INT_FILE_BYTES as usize) + 1]).unwrap();
        assert!(matches!(
            IntFile::load_cached(&huge),
            Err(IntFileError::TooLarge { size, limit, .. }) if size == MAX_INT_FILE_BYTES + 1 && limit == MAX_INT_FILE_BYTES
        ));

        // 5. Truncated UTF-16LE (BOM + odd byte count) -> TruncatedUtf16.
        let trunc_le = dir.0.join("TruncLe.int");
        let mut le_bytes = encode_utf16le_bom("[vo_trunc]\nSubtitles[0]=(Text=\"Hi\",Time=0)\n");
        le_bytes.pop();
        assert!(!le_bytes.len().is_multiple_of(2));
        fs::write(&trunc_le, &le_bytes).unwrap();
        assert!(matches!(
            IntFile::load_cached(&trunc_le),
            Err(IntFileError::TruncatedUtf16 { byte_len, .. }) if byte_len == le_bytes.len()
        ));

        // 6. Truncated UTF-16BE (BOM + odd byte count) -> TruncatedUtf16.
        let trunc_be = dir.0.join("TruncBe.int");
        let mut be_bytes = encode_utf16be_bom("[vo_trunc]\n");
        be_bytes.pop();
        fs::write(&trunc_be, &be_bytes).unwrap();
        assert!(matches!(
            IntFile::load_cached(&trunc_be),
            Err(IntFileError::TruncatedUtf16 { byte_len, .. }) if byte_len == be_bytes.len()
        ));

        // 7. Cached valid UTF-8 .int overwritten with SAME-SIZE truncated UTF-16LE must NOT serve stale cache.
        let flip = dir.0.join("FlipCorrupt.int");
        let valid_utf8 = b"[vo_flip]\nSubtitles[0]=(Text=\"Valid!!\",Time=0)\n"; // 47 bytes (odd)
        assert!(!valid_utf8.len().is_multiple_of(2));
        fs::write(&flip, valid_utf8).unwrap();
        let loaded = IntFile::load_cached(&flip).unwrap();
        assert!(loaded.get("vo_flip", "subtitles[0]").is_some());

        let mut same_len_trunc = vec![0xFFu8, 0xFEu8];
        same_len_trunc.resize(valid_utf8.len(), b'A');
        assert_eq!(same_len_trunc.len(), valid_utf8.len());
        fs::write(&flip, &same_len_trunc).unwrap();
        assert!(matches!(
            IntFile::load_cached(&flip),
            Err(IntFileError::TruncatedUtf16 { byte_len, .. }) if byte_len == valid_utf8.len()
        ));

        // 8. Duplicate section headers merge cleanly with last-key-wins semantics and ignore empty sections.
        let dup_ini = "[sec_empty]\n[sec_dup]\nKeyA=first\nKeyB=keep\n[sec_dup]\nKeyA=second\nKeyC=added\n";
        let dup = IntFile::parse_str(dup_ini);
        assert_eq!(dup.get("sec_empty", "KeyA"), None);
        assert_eq!(dup.get("sec_dup", "keya"), Some("second"));
        assert_eq!(dup.get("SEC_DUP", "KEYB"), Some("keep"));
        assert_eq!(dup.get("sec_dup", "keyc"), Some("added"));
    }

    #[test]
    fn parallel_multi_file_int_catalog_scan_matches_sequential_identically() {
        let _guard = loc_cache_test_guard();

        let dir = LocTempDir::new("parallel-scan");
        let int_dir = dir.0.join("WillowGame").join("Localization").join("INT");
        fs::create_dir_all(&int_dir).unwrap();

        let mut paths = Vec::new();
        for idx in 0..12usize {
            let path = int_dir.join(format!("Ake_VO_Synth_{idx:02}.int"));
            let content = format!(
                "[vo_synth_item_{idx:02}_live_bot]\n\
                 Subtitles[1]=(Text=\"Part two for [npc]Bot{idx:02}[-npc].\",Time=1.5)\n\
                 Subtitles[0]=(Text=\"Part one at [place]Zone{idx:02}[-place].\",Time=0)\n\
                 [vo_synth_shared_override]\n\
                 Subtitles[0]=(Text=\"Winner from file {idx:02}\",Time=0)\n"
            );
            let bytes = match idx % 4 {
                0 => encode_utf16le_bom(&content),
                1 => encode_utf16be_bom(&content),
                2 => {
                    let mut b = vec![0xEF, 0xBB, 0xBF];
                    b.extend_from_slice(content.as_bytes());
                    b
                }
                _ => content.into_bytes(),
            };
            fs::write(&path, bytes).unwrap();
            paths.push(path);
        }

        // Also place an empty file and a truncated UTF-16 file in the same directory; both must be skipped cleanly.
        let empty_path = int_dir.join("Ake_VO_Synth_98_Empty.int");
        fs::write(&empty_path, b"").unwrap();
        paths.push(empty_path);

        let trunc_path = int_dir.join("Ake_VO_Synth_99_Trunc.int");
        let mut trunc_bytes = encode_utf16le_bom("[vo_bad]\nSubtitles[0]=(Text=\"Broken\",Time=0)\n");
        trunc_bytes.pop();
        fs::write(&trunc_path, trunc_bytes).unwrap();
        paths.push(trunc_path);

        paths.sort();

        let sequential = SubtitleCatalog::load_from_int_paths_sequential_uncached(&paths);
        let parallel = SubtitleCatalog::load_from_game(&dir.0);

        assert_eq!(parallel, sequential, "parallel catalog scan must match sequential identically");
        assert_eq!(parallel.len(), 13); // 12 unique + 1 shared override
        assert_eq!(
            parallel.lookup("Ak_Play_VO_Synth_Shared_Override"),
            Some("Winner from file 11"),
            "later-sorted file must deterministically override earlier file"
        );
        assert_eq!(
            parallel.lookup("Ak_Play_VO_Synth_Item_05_EchoX_Bot"),
            Some("Part one at Zone05. Part two for Bot05.")
        );
        assert_eq!(parallel.lookup("vo_bad"), None);
    }

    #[test]
    fn decode_int_text_utf16_matches_from_utf16_lossy_including_surrogates() {
        // ASCII, BMP non-ASCII, valid surrogate pair (U+1F600), lone high surrogate,
        // lone high surrogate followed by valid surrogate pair, lone low surrogate.
        let units: &[u16] = &[
            b'A' as u16,
            0x00E9, // é
            0xD83D,
            0xDE00, // 😀
            0xD83D, // lone high before ASCII
            b'Z' as u16,
            0xD83D, // lone high before valid pair
            0xD83D,
            0xDE00,
            0xDE00, // lone low
            0xD83D, // trailing lone high
        ];
        let expected = String::from_utf16_lossy(units);

        let mut le = vec![0xFFu8, 0xFEu8];
        let mut be = vec![0xFEu8, 0xFFu8];
        for &u in units {
            le.extend_from_slice(&u.to_le_bytes());
            be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_int_text(&le), expected);
        assert_eq!(decode_int_text(&be), expected);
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
