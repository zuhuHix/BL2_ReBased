//! Owner: lane W1-PKG. `Package` and its loading (architecture section 3.2): the port of the C++ `Package::load`,
//! `object`, `path` and `findExport` (`src/package.cpp`). `PackageId` is final from the scaffold (architecture
//! section 15).
//!
//! Loading reads the file, decodes it with `ow_container::decode_package` (fully compressed, partially compressed,
//! or returned as is), then reads the summary and the three tables from the decoded bytes. Every check of the C++
//! loader is here in the same order and with the same message, so a refused file is refused with the C++ text.
//! [`Package::from_decoded`] reads bytes that are already decoded (synthetic fixtures, tools that decode
//! themselves).
//!
//! `Package` is `Send + Sync` and shared as `Arc<Package>` (decision D18).

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_container::ContainerError;
use ow_core::{IdentError, PackageName};

use crate::header::{self, HeaderError};
use crate::reader::{ReadError, Reader};
use crate::tables::{self, ObjectEntry, TableError};

/// The index of a package in a `PackageStore`, stable for one store.
pub type PackageId = u32;

/// How deep an outer chain may be before `path_of` refuses it (the C++ `Package::path` bound).
pub const MAX_OUTER_DEPTH: usize = 256;

/// Why a package could not be loaded or an object in it could not be named. `Display` gives the C++ exception
/// text, which the CLI prints after `ow-package: `.
///
/// It stays `Clone + PartialEq + Eq` so tests can compare errors: any future cause that is neither (an `io::Error`, a
/// boxed error) is carried as its text (a `String` field), never as the error value itself, so the derives stay.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageError {
    /// "cannot open input package" (the file could not be read).
    Open,
    Container(ContainerError),
    Header(HeaderError),
    Table(TableError),
    Read(ReadError),
    /// "cyclic or excessively deep object outer chain"
    OuterChain,
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackageError::Open => f.write_str("cannot open input package"),
            // A bad magic prints the C++ text alone, as `src/container.cpp` throws it (rule R7); `source()` is
            // then empty. Any other container error's own text is its `source()`, so a chained reporter prints it once.
            PackageError::Container(e @ ContainerError::BadMagic) => e.fmt(f),
            PackageError::Container(_) => f.write_str("cannot decode the package container"),
            PackageError::Header(e) => e.fmt(f),
            PackageError::Table(e) => e.fmt(f),
            PackageError::Read(e) => e.fmt(f),
            PackageError::OuterChain => f.write_str("cyclic or excessively deep object outer chain"),
        }
    }
}

impl std::error::Error for PackageError {
    /// The container error behind [`PackageError::Container`]; the other variants print their whole cause.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PackageError::Container(ContainerError::BadMagic) => None,
            PackageError::Container(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ContainerError> for PackageError {
    fn from(e: ContainerError) -> Self {
        PackageError::Container(e)
    }
}
impl From<HeaderError> for PackageError {
    fn from(e: HeaderError) -> Self {
        PackageError::Header(e)
    }
}
impl From<TableError> for PackageError {
    fn from(e: TableError) -> Self {
        PackageError::Table(e)
    }
}
impl From<ReadError> for PackageError {
    fn from(e: ReadError) -> Self {
        PackageError::Read(e)
    }
}

/// A loaded package: its decoded bytes and its three tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The absolute, lexically normal path it was loaded from (empty for bytes given directly).
    pub source: PathBuf,
    /// The file stem, as the C++ `packageName` (`path.stem()`). Kept as text: a stem may hold characters a
    /// [`PackageName`] refuses (see [`Package::package_name`]).
    pub name: String,
    pub version: u16,
    pub licensee: u16,
    /// The decoded package bytes; export offsets point into these.
    pub data: Vec<u8>,
    pub names: Vec<String>,
    /// Import `-1` is `imports[0]`.
    pub imports: Vec<ObjectEntry>,
    /// Export `1` is `exports[0]`.
    pub exports: Vec<ObjectEntry>,
}

impl Package {
    /// Reads, decodes and parses the package file at `path` (C++ `Package::load`), recovering canonical mixed-case
    /// package names when a lowercase file stem (as on Linux Aspyr installs) matches a mixed-case NameTable entry or
    /// known UE3/BL2 core script package.
    ///
    /// Backed by a process-wide weak + bounded recent-pin cache with concurrent in-flight coalescing keyed on
    /// `(normalized_path, file_len, modified_nanos)`: concurrent callers requesting the same unchanged file decode it
    /// once, sequential callers within the bounded pin window (or while any caller still holds the `Arc<Package>`)
    /// share the existing `Arc<Package>`, and any change to file length or modification time invalidates cleanly.
    pub fn load(path: &Path) -> Result<Arc<Package>, PackageError> {
        global_load_cache().load(path)
    }

    /// Convenience alias for [`Package::load`] accepting any `AsRef<Path>`.
    pub fn load_shared(path: impl AsRef<Path>) -> Result<Arc<Package>, PackageError> {
        Self::load(path.as_ref())
    }

    /// Clears the process-wide `Package::load` cache (both the bounded recent-pin ring and the weak lookup table).
    ///
    /// Already-handed-out `Arc<Package>` handles stay valid; in-flight loads that began prior to this call finish
    /// normally for their callers without repopulating the cleared cache.
    pub fn clear_load_cache() {
        global_load_cache().clear();
    }

    /// Shrinks the process-wide `Package::load` recent-pin ring to at most `max_entries` packages and `max_bytes`
    /// estimated decoded bytes, and compacts dead entries from the weak table.
    pub fn trim_load_cache(max_entries: usize, max_bytes: usize) {
        global_load_cache().trim(max_entries, max_bytes);
    }

    /// Decodes `raw` (a package file's bytes) with `ow_container::decode_package` and parses the result.
    pub fn from_bytes(source: PathBuf, name: String, raw: &[u8]) -> Result<Package, PackageError> {
        let data = ow_container::decode_package(raw)?;
        Package::from_decoded(source, name, data)
    }

    /// Parses already decoded package bytes: the summary, then the name, import and export tables, with the C++
    /// loader's checks in its order.
    pub fn from_decoded(source: PathBuf, name: String, data: Vec<u8>) -> Result<Package, PackageError> {
        let summary = header::read_summary(&data)?;
        let mut r = Reader::new(&data);
        let names = tables::read_names(&mut r, summary.name_count, summary.name_offset)?;
        let imports = tables::read_imports(
            &mut r,
            &names,
            summary.import_count,
            summary.import_offset,
            summary.export_count,
        )?;
        let exports = tables::read_exports(
            &mut r,
            &names,
            summary.import_count,
            summary.export_count,
            summary.export_offset,
        )?;
        Ok(Package {
            source,
            name,
            version: summary.version,
            licensee: summary.licensee,
            data,
            names,
            imports,
            exports,
        })
    }

    /// The stem as a [`PackageName`], for the store and resolvers; fails where the stem is not a valid package name.
    pub fn package_name(&self) -> Result<PackageName, IdentError> {
        PackageName::parse(&self.name)
    }

    /// A reader over the decoded bytes, at position 0 with no limit.
    pub fn reader(&self) -> Reader<'_> {
        Reader::new(&self.data)
    }

    /// The import (`index < 0`) or export (`index > 0`) entry; 0 and out-of-range indices are refused with
    /// "invalid object reference" (C++ `Package::object`).
    pub fn object(&self, index: i32) -> Result<&ObjectEntry, PackageError> {
        let wide = i64::from(index);
        if index == 0 || wide < -(self.imports.len() as i64) || wide > self.exports.len() as i64 {
            return Err(PackageError::Read(ReadError::InvalidReference));
        }
        let entry = if index < 0 {
            &self.imports[(-wide - 1) as usize]
        } else {
            &self.exports[(wide - 1) as usize]
        };
        Ok(entry)
    }

    /// The object's path: the names of its outer chain, outermost first, joined with `.` (C++ `Package::path`).
    /// 0 is the empty path. A cycle or a chain of more than [`MAX_OUTER_DEPTH`] links is refused.
    pub fn path_of(&self, reference: i32) -> Result<String, PackageError> {
        let mut parts: Vec<&str> = Vec::new();
        let mut seen: Vec<i32> = Vec::new();
        let mut index = reference;
        while index != 0 {
            if seen.contains(&index) || parts.len() >= MAX_OUTER_DEPTH {
                return Err(PackageError::OuterChain);
            }
            seen.push(index);
            let current = self.object(index)?;
            parts.push(current.name.as_str());
            index = current.outer;
        }
        // C++ `Package::path`: a `.` goes in only when the text built so far is non-empty, so a leading outer with an
        // empty name adds no separator (`""` then `Thing` gives `Thing`, not `.Thing`).
        let mut result = String::new();
        for part in parts.iter().rev() {
            if !result.is_empty() {
                result.push('.');
            }
            result.push_str(part);
        }
        Ok(result)
    }

