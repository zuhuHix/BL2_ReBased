//! Owner: lane LINUX-PATHS. Finding files of the player's installed game whatever the case of their names.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-25-10-install-layout-and-path-case.md`.
//!
//! The Windows build of Borderlands 2 names its folders and packages in mixed case (`WillowGame/CookedPCConsole/
//! Startup.upk`), and the code names them that way. Aspyr's native Linux build has the same packages, every path in
//! lower case, under one more folder (`steamassets/willowgame/cookedpcconsole/startup.upk`). Windows file systems
//! ignore case, Linux ones do not, so a mixed-case join finds nothing there.
//!
//! **The rule** ([`resolve`]): a relative path is followed one component at a time. A component whose exact name
//! exists is taken (so a Windows install, and any exact match, behaves as before); otherwise the folder is listed and
//! the one entry whose name equals it ignoring ASCII case is taken. None is "not found"; two or more is an error
//! ([`PathCaseError::Ambiguous`]), never a guess. A folder that cannot be read for any reason but its absence is
//! [`PathCaseError::Io`], not "not found" (review r1 of #675). [`ends_with`] is the same comparison for a path the census already
//! holds: each trailing component equal exactly or ignoring ASCII case.
//!
//! **The install layouts** ([`cooked_folder`]): `<root>/WillowGame/CookedPCConsole` (Windows), then
//! `<root>/steamassets/WillowGame/CookedPCConsole` (Aspyr's Linux build), each by [`resolve`]. Both are the player's own
//! installed game (AGENTS.md rule 11); when neither exists there is no install.

use std::fmt;
use std::path::{Path, PathBuf};

/// The cooked folder of each install layout, relative to the install root, in the order [`cooked_folder`] tries them.
pub const COOKED_LAYOUTS: [&str; 2] = ["WillowGame/CookedPCConsole", "steamassets/WillowGame/CookedPCConsole"];

/// Why a path could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathCaseError {
    /// Several entries of `dir` equal `name` ignoring case (and none equals it exactly).
    Ambiguous { dir: PathBuf, name: String, matches: Vec<String> },
    /// `path` could not be checked or listed for a reason other than its absence.
    Io { path: PathBuf, message: String },
}

impl fmt::Display for PathCaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PathCaseError::Ambiguous { dir, name, matches } => write!(
                f,
                "{} holds {} entries named {name} ignoring case ({}); refusing to pick one",
                dir.display(),
                matches.len(),
                matches.join(", ")
            ),
            PathCaseError::Io { path, message } => write!(f, "{}: {message}", path.display()),
        }
    }
}

impl std::error::Error for PathCaseError {}

/// The entry of `dir` named `name` (module documentation): the exact name if it exists, else the one entry equal to
/// it ignoring ASCII case; `Ok(None)` when there is none or `dir` does not exist. Any other failure to check or list
/// is [`PathCaseError::Io`].
pub fn resolve_child(dir: &Path, name: &str) -> Result<Option<PathBuf>, PathCaseError> {
    let io = |path: &Path, e: std::io::Error| PathCaseError::Io { path: path.to_path_buf(), message: e.to_string() };
    let exact = dir.join(name);
    if exact.try_exists().map_err(|e| io(&exact, e))? {
        return Ok(Some(exact));
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(dir, e)),
    };
    let mut matches: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| io(dir, e))?;
        if let Some(n) = entry.file_name().to_str()
            && n.eq_ignore_ascii_case(name)
        {
            matches.push(n.to_string());
        }
    }
    matches.sort();
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(dir.join(&matches[0]))),
        _ => Err(PathCaseError::Ambiguous { dir: dir.to_path_buf(), name: name.to_string(), matches }),
    }
}

/// `rel` (components separated by `/`) under `base`, each component by [`resolve_child`]; `Ok(None)` when one is
/// missing.
pub fn resolve(base: &Path, rel: &str) -> Result<Option<PathBuf>, PathCaseError> {
    let mut at = base.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty()) {
        match resolve_child(&at, part)? {
            Some(next) => at = next,
            None => return Ok(None),
        }
    }
    Ok(Some(at))
}

