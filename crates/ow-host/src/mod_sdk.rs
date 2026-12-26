//! Phase 4C: Clean, safe, extensible Modding SDK (`--mod-dir` architecture).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Provides deterministic discovery, sandboxing, validation, and override resolution for
//! user-supplied Borderlands 2 mods under one or more `--mod-dir` roots:
//! - **Requires the player's own installed Borderlands 2 (`AGENTS.md` Rule 11):** Mods strictly
//!   overlay and extend an existing valid [`crate::Install`] (checked via
//!   [`ModRegistry::discover_for_install`]); the SDK never bypasses the installed-game check.
//! - **Zero new crates (`AGENTS.md` Rule 6):** Pure Rust `std` + `wgpu::naga` (already pinned in
//!   `ow-host`) and deterministic `BTreeMap` / `BTreeSet` tables (`tests/crate_edges_test.py` N7).
//! - **Strict sandboxing & caps:** Rejects path traversal (`..`), absolute paths, drive prefixes,
//!   NUL bytes, and symlinks escaping the mod root (canonicalize + `starts_with(&mod_root)`), and
//!   enforces hard caps on directory count, mods per directory, manifest/shader/balance byte sizes,
//!   and total entries per mod before reading payloads into memory.
//! - **Naga-validated native `.wgsl` shaders & VFX:** Every custom material, post-process, or VFX
//!   `.wgsl` override is parsed and validated at registration time with `wgpu::naga` so malformed
//!   mod shaders fail with a clear diagnostic instead of panicking or crashing `wgpu`.
//! - **Map-agnostic custom `.upk` maps & loading cards:** Custom maps plug directly into the
//!   engine's generic `KismetRuntime`, `EnemyBlueprint`, and `CollisionWorld` with zero hardcoded
//!   map names.
//! - **Open media & finite-checked balance overlays:** Supports open audio/video cues (`.mp4`,
//!   `.webm`, `.mkv`, `.ogg`, `.wav`, `.flac`, `.bik`) and finite/range-checked enemy & weapon
//!   balance JSON overlays.
//!
//! **Verification status (`AGENTS.md` Rule 7):** The modding SDK manifest format, balance clamp
//! bounds, WGSL shader override hooks, and open media routing are OpenWillow host extensions
//! (not original `Borderlands2.exe` features) and remain **`UNVERIFIED`** against the running
//! original game.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::{Install, REQUIRED_PACKAGES};

// ============================================================================
// Constants & Hard Safety Caps
// ============================================================================

/// Manifest filename expected inside each mod folder.
pub const MOD_MANIFEST_FILENAME: &str = "mod.json";

/// Supported `mod.json` schema version.
pub const MOD_SCHEMA_VERSION: u32 = 1;

/// Maximum number of `--mod-dir` root directories accepted in one session.
pub const MAX_MOD_DIRS: usize = 16;

/// Maximum number of mod packages discovered inside a single `--mod-dir` root.
pub const MAX_MODS_PER_DIR: usize = 64;

/// Maximum total directory entries scanned inside a single `--mod-dir` root before failing fast.
pub const MAX_DIR_SCAN_ENTRIES: usize = 1024;

/// Maximum `mod.json` manifest file size in bytes (256 KiB).
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;

/// Maximum custom `.wgsl` shader/VFX file size in bytes (512 KiB).
pub const MAX_SHADER_BYTES: usize = 512 * 1024;

/// Maximum cumulative distinct `.wgsl` shader bytes loaded by a single mod (4 MiB).
pub const MAX_TOTAL_SHADER_BYTES_PER_MOD: usize = 4 * 1024 * 1024;

/// Maximum cumulative distinct `.wgsl` shader bytes loaded across the whole registry (32 MiB).
pub const MAX_TOTAL_SHADER_BYTES_REGISTRY: usize = 32 * 1024 * 1024;

/// Maximum balance overlay `.json` file size in bytes (1 MiB).
pub const MAX_BALANCE_JSON_BYTES: usize = 1024 * 1024;

/// Maximum total registered asset/overlay entries permitted within a single mod.
pub const MAX_MOD_ENTRIES_PER_MOD: usize = 512;

/// Maximum total mods permitted across all `--mod-dir` roots in one registry
/// (**UNVERIFIED** host OOM safety cap).
pub const MAX_TOTAL_MODS_REGISTRY: usize = 256;

/// Maximum total registered asset/overlay entries across the whole registry
/// (**UNVERIFIED** host OOM safety cap).
pub const MAX_TOTAL_MOD_ENTRIES_REGISTRY: usize = 4096;

/// Maximum byte length of a relative path string inside `mod.json`.
pub const MAX_REL_PATH_BYTES: usize = 512;

/// Maximum length of a mod identifier or key string.
pub const MAX_MOD_KEY_BYTES: usize = 128;

/// Maximum display title / tip string length.
pub const MAX_MOD_TEXT_BYTES: usize = 512;

/// Maximum tips allowed on a single custom loading card.
pub const MAX_TIPS_PER_CARD: usize = 32;

// Balance safety bounds (host modding limits; UNVERIFIED against original BL2).
pub const MIN_ENEMY_HP_MULT: f32 = 0.05;
pub const MAX_ENEMY_HP_MULT: f32 = 100.0;
pub const MIN_ENEMY_SPEED_UU_S: f32 = 0.0;
pub const MAX_ENEMY_SPEED_UU_S: f32 = 2500.0;
pub const MIN_CYLINDER_RADIUS_UU: f32 = 1.0;
pub const MAX_CYLINDER_RADIUS_UU: f32 = 1000.0;
pub const MIN_CYLINDER_HALF_HEIGHT_UU: f32 = 1.0;
pub const MAX_CYLINDER_HALF_HEIGHT_UU: f32 = 1500.0;

pub const MIN_WEAPON_DAMAGE: f32 = 0.0;
pub const MAX_WEAPON_DAMAGE: f32 = 1_000_000.0;
pub const MIN_WEAPON_DAMAGE_MULT: f32 = 0.05;
pub const MAX_WEAPON_DAMAGE_MULT: f32 = 100.0;
pub const MIN_WEAPON_FIRE_RATE_RPS: f32 = 0.05;
pub const MAX_WEAPON_FIRE_RATE_RPS: f32 = 100.0;
pub const MIN_WEAPON_MAG_SIZE: u32 = 1;
pub const MAX_WEAPON_MAG_SIZE: u32 = 1000;
pub const MIN_WEAPON_RELOAD_SECS: f32 = 0.05;
pub const MAX_WEAPON_RELOAD_SECS: f32 = 30.0;

const MAX_JSON_DEPTH: usize = 32;
const MAX_JSON_COLLECTION_LEN: usize = 1024;

const MAP_EXTENSIONS: [&str; 2] = ["upk", "umap"];
const IMAGE_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];
const SHADER_EXTENSIONS: [&str; 1] = ["wgsl"];
const VIDEO_EXTENSIONS: [&str; 4] = ["mp4", "webm", "mkv", "bik"];
const AUDIO_EXTENSIONS: [&str; 3] = ["ogg", "wav", "flac"];
const BALANCE_EXTENSIONS: [&str; 1] = ["json"];

// ============================================================================
// Errors
// ============================================================================

/// Error returned when discovering, validating, or loading mods under `--mod-dir`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModSdkError {
    /// Original Borderlands 2 install requirement (`AGENTS.md` Rule 11) was not satisfied.
    MissingBaseInstall { reason: String },
    /// Too many `--mod-dir` directories were passed (`> MAX_MOD_DIRS`).
    TooManyModDirs { limit: usize, found: usize },
    /// A `--mod-dir` root does not exist or is not a directory.
    ModDirNotFound { path: PathBuf },
    /// A `--mod-dir` root contained more than `MAX_MODS_PER_DIR` mods.
    TooManyModsInDir {
        dir: PathBuf,
        limit: usize,
        found: usize,
    },
    /// A `--mod-dir` root exceeded `MAX_DIR_SCAN_ENTRIES` directory entries during discovery.
    TooManyDirEntries {
        dir: PathBuf,
        limit: usize,
        found: usize,
    },
    /// Cumulative distinct `.wgsl` shader source bytes exceeded the per-mod or registry cap.
    ShaderBudgetExceeded {
        mod_id: String,
        limit_bytes: usize,
        actual_bytes: usize,
    },
    /// Two discovered mods declared the same normalized `id`.
    DuplicateModId { id: String },
    /// A mod exceeded `MAX_MOD_ENTRIES_PER_MOD`.
    TooManyEntriesInMod {
        mod_id: String,
        limit: usize,
        found: usize,
    },
    /// Total discovered mods across all `--mod-dir` roots exceeded `MAX_TOTAL_MODS_REGISTRY`.
    TooManyModsInRegistry {
        limit: usize,
        found: usize,
    },
    /// Total registered entries across all loaded mods exceeded `MAX_TOTAL_MOD_ENTRIES_REGISTRY`.
    TooManyEntriesInRegistry {
        limit: usize,
        found: usize,
    },
    /// A file exceeded its hard byte-size cap before reading.
    FileTooLarge {
        path: PathBuf,
        limit_bytes: usize,
        actual_bytes: u64,
    },
    /// A relative asset path failed traversal, prefix, NUL, extension, or symlink-escape checks.
    InvalidAssetPath {
        mod_id: String,
        raw_path: String,
        reason: String,
    },
    /// A `mod.json` or balance JSON file failed parsing or schema validation.
    InvalidManifest {
        path: PathBuf,
        reason: String,
    },
    /// A custom `.wgsl` shader or VFX file failed Naga parsing or validation.
    InvalidWgslShader {
        mod_id: String,
        key: String,
        path: PathBuf,
        diagnostic: String,
    },
    /// A balance overlay contained a non-finite, negative, or out-of-range value.
    InvalidBalanceValue {
        mod_id: String,
        target: String,
        field: String,
        reason: String,
    },
    /// An I/O error reading a mod directory or asset file.
    Io {
        path: PathBuf,
        message: String,
    },
}

