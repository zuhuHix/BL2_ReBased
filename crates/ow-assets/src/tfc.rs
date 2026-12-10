//! Owner: lane W2-ASSETS (extended by W1-UHD-TFC-BC). Texture file caches: the port of `assets::TfcStore`
//! (`src/assets.cpp`). A streamed mip's bytes live in `<root>/<cache name>.tfc` (or an optional DLC texture cache
//! directory) at the offset its record gives; the cache name is the texture's `TextureFileCacheName` property.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::texture::{AssetError, check};

/// The largest stored mip the store reads (the C++ bound).
const MAX_STORED: u32 = 512 * 1024 * 1024;

/// The `.tfc` files of one primary directory, with optional fallback directories (explicit [`Self::with_extra_roots`]
/// or lazily discovered sibling `DLC/*/{Compat,Lic}/Textures` roots).
#[derive(Debug)]
pub struct TfcStore {
    root: PathBuf,
    extra_roots: Vec<PathBuf>,
    discovered_dlc_roots: OnceLock<Vec<PathBuf>>,
}

impl Clone for TfcStore {
    fn clone(&self) -> Self {
        let discovered = OnceLock::new();
        if let Some(roots) = self.discovered_dlc_roots.get() {
            let _ = discovered.set(roots.clone());
        }
        TfcStore {
            root: self.root.clone(),
            extra_roots: self.extra_roots.clone(),
            discovered_dlc_roots: discovered,
        }
    }
}

impl PartialEq for TfcStore {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root && self.extra_roots == other.extra_roots
    }
}

impl Eq for TfcStore {}

impl TfcStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        TfcStore {
            root: root.into(),
            extra_roots: Vec::new(),
            discovered_dlc_roots: OnceLock::new(),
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

    /// Opens `filename` in [`Self::root`] first, then in [`Self::extra_roots`] (if non-empty), else in lazily
    /// discovered sibling DLC texture roots.
    fn open_cache_file(&self, filename: &str) -> Result<std::fs::File, AssetError> {
        // Primary root first (exact existing error semantics: an ambiguous name or unreadable primary match fails
        // directly without falling through).
        match ow_core::install::resolve_child(&self.root, filename) {
            Ok(Some(path)) => return std::fs::File::open(path).map_err(|_| AssetError::TfcOpen),
            Ok(None) => {}
            Err(_) => return Err(AssetError::TfcOpen),
        }

        let fallbacks: &[PathBuf] = if !self.extra_roots.is_empty() {
            &self.extra_roots
        } else {
            self.discovered_dlc_roots
                .get_or_init(|| ow_core::install::dlc_tfc_roots(&self.root))
                .as_slice()
        };

        for dir in fallbacks {
            match ow_core::install::resolve_child(dir, filename) {
                Ok(Some(path)) => return std::fs::File::open(path).map_err(|_| AssetError::TfcOpen),
                Ok(None) => {}
                Err(_) => return Err(AssetError::TfcOpen),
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
                && !cache_name.contains(['/', '\\', ':']),
            AssetError::TfcName,
        )?;
        let filename = if cache_name.ends_with(".tfc") {
            cache_name.to_string()
        } else {
            format!("{cache_name}.tfc")
        };
        let mut file = self.open_cache_file(&filename)?;
        // The C++ opens at the end and takes the position as the size; a size it cannot get fails the range check.
        let total = file.metadata().map_err(|_| AssetError::TfcRange)?.len();
        check(
            u64::from(offset) + u64::from(stored_bytes) <= total,
            AssetError::TfcRange,
        )?;
        check(stored_bytes <= MAX_STORED, AssetError::TfcTooLarge)?;
        let mut payload = vec![0u8; stored_bytes as usize];
        if stored_bytes > 0 {
            file.seek(SeekFrom::Start(u64::from(offset)))
                .map_err(|_| AssetError::TfcRead)?;
            file.read_exact(&mut payload)
                .map_err(|_| AssetError::TfcRead)?;
        }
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
}
