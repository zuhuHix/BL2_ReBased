//! Owner: lane W2-ASSETS (extended by W1-UHD-TFC-BC, W4-2). Texture file caches: the port of `assets::TfcStore`
//! (`src/assets.cpp`). A streamed mip's bytes live in `<root>/<cache name>.tfc` (or an optional DLC texture cache
//! directory) at the offset its record gives; the cache name is the texture's `TextureFileCacheName` property.
//!
//! Process-wide bounded read-only caching avoids repeated directory scans (`read_dir` over thousands of cooked files on
//! case-sensitive Linux installs), repeated DLC tree walks, and repeated `open`/`close` syscalls per streamed mip:
//! - Directory `.tfc` indices (bounded, validated against directory mtime + unix dev/ino).
//! - Discovered DLC TFC root lists (bounded, validated against content/DLC directory signatures).
//! - Open read-only `Arc<std::fs::File>` handles (bounded LRU, validated against file length, mtime, creation time,
//!   and unix dev/ino, read concurrently via lock-free positional reads without `unsafe`).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::texture::{AssetError, check};

/// The largest stored mip the store reads (the C++ bound).
const MAX_STORED: u32 = 512 * 1024 * 1024;

/// Maximum open read-only `.tfc` file handles kept in the process-wide cache.
const MAX_CACHED_HANDLES: usize = 64;

/// Maximum directory `.tfc` name indices kept in the process-wide cache.
const MAX_CACHED_DIRS: usize = 128;

/// Maximum discovered DLC root lists kept in the process-wide cache.
const MAX_CACHED_DLC_ROOTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileSignature {
    len: u64,
    modified_nanos: i128,
    created_nanos: Option<i128>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirSignature {
    modified_nanos: i128,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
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

impl FileSignature {
    fn from_metadata(meta: &std::fs::Metadata) -> Option<Self> {
        let modified_nanos = system_time_to_nanos(meta.modified().ok()?);
        let created_nanos = meta.created().ok().map(system_time_to_nanos);
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt as _;
            (meta.dev(), meta.ino())
        };
        Some(FileSignature {
            len: meta.len(),
            modified_nanos,
            created_nanos,
            #[cfg(unix)]
            dev,
            #[cfg(unix)]
            ino,
        })
    }
}

impl DirSignature {
    fn from_metadata(meta: &std::fs::Metadata) -> Option<Self> {
        let modified_nanos = system_time_to_nanos(meta.modified().ok()?);
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt as _;
            (meta.dev(), meta.ino())
        };
        Some(DirSignature {
            modified_nanos,
            #[cfg(unix)]
            dev,
            #[cfg(unix)]
            ino,
        })
    }
}

struct CachedHandle {
    file: Arc<std::fs::File>,
    sig: FileSignature,
    last_used: AtomicU64,
}

struct CachedDirEntry {
    sig: DirSignature,
    /// Exact filename -> full path for every `.tfc` entry (ignoring ASCII case on extension) in the directory.
    exact: BTreeMap<String, PathBuf>,
    /// ASCII-lowercased filename -> sorted matching full paths in the directory.
    folded: BTreeMap<String, Vec<PathBuf>>,
    last_used: AtomicU64,
}

impl CachedDirEntry {
    fn resolve(&self, filename: &str) -> Result<Option<PathBuf>, AssetError> {
        if let Some(path) = self.exact.get(filename) {
            return Ok(Some(path.clone()));
        }
        let lower = filename.to_ascii_lowercase();
        match self.folded.get(&lower).map(Vec::as_slice) {
            None => Ok(None),
            Some([only]) => Ok(Some(only.clone())),
            // Two or more case-folded matches without an exact match: ambiguous (matches resolve_child -> TfcOpen).
            Some(_) => Err(AssetError::TfcOpen),
        }
    }
}

struct CachedDlcRoots {
    content_sig: Option<DirSignature>,
    dlc_dir: Option<(PathBuf, DirSignature)>,
    roots: Arc<[PathBuf]>,
    last_used: AtomicU64,
}

#[cfg(test)]
#[derive(Default)]
struct CacheStats {
    file_opens: BTreeMap<PathBuf, usize>,
    dir_scans: BTreeMap<PathBuf, usize>,
}