impl fmt::Display for ModSdkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModSdkError::MissingBaseInstall { reason } => {
                write!(f, "base Borderlands 2 installation required: {reason}")
            }
            ModSdkError::TooManyModDirs { limit, found } => {
                write!(f, "too many --mod-dir roots: {found} (max {limit})")
            }
            ModSdkError::ModDirNotFound { path } => {
                write!(f, "mod directory not found: {}", path.display())
            }
            ModSdkError::TooManyModsInDir { dir, limit, found } => write!(
                f,
                "mod directory {} contains {found} mods (max {limit})",
                dir.display()
            ),
            ModSdkError::TooManyDirEntries { dir, limit, found } => write!(
                f,
                "mod directory {} exceeded scan limit ({found} entries, max {limit})",
                dir.display()
            ),
            ModSdkError::ShaderBudgetExceeded {
                mod_id,
                limit_bytes,
                actual_bytes,
            } => write!(
                f,
                "mod {mod_id:?} exceeded cumulative WGSL shader byte budget: {actual_bytes} bytes (max {limit_bytes})"
            ),
            ModSdkError::DuplicateModId { id } => write!(f, "duplicate mod id {id:?}"),
            ModSdkError::TooManyEntriesInMod {
                mod_id,
                limit,
                found,
            } => write!(
                f,
                "mod {mod_id:?} declares {found} entries (max {limit})"
            ),
            ModSdkError::TooManyModsInRegistry { limit, found } => {
                write!(f, "mod registry discovered {found} mods (max {limit})")
            }
            ModSdkError::TooManyEntriesInRegistry { limit, found } => {
                write!(f, "mod registry exceeded {found} total entries (max {limit})")
            }
            ModSdkError::FileTooLarge {
                path,
                limit_bytes,
                actual_bytes,
            } => write!(
                f,
                "mod file {} is {actual_bytes} bytes (max {limit_bytes})",
                path.display()
            ),
            ModSdkError::InvalidAssetPath {
                mod_id,
                raw_path,
                reason,
            } => write!(
                f,
                "mod {mod_id:?} rejected asset path {raw_path:?}: {reason}"
            ),
            ModSdkError::InvalidManifest { path, reason } => {
                write!(f, "invalid mod manifest {}: {reason}", path.display())
            }
            ModSdkError::InvalidWgslShader {
                mod_id,
                key,
                path,
                diagnostic,
            } => write!(
                f,
                "mod {mod_id:?} shader {key:?} ({}) failed Naga validation:\n{diagnostic}",
                path.display()
            ),
            ModSdkError::InvalidBalanceValue {
                mod_id,
                target,
                field,
                reason,
            } => write!(
                f,
                "mod {mod_id:?} balance overlay {target:?}.{field} invalid: {reason}"
            ),
            ModSdkError::Io { path, message } => {
                write!(f, "mod I/O error on {}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for ModSdkError {}

// ============================================================================
// Public Manifest & Registry Types
// ============================================================================

/// Shader override category registered by a mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModShaderKind {
    /// Replaces or customizes a material shader keyed by material name.
    Material,
    /// Replaces or customizes a post-processing pass shader.
    PostProcess,
    /// Custom native WGSL particle / VFX shader keyed by `vfx_id`.
    Vfx,
}

/// WGSL entry point stage discovered by Naga during registration-time validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModShaderStage {
    Vertex,
    Fragment,
    Compute,
    Other,
}

/// Media asset category for open media overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModMediaKind {
    Video,
    Audio,
}

/// Parsed `mod.json` metadata header (without expanded external file contents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModManifest {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub load_order: i32,
    pub entry_count: usize,
}

/// One discovered and validated mod directory in resolved load order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedMod {
    pub manifest: ModManifest,
    pub root_dir: PathBuf,
    pub manifest_path: PathBuf,
}

/// Custom loading card asset & copy attached to a custom or base map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModLoadingCardEntry {
    pub map_id: String,
    pub image_path: PathBuf,
    pub title: Option<String>,
    pub tips: Vec<String>,
    pub source_mod_id: String,
}

/// Custom `.upk` map registration that plugs directly into OpenWillow's map-agnostic
/// `KismetRuntime`, `EnemyBlueprint`, and `CollisionWorld`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModMapEntry {
    pub map_id: String,
    pub title: String,
    pub package_path: PathBuf,
    pub loading_image_path: Option<PathBuf>,
    pub tips: Vec<String>,
    pub source_mod_id: String,
}

/// Naga-validated native `.wgsl` shader or VFX override registered by a mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModShaderEntry {
    pub key: String,
    pub kind: ModShaderKind,
    pub wgsl_path: PathBuf,
    pub wgsl_source: Arc<str>,
    pub entry_points: Vec<(String, ModShaderStage)>,
    pub source_mod_id: String,
}

/// Open media override (`.mp4`, `.webm`, `.mkv`, `.ogg`, `.wav`, `.flac`, `.bik`) keyed by movie
/// or audio cue name (e.g. `2k_logo`, `megaintro`, custom cutscenes, custom audio cues).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModMediaEntry {
    pub cue_key: String,
    pub kind: ModMediaKind,
    pub extension: String,
    pub media_path: PathBuf,
    pub source_mod_id: String,
}

/// Finite- and bounds-checked balance overlay for a single enemy archetype.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyBalanceOverlay {
    pub archetype_id: String,
    pub display_name: Option<String>,
    pub hp_multiplier: Option<f32>,
    pub max_speed_uu_s: Option<f32>,
    pub cylinder_radius_uu: Option<f32>,
    pub cylinder_half_height_uu: Option<f32>,
    pub source_mod_id: String,
}

impl EnemyBalanceOverlay {
    /// Strict validation: rejects any non-finite, negative, or out-of-range field.
    pub fn validate(&self) -> Result<(), ModSdkError> {
        let mod_id = &self.source_mod_id;
        let target = &self.archetype_id;
        if let Some(hp) = self.hp_multiplier {
            validate_f32_range(mod_id, target, "hp_multiplier", hp, MIN_ENEMY_HP_MULT, MAX_ENEMY_HP_MULT)?;
        }
        if let Some(speed) = self.max_speed_uu_s {
            validate_f32_range(mod_id, target, "max_speed_uu_s", speed, MIN_ENEMY_SPEED_UU_S, MAX_ENEMY_SPEED_UU_S)?;
        }
        if let Some(radius) = self.cylinder_radius_uu {
            validate_f32_range(
                mod_id,
                target,
                "cylinder_radius_uu",
                radius,
                MIN_CYLINDER_RADIUS_UU,
                MAX_CYLINDER_RADIUS_UU,
            )?;
        }
        if let Some(hh) = self.cylinder_half_height_uu {
            validate_f32_range(
                mod_id,
                target,
                "cylinder_half_height_uu",
                hh,
                MIN_CYLINDER_HALF_HEIGHT_UU,
                MAX_CYLINDER_HALF_HEIGHT_UU,
            )?;
        }
        Ok(())
    }

    /// Returns a clamped copy for runtime callers. Still strictly rejects non-finite (`NaN`/`Inf`)
    /// or negative values so silent corruption cannot slip through.
    pub fn sanitized_clamped(&self) -> Result<Self, ModSdkError> {
        let mut out = self.clone();
        if let Some(hp) = out.hp_multiplier {
            out.hp_multiplier = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.archetype_id,
                "hp_multiplier",
                hp,
                MIN_ENEMY_HP_MULT,
                MAX_ENEMY_HP_MULT,
            )?);
        }
        if let Some(speed) = out.max_speed_uu_s {
            out.max_speed_uu_s = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.archetype_id,
                "max_speed_uu_s",
                speed,
                MIN_ENEMY_SPEED_UU_S,
                MAX_ENEMY_SPEED_UU_S,
            )?);
        }
        if let Some(radius) = out.cylinder_radius_uu {
            out.cylinder_radius_uu = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.archetype_id,
                "cylinder_radius_uu",
                radius,
                MIN_CYLINDER_RADIUS_UU,
                MAX_CYLINDER_RADIUS_UU,
            )?);
        }
        if let Some(hh) = out.cylinder_half_height_uu {
            out.cylinder_half_height_uu = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.archetype_id,
                "cylinder_half_height_uu",
                hh,
                MIN_CYLINDER_HALF_HEIGHT_UU,
                MAX_CYLINDER_HALF_HEIGHT_UU,
            )?);
        }
        Ok(out)
    }

    fn merge_from(&mut self, newer: EnemyBalanceOverlay) {
        if newer.display_name.is_some() {
            self.display_name = newer.display_name;
        }
        if newer.hp_multiplier.is_some() {
            self.hp_multiplier = newer.hp_multiplier;
        }
        if newer.max_speed_uu_s.is_some() {
            self.max_speed_uu_s = newer.max_speed_uu_s;
        }
        if newer.cylinder_radius_uu.is_some() {
            self.cylinder_radius_uu = newer.cylinder_radius_uu;
        }
        if newer.cylinder_half_height_uu.is_some() {
            self.cylinder_half_height_uu = newer.cylinder_half_height_uu;
        }
        self.source_mod_id = newer.source_mod_id;
    }
}

/// Finite- and bounds-checked balance overlay for a single weapon definition.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponBalanceOverlay {
    pub weapon_id: String,
    pub display_name: Option<String>,
    pub damage: Option<f32>,
    pub damage_multiplier: Option<f32>,
    pub fire_rate_rps: Option<f32>,
    pub magazine_size: Option<u32>,
    pub reload_seconds: Option<f32>,
    pub source_mod_id: String,
}

impl WeaponBalanceOverlay {
    /// Strict validation: rejects any non-finite, negative, zero (where disallowed), or
    /// out-of-range field.
    pub fn validate(&self) -> Result<(), ModSdkError> {
        let mod_id = &self.source_mod_id;
        let target = &self.weapon_id;
        if let Some(dmg) = self.damage {
            validate_f32_range(mod_id, target, "damage", dmg, MIN_WEAPON_DAMAGE, MAX_WEAPON_DAMAGE)?;
        }
        if let Some(mult) = self.damage_multiplier {
            validate_f32_range(
                mod_id,
                target,
                "damage_multiplier",
                mult,
                MIN_WEAPON_DAMAGE_MULT,
                MAX_WEAPON_DAMAGE_MULT,
            )?;
        }
        if let Some(rate) = self.fire_rate_rps {
            validate_f32_range(
                mod_id,
                target,
                "fire_rate_rps",
                rate,
                MIN_WEAPON_FIRE_RATE_RPS,
                MAX_WEAPON_FIRE_RATE_RPS,
            )?;
        }
        if let Some(mag) = self.magazine_size {
            if !(MIN_WEAPON_MAG_SIZE..=MAX_WEAPON_MAG_SIZE).contains(&mag) {
                return Err(ModSdkError::InvalidBalanceValue {
                    mod_id: mod_id.clone(),
                    target: target.clone(),
                    field: "magazine_size".to_string(),
                    reason: format!(
                        "value {mag} out of allowed range [{MIN_WEAPON_MAG_SIZE}, {MAX_WEAPON_MAG_SIZE}]"
                    ),
                });
            }
        }
        if let Some(reload) = self.reload_seconds {
            validate_f32_range(
                mod_id,
                target,
                "reload_seconds",
                reload,
                MIN_WEAPON_RELOAD_SECS,
                MAX_WEAPON_RELOAD_SECS,
            )?;
        }
        Ok(())
    }