    /// The first export whose path equals `object_path`, compared with ASCII case folded (C++ `findExport`, which
    /// folds with `tolower` in the C locale). A leading `<package name>.` is dropped first. `Ok(None)` when no export
    /// matches; an export whose path cannot be built fails the search, as in the C++.
    pub fn find_export(&self, object_path: &str) -> Result<Option<i32>, PackageError> {
        let prefix = format!("{}.", self.name);
        let wanted = if starts_with_folded(object_path, &prefix) {
            &object_path[prefix.len()..]
        } else {
            object_path
        };
        for index in 1..=self.exports.len() as i32 {
            if self.path_of(index)?.eq_ignore_ascii_case(wanted) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}

/// C++ `std::filesystem::path::lexically_normal`, from the text alone (no file system access): what `Package::load`
/// keeps of `absolute(path)` (`src/package.cpp`) and what `PackageStore` keys on. `std::path::absolute` already
/// resolves `.` and `..` on Windows but keeps `..` on POSIX, and Rust's `components()` drops the trailing separator
/// the C++ form keeps, so the steps of the standard ([fs.path.generic]) are done here:
///
/// - Separators become one preferred separator (`\` on Windows, `/` elsewhere), in the root name too.
/// - `.` goes. `name/..` goes (a `name` that is not `..`). Directly under a root directory (`/`, `C:\`) a `..` goes;
///   after a drive with no root directory (`C:..\X.upk`) and in a relative path, a leading `..` is kept.
/// - A trailing separator is kept, and so is the one a final `.` or `name/..` leaves (`a/b/` -> `a\b\`,
///   `a/.` -> `a\`, `a/b/..` -> `a\` on Windows), except after a final `..` (`a/../../` -> `..`).
/// - An empty result is `.`; an empty path stays empty.
/// - A UNC path's root name is `\\server` and its share an ordinary name (`\\server\share\..` -> `\\server\`), as
///   MSVC parses it. Other prefixes (`\\?\C:`, `\\.\`) are kept as `std::path` reads them.
///
/// The cases in the tests are what MSVC 14.50's `lexically_normal` printed for them (a local probe).
pub(crate) fn lexically_normal(path: &Path) -> PathBuf {
    use std::ffi::{OsStr, OsString};
    use std::path::{Component, Prefix};
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    let sep = if cfg!(windows) { "\\" } else { "/" };
    let is_sep = |b: u8| b == b'/' || (cfg!(windows) && b == b'\\');

    let mut root_name = OsString::new();
    let mut prefix_len = 0;
    let mut has_root = false;
    let mut names: Vec<&OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(p) => {
                prefix_len = p.as_os_str().len();
                if let Prefix::UNC(server, share) = p.kind() {
                    root_name.push(r"\\");
                    root_name.push(server);
                    has_root = true;
                    names.push(share);
                } else {
                    root_name.push(p.as_os_str());
                }
            }
            Component::RootDir => has_root = true,
            Component::CurDir => {}
            Component::ParentDir => match names.last() {
                Some(last) if *last != ".." => {
                    names.pop();
                }
                None if has_root => {}
                _ => names.push(OsStr::new("..")),
            },
            Component::Normal(name) => names.push(name),
        }
    }

    // The raw text after the prefix tells whether it ended in a separator, a `.` or a `..`; each leaves a trailing
    // separator in the C++ form unless nothing or a `..` is left before it.
    let raw = path.as_os_str().as_encoded_bytes();
    let rest = raw.get(prefix_len..).unwrap_or_default();
    let last_element = rest.rsplit(|&b| is_sep(b)).next().unwrap_or_default();
    let ends_open = rest.last().is_some_and(|&b| is_sep(b)) || last_element == b"." || last_element == b"..";
    let trailing = ends_open && names.last().is_some_and(|last| *last != "..");

    let mut out = root_name;
    if has_root {
        out.push(sep);
    }
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        out.push(name);
    }
    if trailing {
        out.push(sep);
    }
    if out.is_empty() {
        out.push(".");
    }
    PathBuf::from(out)
}

/// Well-known UE3 / Borderlands 2 core script package stems used as a fallback when a lowercase filename stem
/// (such as on Linux Aspyr installs) has no mixed-case match in the package's NameTable.
const CANONICAL_CORE_PACKAGE_NAMES: &[(&str, &str)] = &[
    ("core", "Core"),
    ("engine", "Engine"),
    ("willowgame", "WillowGame"),
    ("gearboxframework", "GearboxFramework"),
    ("gameframework", "GameFramework"),
    ("gfxui", "GFxUI"),
    ("akaudio", "AkAudio"),
    ("ipdrv", "IpDrv"),
    ("onlinesubsystemsteamworks", "OnlineSubsystemSteamworks"),
    ("onlinesubsystempc", "OnlineSubsystemPC"),
];

/// Recovers a canonical mixed-case package name for a lowercase file stem (such as Linux Aspyr `.upk` files
/// `engine.upk`, `core.upk`, `willowgame.upk`, `sanctuary_p.upk`).
///
/// - If `stem` already contains any ASCII uppercase letter (e.g. `"Engine"`, `"Sanctuary_P"` on Windows), returns
///   `stem` unchanged.
/// - Otherwise searches `names` (the package's NameTable) for the first entry matching `stem` ignoring ASCII case
///   that contains at least one ASCII uppercase letter.
/// - If none is found, checks the well-known UE3/BL2 core script package fallback table.
/// - Otherwise returns `stem` unchanged so synthetic lowercase test packages keep their stem.
pub fn canonicalize_package_name(stem: &str, names: &[String]) -> String {
    if stem.is_empty() || stem.bytes().any(|b| b.is_ascii_uppercase()) {
        return stem.to_string();
    }
    if let Some(found) = names
        .iter()
        .find(|n| n.eq_ignore_ascii_case(stem) && n.bytes().any(|b| b.is_ascii_uppercase()))
    {
        return found.clone();
    }
    for &(lower, canonical) in CANONICAL_CORE_PACKAGE_NAMES {
        if stem == lower {
            return canonical.to_string();
        }
    }
    stem.to_string()
}