struct TfcCache {
    clock: AtomicU64,
    handles: RwLock<BTreeMap<PathBuf, CachedHandle>>,
    dirs: RwLock<BTreeMap<PathBuf, CachedDirEntry>>,
    dlc_roots: RwLock<BTreeMap<PathBuf, CachedDlcRoots>>,
    #[cfg(test)]
    stats: RwLock<CacheStats>,
}

impl TfcCache {
    fn new() -> Self {
        TfcCache {
            clock: AtomicU64::new(1),
            handles: RwLock::new(BTreeMap::new()),
            dirs: RwLock::new(BTreeMap::new()),
            dlc_roots: RwLock::new(BTreeMap::new()),
            #[cfg(test)]
            stats: RwLock::new(CacheStats::default()),
        }
    }

    fn next_tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::Relaxed)
    }

    fn clear(&self) {
        self.handles
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.dirs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.dlc_roots
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    #[cfg(test)]
    fn record_open(&self, path: &Path) {
        let mut stats = self.stats.write().unwrap_or_else(|e| e.into_inner());
        *stats.file_opens.entry(path.to_path_buf()).or_insert(0) += 1;
    }

    #[cfg(test)]
    fn record_dir_scan(&self, dir: &Path) {
        let mut stats = self.stats.write().unwrap_or_else(|e| e.into_inner());
        *stats.dir_scans.entry(dir.to_path_buf()).or_insert(0) += 1;
    }
}

fn global_tfc_cache() -> &'static TfcCache {
    static CACHE: OnceLock<TfcCache> = OnceLock::new();
    CACHE.get_or_init(TfcCache::new)
}

/// Clears the process-wide TFC path-resolution, DLC-root, and file-handle caches.
///
/// Useful in tests or after external filesystem changes; in-flight positional reads on already-cloned `Arc<File>`
/// handles finish cleanly without blocking.
pub fn clear_tfc_cache() {
    global_tfc_cache().clear();
}

fn evict_lru<V>(map: &mut BTreeMap<PathBuf, V>, max_entries: usize, last_used: impl Fn(&V) -> u64) {
    while map.len() >= max_entries {
        let victim = map
            .iter()
            .min_by_key(|(_, entry)| last_used(entry))
            .map(|(k, _)| k.clone());
        match victim {
            Some(key) => {
                map.remove(&key);
            }
            None => break,
        }
    }
}

fn ends_with_tfc_ignore_ascii_case(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes
        .len()
        .checked_sub(4)
        .and_then(|start| bytes.get(start..))
        .is_some_and(|ext| ext.eq_ignore_ascii_case(b".tfc"))
}

fn dir_signature_opt(dir: &Path) -> Option<DirSignature> {
    let meta = std::fs::metadata(dir).ok()?;
    if !meta.is_dir() {
        return None;
    }
    DirSignature::from_metadata(&meta)
}

fn content_root_from_cooked(cooked: &Path) -> Option<PathBuf> {
    let parent = cooked.parent()?.parent()?;
    if parent.as_os_str().is_empty() {
        Some(PathBuf::from("."))
    } else {
        Some(parent.to_path_buf())
    }
}

enum DirLookup {
    Hit { path: PathBuf, from_cache: bool },
    Miss,
}

fn scan_tfc_dir(dir: &Path, sig: DirSignature) -> Result<CachedDirEntry, AssetError> {
    #[cfg(test)]
    global_tfc_cache().record_dir_scan(dir);

    let entries = std::fs::read_dir(dir).map_err(|_| AssetError::TfcOpen)?;
    let mut exact = BTreeMap::new();
    let mut folded: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|_| AssetError::TfcOpen)?;
        if let Some(name) = entry.file_name().to_str()
            && ends_with_tfc_ignore_ascii_case(name)
        {
            let full = dir.join(name);
            let lower = name.to_ascii_lowercase();
            exact.insert(name.to_string(), full.clone());
            folded.entry(lower).or_default().push(full);
        }
    }
    for matches in folded.values_mut() {
        matches.sort();
    }
    Ok(CachedDirEntry {
        sig,
        exact,
        folded,
        last_used: AtomicU64::new(global_tfc_cache().next_tick()),
    })
}