    /// Returns a clamped copy for runtime callers. Still strictly rejects non-finite (`NaN`/`Inf`)
    /// or negative values.
    pub fn sanitized_clamped(&self) -> Result<Self, ModSdkError> {
        let mut out = self.clone();
        if let Some(dmg) = out.damage {
            out.damage = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.weapon_id,
                "damage",
                dmg,
                MIN_WEAPON_DAMAGE,
                MAX_WEAPON_DAMAGE,
            )?);
        }
        if let Some(mult) = out.damage_multiplier {
            out.damage_multiplier = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.weapon_id,
                "damage_multiplier",
                mult,
                MIN_WEAPON_DAMAGE_MULT,
                MAX_WEAPON_DAMAGE_MULT,
            )?);
        }
        if let Some(rate) = out.fire_rate_rps {
            out.fire_rate_rps = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.weapon_id,
                "fire_rate_rps",
                rate,
                MIN_WEAPON_FIRE_RATE_RPS,
                MAX_WEAPON_FIRE_RATE_RPS,
            )?);
        }
        if let Some(mag) = out.magazine_size {
            out.magazine_size = Some(mag.clamp(MIN_WEAPON_MAG_SIZE, MAX_WEAPON_MAG_SIZE));
        }
        if let Some(reload) = out.reload_seconds {
            out.reload_seconds = Some(clamp_non_negative_finite(
                &self.source_mod_id,
                &self.weapon_id,
                "reload_seconds",
                reload,
                MIN_WEAPON_RELOAD_SECS,
                MAX_WEAPON_RELOAD_SECS,
            )?);
        }
        Ok(out)
    }

    fn merge_from(&mut self, newer: WeaponBalanceOverlay) {
        if newer.display_name.is_some() {
            self.display_name = newer.display_name;
        }
        if newer.damage.is_some() {
            self.damage = newer.damage;
        }
        if newer.damage_multiplier.is_some() {
            self.damage_multiplier = newer.damage_multiplier;
        }
        if newer.fire_rate_rps.is_some() {
            self.fire_rate_rps = newer.fire_rate_rps;
        }
        if newer.magazine_size.is_some() {
            self.magazine_size = newer.magazine_size;
        }
        if newer.reload_seconds.is_some() {
            self.reload_seconds = newer.reload_seconds;
        }
        self.source_mod_id = newer.source_mod_id;
    }
}

/// Merged enemy and weapon balance overlays across all loaded mods.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModBalanceOverlay {
    pub enemies: BTreeMap<String, EnemyBalanceOverlay>,
    pub weapons: BTreeMap<String, WeaponBalanceOverlay>,
}

/// Complete, deterministically ordered registry of all validated mods discovered under `--mod-dir`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModRegistry {
    mods: Vec<LoadedMod>,
    maps: BTreeMap<String, ModMapEntry>,
    loading_cards: BTreeMap<String, ModLoadingCardEntry>,
    material_shaders: BTreeMap<String, ModShaderEntry>,
    postprocess_shaders: BTreeMap<String, ModShaderEntry>,
    vfx_shaders: BTreeMap<String, ModShaderEntry>,
    media: BTreeMap<String, ModMediaEntry>,
    balance: ModBalanceOverlay,
}

impl ModRegistry {
    /// Creates an empty registry (no `--mod-dir` roots configured).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Discovers and validates all mods under `mod_dirs` ONLY after confirming `install` points
    /// to a valid Borderlands 2 installation (`AGENTS.md` Rule 11).
    pub fn discover_for_install(
        install: &Install,
        mod_dirs: &[PathBuf],
    ) -> Result<Self, ModSdkError> {
        verify_base_install(install)?;
        Self::discover(mod_dirs)
    }

    /// Discovers, sorts, validates, and merges all mods under `mod_dirs`.
    ///
    /// Load order is strictly deterministic: ascending `load_order`, tie-broken lexicographically
    /// by normalized `id`. Later mods override earlier mods for the same map, loading card,
    /// material/postprocess/VFX shader, media cue, or balance key.
    pub fn discover(mod_dirs: &[PathBuf]) -> Result<Self, ModSdkError> {
        if mod_dirs.len() > MAX_MOD_DIRS {
            return Err(ModSdkError::TooManyModDirs {
                limit: MAX_MOD_DIRS,
                found: mod_dirs.len(),
            });
        }
        if mod_dirs.is_empty() {
            return Ok(Self::empty());
        }

        let mut candidates: Vec<ParsedModCandidate> = Vec::new();
        let mut seen_roots: BTreeSet<PathBuf> = BTreeSet::new();

        for raw_dir in mod_dirs {
            if !raw_dir.is_dir() {
                return Err(ModSdkError::ModDirNotFound {
                    path: raw_dir.clone(),
                });
            }
            let canon_dir = fs::canonicalize(raw_dir).map_err(|e| ModSdkError::Io {
                path: raw_dir.clone(),
                message: e.to_string(),
            })?;

            let direct_manifest = canon_dir.join(MOD_MANIFEST_FILENAME);
            let mut mod_roots: Vec<PathBuf> = Vec::new();
            if direct_manifest.is_file() {
                mod_roots.push(canon_dir.clone());
            } else {
                let entries = fs::read_dir(&canon_dir).map_err(|e| ModSdkError::Io {
                    path: canon_dir.clone(),
                    message: e.to_string(),
                })?;
                let mut child_dirs: Vec<PathBuf> = Vec::new();
                let mut scanned: usize = 0;
                for entry in entries {
                    scanned = scanned.saturating_add(1);
                    if scanned > MAX_DIR_SCAN_ENTRIES {
                        return Err(ModSdkError::TooManyDirEntries {
                            dir: canon_dir,
                            limit: MAX_DIR_SCAN_ENTRIES,
                            found: scanned,
                        });
                    }
                    let entry = entry.map_err(|e| ModSdkError::Io {
                        path: canon_dir.clone(),
                        message: e.to_string(),
                    })?;
                    let path = entry.path();
                    if path.is_dir() && path.join(MOD_MANIFEST_FILENAME).is_file() {
                        child_dirs.push(path);
                        if child_dirs.len() > MAX_MODS_PER_DIR {
                            return Err(ModSdkError::TooManyModsInDir {
                                dir: canon_dir,
                                limit: MAX_MODS_PER_DIR,
                                found: child_dirs.len(),
                            });
                        }
                    }
                }
                child_dirs.sort();
                for child in child_dirs {
                    let canon_child = fs::canonicalize(&child).map_err(|e| ModSdkError::Io {
                        path: child,
                        message: e.to_string(),
                    })?;
                    // Refuse a child mod directory symlink that escapes the parent `--mod-dir`.
                    if !canon_child.starts_with(&canon_dir) {
                        return Err(ModSdkError::InvalidAssetPath {
                            mod_id: "<discovery>".to_string(),
                            raw_path: canon_child.display().to_string(),
                            reason: "mod folder symlink escapes --mod-dir root".to_string(),
                        });
                    }
                    mod_roots.push(canon_child);
                }
            }

            for root in mod_roots {
                if !seen_roots.insert(root.clone()) {
                    continue;
                }
                if candidates.len() >= MAX_TOTAL_MODS_REGISTRY {
                    return Err(ModSdkError::TooManyModsInRegistry {
                        limit: MAX_TOTAL_MODS_REGISTRY,
                        found: candidates.len().saturating_add(1),
                    });
                }
                let parsed = parse_mod_candidate(&root)?;
                candidates.push(parsed);
            }
        }

        // Deterministic sort: explicit `load_order` ascending, tie-broken lexicographically by `id`.
        candidates.sort_by(|a, b| {
            a.manifest
                .load_order
                .cmp(&b.manifest.load_order)
                .then_with(|| a.manifest.id.cmp(&b.manifest.id))
                .then_with(|| a.root_dir.cmp(&b.root_dir))
        });

        let mut seen_ids: BTreeSet<String> = BTreeSet::new();
        for c in &candidates {
            if !seen_ids.insert(c.manifest.id.clone()) {
                return Err(ModSdkError::DuplicateModId {
                    id: c.manifest.id.clone(),
                });
            }
        }

        let mut registry = Self::empty();
        let mut shader_cache = ValidatedShaderCache::default();
        for candidate in candidates {
            registry.apply_candidate(candidate, &mut shader_cache)?;
        }
        Ok(registry)
    }

    fn apply_candidate(
        &mut self,
        c: ParsedModCandidate,
        shader_cache: &mut ValidatedShaderCache,
    ) -> Result<(), ModSdkError> {
        let mod_id = c.manifest.id.clone();
        let mod_root = &c.root_dir;
        let mut mod_shader_paths: BTreeSet<PathBuf> = BTreeSet::new();
        let mut mod_shader_bytes: usize = 0;

        // 1. Custom maps (.upk / .umap + optional loading card image)
        for map_spec in c.maps {
            let package_path = resolve_mod_asset_path(
                &mod_id,
                mod_root,
                &map_spec.package,
                &MAP_EXTENSIONS,
                None,
            )?;
            let loading_image_path = match map_spec.loading_image {
                Some(ref rel) => Some(resolve_mod_asset_path(
                    &mod_id,
                    mod_root,
                    rel,
                    &IMAGE_EXTENSIONS,
                    None,
                )?),
                None => None,
            };
            let key = normalize_lookup_key(&map_spec.map_id);
            if let Some(ref img) = loading_image_path {
                self.loading_cards.insert(
                    key.clone(),
                    ModLoadingCardEntry {
                        map_id: key.clone(),
                        image_path: img.clone(),
                        title: Some(map_spec.title.clone()),
                        tips: map_spec.tips.clone(),
                        source_mod_id: mod_id.clone(),
                    },
                );
            }
            self.maps.insert(
                key.clone(),
                ModMapEntry {
                    map_id: key,
                    title: map_spec.title,
                    package_path,
                    loading_image_path,
                    tips: map_spec.tips,
                    source_mod_id: mod_id.clone(),
                },
            );
        }

        // 2. Standalone loading-card overrides
        for card_spec in c.loading_cards {
            let image_path = resolve_mod_asset_path(
                &mod_id,
                mod_root,
                &card_spec.image,
                &IMAGE_EXTENSIONS,
                None,
            )?;
            let key = normalize_lookup_key(&card_spec.map_id);
            self.loading_cards.insert(
                key.clone(),
                ModLoadingCardEntry {
                    map_id: key,
                    image_path,
                    title: card_spec.title,
                    tips: card_spec.tips,
                    source_mod_id: mod_id.clone(),
                },
            );
        }

        // 3. Custom native .wgsl shaders (Material / PostProcess), deduplicated & Naga-validated!
        for shader_spec in c.shaders {
            let wgsl_path = resolve_mod_asset_path(
                &mod_id,
                mod_root,
                &shader_spec.wgsl,
                &SHADER_EXTENSIONS,
                Some(MAX_SHADER_BYTES),
            )?;
            let key = normalize_lookup_key(&shader_spec.key);
            let (wgsl_source, entry_points) = shader_cache.load_or_reuse(
                &mod_id,
                &key,
                &wgsl_path,
                &mut mod_shader_paths,
                &mut mod_shader_bytes,
            )?;
            let entry = ModShaderEntry {
                key: key.clone(),
                kind: shader_spec.kind,
                wgsl_path,
                wgsl_source,
                entry_points,
                source_mod_id: mod_id.clone(),
            };
            match shader_spec.kind {
                ModShaderKind::Material => {
                    self.material_shaders.insert(key, entry);
                }
                ModShaderKind::PostProcess => {
                    self.postprocess_shaders.insert(key, entry);
                }
                ModShaderKind::Vfx => {
                    self.vfx_shaders.insert(key, entry);
                }
            }
        }

        // 4. Custom native .wgsl VFX shaders, deduplicated & Naga-validated!
        for vfx_spec in c.vfx {
            let wgsl_path = resolve_mod_asset_path(
                &mod_id,
                mod_root,
                &vfx_spec.wgsl,
                &SHADER_EXTENSIONS,
                Some(MAX_SHADER_BYTES),
            )?;
            let key = normalize_lookup_key(&vfx_spec.vfx_id);
            let (wgsl_source, entry_points) = shader_cache.load_or_reuse(
                &mod_id,
                &key,
                &wgsl_path,
                &mut mod_shader_paths,
                &mut mod_shader_bytes,
            )?;
            self.vfx_shaders.insert(
                key.clone(),
                ModShaderEntry {
                    key,
                    kind: ModShaderKind::Vfx,
                    wgsl_path,
                    wgsl_source,
                    entry_points,
                    source_mod_id: mod_id.clone(),
                },
            );
        }

        // 5. Custom open media overrides (.mp4/.webm/.mkv/.ogg/.wav/.flac/.bik)
        for media_spec in c.media {
            let all_media_exts = [
                "mp4", "webm", "mkv", "bik", "ogg", "wav", "flac",
            ];
            let media_path = resolve_mod_asset_path(
                &mod_id,
                mod_root,
                &media_spec.path,
                &all_media_exts,
                None,
            )?;
            let ext = media_path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let inferred_kind = if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
                ModMediaKind::Video
            } else if AUDIO_EXTENSIONS.contains(&ext.as_str()) {
                ModMediaKind::Audio
            } else {
                return Err(ModSdkError::InvalidAssetPath {
                    mod_id: mod_id.clone(),
                    raw_path: media_spec.path,
                    reason: format!("unsupported media extension '.{ext}'"),
                });
            };
            let kind = match media_spec.kind {
                Some(explicit) if explicit != inferred_kind => {
                    return Err(ModSdkError::InvalidAssetPath {
                        mod_id: mod_id.clone(),
                        raw_path: media_spec.path,
                        reason: format!(
                            "media extension '.{ext}' does not match declared kind {explicit:?}"
                        ),
                    });
                }
                _ => inferred_kind,
            };
            let key = normalize_lookup_key(&media_spec.cue_key);
            self.media.insert(
                key.clone(),
                ModMediaEntry {
                    cue_key: key,
                    kind,
                    extension: ext,
                    media_path,
                    source_mod_id: mod_id.clone(),
                },
            );
        }