fn starts_with_folded(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Maximum number of recently loaded packages kept strongly pinned in the process-wide `Package::load` cache so
/// sequential startup phases share a single decode after earlier callers drop their `Arc<Package>`.
const DEFAULT_RECENT_MAX_ENTRIES: usize = 8;

/// Maximum combined estimated decoded byte footprint of strongly pinned packages in the process-wide `Package::load`
/// cache (256 MiB). Packages still held by external callers remain reusable via the weak table even after eviction.
const DEFAULT_RECENT_MAX_BYTES: usize = 256 * 1024 * 1024;

/// Dead weak-entry slack above `recent.len()` before an opportunistic compaction sweeps dead `Weak<Package>` entries.
const WEAK_PRUNE_SLACK: usize = 16;

/// Upper bound on in-flight retries (after a leader panic or mid-read size mismatch) before decoding directly.
const MAX_IN_FLIGHT_RETRIES: usize = 2;

/// Small files (at or below 256 KiB, covering all synthetic `.upk` test fixtures) include a full FNV-1a
/// content fingerprint in [`PackageCacheKey`] so rapid in-place same-size rewrites within one filesystem
/// `mtime` clock tick (e.g., Windows NTFS's ~15.6 ms granularity) never serve stale cached packages.
/// Multi-megabyte cooked game packages skip the fingerprint read on cache hits.
const SMALL_FILE_FINGERPRINT_LIMIT: u64 = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PackageCacheKey {
    path: PathBuf,
    file_len: u64,
    modified_nanos: i128,
    content_hash: u64,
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

fn cache_key_for(path: &Path, source: &Path) -> Option<PackageCacheKey> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    let modified = meta.modified().ok()?;
    let content_hash = if file_len <= SMALL_FILE_FINGERPRINT_LIMIT {
        let raw = std::fs::read(path).ok()?;
        if raw.len() as u64 != file_len {
            return None;
        }
        fnv1a_64(&raw)
    } else {
        0
    };
    Some(PackageCacheKey {
        path: source.to_path_buf(),
        file_len,
        modified_nanos: system_time_to_nanos(modified),
        content_hash,
    })
}

fn package_estimated_bytes(pkg: &Package) -> usize {
    pkg.data
        .len()
        .saturating_add(
            pkg.imports
                .len()
                .saturating_mul(std::mem::size_of::<ObjectEntry>()),
        )
        .saturating_add(
            pkg.exports
                .len()
                .saturating_mul(std::mem::size_of::<ObjectEntry>()),
        )
        .saturating_add(
            pkg.names
                .len()
                .saturating_mul(std::mem::size_of::<String>()),
        )
}

fn load_uncached(path: &Path, source: PathBuf) -> Result<(Package, u64), PackageError> {
    let raw = std::fs::read(path).map_err(|_| PackageError::Open)?;
    let raw_len = raw.len() as u64;
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut pkg = Package::from_bytes(source, name, &raw)?;
    pkg.name = canonicalize_package_name(&pkg.name, &pkg.names);
    Ok((pkg, raw_len))
}

enum InFlightOutcome {
    Pending,
    Ready(Arc<Package>),
    Failed(PackageError),
    Retry,
}

struct InFlightSlot {
    state: Mutex<InFlightOutcome>,
    ready: Condvar,
}

impl InFlightSlot {
    fn new() -> Self {
        Self {
            state: Mutex::new(InFlightOutcome::Pending),
            ready: Condvar::new(),
        }
    }

    fn finish(&self, outcome: InFlightOutcome) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            *guard = outcome;
        }
        self.ready.notify_all();
    }

    fn wait(&self, #[cfg(test)] waiters_parked: &std::sync::atomic::AtomicUsize) -> InFlightOutcome {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(test)]
        let mut parked = false;
        while matches!(*guard, InFlightOutcome::Pending) {
            #[cfg(test)]
            if !parked {
                parked = true;
                waiters_parked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            guard = self.ready.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        match &*guard {
            InFlightOutcome::Pending => unreachable!(),
            InFlightOutcome::Ready(pkg) => InFlightOutcome::Ready(Arc::clone(pkg)),
            InFlightOutcome::Failed(err) => InFlightOutcome::Failed(err.clone()),
            InFlightOutcome::Retry => InFlightOutcome::Retry,
        }
    }
}

struct RecentEntry {
    key: PackageCacheKey,
    package: Arc<Package>,
    bytes: usize,
}

struct CacheState {
    weak: BTreeMap<PackageCacheKey, Weak<Package>>,
    recent: VecDeque<RecentEntry>,
    recent_bytes: usize,
    in_flight: BTreeMap<PackageCacheKey, Arc<InFlightSlot>>,
    generation: u64,
    #[cfg(test)]
    decode_counts: BTreeMap<PathBuf, usize>,
}

impl CacheState {
    fn new() -> Self {
        Self {
            weak: BTreeMap::new(),
            recent: VecDeque::new(),
            recent_bytes: 0,
            in_flight: BTreeMap::new(),
            generation: 0,
            #[cfg(test)]
            decode_counts: BTreeMap::new(),
        }
    }

    fn touch_recent(
        &mut self,
        key: &PackageCacheKey,
        pkg: &Arc<Package>,
        max_entries: usize,
        max_bytes: usize,
        to_drop: &mut Vec<Arc<Package>>,
    ) {
        if let Some(pos) = self.recent.iter().position(|entry| &entry.key == key) {
            if let Some(entry) = self.recent.remove(pos) {
                self.recent.push_back(entry);
            }
            self.enforce_recent_budget(max_entries, max_bytes, to_drop);
            return;
        }

        // Remove stale entries for the same normalized path (older or equal mtime) from both structures.
        // Never let a slower, older leader evict a strictly newer entry for the same path.
        let mut i = 0;
        while i < self.recent.len() {
            if self.recent[i].key.path == key.path
                && self.recent[i].key.modified_nanos <= key.modified_nanos
            {
                if let Some(stale) = self.recent.remove(i) {
                    self.recent_bytes = self.recent_bytes.saturating_sub(stale.bytes);
                    self.weak.remove(&stale.key);
                    to_drop.push(stale.package);
                }
            } else {
                i += 1;
            }
        }
        let stale_weak_keys: Vec<PackageCacheKey> = self
            .weak
            .range(
                PackageCacheKey {
                    path: key.path.clone(),
                    file_len: 0,
                    modified_nanos: i128::MIN,
                    content_hash: 0,
                }..=PackageCacheKey {
                    path: key.path.clone(),
                    file_len: u64::MAX,
                    modified_nanos: i128::MAX,
                    content_hash: u64::MAX,
                },
            )
            .map(|(k, _)| k.clone())
            .filter(|k| k != key && k.modified_nanos <= key.modified_nanos)
            .collect();
        for stale_key in stale_weak_keys {
            self.weak.remove(&stale_key);
        }

        let bytes = package_estimated_bytes(pkg);
        if max_entries > 0 && bytes <= max_bytes {
            self.recent.push_back(RecentEntry {
                key: key.clone(),
                package: Arc::clone(pkg),
                bytes,
            });
            self.recent_bytes = self.recent_bytes.saturating_add(bytes);
        }
        self.enforce_recent_budget(max_entries, max_bytes, to_drop);
    }

    fn enforce_recent_budget(
        &mut self,
        max_entries: usize,
        max_bytes: usize,
        to_drop: &mut Vec<Arc<Package>>,
    ) {
        while self.recent.len() > max_entries || self.recent_bytes > max_bytes {
            let Some(evicted) = self.recent.pop_front() else {
                self.recent_bytes = 0;
                break;
            };
            self.recent_bytes = self.recent_bytes.saturating_sub(evicted.bytes);
            if Arc::strong_count(&evicted.package) == 1 {
                self.weak.remove(&evicted.key);
            }
            to_drop.push(evicted.package);
        }
    }

    fn prune_dead_weak(&mut self) {
        if self.weak.len() > self.recent.len().saturating_add(WEAK_PRUNE_SLACK) {
            self.weak.retain(|_, w| w.strong_count() > 0);
        }
    }
}

enum LookupAction {
    Hit(Arc<Package>),
    Wait(Arc<InFlightSlot>),
    Lead {
        slot: Arc<InFlightSlot>,
        generation: u64,
    },
}

struct PackageLoadCache {
    state: Mutex<CacheState>,
    max_entries: usize,
    max_bytes: usize,
    #[cfg(test)]
    decode_count: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    waiters_parked: std::sync::atomic::AtomicUsize,
}

impl PackageLoadCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            state: Mutex::new(CacheState::new()),
            max_entries,
            max_bytes,
            #[cfg(test)]
            decode_count: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            waiters_parked: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn load(&self, path: &Path) -> Result<Arc<Package>, PackageError> {
        self.load_with(path, load_uncached)
    }

    fn load_with<F>(&self, path: &Path, mut loader: F) -> Result<Arc<Package>, PackageError>
    where
        F: FnMut(&Path, PathBuf) -> Result<(Package, u64), PackageError>,
    {
        let source = lexically_normal(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()));
        let mut retries = 0usize;
        loop {
            let Some(key) = cache_key_for(path, &source) else {
                self.record_decode(&source);
                let (pkg, _) = loader(path, source)?;
                return Ok(Arc::new(pkg));
            };
            match self.begin_lookup(&key) {
                LookupAction::Hit(pkg) => return Ok(pkg),
                LookupAction::Wait(slot) => {
                    #[cfg(test)]
                    let outcome = slot.wait(&self.waiters_parked);
                    #[cfg(not(test))]
                    let outcome = slot.wait();
                    match outcome {
                        InFlightOutcome::Pending => unreachable!(),
                        InFlightOutcome::Ready(pkg) => return Ok(pkg),
                        InFlightOutcome::Failed(err) => return Err(err),
                        InFlightOutcome::Retry => {
                            retries += 1;
                            if retries > MAX_IN_FLIGHT_RETRIES {
                                self.record_decode(&source);
                                let (pkg, _) = loader(path, source)?;
                                return Ok(Arc::new(pkg));
                            }
                        }
                    }
                }
                LookupAction::Lead { slot, generation } => {
                    let guard = InFlightGuard {
                        cache: self,
                        key: key.clone(),
                        slot,
                        finished: false,
                    };
                    self.record_decode(&source);
                    match loader(path, source.clone()) {
                        Ok((pkg, raw_len)) => {
                            let pkg = Arc::new(pkg);
                            if raw_len == key.file_len {
                                return Ok(guard.finish_ok(pkg, generation));
                            }
                            guard.finish_retry();
                            return Ok(pkg);
                        }
                        Err(err) => return Err(guard.finish_err(err)),
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn record_decode(&self, source: &Path) {
        self.decode_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *state.decode_counts.entry(source.to_path_buf()).or_insert(0) += 1;
    }

    #[cfg(not(test))]
    fn record_decode(&self, _source: &Path) {}

    fn begin_lookup(&self, key: &PackageCacheKey) -> LookupAction {
        let mut to_drop = Vec::new();
        let action = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(weak) = state.weak.get(key) {
                if let Some(pkg) = weak.upgrade() {
                    state.touch_recent(key, &pkg, self.max_entries, self.max_bytes, &mut to_drop);
                    LookupAction::Hit(pkg)
                } else {
                    state.weak.remove(key);
                    Self::join_or_lead(&mut state, key)
                }
            } else {
                Self::join_or_lead(&mut state, key)
            }
        };
        drop(to_drop);
        action
    }

    fn join_or_lead(state: &mut CacheState, key: &PackageCacheKey) -> LookupAction {
        if let Some(slot) = state.in_flight.get(key) {
            return LookupAction::Wait(Arc::clone(slot));
        }
        let slot = Arc::new(InFlightSlot::new());
        state.in_flight.insert(key.clone(), Arc::clone(&slot));
        LookupAction::Lead {
            slot,
            generation: state.generation,
        }
    }

    fn clear(&self) {
        let dropped_recent = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.generation = state.generation.wrapping_add(1);
            state.weak.clear();
            state.recent_bytes = 0;
            std::mem::take(&mut state.recent)
        };
        drop(dropped_recent);
    }

    fn trim(&self, max_entries: usize, max_bytes: usize) {
        let mut to_drop = Vec::new();
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.enforce_recent_budget(max_entries, max_bytes, &mut to_drop);
            state.weak.retain(|_, w| w.strong_count() > 0);
        }
        drop(to_drop);
    }

    #[cfg(test)]
    fn decode_count(&self) -> usize {
        self.decode_count.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    fn decode_count_for(&self, path: &Path) -> usize {
        let source = lexically_normal(&std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()));
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.decode_counts.get(&source).copied().unwrap_or(0)
    }

    #[cfg(test)]
    fn waiters_parked(&self) -> usize {
        self.waiters_parked.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    fn snapshot_counts(&self) -> (usize, usize, usize, usize) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (
            state.weak.len(),
            state.recent.len(),
            state.recent_bytes,
            state.in_flight.len(),
        )
    }
}

struct InFlightGuard<'a> {
    cache: &'a PackageLoadCache,
    key: PackageCacheKey,
    slot: Arc<InFlightSlot>,
    finished: bool,
}