/// [`resolve`], or `base` joined with `rel` as written when it finds nothing, so a caller's own "cannot open" error
/// names the path it looked for.
pub fn resolve_or_join(base: &Path, rel: &str) -> Result<PathBuf, PathCaseError> {
    Ok(resolve(base, rel)?.unwrap_or_else(|| rel.split('/').fold(base.to_path_buf(), |p, c| p.join(c))))
}

/// The install's cooked package folder (module documentation): the first of [`COOKED_LAYOUTS`] that resolves to a
/// folder under `root`, or `Ok(None)`.
pub fn cooked_folder(root: &Path) -> Result<Option<PathBuf>, PathCaseError> {
    for layout in COOKED_LAYOUTS {
        if let Some(p) = resolve(root, layout)?
            && p.is_dir()
        {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// The folder that holds `WillowGame` in the install at `root`: the cooked folder's grandparent when
/// [`cooked_folder`] finds one (`root` itself for the Windows layout, `root/steamassets` for Aspyr's), else `root`.
/// Paths such as `WillowGame/Localization/INT/<package>.int` are resolved from it.
pub fn content_root(root: &Path) -> Result<PathBuf, PathCaseError> {
    Ok(cooked_folder(root)?
        .and_then(|c| c.parent().and_then(Path::parent).map(Path::to_path_buf))
        .unwrap_or_else(|| root.to_path_buf()))
}

/// The install's cooked folder for a caller that reports a missing one itself: [`cooked_folder`], or
/// `root/WillowGame/CookedPCConsole` as written when there is none.
pub fn cooked_or_join(root: &Path) -> Result<PathBuf, PathCaseError> {
    Ok(cooked_folder(root)?.unwrap_or_else(|| root.join("WillowGame").join("CookedPCConsole")))
}

/// The install's localization roots for the cooked folder `cooked`, in priority order: `Engine`, `Gearbox` and
/// `WillowGame`'s `Localization` folders under the folder two above `cooked`, each by [`resolve_or_join`] (review r1
/// of #675).
pub fn localization_roots(cooked: &Path) -> Result<Vec<PathBuf>, PathCaseError> {
    let game = cooked.parent().and_then(Path::parent).ok_or_else(|| PathCaseError::Io {
        path: cooked.to_path_buf(),
        message: "the cooked folder has no install parent".to_string(),
    })?;
    ["Engine", "Gearbox", "WillowGame"].iter().map(|n| resolve_or_join(game, &format!("{n}/Localization"))).collect()
}

/// The content root two levels above `cooked` (`<root>` for Windows `<root>/WillowGame/CookedPCConsole`,
/// `<root>/steamassets` for Aspyr's Linux build), or `None` when `cooked` has no such ancestor.
fn content_root_from_cooked(cooked: &Path) -> Option<PathBuf> {
    let parent = cooked.parent()?.parent()?;
    if parent.as_os_str().is_empty() {
        Some(PathBuf::from("."))
    } else {
        Some(parent.to_path_buf())
    }
}

/// Sort key for deterministic cross-platform path ordering (ASCII-case-folded primary key, exact tie-breaker).
fn path_sort_key(path: &Path) -> (String, String) {
    let exact = path.to_string_lossy().into_owned();
    (exact.to_ascii_lowercase(), exact)
}

/// Immediate subdirectories of `<content_root>/DLC` (resolved ignoring ASCII case), in deterministic sorted order.
/// Returns an empty `Vec` when `cooked` has no content root or `DLC/` is absent or unreadable.
fn dlc_subdirs(cooked: &Path) -> Vec<PathBuf> {
    let Some(root) = content_root_from_cooked(cooked) else {
        return Vec::new();
    };
    let Ok(Some(dlc_dir)) = resolve_child(&root, "DLC") else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dlc_dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort_by_key(|p| path_sort_key(p));
    dirs
}

/// Case-insensitive discovery of optional DLC content folders under `<content_root>/DLC/*/{Compat,Lic}/Content`
/// (plus `Content/Patch` and `Content/Remaster` subfolders when present), in deterministic sorted order.
///
/// Returns an empty `Vec` when `DLC/` is absent — never errors on missing optional DLCs.
pub fn dlc_content_roots(cooked: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for dlc in dlc_subdirs(cooked) {
        for branch in ["Compat", "Lic"] {
            let Ok(Some(branch_dir)) = resolve_child(&dlc, branch) else {
                continue;
            };
            if !branch_dir.is_dir() {
                continue;
            }
            let Ok(Some(content_dir)) = resolve_child(&branch_dir, "Content") else {
                continue;
            };
            if !content_dir.is_dir() {
                continue;
            }
            roots.push(content_dir.clone());
            for sub in ["Patch", "Remaster"] {
                if let Ok(Some(sub_dir)) = resolve_child(&content_dir, sub)
                    && sub_dir.is_dir()
                {
                    roots.push(sub_dir);
                }
            }
        }
    }
    roots.sort_by_key(|p| path_sort_key(p));
    roots.dedup();
    roots
}

/// Case-insensitive discovery of optional DLC texture-cache folders under `<content_root>/DLC/*/{Compat,Lic}/Textures`
/// (plus `Compat/Content/Patch` where `Startup_Patch0_mancana.tfc` lives), in deterministic sorted order.
///
/// Returns an empty `Vec` when `DLC/` is absent — never errors on missing optional DLCs.
pub fn dlc_tfc_roots(cooked: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for dlc in dlc_subdirs(cooked) {
        for branch in ["Compat", "Lic"] {
            let Ok(Some(branch_dir)) = resolve_child(&dlc, branch) else {
                continue;
            };
            if !branch_dir.is_dir() {
                continue;
            }
            if let Ok(Some(tex_dir)) = resolve_child(&branch_dir, "Textures")
                && tex_dir.is_dir()
            {
                roots.push(tex_dir);
            }
            if branch == "Compat"
                && let Ok(Some(patch_dir)) = resolve(&branch_dir, "Content/Patch")
                && patch_dir.is_dir()
            {
                roots.push(patch_dir);
            }
        }
    }
    roots.sort_by_key(|p| path_sort_key(p));
    roots.dedup();
    roots
}

/// Locates the Ultra HD Texture Pack (`DLC/Mancana`) remaster startup `.upk` packages relative to `cooked`,
/// returning `Mancana_StartupRemaster_Patch0.upk` first (when present, so patch overrides base) followed by
/// `Mancana_StartupRemaster.upk` (when present).
///
/// Returns an empty `Vec` when the optional Ultra HD Texture Pack is not installed.
pub fn uhd_remaster_startup_upks(cooked: &Path) -> Vec<PathBuf> {
    let Some(root) = content_root_from_cooked(cooked) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for rel in [
        "DLC/Mancana/Compat/Content/Patch/Mancana_StartupRemaster_Patch0.upk",
        "DLC/Mancana/Lic/Content/Remaster/Mancana_StartupRemaster.upk",
    ] {
        if let Ok(Some(path)) = resolve(&root, rel)
            && path.is_file()
        {
            out.push(path);
        }
    }
    out
}

/// The one of `paths` that ends with `rel` (review r2 of #675): exact trailing components first; when none matches
/// exactly, the one that matches ignoring ASCII case ([`ends_with`]). `Ok(None)` when none matches; two or more at
/// the deciding step is [`PathCaseError::Ambiguous`].
pub fn select_tail<'a>(paths: &'a [PathBuf], rel: &str) -> Result<Option<&'a PathBuf>, PathCaseError> {
    let exact_rel: PathBuf = rel.split('/').filter(|p| !p.is_empty()).collect();
    let exact: Vec<&PathBuf> = paths.iter().filter(|p| p.ends_with(&exact_rel)).collect();
    let pick = if exact.is_empty() { paths.iter().filter(|p| ends_with(p, rel)).collect() } else { exact };
    match pick.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(*one)),
        many => Err(PathCaseError::Ambiguous {
            dir: PathBuf::new(),
            name: rel.to_string(),
            matches: many.iter().map(|p| p.display().to_string()).collect(),
        }),
    }
}