        // 6. Balance overlay JSON files + optional inline balance overlays
        let mut total_balance_entries = c.manifest.entry_count;
        for rel_balance in c.balance_files {
            let bal_path = resolve_mod_asset_path(
                &mod_id,
                mod_root,
                &rel_balance,
                &BALANCE_EXTENSIONS,
                Some(MAX_BALANCE_JSON_BYTES),
            )?;
            let raw = read_bounded_utf8(&bal_path, MAX_BALANCE_JSON_BYTES)?;
            let json = parse_json(&raw).map_err(|reason| ModSdkError::InvalidManifest {
                path: bal_path.clone(),
                reason,
            })?;
            let parsed = parse_balance_overlay_value(&mod_id, &bal_path, &json)?;
            total_balance_entries = total_balance_entries
                .saturating_add(parsed.enemies.len())
                .saturating_add(parsed.weapons.len());
            if total_balance_entries > MAX_MOD_ENTRIES_PER_MOD {
                return Err(ModSdkError::TooManyEntriesInMod {
                    mod_id: mod_id.clone(),
                    limit: MAX_MOD_ENTRIES_PER_MOD,
                    found: total_balance_entries,
                });
            }
            self.merge_balance(parsed);
        }
        if let Some(inline) = c.inline_balance {
            self.merge_balance(inline);
        }

        let reg_entries = self.total_entry_count();
        if reg_entries > MAX_TOTAL_MOD_ENTRIES_REGISTRY {
            return Err(ModSdkError::TooManyEntriesInRegistry {
                limit: MAX_TOTAL_MOD_ENTRIES_REGISTRY,
                found: reg_entries,
            });
        }

        self.mods.push(LoadedMod {
            manifest: c.manifest,
            root_dir: c.root_dir,
            manifest_path: c.manifest_path,
        });
        Ok(())
    }

    /// Total number of registered entries across maps, loading cards, shaders, media, and balance overlays.
    pub fn total_entry_count(&self) -> usize {
        self.maps
            .len()
            .saturating_add(self.loading_cards.len())
            .saturating_add(self.material_shaders.len())
            .saturating_add(self.postprocess_shaders.len())
            .saturating_add(self.vfx_shaders.len())
            .saturating_add(self.media.len())
            .saturating_add(self.balance.enemies.len())
            .saturating_add(self.balance.weapons.len())
    }

    fn merge_balance(&mut self, incoming: ModBalanceOverlay) {
        for (k, enemy) in incoming.enemies {
            match self.balance.enemies.get_mut(&k) {
                Some(existing) => existing.merge_from(enemy),
                None => {
                    self.balance.enemies.insert(k, enemy);
                }
            }
        }
        for (k, weapon) in incoming.weapons {
            match self.balance.weapons.get_mut(&k) {
                Some(existing) => existing.merge_from(weapon),
                None => {
                    self.balance.weapons.insert(k, weapon);
                }
            }
        }
    }

    /// Loaded mods in deterministic `(load_order, id)` order.
    pub fn mods(&self) -> &[LoadedMod] {
        &self.mods
    }

    /// All registered custom maps keyed by normalized lowercase `map_id`.
    pub fn maps(&self) -> &BTreeMap<String, ModMapEntry> {
        &self.maps
    }

    /// Looks up a custom map entry case-insensitively by `map_id`.
    pub fn resolve_map(&self, map_id: &str) -> Option<&ModMapEntry> {
        self.maps.get(&normalize_lookup_key(map_id))
    }

    /// All registered loading cards keyed by normalized lowercase `map_id`.
    pub fn loading_cards(&self) -> &BTreeMap<String, ModLoadingCardEntry> {
        &self.loading_cards
    }

    /// Looks up a custom loading card case-insensitively by `map_id`.
    pub fn resolve_loading_card(&self, map_id: &str) -> Option<&ModLoadingCardEntry> {
        self.loading_cards.get(&normalize_lookup_key(map_id))
    }

    /// All Naga-validated material WGSL overrides keyed by normalized `target_material`.
    pub fn material_shaders(&self) -> &BTreeMap<String, ModShaderEntry> {
        &self.material_shaders
    }

    /// Looks up a Naga-validated material WGSL override case-insensitively.
    pub fn resolve_material_shader(&self, target_material: &str) -> Option<&ModShaderEntry> {
        self.material_shaders
            .get(&normalize_lookup_key(target_material))
    }

    /// All Naga-validated post-process WGSL overrides.
    pub fn postprocess_shaders(&self) -> &BTreeMap<String, ModShaderEntry> {
        &self.postprocess_shaders
    }

    /// Looks up a Naga-validated post-process WGSL override case-insensitively.
    pub fn resolve_postprocess_shader(&self, pass_name: &str) -> Option<&ModShaderEntry> {
        self.postprocess_shaders
            .get(&normalize_lookup_key(pass_name))
    }

    /// All Naga-validated VFX WGSL overrides keyed by normalized `vfx_id`.
    pub fn vfx_shaders(&self) -> &BTreeMap<String, ModShaderEntry> {
        &self.vfx_shaders
    }

    /// Looks up a Naga-validated VFX WGSL override case-insensitively.
    pub fn resolve_vfx_shader(&self, vfx_id: &str) -> Option<&ModShaderEntry> {
        self.vfx_shaders.get(&normalize_lookup_key(vfx_id))
    }

    /// All registered open media overrides keyed by normalized cue key.
    pub fn media(&self) -> &BTreeMap<String, ModMediaEntry> {
        &self.media
    }

    /// Looks up a custom open media override case-insensitively (e.g. `"2K_logo"`, `"MegaIntro"`).
    pub fn resolve_media(&self, cue_key: &str) -> Option<&ModMediaEntry> {
        self.media.get(&normalize_lookup_key(cue_key))
    }

    /// Merged enemy and weapon balance overlays across all loaded mods.
    pub fn balance(&self) -> &ModBalanceOverlay {
        &self.balance
    }

    /// Looks up an enemy archetype balance overlay case-insensitively.
    pub fn resolve_enemy_balance(&self, archetype_id: &str) -> Option<&EnemyBalanceOverlay> {
        self.balance
            .enemies
            .get(&normalize_lookup_key(archetype_id))
    }

    /// Looks up a weapon balance overlay case-insensitively.
    pub fn resolve_weapon_balance(&self, weapon_id: &str) -> Option<&WeaponBalanceOverlay> {
        self.balance.weapons.get(&normalize_lookup_key(weapon_id))
    }
}

// ============================================================================
// Base Install Gate (AGENTS.md Rule 11)
// ============================================================================

fn verify_base_install(install: &Install) -> Result<(), ModSdkError> {
    if !install.root.is_dir() || !install.cooked.is_dir() {
        return Err(ModSdkError::MissingBaseInstall {
            reason: format!(
                "cooked folder {} does not exist",
                install.cooked.display()
            ),
        });
    }
    for pkg in REQUIRED_PACKAGES {
        let resolved =
            ow_core::install::resolve_or_join(&install.cooked, pkg).map_err(|e| {
                ModSdkError::MissingBaseInstall {
                    reason: e.to_string(),
                }
            })?;
        if !resolved.is_file() {
            return Err(ModSdkError::MissingBaseInstall {
                reason: format!("missing required base package {}", resolved.display()),
            });
        }
    }
    Ok(())
}

// ============================================================================
// Naga WGSL Validation & Deduplicated Shader Budget
// ============================================================================

#[derive(Default)]
struct ValidatedShaderCache {
    entries: BTreeMap<PathBuf, (Arc<str>, Vec<(String, ModShaderStage)>)>,
    total_registry_bytes: usize,
}