impl InFlightGuard<'_> {
    fn finish_ok(mut self, pkg: Arc<Package>, generation: u64) -> Arc<Package> {
        let mut to_drop = Vec::new();
        {
            let mut state = self.cache.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::remove_slot_locked(&mut state, &self.key, &self.slot);
            if state.generation == generation {
                state.weak.insert(self.key.clone(), Arc::downgrade(&pkg));
                state.touch_recent(
                    &self.key,
                    &pkg,
                    self.cache.max_entries,
                    self.cache.max_bytes,
                    &mut to_drop,
                );
                state.prune_dead_weak();
            }
        }
        self.slot.finish(InFlightOutcome::Ready(Arc::clone(&pkg)));
        self.finished = true;
        drop(to_drop);
        pkg
    }

    fn finish_retry(mut self) {
        {
            let mut state = self.cache.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::remove_slot_locked(&mut state, &self.key, &self.slot);
        }
        self.slot.finish(InFlightOutcome::Retry);
        self.finished = true;
    }

    fn finish_err(mut self, err: PackageError) -> PackageError {
        {
            let mut state = self.cache.state.lock().unwrap_or_else(|e| e.into_inner());
            Self::remove_slot_locked(&mut state, &self.key, &self.slot);
        }
        self.slot.finish(InFlightOutcome::Failed(err.clone()));
        self.finished = true;
        err
    }

    fn remove_slot_locked(state: &mut CacheState, key: &PackageCacheKey, slot: &Arc<InFlightSlot>) {
        if let Some(current) = state.in_flight.get(key)
            && Arc::ptr_eq(current, slot)
        {
            state.in_flight.remove(key);
        }
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            {
                let mut state = self.cache.state.lock().unwrap_or_else(|e| e.into_inner());
                Self::remove_slot_locked(&mut state, &self.key, &self.slot);
            }
            self.slot.finish(InFlightOutcome::Retry);
        }
    }
}