/// Whether `path` ends with `rel` (components separated by `/`), each component equal exactly or ignoring ASCII
/// case (module documentation).
pub fn ends_with(path: &Path, rel: &str) -> bool {
    let want: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    let have: Vec<String> = path.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    if want.is_empty() || have.len() < want.len() {
        return false;
    }
    have[have.len() - want.len()..].iter().zip(&want).all(|(h, w)| h == w || h.eq_ignore_ascii_case(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary folder with the given relative files (created empty), removed on drop.
    struct Tree(PathBuf);

    impl Tree {
        fn new(tag: &str, files: &[&str]) -> Tree {
            let dir = std::env::temp_dir().join(format!("ow-core-install-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for f in files {
                let p = dir.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, b"").unwrap();
            }
            std::fs::create_dir_all(&dir).unwrap();
            Tree(dir)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Whether this file system tells `a` and `A` apart (Linux does; Windows and a default macOS volume do not).
    fn case_sensitive(dir: &Path) -> bool {
        let probe = dir.join("case_probe");
        std::fs::write(&probe, b"").unwrap();
        let sensitive = !dir.join("CASE_PROBE").exists();
        std::fs::remove_file(&probe).unwrap();
        sensitive
    }

    /// `got` names the fixture's `tail` (review r2 of #675): component for component on a case-sensitive volume, where
    /// the resolver returns the file's own spelling; ignoring case on a case-insensitive one (Windows CI), where the
    /// requested spelling already exists. Either way the path must open.
    fn names(got: &Path, tail: &str, sensitive: bool) {
        let exact: PathBuf = tail.split('/').collect();
        assert!(if sensitive { got.ends_with(&exact) } else { ends_with(got, tail) }, "{got:?} vs {tail}");
        assert!(got.exists(), "{got:?} opens");
    }

    #[test]
    fn a_lower_case_tree_resolves_from_the_windows_names() {
        let t = Tree::new("lower", &["steamassets/willowgame/cookedpcconsole/startup.upk"]);
        let sensitive = case_sensitive(&t.0);
        let got = resolve(&t.0, "steamassets/WillowGame/CookedPCConsole/Startup.upk").unwrap().unwrap();
        names(&got, "steamassets/willowgame/cookedpcconsole/startup.upk", sensitive);
        assert_eq!(resolve(&t.0, "steamassets/WillowGame/NoSuch.upk").unwrap(), None);
        let cooked = cooked_folder(&t.0).unwrap().unwrap();
        names(&cooked, "steamassets/willowgame/cookedpcconsole", sensitive);
        assert_eq!(content_root(&t.0).unwrap(), t.0.join("steamassets"));
        assert_eq!(cooked_or_join(&t.0).unwrap(), cooked);
    }

    #[test]
    fn an_exact_name_is_taken_first_and_the_windows_layout_before_aspyr_s() {
        let t = Tree::new("exact", &["WillowGame/CookedPCConsole/Core.upk", "steamassets/willowgame/cookedpcconsole/core.upk"]);
        let cooked = cooked_folder(&t.0).unwrap().unwrap();
        assert!(cooked.ends_with("WillowGame/CookedPCConsole"), "{cooked:?}");
        let core = resolve(&cooked, "Core.upk").unwrap().unwrap();
        assert!(core.ends_with("CookedPCConsole/Core.upk"), "{core:?}");
    }

    #[test]
    fn two_names_equal_ignoring_case_are_an_error_not_a_guess() {
        let t = Tree::new("ambiguous", &[]);
        if !case_sensitive(&t.0) {
            return; // two such names cannot exist side by side here
        }
        std::fs::write(t.0.join("startup.upk"), b"").unwrap();
        std::fs::write(t.0.join("STARTUP.upk"), b"").unwrap();
        match resolve(&t.0, "Startup.upk") {
            Err(PathCaseError::Ambiguous { matches, .. }) => assert_eq!(matches, ["STARTUP.upk", "startup.upk"]),
            other => panic!("{other:?}"),
        }
        // An exact name among them is no ambiguity.
        assert!(resolve(&t.0, "startup.upk").unwrap().unwrap().ends_with("startup.upk"));
    }

    #[test]
    fn the_localization_roots_resolve_in_aspyr_s_layout() {
        let t = Tree::new("loc", &["steamassets/engine/localization/int/core.int", "steamassets/willowgame/cookedpcconsole/core.upk"]);
        let sensitive = case_sensitive(&t.0);
        let cooked = cooked_folder(&t.0).unwrap().unwrap();
        let roots = localization_roots(&cooked).unwrap();
        names(&roots[0], "steamassets/engine/localization", sensitive);
        // A root that is not there is joined as written; its reader finds no file there.
        assert!(roots[1].ends_with("steamassets/Gearbox/Localization"), "{roots:?}");
        assert!(!roots[1].exists());
        let int = resolve_child(&roots[0], "INT").unwrap().unwrap();
        names(&int, "steamassets/engine/localization/int", sensitive);
        assert!(int.join("core.int").exists());
    }

    #[test]
    fn no_install_layout_is_no_install() {
        let t = Tree::new("none", &["Binaries/x.txt"]);
        assert_eq!(cooked_folder(&t.0).unwrap(), None);
        assert_eq!(content_root(&t.0).unwrap(), t.0);
        assert_eq!(cooked_or_join(&t.0).unwrap(), t.0.join("WillowGame").join("CookedPCConsole"));
        assert_eq!(resolve_or_join(&t.0, "WillowGame/X.upk").unwrap(), t.0.join("WillowGame").join("X.upk"));
    }

    #[test]
    fn select_tail_prefers_an_exact_match_and_refuses_two_folded_ones() {
        let p = |s: &str| PathBuf::from(s);
        let both = [p("/g/c/Map.upk"), p("/g/c/map.upk")];
        assert_eq!(select_tail(&both, "c/Map.upk").unwrap(), Some(&both[0]));
        assert!(matches!(select_tail(&both, "c/MAP.upk"), Err(PathCaseError::Ambiguous { .. })));
        let one = [p("/g/c/map.upk")];
        assert_eq!(select_tail(&one, "c/Map.upk").unwrap(), Some(&one[0]));
        assert_eq!(select_tail(&one, "c/Other.upk").unwrap(), None);
    }

    #[test]
    fn ends_with_compares_trailing_components_ignoring_case() {
        let p = Path::new("/g/steamassets/willowgame/cookedpcconsole/startup.upk");
        assert!(ends_with(p, "WillowGame/CookedPCConsole/Startup.upk"));
        assert!(!ends_with(p, "WillowGame/CookedPCConsole/Other.upk"));
        assert!(!ends_with(Path::new("startup.upk"), "CookedPCConsole/Startup.upk"));
        assert!(ends_with(Path::new("/a/WillowGame/CookedPCConsole/Startup.upk"), "WillowGame/CookedPCConsole/Startup.upk"));
    }

    #[test]
    fn dlc_discovery_returns_empty_when_dlc_folder_is_absent() {
        let t = Tree::new("dlc-missing", &["WillowGame/CookedPCConsole/Startup.upk"]);
        let cooked = cooked_folder(&t.0).unwrap().unwrap();
        assert!(dlc_content_roots(&cooked).is_empty());
        assert!(dlc_tfc_roots(&cooked).is_empty());
        assert!(uhd_remaster_startup_upks(&cooked).is_empty());
    }

    #[test]
    fn dlc_discovery_finds_windows_mixed_case_roots_in_deterministic_sorted_order() {
        let t = Tree::new(
            "dlc-win",
            &[
                "WillowGame/CookedPCConsole/Startup.upk",
                "DLC/Orchid/Lic/Content/Orchid_Startup.upk",
                "DLC/Orchid/Lic/Textures/Textures_orchid.tfc",
                "DLC/Aster/Compat/Content/Aster_Compat.upk",
                "DLC/Aster/Compat/Textures/CharTextures_aster.tfc",
                "DLC/Mancana/Compat/Content/Patch/Mancana_StartupRemaster_Patch0.upk",
                "DLC/Mancana/Compat/Content/Patch/Startup_Patch0_mancana.tfc",
                "DLC/Mancana/Lic/Content/Remaster/Mancana_StartupRemaster.upk",
                "DLC/Mancana/Lic/Textures/Textures0_mancana.tfc",
            ],
        );
        let sensitive = case_sensitive(&t.0);
        let cooked = cooked_folder(&t.0).unwrap().unwrap();

        let content = dlc_content_roots(&cooked);
        let expected_content = [
            "DLC/Aster/Compat/Content",
            "DLC/Mancana/Compat/Content",
            "DLC/Mancana/Compat/Content/Patch",
            "DLC/Mancana/Lic/Content",
            "DLC/Mancana/Lic/Content/Remaster",
            "DLC/Orchid/Lic/Content",
        ];
        assert_eq!(content.len(), expected_content.len(), "{content:?}");
        for (got, want) in content.iter().zip(expected_content) {
            names(got, want, sensitive);
        }

        let tfcs = dlc_tfc_roots(&cooked);
        let expected_tfcs = [
            "DLC/Aster/Compat/Textures",
            "DLC/Mancana/Compat/Content/Patch",
            "DLC/Mancana/Lic/Textures",
            "DLC/Orchid/Lic/Textures",
        ];
        assert_eq!(tfcs.len(), expected_tfcs.len(), "{tfcs:?}");
        for (got, want) in tfcs.iter().zip(expected_tfcs) {
            names(got, want, sensitive);
        }

        let upks = uhd_remaster_startup_upks(&cooked);
        assert_eq!(upks.len(), 2, "{upks:?}");
        // Patch MUST precede base so patch overrides base.
        names(&upks[0], "DLC/Mancana/Compat/Content/Patch/Mancana_StartupRemaster_Patch0.upk", sensitive);
        names(&upks[1], "DLC/Mancana/Lic/Content/Remaster/Mancana_StartupRemaster.upk", sensitive);
    }

    #[test]
    fn dlc_discovery_finds_linux_lowercase_steamassets_roots() {
        let t = Tree::new(
            "dlc-linux",
            &[
                "steamassets/willowgame/cookedpcconsole/startup.upk",
                "steamassets/dlc/anemone/lic/textures/textures_anemone.tfc",
                "steamassets/dlc/mancana/lic/content/remaster/mancana_startupremaster.upk",
                "steamassets/dlc/mancana/lic/textures/textures0_mancana.tfc",
            ],
        );
        let sensitive = case_sensitive(&t.0);
        let cooked = cooked_folder(&t.0).unwrap().unwrap();

        let content = dlc_content_roots(&cooked);
        assert_eq!(content.len(), 2, "{content:?}");
        names(&content[0], "steamassets/dlc/mancana/lic/content", sensitive);
        names(&content[1], "steamassets/dlc/mancana/lic/content/remaster", sensitive);

        let tfcs = dlc_tfc_roots(&cooked);
        assert_eq!(tfcs.len(), 2, "{tfcs:?}");
        names(&tfcs[0], "steamassets/dlc/anemone/lic/textures", sensitive);
        names(&tfcs[1], "steamassets/dlc/mancana/lic/textures", sensitive);

        let upks = uhd_remaster_startup_upks(&cooked);
        assert_eq!(upks.len(), 1, "{upks:?}");
        names(&upks[0], "steamassets/dlc/mancana/lic/content/remaster/mancana_startupremaster.upk", sensitive);
    }
}