impl ValidatedShaderCache {
    fn load_or_reuse(
        &mut self,
        mod_id: &str,
        key: &str,
        canonical_path: &Path,
        mod_seen_paths: &mut BTreeSet<PathBuf>,
        mod_bytes: &mut usize,
    ) -> Result<(Arc<str>, Vec<(String, ModShaderStage)>), ModSdkError> {
        if let Some((source, eps)) = self.entries.get(canonical_path) {
            if mod_seen_paths.insert(canonical_path.to_path_buf()) {
                let next_mod = mod_bytes.saturating_add(source.len());
                if next_mod > MAX_TOTAL_SHADER_BYTES_PER_MOD {
                    return Err(ModSdkError::ShaderBudgetExceeded {
                        mod_id: mod_id.to_string(),
                        limit_bytes: MAX_TOTAL_SHADER_BYTES_PER_MOD,
                        actual_bytes: next_mod,
                    });
                }
                *mod_bytes = next_mod;
            }
            return Ok((Arc::clone(source), eps.clone()));
        }

        let raw = read_bounded_utf8(canonical_path, MAX_SHADER_BYTES)?;
        let len = raw.len();
        let next_mod = mod_bytes.saturating_add(len);
        if next_mod > MAX_TOTAL_SHADER_BYTES_PER_MOD {
            return Err(ModSdkError::ShaderBudgetExceeded {
                mod_id: mod_id.to_string(),
                limit_bytes: MAX_TOTAL_SHADER_BYTES_PER_MOD,
                actual_bytes: next_mod,
            });
        }
        let next_reg = self.total_registry_bytes.saturating_add(len);
        if next_reg > MAX_TOTAL_SHADER_BYTES_REGISTRY {
            return Err(ModSdkError::ShaderBudgetExceeded {
                mod_id: mod_id.to_string(),
                limit_bytes: MAX_TOTAL_SHADER_BYTES_REGISTRY,
                actual_bytes: next_reg,
            });
        }

        let eps = validate_wgsl_shader(mod_id, key, canonical_path, &raw)?;
        let shared: Arc<str> = Arc::from(raw);
        self.total_registry_bytes = next_reg;
        *mod_bytes = next_mod;
        mod_seen_paths.insert(canonical_path.to_path_buf());
        self.entries
            .insert(canonical_path.to_path_buf(), (Arc::clone(&shared), eps.clone()));
        Ok((shared, eps))
    }
}

/// Parses and validates a native `.wgsl` shader source string using `wgpu::naga` without creating
/// a GPU device, returning the discovered `(entry_point_name, ModShaderStage)` list or a rich
/// human-readable diagnostic error. Never panics on malformed WGSL.
pub fn validate_wgsl_shader(
    mod_id: &str,
    key: &str,
    path: &Path,
    source: &str,
) -> Result<Vec<(String, ModShaderStage)>, ModSdkError> {
    if source.trim().is_empty() {
        return Err(ModSdkError::InvalidWgslShader {
            mod_id: mod_id.to_string(),
            key: key.to_string(),
            path: path.to_path_buf(),
            diagnostic: "WGSL shader file is empty".to_string(),
        });
    }
    if source.len() > MAX_SHADER_BYTES {
        return Err(ModSdkError::FileTooLarge {
            path: path.to_path_buf(),
            limit_bytes: MAX_SHADER_BYTES,
            actual_bytes: source.len() as u64,
        });
    }
    let path_label = path.display().to_string();
    let module = wgpu::naga::front::wgsl::parse_str(source).map_err(|err| {
        ModSdkError::InvalidWgslShader {
            mod_id: mod_id.to_string(),
            key: key.to_string(),
            path: path.to_path_buf(),
            diagnostic: err.emit_to_string_with_path(source, &path_label),
        }
    })?;
    let mut validator = wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::default(),
    );
    validator.validate(&module).map_err(|err| {
        ModSdkError::InvalidWgslShader {
            mod_id: mod_id.to_string(),
            key: key.to_string(),
            path: path.to_path_buf(),
            diagnostic: err.emit_to_string_with_path(source, &path_label),
        }
    })?;

    let mut entry_points = Vec::with_capacity(module.entry_points.len());
    for ep in &module.entry_points {
        let stage = match ep.stage {
            wgpu::naga::ShaderStage::Vertex => ModShaderStage::Vertex,
            wgpu::naga::ShaderStage::Fragment => ModShaderStage::Fragment,
            wgpu::naga::ShaderStage::Compute => ModShaderStage::Compute,
            _ => ModShaderStage::Other,
        };
        entry_points.push((ep.name.clone(), stage));
    }
    Ok(entry_points)
}

// ============================================================================
// Strict Path-Traversal & Symlink Escape Defense
// ============================================================================

/// Resolves a relative asset path strictly inside canonical `mod_root`.
///
/// Rejects:
/// - empty or overly long strings, NUL bytes, or ASCII control characters;
/// - absolute paths, leading `/` or `\`, Windows drive prefixes (`C:`), UNC prefixes, or colons;
/// - any `..` parent-directory component;
/// - symlinks (or directory symlinks/junctions) whose canonical target escapes `mod_root`;
/// - non-files, disallowed file extensions, or files exceeding `max_bytes`.
pub fn resolve_mod_asset_path(
    mod_id: &str,
    mod_root: &Path,
    raw_rel: &str,
    allowed_extensions: &[&str],
    max_bytes: Option<usize>,
) -> Result<PathBuf, ModSdkError> {
    let err = |reason: String| ModSdkError::InvalidAssetPath {
        mod_id: mod_id.to_string(),
        raw_path: raw_rel.to_string(),
        reason,
    };

    if raw_rel.is_empty() || raw_rel.len() > MAX_REL_PATH_BYTES {
        return Err(err(format!(
            "path length must be in 1..={MAX_REL_PATH_BYTES}"
        )));
    }
    if raw_rel.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7F) {
        return Err(err(
            "path contains NUL or ASCII control character".to_string(),
        ));
    }
    if raw_rel.starts_with('/') || raw_rel.starts_with('\\') || raw_rel.contains(':') {
        return Err(err(
            "absolute path, UNC prefix, or drive/colon prefix is forbidden".to_string(),
        ));
    }

    let normalized = raw_rel.replace('\\', "/");
    let mut clean_rel = PathBuf::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            return Err(err(
                "path must not contain empty or '.' segments".to_string(),
            ));
        }
        if seg == ".." {
            return Err(err("parent directory traversal ('..') is forbidden".to_string()));
        }
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(err(
                "path segment must not end with '.' or ' ' (Windows normalization hazard)"
                    .to_string(),
            ));
        }
        if is_windows_reserved_device_name(seg) {
            return Err(err(format!(
                "Windows reserved device name {seg:?} is forbidden"
            )));
        }
        clean_rel.push(seg);
    }

    // Secondary OS-level Path component defense (catches platform-specific prefixes/roots).
    for comp in Path::new(raw_rel).components() {
        match comp {
            Component::Normal(_) => {}
            Component::Prefix(_) | Component::RootDir => {
                return Err(err("absolute or prefixed path is forbidden".to_string()));
            }
            Component::ParentDir => {
                return Err(err("parent directory traversal ('..') is forbidden".to_string()));
            }
            Component::CurDir => {
                return Err(err("'.' segment is forbidden in manifest paths".to_string()));
            }
        }
    }

    let canon_root = fs::canonicalize(mod_root).map_err(|e| ModSdkError::Io {
        path: mod_root.to_path_buf(),
        message: e.to_string(),
    })?;
    let joined = canon_root.join(&clean_rel);
    let canon_target = fs::canonicalize(&joined).map_err(|_| {
        err("target file does not exist or cannot be resolved".to_string())
    })?;

    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err(err(
            "resolved path escapes mod root directory (symlink or traversal)".to_string(),
        ));
    }
    let meta = fs::metadata(&canon_target).map_err(|e| ModSdkError::Io {
        path: canon_target.clone(),
        message: e.to_string(),
    })?;
    if !meta.is_file() {
        return Err(err("resolved asset path is not a regular file".to_string()));
    }

    if !allowed_extensions.is_empty() {
        let ext = canon_target
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !allowed_extensions.iter().any(|allowed| *allowed == ext) {
            return Err(err(format!(
                "extension '.{ext}' is not allowed (expected one of {:?})",
                allowed_extensions
            )));
        }
    }

    if let Some(limit) = max_bytes {
        if meta.len() > limit as u64 {
            return Err(ModSdkError::FileTooLarge {
                path: canon_target,
                limit_bytes: limit,
                actual_bytes: meta.len(),
            });
        }
    }

    Ok(canon_target)
}

fn is_windows_reserved_device_name(seg: &str) -> bool {
    let stem = seg.split('.').next().unwrap_or(seg).trim_end();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    RESERVED.iter().any(|r| stem.eq_ignore_ascii_case(r))
}