/// Resolves `filename` (which ends with `.tfc`) inside `dir` with the exact precedence and error semantics of
/// `ow_core::install::resolve_child`: exact match wins, else a single ASCII-case-folded match wins, else `Err(TfcOpen)`
/// on ambiguity or unreadable directory, and `Ok(Miss)` when absent or `dir` does not exist.
fn resolve_in_dir(dir: &Path, filename: &str, force_rescan: bool) -> Result<DirLookup, AssetError> {
    let meta = match std::fs::metadata(dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(DirLookup::Miss),
        Err(_) => return Err(AssetError::TfcOpen),
    };
    if !meta.is_dir() {
        return Err(AssetError::TfcOpen);
    }
    let Some(dir_sig) = DirSignature::from_metadata(&meta) else {
        // Fallback when filesystem reports no modification time.
        return match ow_core::install::resolve_child(dir, filename) {
            Ok(Some(path)) => Ok(DirLookup::Hit {
                path,
                from_cache: false,
            }),
            Ok(None) => Ok(DirLookup::Miss),
            Err(_) => Err(AssetError::TfcOpen),
        };
    };

    let cache = global_tfc_cache();
    if !force_rescan {
        let guard = cache.dirs.read().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(dir)
            && entry.sig == dir_sig
        {
            entry.last_used.store(cache.next_tick(), Ordering::Relaxed);
            match entry.resolve(filename)? {
                Some(path) => {
                    return Ok(DirLookup::Hit {
                        path,
                        from_cache: true,
                    });
                }
                None => {
                    drop(guard);
                    // Guard against a new file created with the exact name within the same filesystem mtime tick.
                    if dir.join(filename).try_exists().unwrap_or(false) {
                        return resolve_in_dir(dir, filename, true);
                    }
                    return Ok(DirLookup::Miss);
                }
            }
        }
    }

    let scanned = scan_tfc_dir(dir, dir_sig)?;
    let result = scanned.resolve(filename);
    {
        let mut guard = cache.dirs.write().unwrap_or_else(|e| e.into_inner());
        if !guard.contains_key(dir) {
            evict_lru(&mut guard, MAX_CACHED_DIRS, |e| {
                e.last_used.load(Ordering::Relaxed)
            });
        }
        guard.insert(dir.to_path_buf(), scanned);
    }
    match result? {
        Some(path) => Ok(DirLookup::Hit {
            path,
            from_cache: false,
        }),
        None => Ok(DirLookup::Miss),
    }
}

fn cached_dlc_roots(cooked: &Path) -> Arc<[PathBuf]> {
    let Some(content_root) = content_root_from_cooked(cooked) else {
        return Arc::from([]);
    };
    let content_sig = dir_signature_opt(&content_root);
    let cache = global_tfc_cache();
    {
        let guard = cache.dlc_roots.read().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(cooked)
            && entry.content_sig == content_sig
        {
            let valid = match &entry.dlc_dir {
                Some((dlc_dir, dlc_sig)) => dir_signature_opt(dlc_dir) == Some(*dlc_sig),
                None => {
                    content_sig.is_some()
                        && !content_root.join("DLC").exists()
                        && !content_root.join("dlc").exists()
                }
            };
            if valid {
                entry.last_used.store(cache.next_tick(), Ordering::Relaxed);
                return Arc::clone(&entry.roots);
            }
        }
    }

    let roots: Arc<[PathBuf]> = Arc::from(ow_core::install::dlc_tfc_roots(cooked));
    let dlc_dir = ow_core::install::resolve_child(&content_root, "DLC")
        .ok()
        .flatten()
        .and_then(|p| dir_signature_opt(&p).map(|sig| (p, sig)));

    if content_sig.is_some() {
        let mut guard = cache.dlc_roots.write().unwrap_or_else(|e| e.into_inner());
        if !guard.contains_key(cooked) {
            evict_lru(&mut guard, MAX_CACHED_DLC_ROOTS, |e| {
                e.last_used.load(Ordering::Relaxed)
            });
        }
        guard.insert(
            cooked.to_path_buf(),
            CachedDlcRoots {
                content_sig,
                dlc_dir,
                roots: Arc::clone(&roots),
                last_used: AtomicU64::new(cache.next_tick()),
            },
        );
    }
    roots
}

enum OpenError {
    NotFound,
    Asset(AssetError),
}

impl OpenError {
    fn into_asset_error(self) -> AssetError {
        match self {
            OpenError::NotFound => AssetError::TfcOpen,
            OpenError::Asset(err) => err,
        }
    }
}