fn global_load_cache() -> &'static PackageLoadCache {
    static CACHE: OnceLock<PackageLoadCache> = OnceLock::new();
    CACHE.get_or_init(|| PackageLoadCache::new(DEFAULT_RECENT_MAX_ENTRIES, DEFAULT_RECENT_MAX_BYTES))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// The synthetic package of `tests/package_test.py` (invented values: one name, one import, one export).
    fn valid() -> Vec<u8> {
        let mut data = le(&[0x9E2A83C1, 832 | (46 << 16), 48, 0, 0, 1, 48, 1, 93, 1, 65, 0]);
        data.extend_from_slice(&le(&[5]));
        data.extend_from_slice(b"None\0");
        data.extend_from_slice(&[0; 8]);
        data.extend_from_slice(&le(&[0, 0, 0, 0, 0, 0, 0]));
        data.extend_from_slice(&le(&[
            0xFFFFFFFF, 0, 0, 0, 0, 0, 0, 0, 0, 161, 0, 0, 0, 0, 0, 0, 0,
        ]));
        data
    }

    fn parse(data: Vec<u8>) -> Result<Package, PackageError> {
        Package::from_decoded(PathBuf::new(), "synthetic".into(), data)
    }

    #[test]
    fn reads_the_synthetic_package() {
        let p = parse(valid()).unwrap();
        assert_eq!((p.version, p.licensee), (832, 46));
        assert_eq!(p.names, vec!["None".to_string()]);
        assert_eq!(p.imports.len(), 1);
        assert_eq!(p.exports.len(), 1);
        assert_eq!(p.exports[0].class, -1);
        assert_eq!((p.exports[0].size, p.exports[0].offset), (0, 161));
        assert_eq!(p.path_of(1).unwrap(), "None");
        assert_eq!(p.path_of(-1).unwrap(), "None");
        assert_eq!(p.path_of(0).unwrap(), "");
        assert_eq!(p.find_export("synthetic.none").unwrap(), Some(1));
        assert_eq!(p.find_export("NONE").unwrap(), Some(1));
        assert_eq!(p.find_export("Other").unwrap(), None);
    }

    /// A package written by the shared testkit builder (W1-TESTKIT) reads back with every field it was given.
    #[test]
    fn reads_what_the_testkit_builder_writes() {
        use crate::testkit::{Export, PackageBuilder};
        let mut b = PackageBuilder::new_empty();
        b.name_utf16("Wide\u{1f600}");
        let class = b.add_import("Core", "Class", 0, "Thing");
        let inner = b.add_import("Core", "Package", class, "Inner");
        let outer = b.add_export(class, "Outer", vec![1, 2, 3]);
        let mut child = Export::new(inner, "Child", vec![9]);
        child.outer = outer;
        child.number = 4;
        child.archetype = outer;
        child.super_ = class;
        let child = b.add_export_with(child);
        let (data, layout) = b.build_with_layout();
        let p = parse(data).unwrap();
        assert!(p.names.iter().any(|n| n == "Wide\u{1f600}"));
        assert_eq!(p.path_of(inner).unwrap(), "Thing.Inner");
        assert_eq!(p.object(inner).unwrap().class_name, "Package");
        assert_eq!(p.path_of(child).unwrap(), "Outer.Child_3");
        let e = p.object(child).unwrap();
        assert_eq!((e.class, e.super_, e.outer, e.archetype), (inner, class, outer, outer));
        let o = p.object(outer).unwrap();
        assert_eq!(
            &p.data[o.offset as usize..(o.offset + o.size) as usize],
            &[1, 2, 3]
        );
        assert_eq!(p.data.len(), layout.len);
        assert_eq!(p.find_export("synthetic.OUTER.child_3").unwrap(), Some(child));
    }

    /// `from_bytes` decodes through `ow_container`: a plain package, the same package in an LZO container and the
    /// partially compressed form all read the same tables; a bad container is a `Container` error with its cause as
    /// `source()`.
    #[test]
    fn from_bytes_decodes_every_container_form() {
        use crate::testkit::{PackageBuilder, container};
        use std::error::Error as _;
        let mut b = PackageBuilder::new_empty();
        b.add_import("Core", "Class", 0, "Thing");
        b.add_export(-1, "Obj", vec![7, 8]);
        let plain = b.build();
        let load = |raw: &[u8]| Package::from_bytes(PathBuf::new(), "synthetic".into(), raw);
        let reference = load(&plain).unwrap();
        let compressed = load(&container(&plain, 4096)).unwrap();
        assert_eq!(compressed.data, plain);
        assert_eq!(compressed.exports, reference.exports);
        let partial = load(&b.build_partial()).unwrap();
        assert_eq!(partial.names, reference.names);
        assert_eq!(partial.imports, reference.imports);
        assert_eq!(partial.path_of(1).unwrap(), "Obj");

        let mut bad = container(&plain, 4096);
        bad[4..8].copy_from_slice(&1000u32.to_le_bytes());
        let error = load(&bad).unwrap_err();
        assert!(matches!(error, PackageError::Container(_)), "{error:?}");
        assert_eq!(error.to_string(), "cannot decode the package container");
        assert!(error.source().is_some());

        let mut not_a_package = container(&plain, 4096);
        not_a_package[0..4].copy_from_slice(&0u32.to_le_bytes());
        let error = load(&not_a_package).unwrap_err();
        assert_eq!(error, PackageError::Container(ContainerError::BadMagic));
        assert_eq!(error.to_string(), "invalid package magic");
        assert!(error.source().is_none());
    }

    #[test]
    fn every_truncation_is_refused() {
        let data = valid();
        for end in 0..data.len() {
            assert!(parse(data[..end].to_vec()).is_err(), "{end}");
        }
    }

    #[test]
    fn the_package_test_corruptions_are_refused_with_the_cxx_texts() {
        // The offsets and values of tests/package_test.py's corruption loop.
        let cases: [(usize, u32, &str); 8] = [
            (0, 0, "invalid package magic"),
            (4, 0, "requires decompressed BL2 version 832/46"),
            (20, 0xFFFFFFFF, "invalid table bounds"),
            (24, 999999, "invalid table bounds"),
            (65, 9, "invalid FName"),
            (93, 2, "invalid object reference"),
            (125, 999999, "invalid export payload bounds"),
            (137, 0xFFFFFFFF, "invalid net object count"),
        ];
        for (offset, value, text) in cases {
            let mut bad = valid();
            bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            let error = parse(bad).unwrap_err();
            assert_eq!(error.to_string(), text, "offset {offset}");
        }
    }

    #[test]
    fn object_and_path_check_references_and_cycles() {
        let mut p = parse(valid()).unwrap();
        assert_eq!(p.object(0).unwrap_err().to_string(), "invalid object reference");
        assert!(p.object(2).is_err());
        assert!(p.object(-2).is_err());
        assert!(p.object(i32::MIN).is_err());
        // An export that is its own outer is a cycle.
        p.exports[0].outer = 1;
        assert_eq!(p.path_of(1), Err(PackageError::OuterChain));
        assert_eq!(p.find_export("x"), Err(PackageError::OuterChain));
        // Import -> export -> import, named Outer.Inner.
        p.names = vec!["Outer".into(), "Inner".into()];
        p.exports[0] = ObjectEntry {
            name: "Outer".into(),
            ..ObjectEntry::default()
        };
        p.imports[0] = ObjectEntry {
            name: "Inner".into(),
            outer: 1,
            ..ObjectEntry::default()
        };
        assert_eq!(p.path_of(-1).unwrap(), "Outer.Inner");
    }

    /// Review r1 item 1: an empty-named leading outer adds no separator, as C++ `Package::path` (it adds `.` only
    /// after a non-empty prefix). A later empty part still gets its separator there, so `A`, ``, `B` is `A..B`.
    #[test]
    fn an_empty_leading_name_adds_no_separator() {
        use crate::testkit::{Export, PackageBuilder};
        let mut b = PackageBuilder::new_empty();
        let empty = b.add_export(0, "", vec![]);
        let mut thing = Export::new(0, "Thing", vec![]);
        thing.outer = empty;
        let thing = b.add_export_with(thing);
        let a = b.add_export(0, "A", vec![]);
        let mut gap = Export::new(0, "", vec![]);
        gap.outer = a;
        let gap = b.add_export_with(gap);
        let mut last = Export::new(0, "B", vec![]);
        last.outer = gap;
        let last = b.add_export_with(last);
        let p = parse(b.build()).unwrap();
        assert_eq!(p.path_of(empty).unwrap(), "");
        assert_eq!(p.path_of(thing).unwrap(), "Thing");
        assert_eq!(p.path_of(gap).unwrap(), "A.");
        assert_eq!(p.path_of(last).unwrap(), "A..B");
        assert_eq!(p.find_export("Thing").unwrap(), Some(thing));
    }

    /// Compares on the OS string: `Path` equality ignores a trailing separator and `.` components.
    fn normal_text(input: &str) -> String {
        lexically_normal(Path::new(input))
            .as_os_str()
            .to_string_lossy()
            .into_owned()
    }

    /// Review r2: each input with what MSVC 14.50's `std::filesystem::path::lexically_normal` printed for it (a
    /// local probe program, `(input, output)` copied from its output).
    #[cfg(windows)]
    #[test]
    fn lexically_normal_matches_msvc() {
        let cases: &[(&str, &str)] = &[
            (r"C:..\X.upk", r"C:..\X.upk"),
            (r"C:\..\X.upk", r"C:\X.upk"),
            (r"C:a\..\..\b", r"C:..\b"),
            ("a/b/", r"a\b\"),
            ("a/.", r"a\"),
            ("a/b/..", r"a\"),
            ("../a", r"..\a"),
            ("a/../../b", r"..\b"),
            (".", "."),
            ("/..", r"\"),
            ("dir/../X.upk", "X.upk"),
            (r"C:\dir\..\X.upk", r"C:\X.upk"),
            ("a/./b/../c", r"a\c"),
            ("a/..", "."),
            ("a//b", r"a\b"),
            (r"a\\b\", r"a\b\"),
            ("./", "."),
            ("./a", "a"),
            ("../", ".."),
            ("a/../../", ".."),
            ("..", ".."),
            ("C:", "C:"),
            ("C:.", "C:"),
            (r"C:\", r"C:\"),
            (r"C:\.", r"C:\"),
            (r"C:\..", r"C:\"),
            ("C:/a/b/../c", r"C:\a\c"),
            (r"C:\a\b\..\..\..", r"C:\"),
            (r"\\server\share\a\..\b", r"\\server\share\b"),
            (r"\\server\share\..", r"\\server\"),
            ("//server/share/x", r"\\server\share\x"),
            (r"\\?\C:\a\..\b", r"\\?\C:\b"),
            ("/a/b/../..", r"\"),
            ("a/./", r"a\"),
            ("a/b/../", r"a\"),
            ("x/./.", r"x\"),
            (".a/..b/../c.", r".a\c."),
        ];
        for (input, expected) in cases {
            assert_eq!(normal_text(input), *expected, "{input}");
        }
        assert_eq!(normal_text(""), "");
    }

    /// The same rules with `/` as the only separator (no drive prefixes off Windows).
    #[cfg(not(windows))]
    #[test]
    fn lexically_normal_matches_the_standard_on_posix() {
        let cases: &[(&str, &str)] = &[
            ("a/b/", "a/b/"),
            ("a/.", "a/"),
            ("a/b/..", "a/"),
            ("../a", "../a"),
            ("a/../../b", "../b"),
            (".", "."),
            ("/..", "/"),
            ("dir/../X.upk", "X.upk"),
            ("a//b", "a/b"),
            ("./", "."),
            ("../", ".."),
            ("a/../../", ".."),
            ("/a/b/../..", "/"),
            ("x/./.", "x/"),
        ];
        for (input, expected) in cases {
            assert_eq!(normal_text(input), *expected, "{input}");
        }
        assert_eq!(normal_text(""), "");
    }

    /// Review r1 item 5: `source` is lexically normal, as C++ `absolute(path).lexically_normal()`.
    #[test]
    fn source_paths_are_lexically_normal() {
        let root = std::path::absolute(Path::new("base")).unwrap();
        let messy = root.join("dir").join("..").join(".").join("X.upk");
        assert_eq!(
            lexically_normal(&messy).as_os_str(),
            root.join("X.upk").as_os_str()
        );

        // Through `load`: a real file reached as `dir/../X.upk`.
        let folder = std::env::temp_dir().join(format!("ow-package-w1pkg-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("dir")).unwrap();
        let file = folder.join("X.upk");
        let mut b = crate::testkit::PackageBuilder::new_empty();
        b.add_export(0, "Obj", vec![]);
        std::fs::write(&file, b.build()).unwrap();
        let loaded = Package::load(&folder.join("dir").join("..").join("X.upk"));
        std::fs::remove_dir_all(&folder).unwrap();
        let loaded = loaded.unwrap();
        assert_eq!(
            loaded.source.as_os_str(),
            lexically_normal(&std::path::absolute(&file).unwrap()).as_os_str()
        );
        assert!(!loaded.source.components().any(|c| matches!(c, std::path::Component::ParentDir)));
        assert_eq!(loaded.name, "X");
    }

    #[test]
    fn deep_chains_stop_at_the_bound() {
        let mut p = parse(valid()).unwrap();
        let link = |outer: i32| ObjectEntry {
            name: "L".into(),
            outer,
            ..ObjectEntry::default()
        };
        p.exports = (0..MAX_OUTER_DEPTH as i32).map(link).collect();
        assert_eq!(
            p.path_of(MAX_OUTER_DEPTH as i32).unwrap().split('.').count(),
            MAX_OUTER_DEPTH
        );
        p.exports.push(link(MAX_OUTER_DEPTH as i32));
        assert_eq!(p.path_of(MAX_OUTER_DEPTH as i32 + 1), Err(PackageError::OuterChain));
    }

    #[test]
    fn load_reports_an_unreadable_file() {
        let missing = Path::new("this-file-does-not-exist.upk");
        assert_eq!(Package::load(missing), Err(PackageError::Open));
    }

    #[test]
    fn canonicalize_package_name_recovers_mixed_case_stems() {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        // Mixed-case stems (Windows installs) are returned untouched even if names holds different casing.
        assert_eq!(
            canonicalize_package_name("Engine", &names(&["ENGINE", "Engine"])),
            "Engine"
        );
        assert_eq!(
            canonicalize_package_name("Sanctuary_P", &names(&["SANCTUARY_P"])),
            "Sanctuary_P"
        );
        assert_eq!(canonicalize_package_name("", &names(&["Engine"])), "");

        // Lowercase stems recover their first mixed-case match from the NameTable.
        assert_eq!(
            canonicalize_package_name("sanctuary_p", &names(&["None", "sanctuary_p", "Sanctuary_P"])),
            "Sanctuary_P"
        );
        assert_eq!(
            canonicalize_package_name("menumap", &names(&["None", "MenuMap"])),
            "MenuMap"
        );
        assert_eq!(
            canonicalize_package_name("engine", &names(&["None", "Engine"])),
            "Engine"
        );

        // Lowercase core script packages fall back to the known canonical table when absent from NameTable.
        for &(lower, canonical) in CANONICAL_CORE_PACKAGE_NAMES {
            assert_eq!(canonicalize_package_name(lower, &names(&["None"])), canonical);
        }

        // Unknown lowercase stems (synthetic test fixtures) stay untouched.
        assert_eq!(canonicalize_package_name("foo", &names(&["None", "foo"])), "foo");
        assert_eq!(canonicalize_package_name("synthetic", &names(&["None"])), "synthetic");
    }

    #[test]
    fn load_canonicalizes_lowercase_aspyr_file_stems() {
        let folder = std::env::temp_dir().join(format!("ow-package-aspyr-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();

        // 1. Lowercase map stem whose NameTable carries its canonical mixed-case name.
        let mut map_pkg = crate::testkit::PackageBuilder::new_empty();
        map_pkg.name("Sanctuary_P");
        map_pkg.add_export(0, "TheWorld", vec![]);
        let map_path = folder.join("sanctuary_p.upk");
        std::fs::write(&map_path, map_pkg.build()).unwrap();
        let loaded_map = Package::load(&map_path).unwrap();
        assert_eq!(loaded_map.name, "Sanctuary_P");

        // 2. Lowercase core script stem without mixed-case self-entry uses fallback table.
        let mut eng_pkg = crate::testkit::PackageBuilder::new_empty();
        eng_pkg.add_export(0, "Texture2D", vec![]);
        let eng_path = folder.join("engine.upk");
        std::fs::write(&eng_path, eng_pkg.build()).unwrap();
        let loaded_eng = Package::load(&eng_path).unwrap();
        assert_eq!(loaded_eng.name, "Engine");

        // 3. Synthetic lowercase stem stays untouched.
        let mut synth_pkg = crate::testkit::PackageBuilder::new_empty();
        synth_pkg.add_export(0, "Obj", vec![]);
        let synth_path = folder.join("foo.upk");
        std::fs::write(&synth_path, synth_pkg.build()).unwrap();
        let loaded_synth = Package::load(&synth_path).unwrap();
        assert_eq!(loaded_synth.name, "foo");

        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn package_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Package>();
        check::<Arc<Package>>();
    }

    /// Unique scratch folder removed automatically on drop so synthetic cache tests stay isolated.
    struct CacheScratchDir(PathBuf);

    impl CacheScratchDir {
        fn new(label: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow-package-cache-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write_synthetic(&self, rel: &str, export_name: &str, payload: Vec<u8>) -> PathBuf {
            let mut b = crate::testkit::PackageBuilder::new_empty();
            b.add_export(0, export_name, payload);
            let path = self.0.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, b.build()).unwrap();
            path
        }
    }

    impl Drop for CacheScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn wait_until_parked(cache: &PackageLoadCache, target: usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while cache.waiters_parked() < target {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {target} waiters to park (saw {})",
                cache.waiters_parked()
            );
            std::thread::yield_now();
        }
    }

    /// Serializes tests that assert on or clear the process-wide `Package::load` cache so parallel tests in this
    /// module do not clear each other's entries mid-assertion.
    fn global_cache_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn load_cache_sequential_hit_and_invalidation_on_size_and_mtime() {
        let dir = CacheScratchDir::new("seq-inval");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        let file = dir.write_synthetic("Alpha.upk", "ExportA", vec![1, 2, 3, 4]);
        let unnormalized = dir.0.join("sub").join("..").join("Alpha.upk");

        let cache = PackageLoadCache::new(4, 1024 * 1024);

        // 1. First load decodes once; dropping the handle keeps it pinned in the recent ring.
        let first = cache.load(&file).unwrap();
        let first_ptr = Arc::as_ptr(&first);
        assert_eq!(cache.decode_count(), 1);
        assert_eq!(first.find_export("ExportA").unwrap(), Some(1));
        drop(first);

        // 2. Sequential load after drop hits the recent pin ring with zero re-parse, even via unnormalized path.
        let second = cache.load(&unnormalized).unwrap();
        assert_eq!(Arc::as_ptr(&second), first_ptr);
        assert_eq!(cache.decode_count(), 1);
        drop(second);

        // 3. Rewriting with a different file length invalidates cleanly and evicts the stale key.
        dir.write_synthetic("Alpha.upk", "ExportB", vec![10, 20, 30, 40, 50, 60, 70, 80]);
        let third = cache.load(&file).unwrap();
        assert_eq!(cache.decode_count(), 2);
        assert_eq!(third.find_export("ExportA").unwrap(), None);
        assert_eq!(third.find_export("ExportB").unwrap(), Some(1));
        let (weak_len, recent_len, _, _) = cache.snapshot_counts();
        assert_eq!((weak_len, recent_len), (1, 1), "stale entry for same path must be evicted");
        drop(third);

        // 4. Rewriting with the EXACT SAME byte length but a newer mtime invalidates cleanly too.
        let mut b_same_len = crate::testkit::PackageBuilder::new_empty();
        b_same_len.add_export(0, "ExportC", vec![99, 98, 97, 96, 95, 94, 93, 92]);
        let bytes_c = b_same_len.build();
        let prev_len = std::fs::metadata(&file).unwrap().len();
        assert_eq!(bytes_c.len() as u64, prev_len, "fixture must preserve exact byte length");
        let prev_mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::write(&file, &bytes_c).unwrap();
        let bumped_mtime = prev_mtime + std::time::Duration::from_secs(10);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(bumped_mtime)
            .unwrap();

        let fourth = cache.load(&file).unwrap();
        assert_eq!(cache.decode_count(), 3);
        assert_eq!(fourth.find_export("ExportB").unwrap(), None);
        assert_eq!(fourth.find_export("ExportC").unwrap(), Some(1));
    }

    #[test]
    fn load_cache_coalesces_concurrent_in_flight_loads() {
        let dir = CacheScratchDir::new("coalesce");
        let file = dir.write_synthetic("Coalesce.upk", "SharedObj", vec![42; 512]);
        let cache = Arc::new(PackageLoadCache::new(4, 1024 * 1024));

        // 1. Deterministic Condvar proof: leader pauses inside loader until all 3 waiters are parked on the slot.
        let leader_entered = Arc::new((Mutex::new(false), Condvar::new()));
        let mut handles = Vec::with_capacity(4);

        {
            let cache = Arc::clone(&cache);
            let file = file.clone();
            let leader_entered = Arc::clone(&leader_entered);
            handles.push(std::thread::spawn(move || {
                cache.load_with(&file, |p, src| {
                    {
                        let mut entered = leader_entered.0.lock().unwrap();
                        *entered = true;
                    }
                    leader_entered.1.notify_all();
                    wait_until_parked(&cache, 3);
                    load_uncached(p, src)
                })
            }));
        }

        // Wait until the leader owns the in-flight slot before launching the 3 coalesced waiters.
        {
            let mut entered = leader_entered.0.lock().unwrap();
            while !*entered {
                entered = leader_entered.1.wait(entered).unwrap();
            }
        }
        for _ in 0..3 {
            let cache = Arc::clone(&cache);
            let file = file.clone();
            handles.push(std::thread::spawn(move || cache.load(&file)));
        }

        let results: Vec<Arc<Package>> = handles
            .into_iter()
            .map(|h| h.join().expect("worker must not panic").unwrap())
            .collect();
        assert_eq!(results.len(), 4);
        for pkg in &results[1..] {
            assert!(Arc::ptr_eq(&results[0], pkg), "all 4 callers must share one Arc<Package>");
            assert_eq!(pkg.find_export("SharedObj").unwrap(), Some(1));
        }
        assert_eq!(cache.decode_count(), 1, "4 concurrent callers must decode once");
        assert_eq!(cache.waiters_parked(), 3, "all 3 waiters must have parked on the in-flight Condvar");
        assert_eq!(cache.snapshot_counts().3, 0, "in-flight table must drain cleanly");

        // 2. End-to-end check through the real global `Package::load` with a compressed LZO synthetic container.
        let _global_guard = global_cache_test_guard();
        let mut b = crate::testkit::PackageBuilder::new_empty();
        b.add_export(0, "CompressedObj", vec![7; 4096]);
        let lzo_path = dir.0.join("GlobalCoalesce.upk");
        std::fs::write(&lzo_path, crate::testkit::container(&b.build(), 4096)).unwrap();

        let start = Arc::new(std::sync::Barrier::new(4));
        let global_handles: Vec<_> = (0..4)
            .map(|_| {
                let p = lzo_path.clone();
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    Package::load(&p).unwrap()
                })
            })
            .collect();
        let global_results: Vec<Arc<Package>> = global_handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        for pkg in &global_results[1..] {
            assert!(Arc::ptr_eq(&global_results[0], pkg));
            assert_eq!(pkg.find_export("CompressedObj").unwrap(), Some(1));
        }
        assert_eq!(
            global_load_cache().decode_count_for(&lzo_path),
            1,
            "real global Package::load must decode once across 4 concurrent callers"
        );
    }

    #[test]
    fn load_cache_error_wakes_waiters_and_does_not_poison() {
        let dir = CacheScratchDir::new("error-wake");
        let file = dir.0.join("Corrupt.upk");
        std::fs::write(&file, [0u8, 0, 0, 0, 1, 2, 3, 4]).unwrap();

        let cache = Arc::new(PackageLoadCache::new(4, 1024 * 1024));
        let leader_entered = Arc::new((Mutex::new(false), Condvar::new()));
        let mut handles = Vec::with_capacity(3);

        {
            let cache = Arc::clone(&cache);
            let file = file.clone();
            let leader_entered = Arc::clone(&leader_entered);
            handles.push(std::thread::spawn(move || {
                cache.load_with(&file, |p, src| {
                    {
                        let mut entered = leader_entered.0.lock().unwrap();
                        *entered = true;
                    }
                    leader_entered.1.notify_all();
                    wait_until_parked(&cache, 2);
                    load_uncached(p, src)
                })
            }));
        }

        {
            let mut entered = leader_entered.0.lock().unwrap();
            while !*entered {
                entered = leader_entered.1.wait(entered).unwrap();
            }
        }
        for _ in 0..2 {
            let cache = Arc::clone(&cache);
            let file = file.clone();
            handles.push(std::thread::spawn(move || cache.load(&file)));
        }

        for handle in handles {
            let err = handle.join().unwrap().unwrap_err();
            assert_eq!(err, PackageError::Container(ContainerError::BadMagic));
        }
        assert_eq!(cache.decode_count(), 1);
        assert_eq!(cache.snapshot_counts(), (0, 0, 0, 0), "errors must not poison cache or leak slots");

        // Replacing the corrupt file with a valid synthetic package succeeds cleanly.
        dir.write_synthetic("Corrupt.upk", "HealedObj", vec![1, 2, 3]);
        let healed = cache.load(&file).unwrap();
        assert_eq!(healed.find_export("HealedObj").unwrap(), Some(1));
        assert_eq!(cache.decode_count(), 2);
    }

    #[test]
    fn load_cache_panic_in_leader_wakes_waiters_without_deadlock() {
        let dir = CacheScratchDir::new("panic-guard");
        let file = dir.write_synthetic("PanicRecovery.upk", "Survivor", vec![5, 6, 7]);
        let cache = Arc::new(PackageLoadCache::new(4, 1024 * 1024));
        let leader_entered = Arc::new((Mutex::new(false), Condvar::new()));

        let leader = {
            let cache = Arc::clone(&cache);
            let file = file.clone();
            let leader_entered = Arc::clone(&leader_entered);
            std::thread::spawn(move || {
                let _ = cache.load_with(&file, |_p, _src| -> Result<(Package, u64), PackageError> {
                    {
                        let mut entered = leader_entered.0.lock().unwrap();
                        *entered = true;
                    }
                    leader_entered.1.notify_all();
                    wait_until_parked(&cache, 2);
                    panic!("simulated decode panic");
                });
            })
        };

        {
            let mut entered = leader_entered.0.lock().unwrap();
            while !*entered {
                entered = leader_entered.1.wait(entered).unwrap();
            }
        }
        let waiters: Vec<_> = (0..2)
            .map(|_| {
                let cache = Arc::clone(&cache);
                let file = file.clone();
                std::thread::spawn(move || cache.load(&file).unwrap())
            })
            .collect();

        assert!(leader.join().is_err(), "leader thread must have panicked");
        let recovered: Vec<Arc<Package>> = waiters.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(Arc::ptr_eq(&recovered[0], &recovered[1]));
        assert_eq!(recovered[0].find_export("Survivor").unwrap(), Some(1));
        assert_eq!(cache.snapshot_counts().3, 0, "RAII guard must remove in-flight slot on panic");
        assert_eq!(
            cache.decode_count(),
            2,
            "1 panicked attempt + 1 coalesced retry decode"
        );
    }

    #[test]
    fn load_cache_evicts_by_count_and_byte_budget_and_clears() {
        let dir = CacheScratchDir::new("evict-budget");
        let p_a = dir.write_synthetic("A.upk", "ObjA", vec![1; 1024]);
        let p_b = dir.write_synthetic("B.upk", "ObjB", vec![2; 1024]);
        let p_c = dir.write_synthetic("C.upk", "ObjC", vec![3; 1024]);
        let p_d = dir.write_synthetic("D.upk", "ObjD", vec![4; 1024]);
        let p_big = dir.write_synthetic("Big.upk", "ObjBig", vec![5; 8192]);

        // Part 1: Entry-count LRU eviction + weak preservation for externally held packages.
        let count_cache = PackageLoadCache::new(2, 1024 * 1024);
        let held_a = count_cache.load(&p_a).unwrap();
        let b1 = count_cache.load(&p_b).unwrap();
        let b1_ptr = Arc::as_ptr(&b1);
        drop(b1);
        // Loading C evicts A from the 2-entry recent ring, but A remains in `weak` because `held_a` is alive.
        let c1 = count_cache.load(&p_c).unwrap();
        drop(c1);
        let (weak_len, recent_len, _, _) = count_cache.snapshot_counts();
        assert_eq!(recent_len, 2);
        assert_eq!(weak_len, 3, "held A stays discoverable via weak table after eviction from recent");
        assert_eq!(count_cache.decode_count(), 3);

        // Touch B so B becomes MRU (recent order becomes [C, B]), then load D -> C is evicted and pruned.
        let b2 = count_cache.load(&p_b).unwrap();
        assert_eq!(Arc::as_ptr(&b2), b1_ptr);
        drop(b2);
        let d1 = count_cache.load(&p_d).unwrap();
        drop(d1);
        assert_eq!(count_cache.decode_count(), 4);

        // A is still externally held -> loading A hits `weak` without re-decoding and returns the same Arc.
        let a2 = count_cache.load(&p_a).unwrap();
        assert!(Arc::ptr_eq(&held_a, &a2));
        assert_eq!(count_cache.decode_count(), 4);
        drop(a2);
        drop(held_a);

        // Part 2: Byte-budget eviction.
        let sample_bytes = package_estimated_bytes(&count_cache.load(&p_a).unwrap());
        let two_pkg_budget = sample_bytes.saturating_mul(2).saturating_add(64);
        let byte_cache = PackageLoadCache::new(8, two_pkg_budget);
        let _ = byte_cache.load(&p_a).unwrap();
        let _ = byte_cache.load(&p_b).unwrap();
        assert_eq!(byte_cache.snapshot_counts().1, 2);
        assert!(byte_cache.snapshot_counts().2 <= two_pkg_budget);

        // Third package exceeds the 2-package byte budget -> oldest is evicted to stay <= budget.
        let _ = byte_cache.load(&p_c).unwrap();
        assert_eq!(byte_cache.snapshot_counts().1, 2);
        assert!(byte_cache.snapshot_counts().2 <= two_pkg_budget);

        // A single package larger than `max_bytes` is never pinned in `recent` (budget stays strict),
        // yet stays shareable via `weak` while a caller holds it.
        let held_big = byte_cache.load(&p_big).unwrap();
        assert!(package_estimated_bytes(&held_big) > two_pkg_budget);
        assert_eq!(byte_cache.snapshot_counts().1, 2, "oversized package must not evict pinned entries");
        assert!(byte_cache.snapshot_counts().2 <= two_pkg_budget);
        let held_big_2 = byte_cache.load(&p_big).unwrap();
        assert!(Arc::ptr_eq(&held_big, &held_big_2));
        drop(held_big_2);
        drop(held_big);

        // Trim unpins to requested limits and prunes dead weak entries.
        byte_cache.trim(1, two_pkg_budget);
        let (weak_len, recent_len, recent_bytes, _) = byte_cache.snapshot_counts();
        assert_eq!((weak_len, recent_len), (1, 1));
        assert!(recent_bytes <= two_pkg_budget);

        // Clear drops all cached entries.
        byte_cache.clear();
        assert_eq!(byte_cache.snapshot_counts(), (0, 0, 0, 0));

        // Part 3: Global `Package::load_shared` / `Package::trim_load_cache` / `Package::clear_load_cache`.
        let _global_guard = global_cache_test_guard();
        let g1 = Package::load_shared(&p_a).unwrap();
        let g2 = Package::load(&p_a).unwrap();
        assert!(Arc::ptr_eq(&g1, &g2));
        Package::trim_load_cache(0, 0);
        // `g1` is still held, so weak lookup still returns the exact same Arc after trim(0, 0).
        let g3 = Package::load(&p_a).unwrap();
        assert!(Arc::ptr_eq(&g1, &g3));
        drop(g2);
        drop(g3);
        Package::clear_load_cache();
        // After `clear_load_cache()`, even with `g1` still held, a fresh load re-decodes a new Arc with equal data.
        let g4 = Package::load(&p_a).unwrap();
        assert!(!Arc::ptr_eq(&g1, &g4));
        assert_eq!(*g1, *g4);
    }

    #[test]
    fn load_cache_clear_during_in_flight_does_not_repopulate_and_distinct_files_run_in_parallel() {
        let dir = CacheScratchDir::new("clear-and-parallel");
        let p_a = dir.write_synthetic("ParA.upk", "A", vec![1; 64]);
        let p_b = dir.write_synthetic("ParB.upk", "B", vec![2; 64]);
        let cache = Arc::new(PackageLoadCache::new(4, 1024 * 1024));

        // 1. Two different files decode concurrently (a barrier inside `loader` would deadlock if cache mutex were held).
        let both_decoding = Arc::new(std::sync::Barrier::new(2));
        let t1 = {
            let cache = Arc::clone(&cache);
            let p_a = p_a.clone();
            let barrier = Arc::clone(&both_decoding);
            std::thread::spawn(move || {
                cache
                    .load_with(&p_a, |p, src| {
                        barrier.wait();
                        load_uncached(p, src)
                    })
                    .unwrap()
            })
        };
        let t2 = {
            let cache = Arc::clone(&cache);
            let p_b = p_b.clone();
            let barrier = Arc::clone(&both_decoding);
            std::thread::spawn(move || {
                cache
                    .load_with(&p_b, |p, src| {
                        barrier.wait();
                        load_uncached(p, src)
                    })
                    .unwrap()
            })
        };
        assert_eq!(t1.join().unwrap().find_export("A").unwrap(), Some(1));
        assert_eq!(t2.join().unwrap().find_export("B").unwrap(), Some(1));

        // 2. `clear()` while a load is in flight prevents that pre-clear load from repopulating the cache.
        cache.clear();
        let entered = Arc::new((Mutex::new(false), Condvar::new()));
        let cleared = Arc::new((Mutex::new(false), Condvar::new()));
        let loader_thread = {
            let cache = Arc::clone(&cache);
            let p_a = p_a.clone();
            let entered = Arc::clone(&entered);
            let cleared = Arc::clone(&cleared);
            std::thread::spawn(move || {
                cache
                    .load_with(&p_a, |p, src| {
                        {
                            let mut e = entered.0.lock().unwrap();
                            *e = true;
                        }
                        entered.1.notify_all();
                        let mut c = cleared.0.lock().unwrap();
                        while !*c {
                            c = cleared.1.wait(c).unwrap();
                        }
                        load_uncached(p, src)
                    })
                    .unwrap()
            })
        };
        {
            let mut e = entered.0.lock().unwrap();
            while !*e {
                e = entered.1.wait(e).unwrap();
            }
        }
        cache.clear();
        {
            let mut c = cleared.0.lock().unwrap();
            *c = true;
        }
        cleared.1.notify_all();
        let loaded = loader_thread.join().unwrap();
        assert_eq!(loaded.find_export("A").unwrap(), Some(1));
        assert_eq!(
            cache.snapshot_counts(),
            (0, 0, 0, 0),
            "in-flight load started before clear() must not repopulate the cleared cache"
        );
    }

    #[test]
    fn load_cache_same_size_rapid_rewrite_invalidates_within_same_mtime_tick() {
        let dir = CacheScratchDir::new("ntfs-same-size-rewrite");
        let path = dir.write_synthetic("Mutate.upk", "ExportA", vec![0x11; 64]);
        let cache = PackageLoadCache::new(4, 1024 * 1024);

        let p1 = cache.load(&path).unwrap();
        assert_eq!(p1.find_export("ExportA").unwrap(), Some(1));
        assert_eq!(cache.decode_count(), 1);

        // Immediate same-length overwrite at the exact same path (can share Windows NTFS's ~15.6 ms mtime tick).
        let path2 = dir.write_synthetic("Mutate.upk", "ExportB", vec![0x22; 64]);
        assert_eq!(path, path2);
        let p2 = cache.load(&path).unwrap();
        assert_eq!(p2.find_export("ExportB").unwrap(), Some(1));
        assert_eq!(p2.find_export("ExportA").unwrap(), None);
        assert!(!Arc::ptr_eq(&p1, &p2));
        assert_eq!(cache.decode_count(), 2);

        // Repeat load of unchanged content must hit the cache cleanly.
        let p3 = cache.load(&path).unwrap();
        assert!(Arc::ptr_eq(&p2, &p3));
        assert_eq!(cache.decode_count(), 2);
    }
}