fn read_bounded_utf8(path: &Path, limit_bytes: usize) -> Result<String, ModSdkError> {
    let file = fs::File::open(path).map_err(|e| ModSdkError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let meta = file.metadata().map_err(|e| ModSdkError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    if !meta.is_file() {
        return Err(ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: "path is not a regular file".to_string(),
        });
    }
    if meta.len() > limit_bytes as u64 {
        return Err(ModSdkError::FileTooLarge {
            path: path.to_path_buf(),
            limit_bytes,
            actual_bytes: meta.len(),
        });
    }
    let cap = usize::try_from(meta.len())
        .unwrap_or(limit_bytes)
        .min(limit_bytes);
    let mut bytes = Vec::with_capacity(cap);
    file.take((limit_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| ModSdkError::Io {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
    if bytes.len() > limit_bytes {
        return Err(ModSdkError::FileTooLarge {
            path: path.to_path_buf(),
            limit_bytes,
            actual_bytes: bytes.len() as u64,
        });
    }
    String::from_utf8(bytes).map_err(|e| ModSdkError::InvalidManifest {
        path: path.to_path_buf(),
        reason: format!("file is not valid UTF-8: {e}"),
    })
}

// ============================================================================
// Manifest & Balance Parsing
// ============================================================================

struct MapSpec {
    map_id: String,
    title: String,
    package: String,
    loading_image: Option<String>,
    tips: Vec<String>,
}

struct LoadingCardSpec {
    map_id: String,
    image: String,
    title: Option<String>,
    tips: Vec<String>,
}

struct ShaderSpec {
    key: String,
    kind: ModShaderKind,
    wgsl: String,
}

struct VfxSpec {
    vfx_id: String,
    wgsl: String,
}

struct MediaSpec {
    cue_key: String,
    kind: Option<ModMediaKind>,
    path: String,
}

struct ParsedModCandidate {
    manifest: ModManifest,
    root_dir: PathBuf,
    manifest_path: PathBuf,
    maps: Vec<MapSpec>,
    loading_cards: Vec<LoadingCardSpec>,
    shaders: Vec<ShaderSpec>,
    vfx: Vec<VfxSpec>,
    media: Vec<MediaSpec>,
    balance_files: Vec<String>,
    inline_balance: Option<ModBalanceOverlay>,
}

fn parse_mod_candidate(canon_root: &Path) -> Result<ParsedModCandidate, ModSdkError> {
    let manifest_path = canon_root.join(MOD_MANIFEST_FILENAME);
    let canon_manifest = fs::canonicalize(&manifest_path).map_err(|e| ModSdkError::Io {
        path: manifest_path.clone(),
        message: e.to_string(),
    })?;
    if !canon_manifest.starts_with(canon_root) {
        return Err(ModSdkError::InvalidAssetPath {
            mod_id: "<manifest>".to_string(),
            raw_path: MOD_MANIFEST_FILENAME.to_string(),
            reason: "mod.json symlink escapes mod root directory".to_string(),
        });
    }

    let raw = read_bounded_utf8(&canon_manifest, MAX_MANIFEST_BYTES)?;
    let root_val = parse_json(&raw).map_err(|reason| ModSdkError::InvalidManifest {
        path: canon_manifest.clone(),
        reason,
    })?;
    let obj = root_val
        .as_object()
        .ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "manifest root must be a JSON object".to_string(),
        })?;

    let schema_version = match obj.get("schema_version") {
        None => MOD_SCHEMA_VERSION,
        Some(v) => {
            let n = json_to_u32(v).ok_or_else(|| ModSdkError::InvalidManifest {
                path: canon_manifest.clone(),
                reason: "schema_version must be an unsigned integer".to_string(),
            })?;
            if n != MOD_SCHEMA_VERSION {
                return Err(ModSdkError::InvalidManifest {
                    path: canon_manifest.clone(),
                    reason: format!(
                        "unsupported schema_version {n} (expected {MOD_SCHEMA_VERSION})"
                    ),
                });
            }
            n
        }
    };

    let raw_id = require_non_empty_str(obj, "id", &canon_manifest, MAX_MOD_KEY_BYTES)?;
    let id = validate_mod_id(raw_id, &canon_manifest)?;
    let name = require_non_empty_str(obj, "name", &canon_manifest, MAX_MOD_KEY_BYTES)?.to_string();
    let version =
        require_non_empty_str(obj, "version", &canon_manifest, MAX_MOD_KEY_BYTES)?.to_string();
    let author = optional_str(obj, "author", &canon_manifest, MAX_MOD_KEY_BYTES)?;
    let description = optional_str(obj, "description", &canon_manifest, MAX_MOD_TEXT_BYTES)?;
    let load_order = match obj.get("load_order") {
        None => 0,
        Some(v) => json_to_i32(v).ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "load_order must be a 32-bit integer".to_string(),
        })?,
    };

    let mut maps = Vec::new();
    let mut running_entries: usize = 0;
    let bump_entry_count = |cur: &mut usize, mod_id: &str| -> Result<(), ModSdkError> {
        *cur = cur.saturating_add(1);
        if *cur > MAX_MOD_ENTRIES_PER_MOD {
            return Err(ModSdkError::TooManyEntriesInMod {
                mod_id: mod_id.to_string(),
                limit: MAX_MOD_ENTRIES_PER_MOD,
                found: *cur,
            });
        }
        Ok(())
    };
    if let Some(val) = obj.get("maps") {
        let arr = val.as_array().ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "'maps' must be a JSON array".to_string(),
        })?;
        for item in arr {
            bump_entry_count(&mut running_entries, &id)?;
            let m = item.as_object().ok_or_else(|| ModSdkError::InvalidManifest {
                path: canon_manifest.clone(),
                reason: "each 'maps' entry must be a JSON object".to_string(),
            })?;
            let map_id =
                require_non_empty_str(m, "map_id", &canon_manifest, MAX_MOD_KEY_BYTES)?.to_string();
            let package =
                require_raw_path_str(m, "package", &canon_manifest, MAX_REL_PATH_BYTES)?
                    .to_string();
            let title = optional_str(m, "title", &canon_manifest, MAX_MOD_KEY_BYTES)?
                .unwrap_or_else(|| map_id.clone());
            let loading_image =
                optional_raw_path_str(m, "loading_image", &canon_manifest, MAX_REL_PATH_BYTES)?;
            let tips = parse_tips_array(m.get("tips"), &canon_manifest)?;
            maps.push(MapSpec {
                map_id,
                title,
                package,
                loading_image,
                tips,
            });
        }
    }

    let mut loading_cards = Vec::new();
    if let Some(val) = obj.get("loading_cards") {
        let arr = val.as_array().ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "'loading_cards' must be a JSON array".to_string(),
        })?;
        for item in arr {
            bump_entry_count(&mut running_entries, &id)?;
            let c = item.as_object().ok_or_else(|| ModSdkError::InvalidManifest {
                path: canon_manifest.clone(),
                reason: "each 'loading_cards' entry must be a JSON object".to_string(),
            })?;
            let map_id =
                require_non_empty_str(c, "map_id", &canon_manifest, MAX_MOD_KEY_BYTES)?.to_string();
            let image =
                require_raw_path_str(c, "image", &canon_manifest, MAX_REL_PATH_BYTES)?.to_string();
            let title = optional_str(c, "title", &canon_manifest, MAX_MOD_KEY_BYTES)?;
            let tips = parse_tips_array(c.get("tips"), &canon_manifest)?;
            loading_cards.push(LoadingCardSpec {
                map_id,
                image,
                title,
                tips,
            });
        }
    }

    let mut shaders = Vec::new();
    if let Some(val) = obj.get("shaders") {
        let arr = val.as_array().ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "'shaders' must be a JSON array".to_string(),
        })?;
        for item in arr {
            bump_entry_count(&mut running_entries, &id)?;
            let s = item.as_object().ok_or_else(|| ModSdkError::InvalidManifest {
                path: canon_manifest.clone(),
                reason: "each 'shaders' entry must be a JSON object".to_string(),
            })?;
            let kind = match optional_str(s, "kind", &canon_manifest, 32)?.as_deref() {
                None | Some("material") => ModShaderKind::Material,
                Some("postprocess") | Some("post_process") => ModShaderKind::PostProcess,
                Some("vfx") => ModShaderKind::Vfx,
                Some(other) => {
                    return Err(ModSdkError::InvalidManifest {
                        path: canon_manifest.clone(),
                        reason: format!("unknown shader kind {other:?}"),
                    });
                }
            };
            let key = match (
                optional_str(s, "target_material", &canon_manifest, MAX_MOD_KEY_BYTES)?,
                optional_str(s, "vfx_id", &canon_manifest, MAX_MOD_KEY_BYTES)?,
                optional_str(s, "target", &canon_manifest, MAX_MOD_KEY_BYTES)?,
            ) {
                (Some(k), _, _) | (_, Some(k), _) | (_, _, Some(k)) => k,
                (None, None, None) => {
                    return Err(ModSdkError::InvalidManifest {
                        path: canon_manifest.clone(),
                        reason: "shader entry requires 'target_material', 'vfx_id', or 'target'"
                            .to_string(),
                    });
                }
            };
            let wgsl =
                require_raw_path_str(s, "wgsl", &canon_manifest, MAX_REL_PATH_BYTES)?.to_string();
            shaders.push(ShaderSpec { key, kind, wgsl });
        }
    }

    let mut vfx = Vec::new();
    if let Some(val) = obj.get("vfx") {
        let arr = val.as_array().ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "'vfx' must be a JSON array".to_string(),
        })?;
        for item in arr {
            bump_entry_count(&mut running_entries, &id)?;
            let v = item.as_object().ok_or_else(|| ModSdkError::InvalidManifest {
                path: canon_manifest.clone(),
                reason: "each 'vfx' entry must be a JSON object".to_string(),
            })?;
            let vfx_id =
                require_non_empty_str(v, "vfx_id", &canon_manifest, MAX_MOD_KEY_BYTES)?.to_string();
            let wgsl =
                require_raw_path_str(v, "wgsl", &canon_manifest, MAX_REL_PATH_BYTES)?.to_string();
            vfx.push(VfxSpec { vfx_id, wgsl });
        }
    }

    let mut media = Vec::new();
    if let Some(val) = obj.get("media") {
        let arr = val.as_array().ok_or_else(|| ModSdkError::InvalidManifest {
            path: canon_manifest.clone(),
            reason: "'media' must be a JSON array".to_string(),
        })?;
        for item in arr {
            bump_entry_count(&mut running_entries, &id)?;
            let m = item.as_object().ok_or_else(|| ModSdkError::InvalidManifest {
                path: canon_manifest.clone(),
                reason: "each 'media' entry must be a JSON object".to_string(),
            })?;
            let cue_key =
                require_non_empty_str(m, "cue", &canon_manifest, MAX_MOD_KEY_BYTES)?.to_string();
            let path =
                require_raw_path_str(m, "path", &canon_manifest, MAX_REL_PATH_BYTES)?.to_string();
            let kind = match optional_str(m, "kind", &canon_manifest, 16)?.as_deref() {
                None => None,
                Some("video") => Some(ModMediaKind::Video),
                Some("audio") => Some(ModMediaKind::Audio),
                Some(other) => {
                    return Err(ModSdkError::InvalidManifest {
                        path: canon_manifest.clone(),
                        reason: format!("unknown media kind {other:?}"),
                    });
                }
            };
            media.push(MediaSpec {
                cue_key,
                kind,
                path,
            });
        }
    }

    let mut balance_files = Vec::new();
    let mut inline_balance: Option<ModBalanceOverlay> = None;
    if let Some(val) = obj.get("balance") {
        match val {
            JsonValue::Array(arr) => {
                for item in arr {
                    bump_entry_count(&mut running_entries, &id)?;
                    let s = item.as_str().ok_or_else(|| ModSdkError::InvalidManifest {
                        path: canon_manifest.clone(),
                        reason: "'balance' array entries must be relative .json path strings"
                            .to_string(),
                    })?;
                    balance_files.push(s.to_string());
                }
            }
            JsonValue::Object(_) => {
                inline_balance = Some(parse_balance_overlay_value(&id, &canon_manifest, val)?);
            }
            _ => {
                return Err(ModSdkError::InvalidManifest {
                    path: canon_manifest.clone(),
                    reason: "'balance' must be an array of .json paths or an inline overlay object"
                        .to_string(),
                });
            }
        }
    }

    let inline_count = inline_balance
        .as_ref()
        .map_or(0, |b| b.enemies.len() + b.weapons.len());
    let entry_count = maps.len()
        + loading_cards.len()
        + shaders.len()
        + vfx.len()
        + media.len()
        + balance_files.len()
        + inline_count;
    if entry_count > MAX_MOD_ENTRIES_PER_MOD {
        return Err(ModSdkError::TooManyEntriesInMod {
            mod_id: id,
            limit: MAX_MOD_ENTRIES_PER_MOD,
            found: entry_count,
        });
    }

    Ok(ParsedModCandidate {
        manifest: ModManifest {
            schema_version,
            id,
            name,
            version,
            author,
            description,
            load_order,
            entry_count,
        },
        root_dir: canon_root.to_path_buf(),
        manifest_path: canon_manifest,
        maps,
        loading_cards,
        shaders,
        vfx,
        media,
        balance_files,
        inline_balance,
    })
}