#[cfg(any(unix, windows))]
fn open_cached_handle(path: &Path) -> Result<(Arc<std::fs::File>, u64), OpenError> {
    let cache = global_tfc_cache();
    let disk_meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) => {
            cache
                .handles
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(path);
            if e.kind() == ErrorKind::NotFound {
                return Err(OpenError::NotFound);
            }
            return Err(OpenError::Asset(AssetError::TfcOpen));
        }
    };

    if disk_meta.is_file()
        && let Some(disk_sig) = FileSignature::from_metadata(&disk_meta)
    {
        let guard = cache.handles.read().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(path)
            && entry.sig == disk_sig
        {
            entry.last_used.store(cache.next_tick(), Ordering::Relaxed);
            return Ok((Arc::clone(&entry.file), entry.sig.len));
        }
    }

    #[cfg(test)]
    cache.record_open(path);

    let file = std::fs::File::open(path).map_err(|e| {
        cache
            .handles
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
        if e.kind() == ErrorKind::NotFound {
            OpenError::NotFound
        } else {
            OpenError::Asset(AssetError::TfcOpen)
        }
    })?;
    // The C++ opens at the end and takes the position as the size; a size it cannot get fails the range check.
    let meta = file.metadata().map_err(|_| {
        cache
            .handles
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
        OpenError::Asset(AssetError::TfcRange)
    })?;
    let total = meta.len();
    let file = Arc::new(file);

    if meta.is_file()
        && let Some(open_sig) = FileSignature::from_metadata(&meta)
    {
        let mut guard = cache.handles.write().unwrap_or_else(|e| e.into_inner());
        if !guard.contains_key(path) {
            evict_lru(&mut guard, MAX_CACHED_HANDLES, |e| {
                e.last_used.load(Ordering::Relaxed)
            });
        }
        guard.insert(
            path.to_path_buf(),
            CachedHandle {
                file: Arc::clone(&file),
                sig: open_sig,
                last_used: AtomicU64::new(cache.next_tick()),
            },
        );
    }

    Ok((file, total))
}

#[cfg(not(any(unix, windows)))]
fn open_cached_handle(path: &Path) -> Result<(Arc<std::fs::File>, u64), OpenError> {
    #[cfg(test)]
    global_tfc_cache().record_open(path);

    let file = std::fs::File::open(path).map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            OpenError::NotFound
        } else {
            OpenError::Asset(AssetError::TfcOpen)
        }
    })?;
    let total = file
        .metadata()
        .map_err(|_| OpenError::Asset(AssetError::TfcRange))?
        .len();
    Ok((Arc::new(file), total))
}

#[cfg(unix)]
fn read_exact_at(file: &std::fs::File, buf: &mut [u8], offset: u64) -> Result<(), AssetError> {
    use std::os::unix::fs::FileExt as _;
    file.read_exact_at(buf, offset)
        .map_err(|_| AssetError::TfcRead)
}

#[cfg(windows)]
fn read_exact_at(
    file: &std::fs::File,
    mut buf: &mut [u8],
    mut offset: u64,
) -> Result<(), AssetError> {
    use std::os::windows::fs::FileExt as _;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(AssetError::TfcRead),
            Ok(n) => {
                offset = offset.checked_add(n as u64).ok_or(AssetError::TfcRead)?;
                buf = buf.get_mut(n..).ok_or(AssetError::TfcRead)?;
            }
            Err(ref e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(AssetError::TfcRead),
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn read_exact_at(file: &std::fs::File, buf: &mut [u8], offset: u64) -> Result<(), AssetError> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut handle = file.try_clone().map_err(|_| AssetError::TfcRead)?;
    handle
        .seek(SeekFrom::Start(offset))
        .map_err(|_| AssetError::TfcRead)?;
    handle.read_exact(buf).map_err(|_| AssetError::TfcRead)
}

fn try_open_in_dir(
    dir: &Path,
    filename: &str,
) -> Result<Option<(Arc<std::fs::File>, u64)>, AssetError> {
    match resolve_in_dir(dir, filename, false)? {
        DirLookup::Miss => Ok(None),
        DirLookup::Hit { path, from_cache } => match open_cached_handle(&path) {
            Ok(opened) => Ok(Some(opened)),
            Err(OpenError::NotFound) if from_cache => {
                // The cached directory index pointed at a removed file; re-scan once before deciding.
                match resolve_in_dir(dir, filename, true)? {
                    DirLookup::Miss => Ok(None),
                    DirLookup::Hit { path: fresh, .. } => open_cached_handle(&fresh)
                        .map(Some)
                        .map_err(OpenError::into_asset_error),
                }
            }
            Err(err) => Err(err.into_asset_error()),
        },
    }
}

/// The `.tfc` files of one primary directory, with optional fallback directories (explicit [`Self::with_extra_roots`]
/// or lazily discovered sibling `DLC/*/{Compat,Lic}/Textures` roots).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TfcStore {
    root: PathBuf,
    extra_roots: Vec<PathBuf>,
}