fn parse_balance_overlay_value(
    mod_id: &str,
    path: &Path,
    value: &JsonValue,
) -> Result<ModBalanceOverlay, ModSdkError> {
    let obj = value
        .as_object()
        .ok_or_else(|| ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: "balance overlay root must be a JSON object".to_string(),
        })?;
    let mut out = ModBalanceOverlay::default();

    if let Some(enemies_val) = obj.get("enemies") {
        let enemies_obj = enemies_val
            .as_object()
            .ok_or_else(|| ModSdkError::InvalidManifest {
                path: path.to_path_buf(),
                reason: "'enemies' in balance overlay must be a JSON object".to_string(),
            })?;
        for (raw_id, spec_val) in enemies_obj {
            if out.enemies.len() >= MAX_MOD_ENTRIES_PER_MOD {
                return Err(ModSdkError::TooManyEntriesInMod {
                    mod_id: mod_id.to_string(),
                    limit: MAX_MOD_ENTRIES_PER_MOD,
                    found: out.enemies.len().saturating_add(1),
                });
            }
            let key = normalize_lookup_key(raw_id);
            if key.is_empty() || key.len() > MAX_MOD_KEY_BYTES {
                return Err(ModSdkError::InvalidManifest {
                    path: path.to_path_buf(),
                    reason: format!("invalid enemy archetype key {raw_id:?}"),
                });
            }
            let spec = spec_val
                .as_object()
                .ok_or_else(|| ModSdkError::InvalidManifest {
                    path: path.to_path_buf(),
                    reason: format!("enemy overlay {raw_id:?} must be a JSON object"),
                })?;
            let overlay = EnemyBalanceOverlay {
                archetype_id: key.clone(),
                display_name: optional_str(spec, "display_name", path, MAX_MOD_KEY_BYTES)?,
                hp_multiplier: parse_opt_balance_f32(spec, mod_id, &key, "hp_multiplier")?,
                max_speed_uu_s: parse_opt_balance_f32(spec, mod_id, &key, "max_speed_uu_s")?,
                cylinder_radius_uu: parse_opt_balance_f32(
                    spec,
                    mod_id,
                    &key,
                    "cylinder_radius_uu",
                )?,
                cylinder_half_height_uu: parse_opt_balance_f32(
                    spec,
                    mod_id,
                    &key,
                    "cylinder_half_height_uu",
                )?,
                source_mod_id: mod_id.to_string(),
            };
            overlay.validate()?;
            if out.enemies.contains_key(&key) {
                return Err(ModSdkError::InvalidManifest {
                    path: path.to_path_buf(),
                    reason: format!(
                        "duplicate enemy balance key {raw_id:?} (case-insensitive collision on {key:?})"
                    ),
                });
            }
            out.enemies.insert(key, overlay);
        }
    }

    if let Some(weapons_val) = obj.get("weapons") {
        let weapons_obj = weapons_val
            .as_object()
            .ok_or_else(|| ModSdkError::InvalidManifest {
                path: path.to_path_buf(),
                reason: "'weapons' in balance overlay must be a JSON object".to_string(),
            })?;
        for (raw_id, spec_val) in weapons_obj {
            if out.enemies.len().saturating_add(out.weapons.len()) >= MAX_MOD_ENTRIES_PER_MOD {
                return Err(ModSdkError::TooManyEntriesInMod {
                    mod_id: mod_id.to_string(),
                    limit: MAX_MOD_ENTRIES_PER_MOD,
                    found: out
                        .enemies
                        .len()
                        .saturating_add(out.weapons.len())
                        .saturating_add(1),
                });
            }
            let key = normalize_lookup_key(raw_id);
            if key.is_empty() || key.len() > MAX_MOD_KEY_BYTES {
                return Err(ModSdkError::InvalidManifest {
                    path: path.to_path_buf(),
                    reason: format!("invalid weapon key {raw_id:?}"),
                });
            }
            let spec = spec_val
                .as_object()
                .ok_or_else(|| ModSdkError::InvalidManifest {
                    path: path.to_path_buf(),
                    reason: format!("weapon overlay {raw_id:?} must be a JSON object"),
                })?;
            let magazine_size = match spec.get("magazine_size") {
                None | Some(JsonValue::Null) => None,
                Some(v) => {
                    let n = json_to_u32(v).ok_or_else(|| ModSdkError::InvalidBalanceValue {
                        mod_id: mod_id.to_string(),
                        target: key.clone(),
                        field: "magazine_size".to_string(),
                        reason: "must be a non-negative integer".to_string(),
                    })?;
                    Some(n)
                }
            };
            let overlay = WeaponBalanceOverlay {
                weapon_id: key.clone(),
                display_name: optional_str(spec, "display_name", path, MAX_MOD_KEY_BYTES)?,
                damage: parse_opt_balance_f32(spec, mod_id, &key, "damage")?,
                damage_multiplier: parse_opt_balance_f32(
                    spec,
                    mod_id,
                    &key,
                    "damage_multiplier",
                )?,
                fire_rate_rps: parse_opt_balance_f32(spec, mod_id, &key, "fire_rate_rps")?,
                magazine_size,
                reload_seconds: parse_opt_balance_f32(spec, mod_id, &key, "reload_seconds")?,
                source_mod_id: mod_id.to_string(),
            };
            overlay.validate()?;
            if out.weapons.contains_key(&key) {
                return Err(ModSdkError::InvalidManifest {
                    path: path.to_path_buf(),
                    reason: format!(
                        "duplicate weapon balance key {raw_id:?} (case-insensitive collision on {key:?})"
                    ),
                });
            }
            out.weapons.insert(key, overlay);
        }
    }

    Ok(out)
}

fn parse_opt_balance_f32(
    obj: &BTreeMap<String, JsonValue>,
    mod_id: &str,
    target: &str,
    field: &str,
) -> Result<Option<f32>, ModSdkError> {
    let Some(val) = obj.get(field) else {
        return Ok(None);
    };
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    let num = match val {
        JsonValue::Number(n) => *n,
        _ => {
            return Err(ModSdkError::InvalidBalanceValue {
                mod_id: mod_id.to_string(),
                target: target.to_string(),
                field: field.to_string(),
                reason: "expected finite numeric value".to_string(),
            });
        }
    };
    if !num.is_finite() {
        return Err(ModSdkError::InvalidBalanceValue {
            mod_id: mod_id.to_string(),
            target: target.to_string(),
            field: field.to_string(),
            reason: "non-finite number (NaN/Inf) is forbidden".to_string(),
        });
    }
    let f = num as f32;
    if !f.is_finite() {
        return Err(ModSdkError::InvalidBalanceValue {
            mod_id: mod_id.to_string(),
            target: target.to_string(),
            field: field.to_string(),
            reason: "number overflows f32 to non-finite value".to_string(),
        });
    }
    Ok(Some(f))
}

fn validate_f32_range(
    mod_id: &str,
    target: &str,
    field: &str,
    value: f32,
    min: f32,
    max: f32,
) -> Result<(), ModSdkError> {
    if !value.is_finite() {
        return Err(ModSdkError::InvalidBalanceValue {
            mod_id: mod_id.to_string(),
            target: target.to_string(),
            field: field.to_string(),
            reason: "value must be finite (no NaN or Inf)".to_string(),
        });
    }
    if value < min || value > max {
        return Err(ModSdkError::InvalidBalanceValue {
            mod_id: mod_id.to_string(),
            target: target.to_string(),
            field: field.to_string(),
            reason: format!("value {value} outside allowed range [{min}, {max}]"),
        });
    }
    Ok(())
}

fn clamp_non_negative_finite(
    mod_id: &str,
    target: &str,
    field: &str,
    value: f32,
    min: f32,
    max: f32,
) -> Result<f32, ModSdkError> {
    if !value.is_finite() || value < 0.0 {
        return Err(ModSdkError::InvalidBalanceValue {
            mod_id: mod_id.to_string(),
            target: target.to_string(),
            field: field.to_string(),
            reason: "value must be finite and non-negative".to_string(),
        });
    }
    Ok(value.clamp(min, max))
}

fn validate_mod_id(raw: &str, manifest_path: &Path) -> Result<String, ModSdkError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_MOD_KEY_BYTES {
        return Err(ModSdkError::InvalidManifest {
            path: manifest_path.to_path_buf(),
            reason: "mod 'id' must be 1..=128 characters".to_string(),
        });
    }
    let valid_chars = trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if !valid_chars || trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err(ModSdkError::InvalidManifest {
            path: manifest_path.to_path_buf(),
            reason: format!("mod 'id' {raw:?} contains disallowed characters"),
        });
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn normalize_lookup_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn require_raw_path_str<'a>(
    obj: &'a BTreeMap<String, JsonValue>,
    field: &str,
    path: &Path,
    max_len: usize,
) -> Result<&'a str, ModSdkError> {
    let val = obj
        .get(field)
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("missing or empty string field '{field}'"),
        })?;
    if val.len() > max_len {
        return Err(ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("field '{field}' exceeds max length ({max_len})"),
        });
    }
    Ok(val)
}

fn optional_raw_path_str(
    obj: &BTreeMap<String, JsonValue>,
    field: &str,
    path: &Path,
    max_len: usize,
) -> Result<Option<String>, ModSdkError> {
    let Some(val) = obj.get(field) else {
        return Ok(None);
    };
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    let s = val
        .as_str()
        .ok_or_else(|| ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("field '{field}' must be a string"),
        })?;
    if s.len() > max_len {
        return Err(ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("field '{field}' exceeds max length ({max_len})"),
        });
    }
    Ok(if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    })
}

fn require_non_empty_str<'a>(
    obj: &'a BTreeMap<String, JsonValue>,
    field: &str,
    path: &Path,
    max_len: usize,
) -> Result<&'a str, ModSdkError> {
    let val = obj
        .get(field)
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("missing or empty string field '{field}'"),
        })?;
    if val.len() > max_len {
        return Err(ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("field '{field}' exceeds max length ({max_len})"),
        });
    }
    Ok(val)
}

fn optional_str(
    obj: &BTreeMap<String, JsonValue>,
    field: &str,
    path: &Path,
    max_len: usize,
) -> Result<Option<String>, ModSdkError> {
    let Some(val) = obj.get(field) else {
        return Ok(None);
    };
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    let s = val
        .as_str()
        .ok_or_else(|| ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("field '{field}' must be a string"),
        })?
        .trim();
    if s.len() > max_len {
        return Err(ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("field '{field}' exceeds max length ({max_len})"),
        });
    }
    Ok(if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    })
}

fn parse_tips_array(
    val: Option<&JsonValue>,
    path: &Path,
) -> Result<Vec<String>, ModSdkError> {
    let Some(val) = val else {
        return Ok(Vec::new());
    };
    let arr = val.as_array().ok_or_else(|| ModSdkError::InvalidManifest {
        path: path.to_path_buf(),
        reason: "'tips' must be an array of strings".to_string(),
    })?;
    if arr.len() > MAX_TIPS_PER_CARD {
        return Err(ModSdkError::InvalidManifest {
            path: path.to_path_buf(),
            reason: format!("'tips' exceeds max count ({MAX_TIPS_PER_CARD})"),
        });
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| ModSdkError::InvalidManifest {
                path: path.to_path_buf(),
                reason: "every 'tips' entry must be a string".to_string(),
            })?
            .trim();
        if s.len() > MAX_MOD_TEXT_BYTES {
            return Err(ModSdkError::InvalidManifest {
                path: path.to_path_buf(),
                reason: format!("tip exceeds max length ({MAX_MOD_TEXT_BYTES})"),
            });
        }
        if !s.is_empty() {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

fn json_to_i32(val: &JsonValue) -> Option<i32> {
    let JsonValue::Number(n) = val else {
        return None;
    };
    if !n.is_finite() || n.fract() != 0.0 {
        return None;
    }
    if *n < f64::from(i32::MIN) || *n > f64::from(i32::MAX) {
        return None;
    }
    Some(*n as i32)
}

fn json_to_u32(val: &JsonValue) -> Option<u32> {
    let JsonValue::Number(n) = val else {
        return None;
    };
    if !n.is_finite() || n.fract() != 0.0 || *n < 0.0 || *n > f64::from(u32::MAX) {
        return None;
    }
    Some(*n as u32)
}

// ============================================================================
// Self-Contained Strict RFC 8259 JSON Parser (Zero External Crates)
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(m) => Some(m),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        let bytes = input.as_bytes();
        let pos = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            3
        } else {
            0
        };
        Self {
            input,
            bytes,
            pos,
            depth: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_root(mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let val = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("unexpected trailing token at byte {}", self.pos));
        }
        Ok(val)
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        if self.depth >= MAX_JSON_DEPTH {
            return Err(format!("JSON nesting depth exceeded ({MAX_JSON_DEPTH})"));
        }
        let b = self
            .peek()
            .ok_or_else(|| format!("unexpected EOF at byte {}", self.pos))?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.parse_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonValue::Bool(false)),
            b'n' => self.parse_literal(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            other => Err(format!("unexpected byte 0x{other:02X} at byte {}", self.pos)),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        let Some(end) = self.pos.checked_add(expected.len()) else {
            return Err(format!("invalid JSON literal at byte {}", self.pos));
        };
        if self
            .bytes
            .get(self.pos..end)
            .is_some_and(|s| s == expected)
        {
            self.pos = end;
            Ok(val)
        } else {
            Err(format!("invalid JSON literal at byte {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1;
        self.depth += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            if map.len() >= MAX_JSON_COLLECTION_LEN {
                return Err(format!(
                    "JSON object exceeded max entry count ({MAX_JSON_COLLECTION_LEN})"
                ));
            }
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected object key string at byte {}", self.pos));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' after key at byte {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1;
        self.depth += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            if items.len() >= MAX_JSON_COLLECTION_LEN {
                return Err(format!(
                    "JSON array exceeded max element count ({MAX_JSON_COLLECTION_LEN})"
                ));
            }
            let val = self.parse_value()?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self
                        .peek()
                        .ok_or_else(|| "unterminated JSON escape".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return Err("unpaired high UTF-16 surrogate".to_string());
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid low UTF-16 surrogate".to_string());
                                }
                                let cp = 0x10000
                                    + (((u32::from(code) - 0xD800) << 10)
                                        | (u32::from(low) - 0xDC00));
                                let ch = char::from_u32(cp)
                                    .ok_or_else(|| "invalid Unicode scalar".to_string())?;
                                out.push(ch);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err("unpaired low UTF-16 surrogate".to_string());
                            } else {
                                let ch = char::from_u32(u32::from(code))
                                    .ok_or_else(|| "invalid Unicode scalar".to_string())?;
                                out.push(ch);
                            }
                        }
                        _ => return Err(format!("invalid escape '\\{}'", esc as char)),
                    }
                }
                0x00..=0x1F => {
                    return Err(format!(
                        "unescaped control character 0x{b:02X} in JSON string"
                    ));
                }
                _ => {
                    let ch = self.input[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| "invalid UTF-8 in JSON string".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let end = self
            .pos
            .checked_add(4)
            .ok_or_else(|| "truncated \\uXXXX escape".to_string())?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| "truncated \\uXXXX escape".to_string())?;
        let text = std::str::from_utf8(slice).map_err(|_| "invalid \\uXXXX escape".to_string())?;
        let val = u16::from_str_radix(text, 16).map_err(|_| "invalid hex in \\uXXXX".to_string())?;
        self.pos = end;
        Ok(val)
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid JSON number at byte {start}")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("expected fractional digit at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("expected exponent digit at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = self
            .input
            .get(start..self.pos)
            .ok_or_else(|| "JSON number slice out of bounds".to_string())?;
        let num = text
            .parse::<f64>()
            .map_err(|e| format!("invalid JSON number {text:?}: {e}"))?;
        if !num.is_finite() {
            return Err(format!("non-finite JSON number {text:?}"));
        }
        Ok(num)
    }
}

fn parse_json(text: &str) -> Result<JsonValue, String> {
    let max_bytes = MAX_MANIFEST_BYTES.max(MAX_BALANCE_JSON_BYTES);
    if text.len() > max_bytes {
        return Err(format!(
            "JSON input ({} bytes) exceeds {} byte limit",
            text.len(),
            max_bytes
        ));
    }
    JsonParser::new(text).parse_root()
}

// ============================================================================
// Unit Tests (Synthetic Only — AGENTS.md Rule 9)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-mod-sdk-unit-{}-{}-{}",
            std::process::id(),
            tag,
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validate_wgsl_accepts_valid_and_rejects_syntax_or_type_errors_without_panicking() {
        let valid = r#"
            @vertex
            fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
                return vec4<f32>(f32(idx), 0.0, 0.0, 1.0);
            }
            @fragment
            fn fs_main() -> @location(0) vec4<f32> {
                return vec4<f32>(0.2, 0.6, 1.0, 1.0);
            }
        "#;
        let eps = validate_wgsl_shader("test_mod", "mat_a", Path::new("mat_a.wgsl"), valid)
            .expect("valid WGSL must pass Naga");
        assert_eq!(
            eps,
            vec![
                ("vs_main".to_string(), ModShaderStage::Vertex),
                ("fs_main".to_string(), ModShaderStage::Fragment),
            ]
        );

        let syntax_bad = "@fragment fn fs_main( -> vec4<f32> { return vec4<f32>(1.0); }";
        let err = validate_wgsl_shader("test_mod", "bad_syn", Path::new("bad.wgsl"), syntax_bad)
            .unwrap_err();
        assert!(matches!(err, ModSdkError::InvalidWgslShader { .. }));

        let type_bad = r#"
            @fragment
            fn fs_main() -> @location(0) vec4<f32> {
                let x: i32 = 1.5;
                return vec4<f32>(f32(x), 0.0, 0.0, 1.0);
            }
        "#;
        let err2 = validate_wgsl_shader("test_mod", "bad_ty", Path::new("bad_ty.wgsl"), type_bad)
            .unwrap_err();
        assert!(matches!(err2, ModSdkError::InvalidWgslShader { .. }));
    }

    #[test]
    fn path_resolver_blocks_traversal_absolute_drive_and_nul_bytes() {
        let root = temp_dir("path-guard");
        fs::write(root.join("ok.wgsl"), b"@fragment fn f() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }").unwrap();

        assert!(resolve_mod_asset_path("m", &root, "ok.wgsl", &["wgsl"], None).is_ok());

        for bad in [
            "",
            "../secret.wgsl",
            "sub/../../secret.wgsl",
            "/etc/passwd",
            "\\Windows\\win.txt",
            "C:\\Windows\\win.txt",
            "C:ok.wgsl",
            "ok\0.wgsl",
            "./ok.wgsl",
            "sub//ok.wgsl",
            "ok.wgsl.",
            "ok.wgsl ",
            ".. /ok.wgsl",
            "NUL.wgsl",
            "con.wgsl",
            "COM1.wgsl",
            "lpt9.wgsl",
            "ok.wgsl:stream",
            "\\\\server\\share\\ok.wgsl",
        ] {
            let res = resolve_mod_asset_path("m", &root, bad, &["wgsl"], None);
            assert!(
                matches!(res, Err(ModSdkError::InvalidAssetPath { .. })),
                "expected InvalidAssetPath for {bad:?}, got {res:?}"
            );
        }
        // Single-handle bounded reader refuses a directory path cleanly (`!meta.is_file()`).
        assert!(read_bounded_utf8(&root, MAX_MANIFEST_BYTES).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn balance_overlay_rejects_nan_inf_negative_and_clamps_valid_runtime_values() {
        let mut enemy = EnemyBalanceOverlay {
            archetype_id: "synth_brute".to_string(),
            display_name: Some("Synth Brute".to_string()),
            hp_multiplier: Some(2.5),
            max_speed_uu_s: Some(1200.0),
            cylinder_radius_uu: Some(42.0),
            cylinder_half_height_uu: Some(88.0),
            source_mod_id: "mod_a".to_string(),
        };
        assert!(enemy.validate().is_ok());

        enemy.max_speed_uu_s = Some(3000.0);
        assert!(matches!(
            enemy.validate(),
            Err(ModSdkError::InvalidBalanceValue { .. })
        ));
        let clamped = enemy.sanitized_clamped().expect("finite positive clamps");
        assert_eq!(clamped.max_speed_uu_s, Some(MAX_ENEMY_SPEED_UU_S));

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0] {
            enemy.max_speed_uu_s = Some(bad);
            assert!(enemy.validate().is_err());
            assert!(enemy.sanitized_clamped().is_err());
        }

        let mut weapon = WeaponBalanceOverlay {
            weapon_id: "synth_pistol".to_string(),
            display_name: None,
            damage: Some(120.0),
            damage_multiplier: Some(1.5),
            fire_rate_rps: Some(8.0),
            magazine_size: Some(24),
            reload_seconds: Some(1.8),
            source_mod_id: "mod_a".to_string(),
        };
        assert!(weapon.validate().is_ok());

        weapon.magazine_size = Some(5000);
        assert!(weapon.validate().is_err());
        assert_eq!(
            weapon.sanitized_clamped().unwrap().magazine_size,
            Some(MAX_WEAPON_MAG_SIZE)
        );
    }

    #[test]
    fn discover_for_install_enforces_base_game_requirement() {
        let dir = temp_dir("install-req");
        let bad_install = Install {
            root: dir.clone(),
            cooked: dir.join("WillowGame").join("CookedPCConsole"),
        };
        let err = ModRegistry::discover_for_install(&bad_install, &[]).unwrap_err();
        assert!(matches!(err, ModSdkError::MissingBaseInstall { .. }));

        fs::create_dir_all(&bad_install.cooked).unwrap();
        for pkg in REQUIRED_PACKAGES {
            fs::write(bad_install.cooked.join(pkg), b"").unwrap();
        }
        let ok = ModRegistry::discover_for_install(&bad_install, &[]).unwrap();
        assert!(ok.mods().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