impl TfcStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        TfcStore {
            root: root.into(),
            extra_roots: Vec::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Configures explicit fallback `.tfc` directories searched after [`Self::root`]. When non-empty, only
    /// [`Self::root`] and `roots` are searched; when empty, sibling DLC texture directories are lazily discovered
    /// via [`ow_core::install::dlc_tfc_roots`].
    pub fn with_extra_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.extra_roots = roots;
        self
    }

    /// Explicit fallback `.tfc` directories configured via [`Self::with_extra_roots`].
    pub fn extra_roots(&self) -> &[PathBuf] {
        &self.extra_roots
    }

    /// Opens `filename` in [`Self::root`] first, then in [`Self::extra_roots`] (if non-empty), else in cached
    /// discovered sibling DLC texture roots.
    fn open_cache_file(&self, filename: &str) -> Result<(Arc<std::fs::File>, u64), AssetError> {
        // Primary root first (exact existing error semantics: an ambiguous name or unreadable primary match fails
        // directly without falling through).
        if let Some(opened) = try_open_in_dir(&self.root, filename)? {
            return Ok(opened);
        }

        if !self.extra_roots.is_empty() {
            for dir in &self.extra_roots {
                if let Some(opened) = try_open_in_dir(dir, filename)? {
                    return Ok(opened);
                }
            }
        } else {
            let discovered = cached_dlc_roots(&self.root);
            for dir in discovered.iter() {
                if let Some(opened) = try_open_in_dir(dir, filename)? {
                    return Ok(opened);
                }
            }
        }
        Err(AssetError::TfcOpen)
    }

    /// `stored_bytes` bytes at `offset` of cache `cache_name`, with the C++ checks in its order: a cache name that is
    /// not empty, not `None` and holds no `/`, `\` or `:`; `.tfc` added unless the name ends in it; the file opens;
    /// the range lies inside the file; at most 512 MiB.
    pub fn read(
        &self,
        cache_name: &str,
        offset: u32,
        stored_bytes: u32,
    ) -> Result<Vec<u8>, AssetError> {
        check(
            !cache_name.is_empty()
                && cache_name != "None"
                && !cache_name.contains(['/', '\\', ':', '\0']),
            AssetError::TfcName,
        )?;
        let filename: Cow<'_, str> = if cache_name.ends_with(".tfc") {
            Cow::Borrowed(cache_name)
        } else {
            Cow::Owned(format!("{cache_name}.tfc"))
        };
        let (file, total) = self.open_cache_file(&filename)?;
        let end = u64::from(offset)
            .checked_add(u64::from(stored_bytes))
            .ok_or(AssetError::TfcRange)?;
        check(end <= total, AssetError::TfcRange)?;
        check(stored_bytes <= MAX_STORED, AssetError::TfcTooLarge)?;
        if stored_bytes == 0 {
            return Ok(Vec::new());
        }
        let len = usize::try_from(stored_bytes).map_err(|_| AssetError::TfcTooLarge)?;
        let mut payload = Vec::new();
        payload
            .try_reserve_exact(len)
            .map_err(|_| AssetError::TfcTooLarge)?;
        payload.resize(len, 0);
        read_exact_at(&file, &mut payload, u64::from(offset))?;
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_are_read_by_name_and_range() {
        let dir = std::env::temp_dir().join(format!("ow-assets-tfc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cache.tfc"), [0u8, 1, 2, 3, 4, 5]).unwrap();
        let store = TfcStore::new(&dir);
        assert_eq!(store.read("Cache", 2, 3), Ok(vec![2, 3, 4]));
        assert_eq!(store.read("Cache.tfc", 6, 0), Ok(vec![]));
        assert_eq!(store.read("Cache", 4, 3), Err(AssetError::TfcRange));
        assert_eq!(store.read("Missing", 0, 0), Err(AssetError::TfcOpen));
        for bad in ["", "None", "a/b", "a\\b", "C:x"] {
            assert_eq!(store.read(bad, 0, 0), Err(AssetError::TfcName), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review r1 of #675: a lower-cased cache file (Aspyr's Linux build) is found from the package's spelling.
    #[test]
    fn a_lower_case_cache_file_is_found_from_the_package_s_spelling() {
        let dir = std::env::temp_dir().join(format!("ow-assets-tfc-lower-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("textures_cache.tfc"), [7u8, 8, 9]).unwrap();
        let store = TfcStore::new(&dir);
        assert_eq!(store.read("Textures_Cache", 1, 2), Ok(vec![8, 9]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dlc_tfc_fallback_finds_mancana_and_primary_root_wins() {
        let root = std::env::temp_dir().join(format!("ow-assets-tfc-dlc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        let mancana_tex = root.join("DLC").join("Mancana").join("Lic").join("Textures");
        let mancana_patch = root.join("DLC").join("Mancana").join("Compat").join("Content").join("Patch");
        std::fs::create_dir_all(&cooked).unwrap();
        std::fs::create_dir_all(&mancana_tex).unwrap();
        std::fs::create_dir_all(&mancana_patch).unwrap();

        // Shared cache present in both primary cooked (4 bytes) and DLC (8 bytes): primary MUST win and an
        // out-of-range offset on the primary file must return TfcRange rather than falling through to DLC.
        std::fs::write(cooked.join("Shared.tfc"), [10u8, 11, 12, 13]).unwrap();
        std::fs::write(mancana_tex.join("Shared.tfc"), [90u8, 91, 92, 93, 94, 95, 96, 97]).unwrap();

        // UHD Mancana caches present only under DLC/Mancana.
        std::fs::write(mancana_tex.join("Textures0_mancana.tfc"), [1u8, 2, 3, 4, 5, 6]).unwrap();
        std::fs::write(mancana_patch.join("Startup_Patch0_mancana.tfc"), [42u8, 43, 44]).unwrap();

        let store = TfcStore::new(&cooked);
        assert_eq!(store.read("Shared", 0, 4), Ok(vec![10, 11, 12, 13]));
        assert_eq!(store.read("Shared", 4, 4), Err(AssetError::TfcRange));
        assert_eq!(store.read("Textures0_mancana", 2, 3), Ok(vec![3, 4, 5]));
        assert_eq!(store.read("Startup_Patch0_mancana", 1, 2), Ok(vec![43, 44]));

        // Validation checks remain intact on DLC-discovered caches.
        assert_eq!(store.read("Textures0_mancana", 5, 2), Err(AssetError::TfcRange));
        assert_eq!(store.read("NoSuchDlcCache", 0, 1), Err(AssetError::TfcOpen));
        for bad in ["", "None", "DLC/Textures0_mancana", "a\\b", "C:x"] {
            assert_eq!(store.read(bad, 0, 0), Err(AssetError::TfcName), "{bad:?}");
        }

        // Explicit extra_roots also work and respect primary-first precedence.
        let extra = root.join("CustomExtra");
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join("ExtraOnly.tfc"), [77u8, 78, 79]).unwrap();
        std::fs::write(extra.join("Shared.tfc"), [1u8, 1, 1, 1]).unwrap();
        let explicit = TfcStore::new(&cooked).with_extra_roots(vec![extra]);
        assert_eq!(explicit.read("Shared", 0, 2), Ok(vec![10, 11]));
        assert_eq!(explicit.read("ExtraOnly", 1, 2), Ok(vec![78, 79]));

        let _ = std::fs::remove_dir_all(&root);
    }

    fn cache_test_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn open_count_for(path: &Path) -> usize {
        let stats = global_tfc_cache()
            .stats
            .read()
            .unwrap_or_else(|e| e.into_inner());
        stats.file_opens.get(path).copied().unwrap_or(0)
    }

    fn dir_scan_count_for(dir: &Path) -> usize {
        let stats = global_tfc_cache()
            .stats
            .read()
            .unwrap_or_else(|e| e.into_inner());
        stats.dir_scans.get(dir).copied().unwrap_or(0)
    }

    fn cached_handle_count() -> usize {
        global_tfc_cache()
            .handles
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    #[test]
    fn positional_cache_reuses_handles_and_dir_index_across_stores() {
        let _guard = cache_test_lock();
        let dir = std::env::temp_dir().join(format!(
            "ow-assets-tfc-cache-hit-{}",
            std::process::id()
        ));
        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..1024u32).map(|i| (i.wrapping_mul(37) & 0xff) as u8).collect();
        let tfc_path = dir.join("textures_hit.tfc");
        std::fs::write(&tfc_path, &data).unwrap();

        let opens_before = open_count_for(&tfc_path);
        let scans_before = dir_scan_count_for(&dir);

        // Two distinct TfcStore instances (matching how read_texture constructs TfcStore::new per call)
        // must hit the process-wide path index and file handle cache on subsequent reads.
        let store_a = TfcStore::new(&dir);
        assert_eq!(store_a.read("Textures_Hit", 0, 16), Ok(data[0..16].to_vec()));
        assert_eq!(open_count_for(&tfc_path), opens_before + 1);
        assert_eq!(dir_scan_count_for(&dir), scans_before + 1);

        let store_b = TfcStore::new(&dir);
        for (off, len) in [(16, 64), (500, 128), (1000, 24), (1024, 0), (0, 1024)] {
            assert_eq!(
                store_b.read("Textures_Hit", off, len),
                Ok(data[off as usize..(off + len) as usize].to_vec())
            );
        }
        assert_eq!(
            open_count_for(&tfc_path),
            opens_before + 1,
            "cached handle should be reused without reopening"
        );
        assert_eq!(
            dir_scan_count_for(&dir),
            scans_before + 1,
            "cached directory index should be reused without rescanning"
        );

        // clear_tfc_cache drops cached entries so the next read reopens cleanly.
        clear_tfc_cache();
        assert_eq!(store_b.read("Textures_Hit", 10, 20), Ok(data[10..30].to_vec()));
        assert_eq!(open_count_for(&tfc_path), opens_before + 2);
        assert_eq!(dir_scan_count_for(&dir), scans_before + 2);

        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_invalidates_on_truncation_extension_and_replacement() {
        let _guard = cache_test_lock();
        let dir = std::env::temp_dir().join(format!(
            "ow-assets-tfc-invalidate-{}",
            std::process::id()
        ));
        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tfc_path = dir.join("Dynamic.tfc");
        std::fs::write(&tfc_path, [10u8, 20, 30, 40, 50, 60]).unwrap();
        let store = TfcStore::new(&dir);

        let opens_before = open_count_for(&tfc_path);
        assert_eq!(store.read("Dynamic", 0, 6), Ok(vec![10, 20, 30, 40, 50, 60]));
        assert_eq!(open_count_for(&tfc_path), opens_before + 1);

        // Truncate the file: out-of-range read must fail with TfcRange immediately and reopen.
        std::fs::write(&tfc_path, [1u8, 2, 3]).unwrap();
        assert_eq!(store.read("Dynamic", 0, 6), Err(AssetError::TfcRange));
        assert_eq!(store.read("Dynamic", 1, 2), Ok(vec![2, 3]));
        assert_eq!(open_count_for(&tfc_path), opens_before + 2);

        // Extend the file: newly added range must be readable immediately.
        std::fs::write(&tfc_path, [9u8, 8, 7, 6, 5, 4, 3, 2]).unwrap();
        assert_eq!(store.read("Dynamic", 4, 4), Ok(vec![5, 4, 3, 2]));
        assert_eq!(open_count_for(&tfc_path), opens_before + 3);

        // Same-size in-place rewrite must still return fresh bytes (not stale cached data).
        std::fs::write(&tfc_path, [100u8, 101, 102, 103, 104, 105, 106, 107]).unwrap();
        assert_eq!(store.read("Dynamic", 2, 4), Ok(vec![102, 103, 104, 105]));

        // Atomic rename replacement on Unix (new inode with identical length) invalidates the handle.
        #[cfg(unix)]
        {
            let opens_pre_rename = open_count_for(&tfc_path);
            let staged = dir.join("Dynamic.tfc.tmp");
            std::fs::write(&staged, [200u8, 201, 202, 203, 204, 205, 206, 207]).unwrap();
            std::fs::rename(&staged, &tfc_path).unwrap();
            assert_eq!(store.read("Dynamic", 0, 4), Ok(vec![200, 201, 202, 203]));
            assert_eq!(open_count_for(&tfc_path), opens_pre_rename + 1);
        }

        // Deletion invalidates both handle and directory cache; missing file returns TfcOpen.
        clear_tfc_cache();
        std::fs::remove_file(&tfc_path).unwrap();
        assert_eq!(store.read("Dynamic", 0, 1), Err(AssetError::TfcOpen));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_positional_reads_are_byte_exact_and_share_one_handle() {
        let _guard = cache_test_lock();
        let dir = std::env::temp_dir().join(format!(
            "ow-assets-tfc-concurrent-{}",
            std::process::id()
        ));
        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let payload: Vec<u8> = (0..16_384u32)
            .map(|i| ((i.wrapping_mul(131) ^ (i >> 3)) & 0xff) as u8)
            .collect();
        let tfc_path = dir.join("Concurrent.tfc");
        std::fs::write(&tfc_path, &payload).unwrap();

        let store = TfcStore::new(&dir);
        // Prime the cache once so concurrent threads share the cached Arc<File>.
        assert_eq!(store.read("Concurrent", 0, 8), Ok(payload[0..8].to_vec()));
        let opens_after_prime = open_count_for(&tfc_path);

        let payload_ref = &payload;
        let store_ref = &store;
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8u32)
                .map(|tid| {
                    scope.spawn(move || {
                        for iter in 0..64u32 {
                            let off = ((tid * 997 + iter * 251) % 15_000) as usize;
                            let len = 17 + ((tid * 13 + iter * 7) % 512) as usize;
                            let got = store_ref
                                .read("Concurrent", off as u32, len as u32)
                                .unwrap();
                            assert_eq!(got, payload_ref[off..off + len]);
                        }
                    })
                })
                .collect();
            for handle in handles {
                handle.join().unwrap();
            }
        });
        assert_eq!(
            open_count_for(&tfc_path),
            opens_after_prime,
            "all concurrent positional reads must reuse the single cached handle"
        );

        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handle_cache_is_bounded_and_evicted_files_reopen_cleanly() {
        let _guard = cache_test_lock();
        let dir = std::env::temp_dir().join(format!(
            "ow-assets-tfc-bounded-{}",
            std::process::id()
        ));
        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let total_files = MAX_CACHED_HANDLES + 12;
        for i in 0..total_files {
            let b = (i & 0xff) as u8;
            std::fs::write(dir.join(format!("Cache_{i:03}.tfc")), [b, b.wrapping_add(1), b.wrapping_add(2), b.wrapping_add(3)]).unwrap();
        }
        let store = TfcStore::new(&dir);
        for i in 0..total_files {
            let b = (i & 0xff) as u8;
            assert_eq!(
                store.read(&format!("Cache_{i:03}"), 1, 2),
                Ok(vec![b.wrapping_add(1), b.wrapping_add(2)])
            );
            assert!(
                cached_handle_count() <= MAX_CACHED_HANDLES,
                "handle cache exceeded bound {MAX_CACHED_HANDLES}"
            );
        }
        // Reading the earliest (evicted) cache again still works cleanly.
        assert_eq!(store.read("Cache_000", 0, 4), Ok(vec![0, 1, 2, 3]));
        assert!(cached_handle_count() <= MAX_CACHED_HANDLES);

        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ambiguous_primary_tfc_fails_without_falling_through() {
        let _guard = cache_test_lock();
        let dir = std::env::temp_dir().join(format!(
            "ow-assets-tfc-ambig-{}",
            std::process::id()
        ));
        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
        let primary = dir.join("Primary");
        let extra = dir.join("Extra");
        std::fs::create_dir_all(&primary).unwrap();
        std::fs::create_dir_all(&extra).unwrap();

        // Check whether filesystem is case-sensitive.
        let probe = primary.join("case_probe");
        std::fs::write(&probe, b"").unwrap();
        let case_sensitive = !primary.join("CASE_PROBE").exists();
        let _ = std::fs::remove_file(&probe);
        if !case_sensitive {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        std::fs::write(primary.join("dup.tfc"), [1u8, 2]).unwrap();
        std::fs::write(primary.join("DUP.tfc"), [3u8, 4]).unwrap();
        std::fs::write(extra.join("Dup.tfc"), [9u8, 9]).unwrap();

        let store = TfcStore::new(&primary).with_extra_roots(vec![extra]);
        // Mixed-case request matches neither exact spelling and is ambiguous in primary -> TfcOpen (no fallback).
        assert_eq!(store.read("Dup", 0, 2), Err(AssetError::TfcOpen));
        // Exact spelling still resolves directly.
        assert_eq!(store.read("dup", 0, 2), Ok(vec![1, 2]));
        assert_eq!(store.read("DUP", 0, 2), Ok(vec![3, 4]));

        clear_tfc_cache();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
