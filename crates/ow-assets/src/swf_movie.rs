//! Owner: lane U1-NATIVE-SWFMOVIE-CONVERT (Track U Wave 1). Native UE3 832/46 `GFxUI.SwfMovie`
//! extraction and clean-room Scaleform `GFX`/`CFX` to standard uncompressed `FWS` SWF conversion.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Direct pure-Rust port of the project's clean-room
//! Scaleform conversion tools (`tools/extract_swfmovie.py`, `tools/gfx_compacted_font.py`,
//! `tools/gfx_to_swf.py`, `tools/prepare_hud_icons.py`) and the public Adobe SWF and IETF
//! RFC 1950/1951 (zlib/DEFLATE) specifications. No Scaleform SDK or proprietary source was consulted.
//!
//! **Status (AGENTS.md rule 7):** Every observed Scaleform tag layout and conversion rule here —
//! `DefineCompactedFont` (1005) decoding (`ui15`/`si15`, contours, shared edge lists, 16 edge
//! types, kerning tail, empty fallback for unsupported edge-word bit 0), `DefineExternalImage2`
//! (1009) and its `[0x09, 0x00]` packed-atlas marker, `DefineSubImage` (1008) atlas cropping,
//! `$Alias = Font Name` export detection, font-only `ImportAssets`/`ImportAssets2` inlining,
//! single-frame library import deferral (`defer_library_imports`, local Ruffle 0.7.1 workaround),
//! and `.int` `$File.Section.Key` substitution in `DefineEditText`/`DoAction`/`DoInitAction` — is
//! **UNVERIFIED** in the running game.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::UNIX_EPOCH;

use ow_core::install::{self, PathCaseError};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropError, PropValue};

use crate::png::adler32;
use crate::texture::{AssetError, GpuTexture, read_texture_for_gpu};

/// Standard UE3 property stream byte offset for `GFxUI.SwfMovie` exports (`tools/extract_swfmovie.py`).
pub const SWF_MOVIE_PROPERTY_OFFSET: usize = 4;

/// Maximum uncompressed SWF/CFX payload accepted by [`zlib_decompress`] (64 MiB).
pub const MAX_DECOMPRESSED_SWF_BYTES: usize = 64 * 1024 * 1024;

/// Scaleform tag codes (observed in BL2 packages; UNVERIFIED).
const TAG_END: u16 = 0;
const TAG_DO_ACTION: u16 = 12;
const TAG_BITS_LOSSLESS2: u16 = 36;
const TAG_EDIT_TEXT: u16 = 37;
const TAG_DEFINE_SPRITE: u16 = 39;
const TAG_EXPORT_ASSETS: u16 = 56;
const TAG_IMPORT_ASSETS: u16 = 57;
const TAG_DO_INIT_ACTION: u16 = 59;
const TAG_IMPORT_ASSETS2: u16 = 71;
const TAG_DEFINE_FONT3: u16 = 75;
const TAG_COMPACTED_FONT: u16 = 1005;
const TAG_SUB_IMAGE: u16 = 1008;
const TAG_EXTERNAL_IMAGE2: u16 = 1009;

/// Bytes 2..4 of a packed-atlas `DefineExternalImage2` tag (`tools/gfx_to_swf.py`; UNVERIFIED).
const ATLAS_MARKER: [u8; 2] = [9, 0];

/// `DefineFont3` EM square (1024 * 20 = 20480 twips) divided by Scaleform compacted font nominal
/// size (256) = exact integer 80 (`tools/gfx_compacted_font.py`; UNVERIFIED).
const COMPACTED_FONT_EM_SCALE: i32 = 80;

/// Canonical virtual filename of BL2's shared font library movie.
pub const FONT_LIBRARY_NAME: &str = "gfxfontlib.swf";

/// Minimum number of images/textures in a conversion batch before parallelizing via `std::thread::scope`.
const PARALLEL_IMAGE_THRESHOLD: usize = 4;

/// Maximum scoped worker threads spawned for a single parallel image/texture batch.
const MAX_PARALLEL_IMAGE_WORKERS: usize = 8;

/// Bounded capacities for process-wide SWF extraction, index, conversion, font, and localization caches.
const MAX_PACKAGE_INDEX_CACHE_ENTRIES: usize = 32;
const MAX_PACKAGE_INDEX_CACHE_BYTES: usize = 4 * 1024 * 1024;
const MAX_EXTRACTED_SWF_CACHE_ENTRIES: usize = 256;
const MAX_EXTRACTED_SWF_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_CONVERTED_SWF_CACHE_ENTRIES: usize = 128;
const MAX_CONVERTED_SWF_CACHE_BYTES: usize = 128 * 1024 * 1024;
const MAX_FONT_LIBRARY_CACHE_ENTRIES: usize = 16;
const MAX_FONT_LIBRARY_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_LOCALIZATION_CACHE_ENTRIES: usize = 8;
const MAX_LOCALIZATION_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// On-disk binary SWF bundle/movie cache format version (`OWSWFC01`).
/// Bump whenever the serialized cache layout or GFX->FWS conversion output format changes.
pub const SWF_DISK_CACHE_FORMAT_VERSION: u32 = 1;

/// Environment variable overriding the root directory for OpenWillow's on-disk caches
/// (SWF entries live under `<OPENWILLOW_CACHE_DIR>/swf_v1/`).
pub const SWF_DISK_CACHE_ENV_DIR: &str = "OPENWILLOW_CACHE_DIR";

/// Environment variable disabling the on-disk SWF cache when set to a truthy value (`1`, `true`, `yes`, `on`).
pub const SWF_DISK_CACHE_ENV_DISABLE: &str = "OPENWILLOW_DISABLE_DISK_CACHE";

const SWF_DISK_CACHE_MAGIC: [u8; 8] = *b"OWSWFC01";
const SWF_DISK_CACHE_SUBDIR: &str = "swf_v1";
const SWF_DISK_CACHE_HEADER_BYTES: usize = 40;
const MAX_SWF_DISK_CACHE_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SWF_DISK_CACHE_SOURCES: usize = 4096;
const MAX_SWF_DISK_CACHE_BLOBS: usize = 4096;
const MAX_SWF_DISK_CACHE_VIRTUAL_ASSETS: usize = 4096;
const MAX_SWF_DISK_CACHE_REPORTS: usize = 512;
const MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT: usize = 16_384;
const MAX_SWF_DISK_CACHE_STRING_BYTES: usize = 16 * 1024;

const CACHE_KIND_HUD_BUNDLE: u8 = 1;
const CACHE_KIND_STATUS_MENU_BUNDLE: u8 = 2;
const CACHE_KIND_VENDING_BUNDLE: u8 = 3;
const CACHE_KIND_PAUSE_BUNDLE: u8 = 4;
const CACHE_KIND_FAST_TRAVEL_BUNDLE: u8 = 5;
const CACHE_KIND_SCOPE_BUNDLE: u8 = 6;
const CACHE_KIND_SINGLE_MOVIE: u8 = 7;

const KNOWN_TFC_NAMES: [&str; 4] = [
    "Textures.tfc",
    "CharTextures.tfc",
    "Lighting.tfc",
    "Lighting_physx.tfc",
];

static DISK_CACHE_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

// ------------------------------------------------------------------------------------------------ Errors

/// Why extracting or converting a `GFxUI.SwfMovie` failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwfMovieError {
    Package(PackageError),
    Props(PropError),
    Asset(AssetError),
    PathCase(PathCaseError),
    /// An I/O error reading localization files or packages.
    Io {
        path: String,
        message: String,
    },
    /// The export is not a `GFxUI.SwfMovie`.
    NotSwfMovie(String),
    /// A requested movie export path was not found in the searched packages.
    MovieNotFound {
        movie_path: String,
        package: String,
    },
    /// `RawData` property was absent or had an unexpected shape on a `SwfMovie` export.
    MissingRawData(String),
    /// Input does not start with a valid 8-byte SWF/GFX header (`FWS`, `CWS`, `GFX`, `CFX`).
    InvalidHeader(String),
    /// Zlib / DEFLATE decompression failed (corrupt, truncated, bad Adler-32, or size limit).
    Zlib(String),
    /// SWF tag stream was truncated or malformed.
    MalformedTag {
        tag_code: u16,
        reason: String,
    },
    /// `DefineSubImage` referenced an atlas index that was not previously defined.
    UnknownAtlas {
        character: u16,
        atlas: u16,
    },
    /// `DefineSubImage` had an invalid crop rectangle (`x2 <= x1` or `y2 <= y1`).
    InvalidSubImageRect {
        character: u16,
        x1: u16,
        y1: u16,
        x2: u16,
        y2: u16,
    },
    /// `DefineCompactedFont` header or glyph table was truncated or malformed.
    MalformedCompactedFont(String),
    /// SWF frame count did not match what the operation requires (e.g. `defer_library_imports`
    /// requires a single-frame library with `frame_count == 1`).
    UnsupportedFrameCount {
        expected: u16,
        actual: u16,
    },
}

impl fmt::Display for SwfMovieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SwfMovieError::Package(e) => write!(f, "{e}"),
            SwfMovieError::Props(e) => write!(f, "{e}"),
            SwfMovieError::Asset(e) => write!(f, "{e}"),
            SwfMovieError::PathCase(e) => write!(f, "{e}"),
            SwfMovieError::Io { path, message } => write!(f, "{path}: {message}"),
            SwfMovieError::NotSwfMovie(cls) => write!(f, "export is {cls}, not SwfMovie"),
            SwfMovieError::MovieNotFound { movie_path, package } => {
                write!(f, "SwfMovie {movie_path} was not found in {package}")
            }
            SwfMovieError::MissingRawData(reason) => write!(f, "SwfMovie.RawData: {reason}"),
            SwfMovieError::InvalidHeader(reason) => write!(f, "invalid SWF/GFX header: {reason}"),
            SwfMovieError::Zlib(reason) => write!(f, "zlib error: {reason}"),
            SwfMovieError::MalformedTag { tag_code, reason } => {
                write!(f, "malformed SWF tag {tag_code}: {reason}")
            }
            SwfMovieError::UnknownAtlas { character, atlas } => {
                write!(f, "DefineSubImage {character} references unknown atlas {atlas}")
            }
            SwfMovieError::InvalidSubImageRect {
                character,
                x1,
                y1,
                x2,
                y2,
            } => write!(
                f,
                "DefineSubImage {character} has invalid crop rect ({x1}, {y1})..({x2}, {y2})"
            ),
            SwfMovieError::MalformedCompactedFont(reason) => {
                write!(f, "malformed DefineCompactedFont: {reason}")
            }
            SwfMovieError::UnsupportedFrameCount { expected, actual } => {
                write!(
                    f,
                    "unsupported SWF frame count: expected {expected}, got {actual}"
                )
            }
        }
    }
}

impl std::error::Error for SwfMovieError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SwfMovieError::Package(e) => Some(e),
            SwfMovieError::Props(e) => Some(e),
            SwfMovieError::Asset(e) => Some(e),
            SwfMovieError::PathCase(e) => Some(e),
            _ => None,
        }
    }
}

impl From<PackageError> for SwfMovieError {
    fn from(e: PackageError) -> Self {
        SwfMovieError::Package(e)
    }
}

impl From<PropError> for SwfMovieError {
    fn from(e: PropError) -> Self {
        SwfMovieError::Props(e)
    }
}

impl From<AssetError> for SwfMovieError {
    fn from(e: AssetError) -> Self {
        SwfMovieError::Asset(e)
    }
}

impl From<PathCaseError> for SwfMovieError {
    fn from(e: PathCaseError) -> Self {
        SwfMovieError::PathCase(e)
    }
}

// ------------------------------------------------------------------------------------------------ Public data types

/// An RGBA8 image decoded from a UE3 `Texture2D` (mip 0) or built synthetically in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, R, G, B, A, rows top first.
    pub rgba: Vec<u8>,
}

impl RgbaImage {
    /// Creates a validated RGBA8 image. Returns `None` if `width * height * 4 != rgba.len()`.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if rgba.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            rgba,
        })
    }

    /// Creates a transparent `(0, 0, 0, 0)` RGBA8 image of `width x height` pixels.
    pub fn transparent(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self {
            width: w,
            height: h,
            rgba: vec![0u8; (w as usize) * (h as usize) * 4],
        }
    }

    /// Crops `(x1, y1)..(x2, y2)` matching Pillow's `Image.crop` semantics: pixels outside
    /// `0..width, 0..height` are filled with transparent `(0, 0, 0, 0)`.
    pub fn crop(&self, x1: u32, y1: u32, x2: u32, y2: u32) -> Self {
        let out_w = x2.saturating_sub(x1).max(1);
        let out_h = y2.saturating_sub(y1).max(1);
        let mut out = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
        if x1 >= self.width || y1 >= self.height || x2 <= x1 || y2 <= y1 {
            return Self {
                width: out_w,
                height: out_h,
                rgba: out,
            };
        }
        let copy_w = (x2.min(self.width) - x1) as usize;
        let copy_h = (y2.min(self.height) - y1) as usize;
        let src_stride = (self.width as usize) * 4;
        let dst_stride = (out_w as usize) * 4;
        let row_bytes = copy_w * 4;
        for row in 0..copy_h {
            let src_start = ((y1 as usize) + row) * src_stride + (x1 as usize) * 4;
            let dst_start = row * dst_stride;
            out[dst_start..dst_start + row_bytes]
                .copy_from_slice(&self.rgba[src_start..src_start + row_bytes]);
        }
        Self {
            width: out_w,
            height: out_h,
            rgba: out,
        }
    }
}

/// Raw `GFxUI.SwfMovie` payload and metadata extracted from a UE3 package export.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedSwfMovie {
    pub export_index: i32,
    pub path: String,
    pub source_file: Option<String>,
    /// Raw Scaleform (`CFX`/`GFX`) or Flash (`FWS`/`CWS`) bytes from `RawData`.
    pub raw_data: Vec<u8>,
    /// Same-package `Texture2D` export indices listed in `References` or sharing the movie's outer group.
    pub texture_exports: Vec<i32>,
    /// Movie paths listed in `ReferencedSwfs`.
    pub referenced_swfs: Vec<String>,
}

/// Summary of one external image or packed atlas processed during GFX -> SWF conversion.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalImageReport {
    pub character_id: u32,
    pub is_atlas: bool,
    pub atlas_index: Option<u16>,
    pub width: u16,
    pub height: u16,
    pub export_name: String,
    pub file_name: String,
    pub found: bool,
}

/// Summary of one `DefineCompactedFont` (1005) converted to `DefineFont3` (75).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertedFontReport {
    pub font_id: u16,
    pub name: String,
    pub glyph_count: usize,
    /// Unicode code points whose outlines used unsupported edge-word bit 0 and were emitted empty.
    pub skipped_glyphs: Vec<u16>,
    pub exported_aliases: Vec<String>,
}

/// Summary of one font symbol inlined from a converted font library into an importing movie.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlinedFontReport {
    pub character_id: u16,
    pub name: String,
    pub from_url: String,
}

/// Counts of `$File.Section.Key` localization token replacements during conversion.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalizationCounts {
    pub translated: usize,
    pub untranslated: usize,
    pub script_skipped: usize,
}

/// Structured conversion report returned alongside converted `FWS` bytes.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConvertReport {
    pub swf_version: u8,
    pub output_bytes: usize,
    pub external_images: Vec<ExternalImageReport>,
    pub sub_images: usize,
    pub fonts: Vec<ConvertedFontReport>,
    pub inlined_fonts: Vec<InlinedFontReport>,
    pub localization: LocalizationCounts,
    /// Counts of dropped Scaleform-private tags (`code >= 1000`) keyed by tag code.
    pub dropped_scaleform_tags: BTreeMap<u16, usize>,
}

/// Inputs controlling [`convert_gfx_to_swf`].
#[derive(Debug, Clone)]
pub struct ConvertOptions<'a> {
    /// Decoded RGBA8 textures keyed by ASCII-lowercase file stem (or export name).
    pub textures: &'a BTreeMap<String, RgbaImage>,
    /// Localization table keyed by lowercase `"file.section.key"` (from [`load_localization`]).
    pub localization: Option<&'a BTreeMap<String, String>>,
    /// Converted font libraries available for font-only import inlining:
    /// maps ASCII-lowercase library filename (e.g. `"gfxfontlib.swf"`) or normalized URL to
    /// `{ export_name -> DefineFont3 tag body }`.
    pub font_libraries: Option<&'a BTreeMap<String, BTreeMap<String, Vec<u8>>>>,
}

/// Converted `FWS` SWF bytes together with their [`ConvertReport`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertedSwf {
    pub bytes: Vec<u8>,
    pub report: ConvertReport,
}

/// Per-movie conversion summary inside [`HudSwfBundle`] and [`StatusMenuSwfBundle`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieConvertSummary {
    pub virtual_path: String,
    pub export_path: String,
    pub source_package: String,
    pub report: ConvertReport,
}

/// Alias matching [`MovieConvertSummary`] for per-movie conversion metadata in
/// [`StatusMenuSwfBundle`].
pub type ConvertedMovieMeta = MovieConvertSummary;

pub(crate) fn resolve_virtual_asset<'a>(
    virtual_assets: &'a BTreeMap<String, Vec<u8>>,
    url: &str,
) -> Option<&'a [u8]> {
    if let Some(bytes) = virtual_assets.get(url) {
        return Some(bytes.as_slice());
    }
    let normalized: Cow<'_, str> = if url.contains('\\') {
        Cow::Owned(url.replace('\\', "/"))
    } else {
        Cow::Borrowed(url)
    };
    if matches!(normalized, Cow::Owned(_))
        && let Some(bytes) = virtual_assets.get(normalized.as_ref())
    {
        return Some(bytes.as_slice());
    }
    let mut stripped = normalized.as_ref();
    loop {
        let next = stripped
            .strip_prefix("./")
            .or_else(|| stripped.strip_prefix("../"))
            .or_else(|| stripped.strip_prefix('/'));
        match next {
            Some(rest) => stripped = rest,
            None => break,
        }
    }
    if stripped != normalized.as_ref()
        && let Some(bytes) = virtual_assets.get(stripped)
    {
        return Some(bytes.as_slice());
    }
    virtual_assets
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(normalized.as_ref()) || k.eq_ignore_ascii_case(stripped))
        .map(|(_, v)| v.as_slice())
}

/// Canonical virtual package prefix for BL2 ECHO caller portraits (`Startup.upk`).
pub const ECHO_PORTRAIT_PACKAGE_PREFIX: &str = "UI_HUD_EchoPortraits";

/// Canonical virtual path of the fallback generic ECHO caller portrait (`Startup.upk`, **UNVERIFIED** live).
pub const ECHO_GENERIC_PORTRAIT_VIRTUAL_PATH: &str = "UI_HUD_EchoPortraits/Echo-Generic.swf";

/// Scaleform `/ package/...` alias for the fallback generic ECHO caller portrait (**UNVERIFIED** live).
pub const ECHO_GENERIC_PORTRAIT_PACKAGE_ALIAS: &str = "/ package/UI_HUD_EchoPortraits/Echo-Generic";

/// Canonical lowercase relative virtual URL from `ui_hud/hud.swf` to the generic ECHO caller portrait.
pub const ECHO_GENERIC_PORTRAIT_REL_URL: &str = "../ui_hud_echoportraits/echo-generic.swf";

/// Maps a caller display name or portrait key (e.g. `"Claptrap"`, `"Handsome Jack"`,
/// `"Sir Hammerlock"`, `"Marcus"`, `"Roland"`, `"Lilith"`, `"Echo-Claptrap"`) to the lowercase
/// `UI_HUD_EchoPortraits` SWF stem observed in `Startup.upk` (falling back to `"echo-generic"` for
/// callers without a `UI_HUD_EchoPortraits` SWF such as `"Angel"` or unknown speakers;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
pub fn echo_portrait_stem_for_caller(caller: &str) -> &'static str {
    let mut norm = String::with_capacity(caller.len());
    for ch in caller.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            norm.push(ch.to_ascii_lowercase());
        }
    }
    let key = norm.strip_prefix("echo").unwrap_or(&norm);
    match key {
        "claptrap" | "cl4ptp" => "echo-claptrap",
        "jack" | "handsomejack" => "echo-jack",
        "hammerlock" | "sirhammerlock" => "echo-sirhammerlock",
        // Observed exact export spelling in `Startup.upk`: `UI_HUD_EchoPortraits.Echo-Markus`.
        "marcus" | "markus" | "marcuskincaid" | "markuskincaid" => "echo-markus",
        "roland" => "echo-roland",
        "lilith" => "echo-lilith",
        "firehawk" | "thefirehawk" => "echo-firehawk",
        "mordecai" => "echo-mordecai",
        "bloodwing" => "echo-bloodwing",
        "brick" => "echo-brick",
        "kingslab" | "slabking" => "echo-kingslab",
        "scooter" => "echo-scooter",
        "moxxi" | "madmoxxi" => "echo-moxxi",
        "zed" | "drzed" | "doctorzed" => "echo-zed",
        "tannis" | "patriciatannis" => "echo-tannis",
        "tinytina" | "tina" => "echo-tinytina",
        "ellie" => "echo-ellie",
        "crazyearl" | "earl" => "echo-crazyearl",
        "flynt" | "captainflynt" => "echo-flynt",
        "blake" => "echo-blake",
        "helena" | "helenapierce" => "echo-helena",
        "flanksteak" => "echo-flanksteak",
        "loader1340" => "echo-loader1340",
        "mal" => "echo-mal",
        "sheriff" | "sheriffoflynchwood" => "echo-sheriff",
        "taggart" => "echo-taggart",
        "tector" | "tectorhodunk" => "echo-tector",
        "mickzaford" => "echo-mickzaford",
        "motherkarima" | "karima" => "echo-motherkarima",
        "motherkarimamasked" => "echo-motherkarimamasked",
        "marshallfriedman" => "echo-marshallfriedman",
        "doctorsamuels" | "drsamuels" => "echo-doctorsamuels",
        "mrsharcheck" => "echo-mrsharcheck",
        "hyperionfemale" => "echo-hyperionfemale",
        "securityofficer" => "echo-securityofficer",
        "una" => "echo-una",
        "will" => "echo-will",
        // `Angel` uses live-action video rather than a `UI_HUD_EchoPortraits.*` SWF in `Startup.upk`.
        _ => "echo-generic",
    }
}

/// Resolves a caller name or key (e.g. `"Claptrap"`, `"Handsome Jack"`, `"Sir Hammerlock"`,
/// `"Angel"`, `"Marcus"`) to its canonical lowercase relative virtual URL from `ui_hud/hud.swf`
/// (e.g. `"../ui_hud_echoportraits/echo-claptrap.swf"`, falling back cleanly to
/// `"../ui_hud_echoportraits/echo-generic.swf"`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane STORY-A1.
pub fn resolve_echo_portrait_url(caller: &str) -> String {
    let stem = echo_portrait_stem_for_caller(caller);
    format!("../ui_hud_echoportraits/{stem}.swf")
}

/// Validates and normalizes an explicit ECHO portrait virtual path or Scaleform `/ package/...`
/// path into a safe lowercase relative virtual URL from `ui_hud/hud.swf`
/// (e.g. `"UI_HUD_EchoPortraits/Echo-Claptrap.swf"` or
/// `"/ package/UI_HUD_EchoPortraits/Echo-Claptrap"` ->
/// `"../ui_hud_echoportraits/echo-claptrap.swf"`).
///
/// Rejects empty paths, schemes/drive letters (`:`), NUL/control characters, query/fragment
/// suffixes (`?`, `#`), percent-encoded escapes of those characters, and `..` traversal above the
/// virtual root.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane STORY-A1.
pub fn validate_echo_portrait_rel_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, ':' | '\0' | '?' | '#') || c.is_control())
    {
        return None;
    }
    // Reject percent-encoding tricks (`%00`, `%2e`, `%2f`, `%3a`, `%3f`, `%23`, etc.).
    if trimmed.contains('%') {
        return None;
    }

    let slashed = trimmed.replace('\\', "/");
    let is_hud_relative = slashed.starts_with("./") || slashed.starts_with("../");

    let candidate: String = if let Some(pkg) = strip_scaleform_package_prefix_local(&slashed) {
        pkg
    } else if let Some(root_rel) = slashed.strip_prefix('/') {
        root_rel.to_string()
    } else {
        slashed
    };

    let mut stack: Vec<String> = if is_hud_relative {
        vec!["ui_hud".to_string()]
    } else {
        Vec::new()
    };

    for seg in candidate.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop()?;
            continue;
        }
        if seg.chars().any(|c| matches!(c, ':' | '\0' | '?' | '#') || c.is_control()) {
            return None;
        }
        stack.push(seg.to_ascii_lowercase());
    }
    if stack.is_empty() {
        return None;
    }

    let last = stack.last()?;
    if !last.ends_with(".swf") {
        return None;
    }

    // Compute canonical relative URL from `ui_hud/hud.swf` (base dir = ["ui_hud"]).
    if stack.len() >= 2 && stack[0] == "ui_hud" {
        Some(stack[1..].join("/"))
    } else {
        Some(format!("../{}", stack.join("/")))
    }
}

fn strip_scaleform_package_prefix_local(slashed: &str) -> Option<String> {
    let trimmed = slashed.strip_prefix('/').unwrap_or(slashed);
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with(" package/") {
        &trimmed[" package/".len()..]
    } else if lower.starts_with("package/") {
        &trimmed["package/".len()..]
    } else {
        return None;
    };
    let rest = rest.trim_matches('/');
    if rest.is_empty() {
        return None;
    }
    if rest.to_ascii_lowercase().ends_with(".swf") {
        Some(rest.to_string())
    } else {
        Some(format!("{rest}.swf"))
    }
}

/// Complete converted Borderlands 2 HUD Flash movie bundle ready for in-memory Ruffle playback.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudSwfBundle {
    /// Main converted `UI_HUD/HUD.swf` uncompressed `FWS` bytes.
    pub hud_swf: Vec<u8>,
    /// Virtual URL / relative path -> standard uncompressed `FWS` bytes.
    ///
    /// Includes:
    /// - `"UI_HUD/HUD.swf"`
    /// - `"gfxfontlib.swf"`, `"UI_HUD/gfxfontlib.swf"`, `"SharedWillowComponents/gfxfontlib.swf"`,
    ///   `"SharedComponents/gfxfontlib.swf"`
    /// - `"SharedWillowComponents/SharedWillowComponents.swf"`
    /// - `"SharedComponents/ConsoleComponents.swf"`
    /// - `"UI_HUD_AAIcons/AA-Siren.swf"` and `"/ package/UI_HUD_AAIcons/AA-Siren"` (required)
    /// - `"UI_HUD_AAIcons/AA-Commando.swf"` and `"/ package/UI_HUD_AAIcons/AA-Commando"` (optional, base `Startup.upk`; **UNVERIFIED** live)
    /// - `"UI_HUD_AAIcons/AA-Gunzerker.swf"` and `"/ package/UI_HUD_AAIcons/AA-Gunzerker"` (optional, base `Startup.upk`; **UNVERIFIED** live)
    /// - `"UI_HUD_AAIcons/AA-Assassin.swf"` and `"/ package/UI_HUD_AAIcons/AA-Assassin"` (optional, base `Startup.upk`; **UNVERIFIED** live)
    /// - `"UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA.swf"` and `"/ package/UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA"` (optional, Tulip DLC when installed; **UNVERIFIED** live)
    /// - `"UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA.swf"` and `"/ package/UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA"` (optional, Lilac DLC when installed; **UNVERIFIED** live)
    /// - `"UI_HUD_EchoPortraits/<Name>.swf"` and `"/ package/UI_HUD_EchoPortraits/<Name>"` (optional ECHO caller portraits from `Startup.upk`, including `Echo-Generic` fallback; **UNVERIFIED** live)
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion reports in conversion order.
    pub reports: Vec<MovieConvertSummary>,
}

impl HudSwfBundle {
    /// Constructs a [`HudSwfBundle`] from pre-built SWF bytes, virtual asset table, and reports.
    pub fn from_parts(
        hud_swf: Vec<u8>,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        reports: Vec<MovieConvertSummary>,
    ) -> Self {
        Self {
            hud_swf,
            virtual_assets,
            reports,
        }
    }

    /// Resolves a virtual URL or relative path (normalizing `\` -> `/` and stripping leading `./`
    /// or `../` prefixes when matching a bundled asset).
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        resolve_virtual_asset(&self.virtual_assets, url)
    }

    /// Resolves a caller name or key (e.g. `"Claptrap"`, `"Handsome Jack"`, `"Sir Hammerlock"`,
    /// `"Angel"`, `"Marcus"`) to its lowercase relative virtual URL from `ui_hud/hud.swf`
    /// (e.g. `"../ui_hud_echoportraits/echo-claptrap.swf"`), falling back cleanly to
    /// `"../ui_hud_echoportraits/echo-generic.swf"` when that character's portrait SWF is absent
    /// from [`Self::virtual_assets`].
    pub fn resolve_echo_portrait_url(&self, caller: &str) -> String {
        let candidate = resolve_echo_portrait_url(caller);
        if self.resolve_asset(&candidate).is_some() {
            candidate
        } else {
            ECHO_GENERIC_PORTRAIT_REL_URL.to_string()
        }
    }
}

/// Complete converted Borderlands 2 ECHO StatusMenu / Inventory Flash movie bundle ready for
/// in-memory Ruffle 0.7.1 playback.
///
/// **Status (AGENTS.md rule 7):** All Scaleform conversion rules and the Ruffle single-frame
/// library import deferral applied to `SharedWillowInventory.swf` are **UNVERIFIED** in the
/// running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMenuSwfBundle {
    /// Main converted `UI_StatusMenu/StatusMenu.swf` uncompressed `FWS` bytes.
    pub status_menu_swf: Vec<u8>,
    /// Virtual URL / relative path -> standard uncompressed `FWS` bytes (canonical virtual-root
    /// keys compatible with `ow-host`'s `VirtualAssetTable`, plus `gfxfontlib.swf` per-folder
    /// aliases).
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion metadata in conversion order.
    pub movies: Vec<ConvertedMovieMeta>,
    /// Number of `ImportAssets` / `ImportAssets2` tags deferred before `End` in
    /// `SharedWillowInventory.swf` via [`defer_library_imports`].
    pub deferred_inventory_imports: usize,
}

impl StatusMenuSwfBundle {
    /// Constructs a [`StatusMenuSwfBundle`] from pre-built SWF bytes, virtual asset table,
    /// metadata, and deferred import count.
    pub fn from_parts(
        status_menu_swf: Vec<u8>,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        movies: Vec<ConvertedMovieMeta>,
        deferred_inventory_imports: usize,
    ) -> Self {
        Self {
            status_menu_swf,
            virtual_assets,
            movies,
            deferred_inventory_imports,
        }
    }

    /// Resolves a virtual URL or relative path (normalizing `\` -> `/` and stripping leading `./`
    /// or `../` prefixes when matching a bundled asset).
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

/// Complete converted Borderlands 2 Vending Machine Flash movie bundle (`VendingMachineInterface`
/// + `TwoPanelInterface` + shared font/inventory/component libraries) ready for in-memory Ruffle
/// 0.7.1 playback.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane MENU-VP1.
///
/// **Status (AGENTS.md rule 7):** All Scaleform conversion rules and the Ruffle single-frame
/// library import deferral applied to `SharedWillowInventory.swf` and `TwoPanelInterface.swf` are
/// **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendingMachineSwfBundle {
    /// Main converted `UI_VendingMachine/VendingMachineInterface.swf` uncompressed `FWS` bytes.
    pub vending_swf: Vec<u8>,
    /// Virtual URL / relative path -> standard uncompressed `FWS` bytes (including
    /// `UI_VendingMachine/VendingMachineInterface.swf`, `UI_TwoPanelInterface/TwoPanelInterface.swf`,
    /// `SharedWillowInventory/SharedWillowInventory.swf`,
    /// `SharedWillowComponents/SharedWillowComponents.swf`,
    /// `SharedComponents/ConsoleComponents.swf`, `gfxfontlib.swf`, and per-folder `gfxfontlib.swf`
    /// aliases).
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion metadata in conversion order.
    pub movies: Vec<ConvertedMovieMeta>,
}

impl VendingMachineSwfBundle {
    /// Constructs a [`VendingMachineSwfBundle`] from pre-built SWF bytes, virtual asset table, and metadata.
    pub fn from_parts(
        vending_swf: Vec<u8>,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        movies: Vec<ConvertedMovieMeta>,
    ) -> Self {
        Self {
            vending_swf,
            virtual_assets,
            movies,
        }
    }

    /// Resolves a virtual URL or relative path (normalizing `\` -> `/` and stripping leading `./`
    /// or `../` prefixes when matching a bundled asset).
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

/// Complete converted Borderlands 2 Pause Menu Flash movie bundle (`TitleMenusClik` +
/// `SharedWillowFrontEnd` + shared font/component libraries + Vault Hunter class icons) ready for
/// in-memory Ruffle 0.7.1 playback.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane MENU-VP1 & Lane UI-PARITY-B.
///
/// **Status (AGENTS.md rule 7):** All Scaleform conversion rules and opportunistic Vault Hunter
/// class-icon staging (`UI_CharacterIcons.*Icon`, `UI_Tulip_CharacterIcons.MechromancerIcon`,
/// `UI_Lilac_CharacterIcons.PsychoIcon`, and `UI_CharacterIcons.DLCIcon` fallback) are
/// **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseMenuSwfBundle {
    /// Main converted `UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf` uncompressed `FWS` bytes.
    pub pause_swf: Vec<u8>,
    /// Virtual URL / relative path -> standard uncompressed `FWS` bytes (including
    /// `UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf`,
    /// `SharedWillowFrontEnd/SharedWillowFrontEnd.swf`,
    /// `SharedWillowComponents/SharedWillowComponents.swf`,
    /// `SharedComponents/ConsoleComponents.swf`, `gfxfontlib.swf`, per-folder `gfxfontlib.swf`
    /// aliases, and Vault Hunter `playerList` class icons:
    /// `UI_CharacterIcons/{SirenIcon,SoldierIcon,GunzerkerIcon,AssassinIcon,DLCIcon}.swf`,
    /// `UI_Tulip_CharacterIcons/MechromancerIcon.swf`,
    /// `UI_Lilac_CharacterIcons/PsychoIcon.swf`, plus `/ package/...` aliases).
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion metadata in conversion order.
    pub movies: Vec<ConvertedMovieMeta>,
}

impl PauseMenuSwfBundle {
    /// Constructs a [`PauseMenuSwfBundle`] from pre-built SWF bytes, virtual asset table, and metadata.
    pub fn from_parts(
        pause_swf: Vec<u8>,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        movies: Vec<ConvertedMovieMeta>,
    ) -> Self {
        Self {
            pause_swf,
            virtual_assets,
            movies,
        }
    }

    /// Resolves a virtual URL or relative path (normalizing `\` -> `/` and stripping leading `./`
    /// or `../` prefixes when matching a bundled asset).
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

/// Complete converted Borderlands 2 Fast Travel Station Flash movie bundle
/// (`UI_FastTravelStation.FastTravelStation` + shared font and component libraries) ready for
/// in-memory Ruffle 0.7.1 playback.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane P1-FAST-TRAVEL-STATION-AND-MENU.
///
/// **Status (AGENTS.md rule 7):** All Scaleform conversion rules and single-frame library import
/// deferral are **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelSwfBundle {
    /// Main converted `UI_FastTravelStation/FastTravelStation.swf` uncompressed `FWS` bytes.
    pub fast_travel_swf: Vec<u8>,
    /// Virtual URL / relative path -> standard uncompressed `FWS` bytes (including
    /// `UI_FastTravelStation/FastTravelStation.swf`,
    /// `SharedWillowComponents/SharedWillowComponents.swf`,
    /// `SharedComponents/ConsoleComponents.swf`, `gfxfontlib.swf`, and per-folder `gfxfontlib.swf`
    /// aliases).
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion metadata in conversion order.
    pub movies: Vec<ConvertedMovieMeta>,
}

impl FastTravelSwfBundle {
    /// Constructs a [`FastTravelSwfBundle`] from pre-built SWF bytes, virtual asset table, and metadata.
    pub fn from_parts(
        fast_travel_swf: Vec<u8>,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        movies: Vec<ConvertedMovieMeta>,
    ) -> Self {
        Self {
            fast_travel_swf,
            virtual_assets,
            movies,
        }
    }

    /// Resolves a virtual URL or relative path (normalizing `\` -> `/` and stripping leading `./`
    /// or `../` prefixes when matching a bundled asset).
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

/// Complete converted Borderlands 2 Weapon Scope Flash movie bundle (`UI_Scopes.Scopes` +
/// shared font library `gfxfontlib.swf`) ready for in-memory Ruffle 0.7.1 playback.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (`lane/wf1-native-scopes-and-ads-parity`).
///
/// Observed in `Startup.upk` (`UI_Scopes.Scopes`, referenced by `UI_Scopes.Scopes_Definition` /
/// `WillowGame.WeaponScopeGFxMovie`):
/// - Self-contained `1280x720` (24 fps, 18 frames) Scaleform `CFX` movie with 6 `Texture2D`
///   exports (`Scopes_I7`, `Scopes_I9C`, `Scopes_I27D`, `Scopes_I283`, `Scopes_I294`,
///   `Scopes_I298`), 2 packed atlases + 4 standalone external images, 14 `DefineSubImage` crops,
///   and 136 modular scope-part `ExportAssets` symbols (`housing*`, `stock*`, `grip*`,
///   `crosshairs*`, `collateral*`).
/// - Stock `UI_Scopes.Scopes` has no `ImportAssets` tags; `gfxfontlib.swf` and
///   `UI_Scopes/gfxfontlib.swf` are bundled alongside `UI_Scopes/Scopes.swf` for uniform
///   virtual-asset resolution.
///
/// **Status (AGENTS.md rule 7):** All Scaleform conversion rules and optional single-frame
/// library import deferral are **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeSwfBundle {
    /// Main converted `UI_Scopes/Scopes.swf` uncompressed `FWS` bytes.
    pub scope_swf: Vec<u8>,
    /// Virtual URL / relative path -> standard uncompressed `FWS` bytes (including
    /// `UI_Scopes/Scopes.swf`, `gfxfontlib.swf`, and `UI_Scopes/gfxfontlib.swf`).
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    /// Per-movie conversion metadata in conversion order.
    pub movies: Vec<ConvertedMovieMeta>,
}

impl ScopeSwfBundle {
    /// Constructs a [`ScopeSwfBundle`] from pre-built SWF bytes, virtual asset table, and metadata.
    pub fn from_parts(
        scope_swf: Vec<u8>,
        virtual_assets: BTreeMap<String, Vec<u8>>,
        movies: Vec<ConvertedMovieMeta>,
    ) -> Self {
        Self {
            scope_swf,
            virtual_assets,
            movies,
        }
    }

    /// Resolves a virtual URL or relative path (normalizing `\` -> `/` and stripping leading `./`
    /// or `../` prefixes when matching a bundled asset).
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

// ------------------------------------------------------------------------------------------------ 0. Bounded caches & fingerprinting

/// Fast deterministic 128-bit content digest (two independent 64-bit mixing lanes) used to key
/// process-wide SWF extraction and conversion caches without external dependencies.
struct Hash128 {
    h1: u64,
    h2: u64,
}

impl Hash128 {
    const fn new() -> Self {
        Self {
            h1: 0xcbf2_9ce4_8422_2325,
            h2: 0x8422_2325_cbf2_9ce4,
        }
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.h1 = (self.h1 ^ v).wrapping_mul(0x0000_0100_0000_01b3);
        self.h2 = (self.h2 ^ v.rotate_left(29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.h2 ^= self.h2 >> 31;
    }

    #[inline]
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        self.write_usize(bytes.len());
        let chunks = bytes.chunks_exact(8);
        let rem = chunks.remainder();
        for c in chunks {
            let word = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
            self.write_u64(word);
        }
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.write_u64(u64::from_le_bytes(tail));
        }
    }

    #[inline]
    fn finish(mut self) -> (u64, u64) {
        self.h1 ^= self.h1 >> 33;
        self.h1 = self.h1.wrapping_mul(0xff51_afd7_ed55_8ccd);
        self.h1 ^= self.h1 >> 33;
        self.h2 ^= self.h2 >> 30;
        self.h2 = self.h2.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        self.h2 ^= self.h2 >> 27;
        (self.h1, self.h2)
    }
}

fn hash128_bytes(bytes: &[u8]) -> (u64, u64) {
    let mut h = Hash128::new();
    h.write_bytes(bytes);
    h.finish()
}

fn parallel_worker_count(work_items: usize) -> usize {
    if work_items < PARALLEL_IMAGE_THRESHOLD {
        return 1;
    }
    let avail = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    avail.min(work_items).min(MAX_PARALLEL_IMAGE_WORKERS)
}

fn normalize_path_key(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Content-verified package identity key. Ensures distinct synthetic `Package` values (even with
/// empty `source`, identical `name`, identical `data.len()`, or reused heap/stack addresses) never
/// collide in process-wide caches.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PackageFingerprint {
    source: PathBuf,
    name: String,
    version: u16,
    licensee: u16,
    data_len: usize,
    names_len: usize,
    imports_len: usize,
    exports_len: usize,
    digest_hi: u64,
    digest_lo: u64,
}

fn package_fingerprint(package: &Package) -> PackageFingerprint {
    let mut h = Hash128::new();
    h.write_u64(u64::from(package.version));
    h.write_u64(u64::from(package.licensee));
    h.write_bytes(package.name.as_bytes());
    h.write_usize(package.data.len());
    h.write_usize(package.names.len());
    h.write_usize(package.imports.len());
    h.write_usize(package.exports.len());

    for imp in &package.imports {
        h.write_u64(imp.outer as i64 as u64);
        h.write_bytes(imp.class_name.as_bytes());
        h.write_bytes(imp.name.as_bytes());
    }

    for exp in &package.exports {
        h.write_u64(((exp.class as u64) << 32) | (exp.outer as u32 as u64));
        h.write_u64(((exp.offset as u64) << 32) | (exp.size as u32 as u64));
        h.write_bytes(exp.name.as_bytes());
    }

    // Hash full decoded bytes for small/synthetic packages (<= 32 KiB); for large disk packages
    // hash head, middle, and tail windows (export-level caches also hash full export payload slices).
    const FULL_HASH_LIMIT: usize = 32 * 1024;
    const SAMPLE_WINDOW: usize = 4 * 1024;
    if package.data.len() <= FULL_HASH_LIMIT {
        h.write_bytes(&package.data);
    } else {
        let len = package.data.len();
        let mid = (len / 2).saturating_sub(SAMPLE_WINDOW / 2);
        h.write_bytes(&package.data[..SAMPLE_WINDOW]);
        h.write_bytes(&package.data[mid..mid + SAMPLE_WINDOW]);
        h.write_bytes(&package.data[len - SAMPLE_WINDOW..]);
    }

    let (digest_hi, digest_lo) = h.finish();
    PackageFingerprint {
        source: package.source.clone(),
        name: package.name.clone(),
        version: package.version,
        licensee: package.licensee,
        data_len: package.data.len(),
        names_len: package.names.len(),
        imports_len: package.imports.len(),
        exports_len: package.exports.len(),
        digest_hi,
        digest_lo,
    }
}

fn export_payload_slice(package: &Package, export_index: i32) -> Option<&[u8]> {
    if export_index <= 0 {
        return None;
    }
    let obj = package.object(export_index).ok()?;
    let start = usize::try_from(obj.offset).ok()?;
    let size = usize::try_from(obj.size).ok()?;
    let end = start.checked_add(size)?;
    package.data.get(start..end)
}

fn textures_payload_digest(package: &Package, texture_exports: &[i32]) -> Option<(u64, u64)> {
    let mut h = Hash128::new();
    h.write_usize(texture_exports.len());
    for &tex_idx in texture_exports {
        h.write_u64(tex_idx as i64 as u64);
        let obj = package.object(tex_idx).ok()?;
        h.write_bytes(obj.name.as_bytes());
        let slice = export_payload_slice(package, tex_idx)?;
        h.write_bytes(slice);
    }
    Some(h.finish())
}

fn localization_digest(table: &BTreeMap<String, String>) -> (usize, u64, u64) {
    let mut h = Hash128::new();
    h.write_usize(table.len());
    for (k, v) in table {
        h.write_bytes(k.as_bytes());
        h.write_bytes(v.as_bytes());
    }
    let (hi, lo) = h.finish();
    (table.len(), hi, lo)
}

fn font_libraries_digest(
    libs: &BTreeMap<String, BTreeMap<String, Vec<u8>>>,
) -> (usize, u64, u64) {
    let mut h = Hash128::new();
    h.write_usize(libs.len());
    for (lib_name, fonts) in libs {
        h.write_bytes(lib_name.as_bytes());
        h.write_usize(fonts.len());
        for (font_name, body) in fonts {
            h.write_bytes(font_name.as_bytes());
            h.write_bytes(body);
        }
    }
    let (hi, lo) = h.finish();
    (libs.len(), hi, lo)
}

// ------------------------------------------------------------------------------------------------ 0b. Versioned checksummed on-disk binary SWF cache

/// On-disk source file identity stamp recorded inside every [`SwfDiskCacheKey`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct DiskSourceStamp {
    normalized_path: String,
    present: bool,
    file_len: u64,
    modified_nanos: Option<u128>,
}

/// Complete invalidation key stored inside each versioned `.owswf` cache entry and verified
/// for exact equality before returning cached SWF payloads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SwfDiskCacheKey {
    format_version: u32,
    movie_export_path: String,
    sources: Vec<DiskSourceStamp>,
    extra_digest: (u64, u64),
}

struct CachedBundleData {
    main_swf: Vec<u8>,
    virtual_assets: BTreeMap<String, Vec<u8>>,
    reports: Vec<MovieConvertSummary>,
    deferred_inventory_imports: usize,
}

fn is_env_truthy(val: Option<&OsStr>) -> bool {
    let Some(s) = val.and_then(OsStr::to_str) else {
        return false;
    };
    let trimmed = s.trim();
    trimmed == "1"
        || trimmed.eq_ignore_ascii_case("true")
        || trimmed.eq_ignore_ascii_case("yes")
        || trimmed.eq_ignore_ascii_case("on")
}

fn is_disk_cache_disabled_by_env() -> bool {
    let val = std::env::var_os(SWF_DISK_CACHE_ENV_DISABLE);
    is_env_truthy(val.as_deref())
}

fn find_repo_root_from(start: &Path) -> Option<PathBuf> {
    let mut cur = if start.is_file() {
        start.parent()
    } else {
        Some(start)
    };
    while let Some(dir) = cur {
        if dir.join("Cargo.toml").is_file() && dir.join("crates").is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

fn resolve_swf_disk_cache_dir_from_env(
    env_cache_dir: Option<&OsStr>,
    env_disable: Option<&OsStr>,
    is_test: bool,
) -> Option<PathBuf> {
    if is_env_truthy(env_disable) {
        return None;
    }
    if is_test {
        return None;
    }
    if let Some(raw) = env_cache_dir {
        let trimmed = raw.to_string_lossy();
        if !trimmed.trim().is_empty() {
            let base = PathBuf::from(raw);
            if base
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|n| n.eq_ignore_ascii_case(SWF_DISK_CACHE_SUBDIR))
            {
                return Some(base);
            }
            return Some(base.join(SWF_DISK_CACHE_SUBDIR));
        }
    }
    let repo_root = std::env::current_dir()
        .ok()
        .and_then(|d| find_repo_root_from(&d))
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| find_repo_root_from(&exe))
        });
    if let Some(root) = repo_root {
        return Some(root.join("local").join("cache").join(SWF_DISK_CACHE_SUBDIR));
    }
    std::env::current_dir()
        .ok()
        .map(|d| d.join("local").join("cache").join(SWF_DISK_CACHE_SUBDIR))
}

/// Resolves the default on-disk SWF cache directory (`OPENWILLOW_CACHE_DIR/swf_v1` or
/// `<repo_root>/local/cache/swf_v1`).
///
/// Returns `None` under `#[cfg(test)]` (so unit tests stay isolated unless given an explicit
/// `cache_dir`) or whenever `OPENWILLOW_DISABLE_DISK_CACHE=1`.
pub fn default_swf_disk_cache_dir() -> Option<PathBuf> {
    let env_cache_dir = std::env::var_os(SWF_DISK_CACHE_ENV_DIR);
    let env_disable = std::env::var_os(SWF_DISK_CACHE_ENV_DISABLE);
    resolve_swf_disk_cache_dir_from_env(
        env_cache_dir.as_deref(),
        env_disable.as_deref(),
        cfg!(test),
    )
}

fn normalized_path_string(path: &Path) -> String {
    normalize_path_key(path).to_string_lossy().into_owned()
}

fn stamp_required_file(path: &Path) -> Option<DiskSourceStamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    Some(DiskSourceStamp {
        normalized_path: normalized_path_string(path),
        present: true,
        file_len: meta.len(),
        modified_nanos,
    })
}

fn stamp_optional_file(slot_label: &str, found_path: Option<&Path>) -> DiskSourceStamp {
    if let Some(path) = found_path
        && let Some(stamp) = stamp_required_file(path)
    {
        return stamp;
    }
    DiskSourceStamp {
        normalized_path: format!("absent:{slot_label}"),
        present: false,
        file_len: 0,
        modified_nanos: None,
    }
}

fn probe_optional_dlc_package_fast(cooked: &Path, hints: &[&str]) -> Option<PathBuf> {
    for hint in hints {
        let direct = cooked.join(hint);
        if direct.is_file() {
            return Some(direct);
        }
        #[cfg(not(windows))]
        {
            let lower = cooked.join(hint.to_ascii_lowercase());
            if lower.is_file() {
                return Some(lower);
            }
        }
    }
    let mut ancestor = cooked.parent();
    for _ in 0..3 {
        let Some(dir) = ancestor else {
            break;
        };
        for hint in hints {
            if hint.contains('/') {
                let candidate = dir.join(hint);
                if candidate.is_file() {
                    return Some(candidate);
                }
                #[cfg(not(windows))]
                {
                    let lower = dir.join(hint.to_ascii_lowercase());
                    if lower.is_file() {
                        return Some(lower);
                    }
                }
            }
        }
        ancestor = dir.parent();
    }
    let dlc_roots = install::dlc_content_roots(cooked);
    for dlc_root in &dlc_roots {
        for hint in hints {
            let file_name = hint.rsplit('/').next().unwrap_or(hint);
            let direct = dlc_root.join(file_name);
            if direct.is_file() {
                return Some(direct);
            }
            if let Ok(Some(found)) = install::resolve_child(dlc_root, file_name)
                && found.is_file()
            {
                return Some(found);
            }
        }
    }
    #[cfg(not(windows))]
    {
        return resolve_optional_dlc_package(cooked, hints);
    }
    #[cfg(windows)]
    None
}

fn append_known_tfc_stamps(cooked: &Path, out: &mut Vec<DiskSourceStamp>) {
    for name in KNOWN_TFC_NAMES {
        let direct = cooked.join(name);
        if direct.is_file() {
            if let Some(st) = stamp_required_file(&direct) {
                out.push(st);
                continue;
            }
        }
        #[cfg(not(windows))]
        {
            let lower = cooked.join(name.to_ascii_lowercase());
            if lower.is_file()
                && let Some(st) = stamp_required_file(&lower)
            {
                out.push(st);
                continue;
            }
        }
        out.push(stamp_optional_file(name, None));
    }
}

fn append_localization_stamps(
    cooked: &Path,
    loc_dir: Option<&Path>,
    out: &mut Vec<DiskSourceStamp>,
) -> Option<String> {
    let resolved_dir: Option<PathBuf> = match loc_dir {
        Some(dir) => {
            if !dir.is_dir() {
                return None;
            }
            Some(dir.to_path_buf())
        }
        None => cooked
            .parent()
            .and_then(|parent| install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir()),
    };

    let Some(dir) = resolved_dir else {
        out.push(stamp_optional_file("loc_dir", None));
        return Some("none".to_string());
    };
    let dir_norm = normalized_path_string(&dir);
    let entries = std::fs::read_dir(&dir).ok()?;
    let mut loc_files: Vec<(String, DiskSourceStamp)> = Vec::new();
    for entry in entries {
        let entry = entry.ok()?;
        let name_os = entry.file_name();
        let Some(name_str) = name_os.to_str() else {
            continue;
        };
        if !name_str
            .rsplit('.')
            .next()
            .is_some_and(|e| e.eq_ignore_ascii_case("int"))
        {
            continue;
        }
        let meta = entry.metadata().ok()?;
        if !meta.is_file() {
            continue;
        }
        let modified_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos());
        let lower_name = name_str.to_ascii_lowercase();
        let norm_path = format!("{dir_norm}/{lower_name}");
        loc_files.push((
            lower_name,
            DiskSourceStamp {
                normalized_path: norm_path,
                present: true,
                file_len: meta.len(),
                modified_nanos,
            },
        ));
    }
    loc_files.sort_by(|(an, _), (bn, _)| {
        let ap = an.starts_with("patched");
        let bp = bn.starts_with("patched");
        ap.cmp(&bp).then_with(|| an.cmp(bn))
    });
    if out.len().saturating_add(loc_files.len()) > MAX_SWF_DISK_CACHE_SOURCES {
        return None;
    }
    for (_, stamp) in loc_files {
        out.push(stamp);
    }
    Some(dir_norm)
}

fn cache_file_path(
    cache_dir: &Path,
    entry_kind: u8,
    slot_tag: &str,
    movie_export_path: &str,
    stable_paths: &[&str],
) -> PathBuf {
    let mut h = Hash128::new();
    h.write_u64(u64::from(entry_kind));
    h.write_u64(u64::from(SWF_DISK_CACHE_FORMAT_VERSION));
    h.write_bytes(movie_export_path.as_bytes());
    h.write_usize(stable_paths.len());
    for p in stable_paths {
        h.write_bytes(p.as_bytes());
    }
    let (hi, lo) = h.finish();
    cache_dir.join(format!("{slot_tag}_{hi:016x}{lo:016x}.owswf"))
}

struct CacheBinWriter {
    buf: Vec<u8>,
}

impl CacheBinWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u128(&mut self, v: u128) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_str(&mut self, s: &str) -> bool {
        let Ok(len) = u32::try_from(s.len()) else {
            return false;
        };
        if s.len() > MAX_SWF_DISK_CACHE_STRING_BYTES {
            return false;
        }
        self.write_u32(len);
        self.buf.extend_from_slice(s.as_bytes());
        true
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> bool {
        let Ok(len) = u32::try_from(bytes.len()) else {
            return false;
        };
        if bytes.len() > MAX_DECOMPRESSED_SWF_BYTES {
            return false;
        }
        self.write_u32(len);
        self.buf.extend_from_slice(bytes);
        true
    }
}

struct CacheBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> CacheBinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_exact(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.data.len() {
            return None;
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        Some(self.read_exact(1)?[0])
    }

    fn read_bool(&mut self) -> Option<bool> {
        match self.read_u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn read_u16(&mut self) -> Option<u16> {
        let b = self.read_exact(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let b = self.read_exact(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> Option<u64> {
        let b = self.read_exact(8)?;
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_u128(&mut self) -> Option<u128> {
        let b = self.read_exact(16)?;
        let mut arr = [0u8; 16];
        arr.copy_from_slice(b);
        Some(u128::from_le_bytes(arr))
    }

    fn read_usize_u32_capped(&mut self, max_count: usize, min_elem_bytes: usize) -> Option<usize> {
        let count = usize::try_from(self.read_u32()?).ok()?;
        if count > max_count {
            return None;
        }
        let needed = count.checked_mul(min_elem_bytes)?;
        if needed > self.remaining() {
            return None;
        }
        Some(count)
    }

    fn read_str(&mut self) -> Option<String> {
        let len = self.read_usize_u32_capped(MAX_SWF_DISK_CACHE_STRING_BYTES, 1)?;
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_string)
    }

    fn read_bytes(&mut self, max_bytes: usize) -> Option<Vec<u8>> {
        let len = self.read_usize_u32_capped(max_bytes, 1)?;
        Some(self.read_exact(len)?.to_vec())
    }
}

fn write_cache_key(w: &mut CacheBinWriter, key: &SwfDiskCacheKey) -> bool {
    if key.sources.len() > MAX_SWF_DISK_CACHE_SOURCES {
        return false;
    }
    w.write_u32(key.format_version);
    if !w.write_str(&key.movie_export_path) {
        return false;
    }
    w.write_u64(key.extra_digest.0);
    w.write_u64(key.extra_digest.1);
    let Ok(src_count) = u32::try_from(key.sources.len()) else {
        return false;
    };
    w.write_u32(src_count);
    for s in &key.sources {
        if !w.write_str(&s.normalized_path) {
            return false;
        }
        w.write_bool(s.present);
        w.write_u64(s.file_len);
        match s.modified_nanos {
            Some(ns) => {
                w.write_bool(true);
                w.write_u128(ns);
            }
            None => {
                w.write_bool(false);
                w.write_u128(0);
            }
        }
    }
    true
}

fn read_cache_key(r: &mut CacheBinReader<'_>) -> Option<SwfDiskCacheKey> {
    let format_version = r.read_u32()?;
    let movie_export_path = r.read_str()?;
    let extra_hi = r.read_u64()?;
    let extra_lo = r.read_u64()?;
    let src_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_SOURCES, 30)?;
    let mut sources = Vec::with_capacity(src_count);
    for _ in 0..src_count {
        let normalized_path = r.read_str()?;
        let present = r.read_bool()?;
        let file_len = r.read_u64()?;
        let has_mtime = r.read_bool()?;
        let raw_mtime = r.read_u128()?;
        let modified_nanos = if has_mtime { Some(raw_mtime) } else { None };
        sources.push(DiskSourceStamp {
            normalized_path,
            present,
            file_len,
            modified_nanos,
        });
    }
    Some(SwfDiskCacheKey {
        format_version,
        movie_export_path,
        sources,
        extra_digest: (extra_hi, extra_lo),
    })
}

fn write_convert_report(w: &mut CacheBinWriter, report: &ConvertReport) -> bool {
    if report.external_images.len() > MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT
        || report.fonts.len() > MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT
        || report.inlined_fonts.len() > MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT
        || report.dropped_scaleform_tags.len() > MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT
    {
        return false;
    }
    w.write_u8(report.swf_version);
    w.write_u64(report.output_bytes as u64);
    w.write_u32(report.external_images.len() as u32);
    for img in &report.external_images {
        w.write_u32(img.character_id);
        w.write_bool(img.is_atlas);
        match img.atlas_index {
            Some(idx) => {
                w.write_bool(true);
                w.write_u16(idx);
            }
            None => {
                w.write_bool(false);
                w.write_u16(0);
            }
        }
        w.write_u16(img.width);
        w.write_u16(img.height);
        if !w.write_str(&img.export_name) || !w.write_str(&img.file_name) {
            return false;
        }
        w.write_bool(img.found);
    }
    w.write_u64(report.sub_images as u64);
    w.write_u32(report.fonts.len() as u32);
    for font in &report.fonts {
        if font.skipped_glyphs.len() > MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT
            || font.exported_aliases.len() > MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT
        {
            return false;
        }
        w.write_u16(font.font_id);
        if !w.write_str(&font.name) {
            return false;
        }
        w.write_u64(font.glyph_count as u64);
        w.write_u32(font.skipped_glyphs.len() as u32);
        for &cp in &font.skipped_glyphs {
            w.write_u16(cp);
        }
        w.write_u32(font.exported_aliases.len() as u32);
        for alias in &font.exported_aliases {
            if !w.write_str(alias) {
                return false;
            }
        }
    }
    w.write_u32(report.inlined_fonts.len() as u32);
    for inl in &report.inlined_fonts {
        w.write_u16(inl.character_id);
        if !w.write_str(&inl.name) || !w.write_str(&inl.from_url) {
            return false;
        }
    }
    w.write_u64(report.localization.translated as u64);
    w.write_u64(report.localization.untranslated as u64);
    w.write_u64(report.localization.script_skipped as u64);
    w.write_u32(report.dropped_scaleform_tags.len() as u32);
    for (&tag_code, &count) in &report.dropped_scaleform_tags {
        w.write_u16(tag_code);
        w.write_u64(count as u64);
    }
    true
}

fn read_convert_report(r: &mut CacheBinReader<'_>) -> Option<ConvertReport> {
    let swf_version = r.read_u8()?;
    let output_bytes = usize::try_from(r.read_u64()?).ok()?;
    let ext_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT, 21)?;
    let mut external_images = Vec::with_capacity(ext_count);
    for _ in 0..ext_count {
        let character_id = r.read_u32()?;
        let is_atlas = r.read_bool()?;
        let has_atlas = r.read_bool()?;
        let raw_atlas = r.read_u16()?;
        let atlas_index = if has_atlas { Some(raw_atlas) } else { None };
        let width = r.read_u16()?;
        let height = r.read_u16()?;
        let export_name = r.read_str()?;
        let file_name = r.read_str()?;
        let found = r.read_bool()?;
        external_images.push(ExternalImageReport {
            character_id,
            is_atlas,
            atlas_index,
            width,
            height,
            export_name,
            file_name,
            found,
        });
    }
    let sub_images = usize::try_from(r.read_u64()?).ok()?;
    let font_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT, 22)?;
    let mut fonts = Vec::with_capacity(font_count);
    for _ in 0..font_count {
        let font_id = r.read_u16()?;
        let name = r.read_str()?;
        let glyph_count = usize::try_from(r.read_u64()?).ok()?;
        let skip_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT, 2)?;
        let mut skipped_glyphs = Vec::with_capacity(skip_count);
        for _ in 0..skip_count {
            skipped_glyphs.push(r.read_u16()?);
        }
        let alias_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT, 4)?;
        let mut exported_aliases = Vec::with_capacity(alias_count);
        for _ in 0..alias_count {
            exported_aliases.push(r.read_str()?);
        }
        fonts.push(ConvertedFontReport {
            font_id,
            name,
            glyph_count,
            skipped_glyphs,
            exported_aliases,
        });
    }
    let inlined_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT, 10)?;
    let mut inlined_fonts = Vec::with_capacity(inlined_count);
    for _ in 0..inlined_count {
        let character_id = r.read_u16()?;
        let name = r.read_str()?;
        let from_url = r.read_str()?;
        inlined_fonts.push(InlinedFontReport {
            character_id,
            name,
            from_url,
        });
    }
    let localization = LocalizationCounts {
        translated: usize::try_from(r.read_u64()?).ok()?,
        untranslated: usize::try_from(r.read_u64()?).ok()?,
        script_skipped: usize::try_from(r.read_u64()?).ok()?,
    };
    let dropped_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_ITEMS_PER_REPORT, 10)?;
    let mut dropped_scaleform_tags = BTreeMap::new();
    for _ in 0..dropped_count {
        let tag_code = r.read_u16()?;
        let count = usize::try_from(r.read_u64()?).ok()?;
        dropped_scaleform_tags.insert(tag_code, count);
    }
    Some(ConvertReport {
        swf_version,
        output_bytes,
        external_images,
        sub_images,
        fonts,
        inlined_fonts,
        localization,
        dropped_scaleform_tags,
    })
}

fn frame_and_write_cache_atomic(
    cache_dir: &Path,
    final_path: &Path,
    entry_kind: u8,
    payload: &[u8],
) -> bool {
    let total_len = SWF_DISK_CACHE_HEADER_BYTES as u64 + payload.len() as u64;
    if total_len > MAX_SWF_DISK_CACHE_FILE_BYTES {
        return false;
    }
    if std::fs::create_dir_all(cache_dir).is_err() {
        return false;
    }
    let mut header = [0u8; SWF_DISK_CACHE_HEADER_BYTES];
    header[0..8].copy_from_slice(&SWF_DISK_CACHE_MAGIC);
    header[8..12].copy_from_slice(&SWF_DISK_CACHE_FORMAT_VERSION.to_le_bytes());
    header[12] = entry_kind;
    header[13] = 0; // flags
    header[14..16].copy_from_slice(&0u16.to_le_bytes());
    header[16..24].copy_from_slice(&(payload.len() as u64).to_le_bytes());

    let mut hasher = Hash128::new();
    hasher.write_bytes(&header[0..24]);
    hasher.write_bytes(payload);
    let (chk_hi, chk_lo) = hasher.finish();
    header[24..32].copy_from_slice(&chk_hi.to_le_bytes());
    header[32..40].copy_from_slice(&chk_lo.to_le_bytes());

    let seq = DISK_CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let stem = final_path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("entry.owswf");
    let tmp_path = cache_dir.join(format!("{stem}.{pid}.{seq}.tmp"));

    let write_ok = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(&header)?;
        f.write_all(payload)?;
        f.flush()?;
        Ok(())
    })()
    .is_ok();
    if !write_ok {
        let _ = std::fs::remove_file(&tmp_path);
        return false;
    }
    if std::fs::rename(&tmp_path, final_path).is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return false;
    }
    true
}

fn read_and_verify_cache_file(path: &Path, expected_kind: u8) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    if file_len < SWF_DISK_CACHE_HEADER_BYTES as u64 || file_len > MAX_SWF_DISK_CACHE_FILE_BYTES {
        return None;
    }
    let raw = std::fs::read(path).ok()?;
    if raw.len() != file_len as usize || raw.len() < SWF_DISK_CACHE_HEADER_BYTES {
        return None;
    }
    if raw[0..8] != SWF_DISK_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
    if version != SWF_DISK_CACHE_FORMAT_VERSION {
        return None;
    }
    if raw[12] != expected_kind || raw[13] != 0 || raw[14] != 0 || raw[15] != 0 {
        return None;
    }
    let payload_len = u64::from_le_bytes([
        raw[16], raw[17], raw[18], raw[19], raw[20], raw[21], raw[22], raw[23],
    ]);
    let expected_total = (SWF_DISK_CACHE_HEADER_BYTES as u64).checked_add(payload_len)?;
    if expected_total != raw.len() as u64 {
        return None;
    }
    let stored_hi = u64::from_le_bytes([
        raw[24], raw[25], raw[26], raw[27], raw[28], raw[29], raw[30], raw[31],
    ]);
    let stored_lo = u64::from_le_bytes([
        raw[32], raw[33], raw[34], raw[35], raw[36], raw[37], raw[38], raw[39],
    ]);
    let payload = &raw[SWF_DISK_CACHE_HEADER_BYTES..];
    let mut hasher = Hash128::new();
    hasher.write_bytes(&raw[0..24]);
    hasher.write_bytes(payload);
    let (actual_hi, actual_lo) = hasher.finish();
    if actual_hi != stored_hi || actual_lo != stored_lo {
        return None;
    }
    Some(payload.to_vec())
}

fn write_cached_bundle(
    cache_dir: &Path,
    entry_kind: u8,
    slot_tag: &str,
    stable_paths: &[&str],
    key: &SwfDiskCacheKey,
    main_swf: &[u8],
    virtual_assets: &BTreeMap<String, Vec<u8>>,
    reports: &[MovieConvertSummary],
    deferred_inventory_imports: usize,
) -> bool {
    if virtual_assets.len() > MAX_SWF_DISK_CACHE_VIRTUAL_ASSETS
        || reports.len() > MAX_SWF_DISK_CACHE_REPORTS
    {
        return false;
    }
    fn intern_blob<'a>(
        blobs: &mut Vec<&'a [u8]>,
        blob_lookup: &mut BTreeMap<(usize, u64, u64), Vec<u32>>,
        slice: &'a [u8],
    ) -> Option<u32> {
        let (hi, lo) = hash128_bytes(slice);
        let bucket = blob_lookup.entry((slice.len(), hi, lo)).or_default();
        for &idx in bucket.iter() {
            if blobs[idx as usize] == slice {
                return Some(idx);
            }
        }
        if blobs.len() >= MAX_SWF_DISK_CACHE_BLOBS {
            return None;
        }
        let idx = u32::try_from(blobs.len()).ok()?;
        blobs.push(slice);
        bucket.push(idx);
        Some(idx)
    }

    // Deduplicate identical SWF byte slices (main_swf, per-folder gfxfontlib aliases,
    // `/ package/...` icon and ECHO portrait aliases) so disk cache files stay compact and fast.
    let mut blobs: Vec<&[u8]> = Vec::new();
    let mut blob_lookup: BTreeMap<(usize, u64, u64), Vec<u32>> = BTreeMap::new();

    let Some(main_idx) = intern_blob(&mut blobs, &mut blob_lookup, main_swf) else {
        return false;
    };
    let mut asset_refs: Vec<(&str, u32)> = Vec::with_capacity(virtual_assets.len());
    for (k, v) in virtual_assets {
        let Some(idx) = intern_blob(&mut blobs, &mut blob_lookup, v.as_slice()) else {
            return false;
        };
        asset_refs.push((k.as_str(), idx));
    }

    let est_blob_bytes: usize = blobs.iter().map(|b| 4 + b.len()).sum();
    let mut w = CacheBinWriter::with_capacity(est_blob_bytes + 4096);
    if !write_cache_key(&mut w, key) {
        return false;
    }
    w.write_u32(blobs.len() as u32);
    for blob in &blobs {
        if !w.write_bytes(blob) {
            return false;
        }
    }
    w.write_u32(main_idx);
    w.write_u32(asset_refs.len() as u32);
    for (k, idx) in asset_refs {
        if !w.write_str(k) {
            return false;
        }
        w.write_u32(idx);
    }
    w.write_u64(deferred_inventory_imports as u64);
    w.write_u32(reports.len() as u32);
    for summary in reports {
        if !w.write_str(&summary.virtual_path)
            || !w.write_str(&summary.export_path)
            || !w.write_str(&summary.source_package)
            || !write_convert_report(&mut w, &summary.report)
        {
            return false;
        }
    }

    let final_path = cache_file_path(
        cache_dir,
        entry_kind,
        slot_tag,
        &key.movie_export_path,
        stable_paths,
    );
    frame_and_write_cache_atomic(cache_dir, &final_path, entry_kind, &w.buf)
}

fn read_cached_bundle(
    cache_dir: &Path,
    entry_kind: u8,
    slot_tag: &str,
    stable_paths: &[&str],
    expected_key: &SwfDiskCacheKey,
) -> Option<CachedBundleData> {
    let final_path = cache_file_path(
        cache_dir,
        entry_kind,
        slot_tag,
        &expected_key.movie_export_path,
        stable_paths,
    );
    let payload = read_and_verify_cache_file(&final_path, entry_kind)?;
    let mut r = CacheBinReader::new(&payload);
    let stored_key = read_cache_key(&mut r)?;
    if stored_key != *expected_key {
        return None;
    }
    let blob_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_BLOBS, 4)?;
    let mut blobs = Vec::with_capacity(blob_count);
    for _ in 0..blob_count {
        blobs.push(r.read_bytes(MAX_DECOMPRESSED_SWF_BYTES)?);
    }
    let main_idx = usize::try_from(r.read_u32()?).ok()?;
    let main_swf = blobs.get(main_idx)?.clone();

    let asset_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_VIRTUAL_ASSETS, 8)?;
    let mut virtual_assets = BTreeMap::new();
    for _ in 0..asset_count {
        let key = r.read_str()?;
        let idx = usize::try_from(r.read_u32()?).ok()?;
        let bytes = blobs.get(idx)?.clone();
        virtual_assets.insert(key, bytes);
    }
    let deferred_inventory_imports = usize::try_from(r.read_u64()?).ok()?;
    let report_count = r.read_usize_u32_capped(MAX_SWF_DISK_CACHE_REPORTS, 16)?;
    let mut reports = Vec::with_capacity(report_count);
    for _ in 0..report_count {
        let virtual_path = r.read_str()?;
        let export_path = r.read_str()?;
        let source_package = r.read_str()?;
        let report = read_convert_report(&mut r)?;
        reports.push(MovieConvertSummary {
            virtual_path,
            export_path,
            source_package,
            report,
        });
    }
    if r.remaining() != 0 {
        return None;
    }
    Some(CachedBundleData {
        main_swf,
        virtual_assets,
        reports,
        deferred_inventory_imports,
    })
}

fn write_cached_single_movie(
    cache_dir: &Path,
    stable_paths: &[&str],
    key: &SwfDiskCacheKey,
    converted: &ConvertedSwf,
) -> bool {
    let mut w = CacheBinWriter::with_capacity(converted.bytes.len() + 1024);
    if !write_cache_key(&mut w, key) {
        return false;
    }
    if !w.write_bytes(&converted.bytes) {
        return false;
    }
    if !write_convert_report(&mut w, &converted.report) {
        return false;
    }
    let final_path = cache_file_path(
        cache_dir,
        CACHE_KIND_SINGLE_MOVIE,
        "movie",
        &key.movie_export_path,
        stable_paths,
    );
    frame_and_write_cache_atomic(cache_dir, &final_path, CACHE_KIND_SINGLE_MOVIE, &w.buf)
}

fn read_cached_single_movie(
    cache_dir: &Path,
    stable_paths: &[&str],
    expected_key: &SwfDiskCacheKey,
) -> Option<ConvertedSwf> {
    let final_path = cache_file_path(
        cache_dir,
        CACHE_KIND_SINGLE_MOVIE,
        "movie",
        &expected_key.movie_export_path,
        stable_paths,
    );
    let payload = read_and_verify_cache_file(&final_path, CACHE_KIND_SINGLE_MOVIE)?;
    let mut r = CacheBinReader::new(&payload);
    let stored_key = read_cache_key(&mut r)?;
    if stored_key != *expected_key {
        return None;
    }
    let bytes = r.read_bytes(MAX_DECOMPRESSED_SWF_BYTES)?;
    let report = read_convert_report(&mut r)?;
    if r.remaining() != 0 {
        return None;
    }
    Some(ConvertedSwf { bytes, report })
}

fn build_single_movie_disk_key(
    package: &Package,
    export_path: &str,
    tfc_root: &Path,
    loc_digest: Option<(usize, u64, u64)>,
    font_libs_digest: Option<(usize, u64, u64)>,
) -> Option<(SwfDiskCacheKey, Vec<String>)> {
    if package.source.as_os_str().is_empty() {
        return None;
    }
    let pkg_stamp = stamp_required_file(&package.source)?;
    let pkg_norm = pkg_stamp.normalized_path.clone();
    let tfc_norm = normalized_path_string(tfc_root);
    let mut sources = Vec::with_capacity(8);
    sources.push(pkg_stamp);
    append_known_tfc_stamps(tfc_root, &mut sources);

    let mut extra = Hash128::new();
    extra.write_bytes(tfc_norm.as_bytes());
    if let Some((n, hi, lo)) = loc_digest {
        extra.write_u64(1);
        extra.write_usize(n);
        extra.write_u64(hi);
        extra.write_u64(lo);
    } else {
        extra.write_u64(0);
    }
    if let Some((n, hi, lo)) = font_libs_digest {
        extra.write_u64(1);
        extra.write_usize(n);
        extra.write_u64(hi);
        extra.write_u64(lo);
    } else {
        extra.write_u64(0);
    }

    Some((
        SwfDiskCacheKey {
            format_version: SWF_DISK_CACHE_FORMAT_VERSION,
            movie_export_path: export_path.to_string(),
            sources,
            extra_digest: extra.finish(),
        },
        vec![pkg_norm, tfc_norm],
    ))
}

fn effective_disk_cache_dir(explicit: Option<&Path>) -> Option<&Path> {
    if is_disk_cache_disabled_by_env() {
        return None;
    }
    explicit
}

enum InFlightState<V> {
    Pending,
    Ready(Arc<V>),
    Retry,
}

struct InFlightSlot<V> {
    state: Mutex<InFlightState<V>>,
    condvar: Condvar,
}

impl<V> InFlightSlot<V> {
    fn new() -> Self {
        Self {
            state: Mutex::new(InFlightState::Pending),
            condvar: Condvar::new(),
        }
    }

    fn finish(&self, outcome: InFlightState<V>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *guard = outcome;
        self.condvar.notify_all();
    }

    fn wait(&self) -> Option<Arc<V>> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(*guard, InFlightState::Pending) {
            guard = self.condvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        match &*guard {
            InFlightState::Ready(val) => Some(Arc::clone(val)),
            InFlightState::Retry | InFlightState::Pending => None,
        }
    }
}

struct BoundedCacheEntry<V> {
    value: Arc<V>,
    bytes: usize,
    seq: u64,
}

struct BoundedCacheState<K, V> {
    entries: BTreeMap<K, BoundedCacheEntry<V>>,
    eviction_order: BTreeMap<u64, K>,
    total_bytes: usize,
    next_seq: u64,
    generation: u64,
}

impl<K, V> BoundedCacheState<K, V> {
    fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            eviction_order: BTreeMap::new(),
            total_bytes: 0,
            next_seq: 0,
            generation: 0,
        }
    }
}

enum CacheLookupAction<V> {
    Hit(Arc<V>),
    Wait(Arc<InFlightSlot<V>>),
    Lead {
        slot: Arc<InFlightSlot<V>>,
        generation: u64,
    },
}

/// Thread-safe bounded cache backed by `RwLock<BTreeMap<K, ...>>` with FIFO byte/count eviction
/// and concurrent in-flight coalescing. Cache hits take only a shared reader lock.
struct BoundedBTreeCache<K, V> {
    storage: RwLock<BoundedCacheState<K, V>>,
    in_flight: Mutex<BTreeMap<K, Arc<InFlightSlot<V>>>>,
    max_entries: usize,
    max_bytes: usize,
    #[cfg(test)]
    compute_count: AtomicUsize,
}

impl<K: Ord + Clone, V> BoundedBTreeCache<K, V> {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            storage: RwLock::new(BoundedCacheState::new()),
            in_flight: Mutex::new(BTreeMap::new()),
            max_entries: max_entries.max(1),
            max_bytes,
            #[cfg(test)]
            compute_count: AtomicUsize::new(0),
        }
    }

    fn get(&self, key: &K) -> Option<Arc<V>> {
        let state = self.storage.read().unwrap_or_else(|e| e.into_inner());
        state.entries.get(key).map(|e| Arc::clone(&e.value))
    }

    fn begin_lookup(&self, key: &K) -> CacheLookupAction<V> {
        // Lock order: `in_flight` -> `storage.read()`. Never inverted.
        let mut inflight = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = inflight.get(key) {
            return CacheLookupAction::Wait(Arc::clone(slot));
        }
        let generation = {
            let state = self.storage.read().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = state.entries.get(key) {
                return CacheLookupAction::Hit(Arc::clone(&entry.value));
            }
            state.generation
        };
        let slot = Arc::new(InFlightSlot::new());
        inflight.insert(key.clone(), Arc::clone(&slot));
        CacheLookupAction::Lead { slot, generation }
    }

    fn insert(&self, key: K, value: Arc<V>, bytes: usize, expected_generation: u64) {
        if bytes > self.max_bytes {
            return;
        }
        let mut state = self.storage.write().unwrap_or_else(|e| e.into_inner());
        if state.generation != expected_generation {
            return;
        }
        if let Some(prev) = state.entries.remove(&key) {
            state.eviction_order.remove(&prev.seq);
            state.total_bytes = state.total_bytes.saturating_sub(prev.bytes);
        }
        while state.entries.len() >= self.max_entries
            || (state.total_bytes.saturating_add(bytes) > self.max_bytes && !state.entries.is_empty())
        {
            let Some((_, oldest_key)) = state.eviction_order.pop_first() else {
                break;
            };
            if let Some(removed) = state.entries.remove(&oldest_key) {
                state.total_bytes = state.total_bytes.saturating_sub(removed.bytes);
            }
        }
        let seq = state.next_seq;
        state.next_seq = state.next_seq.wrapping_add(1);
        state.eviction_order.insert(seq, key.clone());
        state.entries.insert(key, BoundedCacheEntry { value, bytes, seq });
        state.total_bytes = state.total_bytes.saturating_add(bytes);
    }

    fn get_or_try_insert_with<E, F>(&self, key: K, mut compute: F) -> Result<Arc<V>, E>
    where
        F: FnMut() -> Result<(V, usize), E>,
    {
        if let Some(hit) = self.get(&key) {
            return Ok(hit);
        }
        const MAX_RETRIES: usize = 4;
        for _ in 0..MAX_RETRIES {
            match self.begin_lookup(&key) {
                CacheLookupAction::Hit(val) => return Ok(val),
                CacheLookupAction::Wait(slot) => {
                    if let Some(val) = slot.wait() {
                        return Ok(val);
                    }
                }
                CacheLookupAction::Lead { slot, generation } => {
                    let mut guard = InFlightGuard {
                        cache: self,
                        key: key.clone(),
                        slot,
                        finished: false,
                    };
                    #[cfg(test)]
                    self.compute_count.fetch_add(1, Ordering::SeqCst);
                    let (val, bytes) = compute()?;
                    let arc = Arc::new(val);
                    self.insert(key, Arc::clone(&arc), bytes, generation);
                    guard.finish_ready(Arc::clone(&arc));
                    return Ok(arc);
                }
            }
        }
        #[cfg(test)]
        self.compute_count.fetch_add(1, Ordering::SeqCst);
        let (val, _) = compute()?;
        Ok(Arc::new(val))
    }

    fn clear(&self) {
        let mut state = self.storage.write().unwrap_or_else(|e| e.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.entries.clear();
        state.eviction_order.clear();
        state.total_bytes = 0;
        #[cfg(test)]
        self.compute_count.store(0, Ordering::SeqCst);
    }

    #[cfg(test)]
    fn snapshot_stats(&self) -> (usize, usize, usize) {
        let state = self.storage.read().unwrap_or_else(|e| e.into_inner());
        (
            state.entries.len(),
            state.total_bytes,
            self.compute_count.load(Ordering::SeqCst),
        )
    }
}

struct InFlightGuard<'a, K: Ord + Clone, V> {
    cache: &'a BoundedBTreeCache<K, V>,
    key: K,
    slot: Arc<InFlightSlot<V>>,
    finished: bool,
}

impl<K: Ord + Clone, V> InFlightGuard<'_, K, V> {
    fn finish_ready(&mut self, val: Arc<V>) {
        self.remove_slot();
        self.slot.finish(InFlightState::Ready(val));
        self.finished = true;
    }

    fn remove_slot(&self) {
        let mut inflight = self.cache.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = inflight.get(&self.key)
            && Arc::ptr_eq(current, &self.slot)
        {
            inflight.remove(&self.key);
        }
    }
}

impl<K: Ord + Clone, V> Drop for InFlightGuard<'_, K, V> {
    fn drop(&mut self) {
        if !self.finished {
            self.remove_slot();
            self.slot.finish(InFlightState::Retry);
        }
    }
}

/// Cached per-package index of `SwfMovie` exports and `Texture2D` exports grouped by outer.
struct PackageSwfIndex {
    swf_by_path: BTreeMap<String, i32>,
    swf_exports: Vec<(i32, String)>,
    textures_by_outer: BTreeMap<i32, Vec<i32>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ExtractedSwfCacheKey {
    package: PackageFingerprint,
    export_index: i32,
    property_offset: usize,
    payload_hi: u64,
    payload_lo: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ConvertedSwfCacheKey {
    package: PackageFingerprint,
    export_index: i32,
    raw_hi: u64,
    raw_lo: u64,
    textures_hi: u64,
    textures_lo: u64,
    tfc_root: PathBuf,
    loc_digest: Option<(usize, u64, u64)>,
    font_libs_digest: Option<(usize, u64, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FontLibraryCacheKey {
    bytes_len: usize,
    digest_hi: u64,
    digest_lo: u64,
}

struct CachedFontLibrary {
    font_libs: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    font_libs_digest: (usize, u64, u64),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct LocalizationCacheKey {
    dir: PathBuf,
    /// `(lowercase_file_name, file_len, modified_nanos, small_file_content_digest)`.
    files: Vec<(String, u64, Option<u128>, (u64, u64))>,
}

struct CachedLocalization {
    table: BTreeMap<String, String>,
    digest: Option<(usize, u64, u64)>,
}

static PACKAGE_SWF_INDEX_CACHE: OnceLock<BoundedBTreeCache<PackageFingerprint, PackageSwfIndex>> =
    OnceLock::new();
static EXTRACTED_SWF_CACHE: OnceLock<BoundedBTreeCache<ExtractedSwfCacheKey, ExtractedSwfMovie>> =
    OnceLock::new();
static CONVERTED_SWF_CACHE: OnceLock<BoundedBTreeCache<ConvertedSwfCacheKey, ConvertedSwf>> =
    OnceLock::new();
static FONT_LIBRARY_CACHE: OnceLock<BoundedBTreeCache<FontLibraryCacheKey, CachedFontLibrary>> =
    OnceLock::new();
static LOCALIZATION_CACHE: OnceLock<BoundedBTreeCache<LocalizationCacheKey, CachedLocalization>> =
    OnceLock::new();

fn package_swf_index_cache() -> &'static BoundedBTreeCache<PackageFingerprint, PackageSwfIndex> {
    PACKAGE_SWF_INDEX_CACHE.get_or_init(|| {
        BoundedBTreeCache::new(MAX_PACKAGE_INDEX_CACHE_ENTRIES, MAX_PACKAGE_INDEX_CACHE_BYTES)
    })
}

fn extracted_swf_cache() -> &'static BoundedBTreeCache<ExtractedSwfCacheKey, ExtractedSwfMovie> {
    EXTRACTED_SWF_CACHE.get_or_init(|| {
        BoundedBTreeCache::new(MAX_EXTRACTED_SWF_CACHE_ENTRIES, MAX_EXTRACTED_SWF_CACHE_BYTES)
    })
}

fn converted_swf_cache() -> &'static BoundedBTreeCache<ConvertedSwfCacheKey, ConvertedSwf> {
    CONVERTED_SWF_CACHE.get_or_init(|| {
        BoundedBTreeCache::new(MAX_CONVERTED_SWF_CACHE_ENTRIES, MAX_CONVERTED_SWF_CACHE_BYTES)
    })
}

fn font_library_cache() -> &'static BoundedBTreeCache<FontLibraryCacheKey, CachedFontLibrary> {
    FONT_LIBRARY_CACHE.get_or_init(|| {
        BoundedBTreeCache::new(MAX_FONT_LIBRARY_CACHE_ENTRIES, MAX_FONT_LIBRARY_CACHE_BYTES)
    })
}

fn localization_cache() -> &'static BoundedBTreeCache<LocalizationCacheKey, CachedLocalization> {
    LOCALIZATION_CACHE.get_or_init(|| {
        BoundedBTreeCache::new(MAX_LOCALIZATION_CACHE_ENTRIES, MAX_LOCALIZATION_CACHE_BYTES)
    })
}

/// Clears all process-wide `SwfMovie` extraction, package export index, converted movie,
/// exported font-library, and `.int` localization caches.
///
/// Already-returned `Arc` handles stay valid; in-flight computations that began before this call
/// finish normally for their callers without repopulating the cleared caches.
pub fn clear_swf_extraction_cache() {
    if let Some(cache) = PACKAGE_SWF_INDEX_CACHE.get() {
        cache.clear();
    }
    if let Some(cache) = EXTRACTED_SWF_CACHE.get() {
        cache.clear();
    }
    if let Some(cache) = CONVERTED_SWF_CACHE.get() {
        cache.clear();
    }
    if let Some(cache) = FONT_LIBRARY_CACHE.get() {
        cache.clear();
    }
    if let Some(cache) = LOCALIZATION_CACHE.get() {
        cache.clear();
    }
}

/// Zero-allocation equivalent of `crate::texture::class_name`, returning the exact same
/// [`AssetError`] on invalid object references.
#[inline]
fn class_name_str(package: &Package, index: i32) -> Result<&str, AssetError> {
    let object = package.object(index)?;
    if object.class == 0 {
        return Ok("");
    }
    Ok(package.object(object.class)?.name.as_str())
}

fn get_or_build_package_swf_index(
    package: &Package,
    fp: &PackageFingerprint,
) -> Option<Arc<PackageSwfIndex>> {
    package_swf_index_cache()
        .get_or_try_insert_with(fp.clone(), || {
            let mut swf_by_path: BTreeMap<String, i32> = BTreeMap::new();
            let mut swf_exports: Vec<(i32, String)> = Vec::new();
            let mut textures_by_outer: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
            let mut approx_bytes: usize = 64;
            for raw_idx in 1..=package.exports.len() {
                let idx = raw_idx as i32;
                let cls = class_name_str(package, idx).map_err(|_| ())?;
                if cls == "SwfMovie" {
                    let path = package.path_of(idx).map_err(|_| ())?;
                    approx_bytes = approx_bytes.saturating_add(path.len() * 2 + 48);
                    swf_by_path.entry(path.clone()).or_insert(idx);
                    swf_exports.push((idx, path));
                } else if cls == "Texture2D" {
                    let outer = package.object(idx).map_err(|_| ())?.outer;
                    if outer != 0 {
                        textures_by_outer.entry(outer).or_default().push(idx);
                        approx_bytes = approx_bytes.saturating_add(8);
                    }
                }
            }
            Ok::<_, ()>((
                PackageSwfIndex {
                    swf_by_path,
                    swf_exports,
                    textures_by_outer,
                },
                approx_bytes,
            ))
        })
        .ok()
}

// ------------------------------------------------------------------------------------------------ 1. SwfMovie extraction

struct SwfMovieArrayTyper;

impl ArrayTyper for SwfMovieArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "References" => Some(ElementType::Object),
            "ReferencedSwfs" => Some(ElementType::Str),
            _ => None,
        }
    }
}

/// Locates a `GFxUI.SwfMovie` export in `package` by its full dotted `export_path` (e.g.
/// `"UI_HUD.HUD"`). Returns `Ok(None)` if no export has that path.
pub fn find_swf_movie(package: &Package, export_path: &str) -> Result<Option<i32>, SwfMovieError> {
    let fp = package_fingerprint(package);
    find_swf_movie_with_fp(package, &fp, export_path)
}

fn find_swf_movie_with_fp(
    package: &Package,
    fp: &PackageFingerprint,
    export_path: &str,
) -> Result<Option<i32>, SwfMovieError> {
    if let Some(index) = get_or_build_package_swf_index(package, fp) {
        return Ok(index.swf_by_path.get(export_path).copied());
    }
    for raw_idx in 1..=package.exports.len() {
        let idx = raw_idx as i32;
        if class_name_str(package, idx)? != "SwfMovie" {
            continue;
        }
        if package.path_of(idx)? == export_path {
            return Ok(Some(idx));
        }
    }
    Ok(None)
}

/// Extracts a `GFxUI.SwfMovie` export at `export_index` using [`SWF_MOVIE_PROPERTY_OFFSET`].
pub fn extract_swf_movie(
    package: &Package,
    export_index: i32,
) -> Result<ExtractedSwfMovie, SwfMovieError> {
    extract_swf_movie_with_offset(package, export_index, SWF_MOVIE_PROPERTY_OFFSET)
}

/// Extracts a `GFxUI.SwfMovie` export at `export_index` using [`SWF_MOVIE_PROPERTY_OFFSET`],
/// returning a shared [`Arc<ExtractedSwfMovie>`] backed by the process-wide bounded extraction
/// cache.
pub fn extract_swf_movie_cached(
    package: &Package,
    export_index: i32,
) -> Result<Arc<ExtractedSwfMovie>, SwfMovieError> {
    extract_swf_movie_with_offset_cached(package, export_index, SWF_MOVIE_PROPERTY_OFFSET)
}

/// Extracts a `GFxUI.SwfMovie` export at `export_index` with a caller-supplied property offset.
///
/// Decodes `RawData` (`ArrayProperty` of bytes), `SourceFile`, `References` (`Texture2D` export
/// indices), and `ReferencedSwfs`, and also collects same-outer sibling `Texture2D` exports as a
/// fallback (matching `tools/extract_swfmovie.py` and `tools/prepare_hud_icons.py`).
pub fn extract_swf_movie_with_offset(
    package: &Package,
    export_index: i32,
    property_offset: usize,
) -> Result<ExtractedSwfMovie, SwfMovieError> {
    extract_swf_movie_with_offset_cached(package, export_index, property_offset)
        .map(|arc| (*arc).clone())
}

/// Extracts a `GFxUI.SwfMovie` export at `export_index` with a caller-supplied property offset,
/// returning a shared [`Arc<ExtractedSwfMovie>`] from the process-wide bounded extraction cache.
pub fn extract_swf_movie_with_offset_cached(
    package: &Package,
    export_index: i32,
    property_offset: usize,
) -> Result<Arc<ExtractedSwfMovie>, SwfMovieError> {
    let fp = package_fingerprint(package);
    extract_swf_movie_with_offset_fp(package, &fp, export_index, property_offset)
}

fn extract_swf_movie_with_offset_fp(
    package: &Package,
    fp: &PackageFingerprint,
    export_index: i32,
    property_offset: usize,
) -> Result<Arc<ExtractedSwfMovie>, SwfMovieError> {
    let cls = class_name_str(package, export_index)?;
    if cls != "SwfMovie" {
        return Err(SwfMovieError::NotSwfMovie(cls.to_string()));
    }
    let Some(payload_slice) = export_payload_slice(package, export_index) else {
        return extract_swf_movie_uncached(package, fp, export_index, property_offset).map(Arc::new);
    };
    let (payload_hi, payload_lo) = hash128_bytes(payload_slice);
    let key = ExtractedSwfCacheKey {
        package: fp.clone(),
        export_index,
        property_offset,
        payload_hi,
        payload_lo,
    };
    extracted_swf_cache().get_or_try_insert_with(key, || {
        let extracted = extract_swf_movie_uncached(package, fp, export_index, property_offset)?;
        let approx_bytes = extracted.raw_data.len()
            + extracted.path.len()
            + extracted.source_file.as_ref().map_or(0, String::len)
            + extracted.texture_exports.len() * 4
            + extracted.referenced_swfs.iter().map(String::len).sum::<usize>()
            + 128;
        Ok((extracted, approx_bytes))
    })
}

fn extract_swf_movie_uncached(
    package: &Package,
    fp: &PackageFingerprint,
    export_index: i32,
    property_offset: usize,
) -> Result<ExtractedSwfMovie, SwfMovieError> {
    let cls = class_name_str(package, export_index)?;
    if cls != "SwfMovie" {
        return Err(SwfMovieError::NotSwfMovie(cls.to_string()));
    }
    let path = package.path_of(export_index)?;
    let walked = props::read_tagged(package, export_index, property_offset, &SwfMovieArrayTyper)?;

    let mut raw_data: Option<Vec<u8>> = None;
    let mut source_file: Option<String> = None;
    let mut texture_exports: Vec<i32> = Vec::new();
    let mut seen_textures: BTreeSet<i32> = BTreeSet::new();
    let mut referenced_swfs: Vec<String> = Vec::new();

    for entry in walked.entries {
        match entry.name.as_str() {
            "RawData" => {
                let expected_count = entry
                    .tag
                    .as_ref()
                    .and_then(|t| t.array.as_ref())
                    .map(|a| a.count);
                match entry.value {
                    PropValue::Raw(bytes) => {
                        if let Some(count) = expected_count
                            && (count < 0 || count as usize != bytes.len())
                        {
                            return Err(SwfMovieError::MissingRawData(format!(
                                "element count ({count}) does not match raw byte length ({})",
                                bytes.len()
                            )));
                        }
                        raw_data = Some(bytes);
                    }
                    PropValue::Array(items) if items.is_empty() => {
                        return Err(SwfMovieError::MissingRawData("RawData is empty".to_string()));
                    }
                    _ => {
                        return Err(SwfMovieError::MissingRawData(
                            "RawData is not a raw byte array".to_string(),
                        ));
                    }
                }
            }
            "SourceFile" => {
                if let PropValue::Str(s) = entry.value {
                    source_file = Some(s);
                }
            }
            "References" => {
                if let PropValue::Array(items) = entry.value {
                    for item in items {
                        if let PropValue::Object(obj_ref) = item
                            && obj_ref > 0
                            && class_name_str(package, obj_ref)? == "Texture2D"
                            && seen_textures.insert(obj_ref)
                        {
                            texture_exports.push(obj_ref);
                        }
                    }
                }
            }
            "ReferencedSwfs" => {
                if let PropValue::Array(items) = entry.value {
                    for item in items {
                        if let PropValue::Str(s) = item {
                            referenced_swfs.push(s);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let raw_data = raw_data
        .ok_or_else(|| SwfMovieError::MissingRawData(format!("{path} has no RawData property")))?;
    if raw_data.len() < 8
        || !matches!(&raw_data[0..3], b"CFX" | b"GFX" | b"FWS" | b"CWS")
    {
        return Err(SwfMovieError::InvalidHeader(format!(
            "{path}: RawData does not start with CFX/GFX/FWS/CWS"
        )));
    }

    // Fallback: include sibling Texture2D exports sharing the movie's outer group (e.g.
    // `UI_HUD_AAIcons.AA-Siren_I1` when `References` is omitted or sparse).
    let outer = package.object(export_index)?.outer;
    if outer != 0 {
        if let Some(index) = get_or_build_package_swf_index(package, fp) {
            if let Some(siblings) = index.textures_by_outer.get(&outer) {
                for &idx in siblings {
                    if seen_textures.insert(idx) {
                        texture_exports.push(idx);
                    }
                }
            }
        } else {
            for raw_idx in 1..=package.exports.len() {
                let idx = raw_idx as i32;
                if package.object(idx)?.outer == outer
                    && class_name_str(package, idx)? == "Texture2D"
                    && seen_textures.insert(idx)
                {
                    texture_exports.push(idx);
                }
            }
        }
    }

    Ok(ExtractedSwfMovie {
        export_index,
        path,
        source_file,
        raw_data,
        texture_exports,
        referenced_swfs,
    })
}

fn decode_swf_texture_mip0(
    package: &Package,
    tex_index: i32,
    tfc_root: &Path,
) -> Result<(String, Option<RgbaImage>), SwfMovieError> {
    // `read_texture_for_gpu` runs the exact same format, bulk-flag, LZO, DXT-size, decoded-limit,
    // and non-empty mip checks as `read_texture`, while keeping DXT1/DXT5 blocks compressed so we
    // only CPU-decompress mip 0 (skipping unused lower mip levels) and move RGBA8 without cloning.
    let gpu_tex = read_texture_for_gpu(
        package,
        tex_index,
        SWF_MOVIE_PROPERTY_OFFSET,
        &NoArrayTypes,
        tfc_root,
    )?;
    let (width, height, rgba) = match gpu_tex {
        GpuTexture::Rgba(mut asset) => {
            let mip0 = asset.mips.swap_remove(0);
            (mip0.width, mip0.height, mip0.rgba)
        }
        GpuTexture::Compressed(asset) => {
            let mip0 = &asset.mips[0];
            let rgba = asset.format.decode_rgba(&mip0.data, mip0.width, mip0.height)?;
            (mip0.width, mip0.height, rgba)
        }
    };
    let leaf = package.object(tex_index)?.name.to_ascii_lowercase();
    Ok((leaf, RgbaImage::new(width, height, rgba)))
}

fn extract_swf_texture_exports(
    package: &Package,
    texture_exports: &[i32],
    tfc_root: &Path,
    force_workers: Option<usize>,
) -> Result<BTreeMap<String, RgbaImage>, SwfMovieError> {
    let count = texture_exports.len();
    if count == 0 {
        return Ok(BTreeMap::new());
    }
    let workers = force_workers
        .unwrap_or_else(|| parallel_worker_count(count))
        .min(count)
        .max(1);
    if workers <= 1 {
        let mut textures = BTreeMap::new();
        for &tex_index in texture_exports {
            let (leaf, img_opt) = decode_swf_texture_mip0(package, tex_index, tfc_root)?;
            if let Some(img) = img_opt {
                textures.insert(leaf, img);
            }
        }
        return Ok(textures);
    }

    let next = AtomicUsize::new(0);
    let mut ordered: Vec<Option<Result<(String, Option<RgbaImage>), SwfMovieError>>> =
        (0..count).map(|_| None).collect();
    let mut worker_err: Option<SwfMovieError> = None;
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next_ref = &next;
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= count {
                        break;
                    }
                    local.push((idx, decode_swf_texture_mip0(package, texture_exports[idx], tfc_root)));
                }
                local
            }));
        }
        for handle in handles {
            match handle.join() {
                Ok(chunk) => {
                    for (idx, res) in chunk {
                        if let Some(slot) = ordered.get_mut(idx) {
                            *slot = Some(res);
                        }
                    }
                }
                Err(_) => {
                    worker_err = Some(SwfMovieError::Io {
                        path: "texture_worker".to_string(),
                        message: "texture decode worker panicked".to_string(),
                    });
                }
            }
        }
    });
    if let Some(err) = worker_err {
        return Err(err);
    }

    let mut textures = BTreeMap::new();
    for slot in ordered {
        let (leaf, img_opt) = slot.ok_or_else(|| SwfMovieError::Io {
            path: "texture_worker".to_string(),
            message: "missing texture decode worker result".to_string(),
        })??;
        if let Some(img) = img_opt {
            textures.insert(leaf, img);
        }
    }
    Ok(textures)
}

/// Decodes all `Texture2D` exports associated with `movie` (mip 0 RGBA8) into a map keyed by
/// ASCII-lowercase export leaf name.
pub fn extract_swf_movie_textures(
    package: &Package,
    movie: &ExtractedSwfMovie,
    tfc_root: &Path,
) -> Result<BTreeMap<String, RgbaImage>, SwfMovieError> {
    extract_swf_texture_exports(package, &movie.texture_exports, tfc_root, None)
}

// ------------------------------------------------------------------------------------------------ 2. Pure-Rust RFC 1950 / 1951 Zlib

#[inline]
fn adler32_zeros(byte_count: usize) -> u32 {
    const MOD: u64 = 65521;
    // Initial a = 1, b = 0; each 0 byte keeps a = 1 and increments b by 1.
    let b = ((byte_count as u64) % MOD) as u32;
    (b << 16) | 1
}

#[inline]
fn zlib_stored_encoded_len(raw_len: usize) -> usize {
    let blocks = raw_len.div_ceil(65535).max(1);
    raw_len + blocks * 5 + 6
}

fn append_zlib_stored(out: &mut Vec<u8>, data: &[u8]) {
    // CMF = 0x78 (deflate, 32 KiB window), FLG = 0x01 (no dict, fastest, 0x7801 % 31 == 0).
    out.extend_from_slice(&[0x78, 0x01]);
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        let mut at = 0usize;
        while at < data.len() {
            let chunk = (data.len() - at).min(65535);
            let is_final = at + chunk == data.len();
            out.push(u8::from(is_final));
            let len16 = chunk as u16;
            out.extend_from_slice(&len16.to_le_bytes());
            out.extend_from_slice(&(!len16).to_le_bytes());
            out.extend_from_slice(&data[at..at + chunk]);
            at += chunk;
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
}

fn append_zlib_stored_zeros(out: &mut Vec<u8>, total_bytes: usize) {
    out.extend_from_slice(&[0x78, 0x01]);
    if total_bytes == 0 {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        let mut remaining = total_bytes;
        while remaining > 0 {
            let chunk = remaining.min(65535);
            remaining -= chunk;
            out.push(u8::from(remaining == 0));
            let len16 = chunk as u16;
            out.extend_from_slice(&len16.to_le_bytes());
            out.extend_from_slice(&(!len16).to_le_bytes());
            out.resize(out.len() + chunk, 0);
        }
    }
    out.extend_from_slice(&adler32_zeros(total_bytes).to_be_bytes());
}

/// Encodes `data` into a valid RFC 1950 zlib stream using RFC 1951 stored (uncompressed) DEFLATE
/// blocks of at most 65,535 bytes plus a trailing big-endian Adler-32 checksum.
pub fn zlib_compress_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(zlib_stored_encoded_len(data.len()));
    append_zlib_stored(&mut out, data);
    out
}

/// Decompresses an RFC 1950 zlib stream (stored, fixed Huffman, and dynamic Huffman RFC 1951
/// DEFLATE blocks), enforcing `max_out` and verifying the trailing Adler-32 checksum.
pub fn zlib_decompress(input: &[u8], max_out: usize) -> Result<Vec<u8>, SwfMovieError> {
    let hint = input.len().saturating_mul(3).min(max_out);
    zlib_decompress_with_hint(input, max_out, hint)
}

fn fixed_huffman_trees() -> Result<&'static (HuffmanTree, HuffmanTree), SwfMovieError> {
    static FIXED: OnceLock<Result<(HuffmanTree, HuffmanTree), SwfMovieError>> = OnceLock::new();
    let res = FIXED.get_or_init(|| {
        let lit = HuffmanTree::fixed_lit()?;
        let dist = HuffmanTree::fixed_dist()?;
        Ok((lit, dist))
    });
    res.as_ref().map_err(Clone::clone)
}

fn zlib_decompress_with_hint(
    input: &[u8],
    max_out: usize,
    capacity_hint: usize,
) -> Result<Vec<u8>, SwfMovieError> {
    if input.len() < 6 {
        return Err(SwfMovieError::Zlib(format!(
            "zlib stream too short ({} bytes, need at least 6)",
            input.len()
        )));
    }
    let cmf = input[0];
    let flg = input[1];
    if (cmf & 0x0F) != 8 {
        return Err(SwfMovieError::Zlib(format!(
            "unsupported zlib compression method {}",
            cmf & 0x0F
        )));
    }
    if (cmf >> 4) > 7 {
        return Err(SwfMovieError::Zlib(format!(
            "invalid zlib window size code {}",
            cmf >> 4
        )));
    }
    if ((u16::from(cmf) << 8) | u16::from(flg)) % 31 != 0 {
        return Err(SwfMovieError::Zlib("invalid zlib header checksum".to_string()));
    }
    if (flg & 0x20) != 0 {
        return Err(SwfMovieError::Zlib(
            "preset zlib dictionary is unsupported".to_string(),
        ));
    }

    let mut bits = DeflateBits::new(&input[2..input.len() - 4]);
    let mut out = Vec::with_capacity(capacity_hint.min(max_out));

    loop {
        let bfinal = bits.read_bits(1)?;
        let btype = bits.read_bits(2)?;
        match btype {
            0 => {
                bits.align_byte();
                let len = bits.read_aligned_u16()?;
                let nlen = bits.read_aligned_u16()?;
                if len != !nlen {
                    return Err(SwfMovieError::Zlib(
                        "stored deflate block LEN/NLEN mismatch".to_string(),
                    ));
                }
                let len = len as usize;
                if out.len().saturating_add(len) > max_out {
                    return Err(SwfMovieError::Zlib(format!(
                        "decompressed size exceeds limit ({max_out} bytes)"
                    )));
                }
                let slice = bits.read_aligned_bytes(len)?;
                out.extend_from_slice(slice);
            }
            1 => {
                let (fixed_lit, fixed_dist) = fixed_huffman_trees()?;
                inflate_huffman_block(&mut bits, fixed_lit, fixed_dist, &mut out, max_out)?;
            }
            2 => {
                let (lit_tree, dist_tree) = read_dynamic_trees(&mut bits)?;
                inflate_huffman_block(&mut bits, &lit_tree, &dist_tree, &mut out, max_out)?;
            }
            _ => {
                return Err(SwfMovieError::Zlib(
                    "invalid deflate block type 3".to_string(),
                ));
            }
        }
        if bfinal != 0 {
            break;
        }
    }

    // Verify Adler-32 trailer (immediately after the byte-aligned DEFLATE stream, or at the end
    // of `input` if there is no trailing garbage).
    bits.align_byte();
    let trailer_pos = 2 + bits.byte_pos();
    if trailer_pos + 4 > input.len() {
        return Err(SwfMovieError::Zlib("truncated zlib Adler-32 trailer".to_string()));
    }
    let expected = u32::from_be_bytes([
        input[trailer_pos],
        input[trailer_pos + 1],
        input[trailer_pos + 2],
        input[trailer_pos + 3],
    ]);
    let actual = adler32(&out);
    if actual != expected {
        return Err(SwfMovieError::Zlib(format!(
            "zlib Adler-32 mismatch: expected 0x{expected:08x}, got 0x{actual:08x}"
        )));
    }
    Ok(out)
}

/// LSB-first bit reader for RFC 1951 DEFLATE streams with a 64-bit accumulator.
struct DeflateBits<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bit_count: u32,
}

impl<'a> DeflateBits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.bit_count <= 56 && self.pos < self.data.len() {
            self.bit_buf |= u64::from(self.data[self.pos]) << self.bit_count;
            self.pos += 1;
            self.bit_count += 8;
        }
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, SwfMovieError> {
        if self.bit_count < n {
            self.refill();
            if self.bit_count < n {
                return Err(SwfMovieError::Zlib(
                    "unexpected end of deflate stream".to_string(),
                ));
            }
        }
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop_bits = self.bit_count % 8;
        self.bit_buf >>= drop_bits;
        self.bit_count -= drop_bits;
    }

    fn byte_pos(&self) -> usize {
        self.pos - (self.bit_count as usize / 8)
    }

    fn read_aligned_u16(&mut self) -> Result<u16, SwfMovieError> {
        let b = self.read_aligned_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_aligned_bytes(&mut self, count: usize) -> Result<&'a [u8], SwfMovieError> {
        // Rewind any whole unread bytes still buffered in `bit_buf`.
        let buffered_bytes = (self.bit_count as usize) / 8;
        self.pos -= buffered_bytes;
        self.bit_buf = 0;
        self.bit_count = 0;
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| SwfMovieError::Zlib("deflate stored length overflow".to_string()))?;
        if end > self.data.len() {
            return Err(SwfMovieError::Zlib(
                "truncated stored deflate block".to_string(),
            ));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }
}

const HUFFMAN_FAST_BITS: u32 = 9;
const HUFFMAN_FAST_SIZE: usize = 1 << HUFFMAN_FAST_BITS;
const HUFFMAN_FAST_MASK: u64 = (HUFFMAN_FAST_SIZE as u64) - 1;

/// Canonical Huffman decoding table (RFC 1951 section 3.2.2) with a 9-bit O(1) lookup table
/// falling back to exact canonical bit-by-bit decoding for >9-bit codes, EOF, or invalid codes.
struct HuffmanTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
    /// Packed `(symbol << 8) | code_len` indexed by LSB-first bits; `0` means slow path.
    fast: [u32; HUFFMAN_FAST_SIZE],
}

impl HuffmanTree {
    fn from_lengths(lengths: &[u8], allow_empty: bool) -> Result<Self, SwfMovieError> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len > 15 {
                return Err(SwfMovieError::Zlib(format!(
                    "Huffman code length {len} exceeds 15"
                )));
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let total: usize = counts[1..].iter().map(|&c| c as usize).sum();
        if total == 0 {
            if allow_empty {
                return Ok(Self {
                    counts,
                    symbols: Vec::new(),
                    fast: [0u32; HUFFMAN_FAST_SIZE],
                });
            }
            return Err(SwfMovieError::Zlib("empty Huffman tree".to_string()));
        }

        // Check for oversubscribed tree (RFC 1951).
        let mut left: i32 = 1;
        for &c in &counts[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(SwfMovieError::Zlib(
                    "oversubscribed Huffman tree".to_string(),
                ));
            }
        }

        let mut offsets = [0usize; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + counts[len] as usize;
        }
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let l = len as usize;
                symbols[offsets[l]] = sym as u16;
                offsets[l] += 1;
            }
        }

        let mut fast = [0u32; HUFFMAN_FAST_SIZE];
        let mut code: u32 = 0;
        let mut sym_idx: usize = 0;
        for len in 1..=15u32 {
            let c = usize::from(counts[len as usize]);
            if len <= HUFFMAN_FAST_BITS {
                let step = 1usize << len;
                for _ in 0..c {
                    let sym = symbols[sym_idx];
                    sym_idx += 1;
                    let rev = (code.reverse_bits() >> (32 - len)) as usize;
                    let entry = (u32::from(sym) << 8) | len;
                    let mut slot = rev;
                    while slot < HUFFMAN_FAST_SIZE {
                        fast[slot] = entry;
                        slot += step;
                    }
                    code += 1;
                }
            } else {
                sym_idx += c;
                code += c as u32;
            }
            code <<= 1;
        }

        Ok(Self {
            counts,
            symbols,
            fast,
        })
    }

    fn fixed_lit() -> Result<Self, SwfMovieError> {
        let mut lens = [0u8; 288];
        for l in &mut lens[0..=143] {
            *l = 8;
        }
        for l in &mut lens[144..=255] {
            *l = 9;
        }
        for l in &mut lens[256..=279] {
            *l = 7;
        }
        for l in &mut lens[280..=287] {
            *l = 8;
        }
        Self::from_lengths(&lens, false)
    }

    fn fixed_dist() -> Result<Self, SwfMovieError> {
        Self::from_lengths(&[5u8; 32], false)
    }

    #[inline]
    fn decode(&self, bits: &mut DeflateBits<'_>) -> Result<u16, SwfMovieError> {
        if bits.bit_count < HUFFMAN_FAST_BITS {
            bits.refill();
        }
        if bits.bit_count > 0 {
            let entry = self.fast[(bits.bit_buf & HUFFMAN_FAST_MASK) as usize];
            let len = entry & 0xFF;
            if len != 0 && len <= bits.bit_count {
                bits.bit_buf >>= len;
                bits.bit_count -= len;
                return Ok((entry >> 8) as u16);
            }
        }
        self.decode_slow(bits)
    }

    fn decode_slow(&self, bits: &mut DeflateBits<'_>) -> Result<u16, SwfMovieError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for len in 1..=15 {
            code |= bits.read_bits(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(SwfMovieError::Zlib("invalid Huffman symbol".to_string()))
    }
}

fn read_dynamic_trees(
    bits: &mut DeflateBits<'_>,
) -> Result<(HuffmanTree, HuffmanTree), SwfMovieError> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = (bits.read_bits(5)? + 257) as usize;
    let hdist = (bits.read_bits(5)? + 1) as usize;
    let hclen = (bits.read_bits(4)? + 4) as usize;
    if hlit > 286 || hdist > 32 {
        return Err(SwfMovieError::Zlib(format!(
            "invalid dynamic deflate header (hlit={hlit}, hdist={hdist})"
        )));
    }

    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[ORDER[i]] = bits.read_bits(3)? as u8;
    }
    let cl_tree = HuffmanTree::from_lengths(&cl_lengths, false)?;

    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_tree.decode(bits)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths.last().ok_or_else(|| {
                    SwfMovieError::Zlib("repeat-previous code with no previous length".to_string())
                })?;
                let repeat = (bits.read_bits(2)? + 3) as usize;
                if lengths.len() + repeat > total {
                    return Err(SwfMovieError::Zlib(
                        "code-length repeat exceeds table size".to_string(),
                    ));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = (bits.read_bits(3)? + 3) as usize;
                if lengths.len() + repeat > total {
                    return Err(SwfMovieError::Zlib(
                        "zero-length repeat exceeds table size".to_string(),
                    ));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = (bits.read_bits(7)? + 11) as usize;
                if lengths.len() + repeat > total {
                    return Err(SwfMovieError::Zlib(
                        "long zero-length repeat exceeds table size".to_string(),
                    ));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => {
                return Err(SwfMovieError::Zlib(format!(
                    "invalid code-length symbol {sym}"
                )));
            }
        }
    }

    if lengths[256] == 0 {
        return Err(SwfMovieError::Zlib(
            "dynamic deflate block missing end-of-block symbol".to_string(),
        ));
    }
    let lit_tree = HuffmanTree::from_lengths(&lengths[..hlit], false)?;
    let dist_tree = HuffmanTree::from_lengths(&lengths[hlit..], true)?;
    Ok((lit_tree, dist_tree))
}

fn inflate_huffman_block(
    bits: &mut DeflateBits<'_>,
    lit_tree: &HuffmanTree,
    dist_tree: &HuffmanTree,
    out: &mut Vec<u8>,
    max_out: usize,
) -> Result<(), SwfMovieError> {
    const LEN_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    loop {
        let sym = lit_tree.decode(bits)?;
        if sym < 256 {
            if out.len() >= max_out {
                return Err(SwfMovieError::Zlib(format!(
                    "decompressed size exceeds limit ({max_out} bytes)"
                )));
            }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let len_idx = (sym - 257) as usize;
            if len_idx >= LEN_BASE.len() {
                return Err(SwfMovieError::Zlib(format!(
                    "invalid deflate length symbol {sym}"
                )));
            }
            let extra_len = LEN_EXTRA[len_idx];
            let length = LEN_BASE[len_idx]
                + if extra_len > 0 {
                    bits.read_bits(extra_len)? as usize
                } else {
                    0
                };
            let dist_sym = dist_tree.decode(bits)? as usize;
            if dist_sym >= DIST_BASE.len() {
                return Err(SwfMovieError::Zlib(format!(
                    "invalid deflate distance symbol {dist_sym}"
                )));
            }
            let extra_dist = DIST_EXTRA[dist_sym];
            let dist = DIST_BASE[dist_sym]
                + if extra_dist > 0 {
                    bits.read_bits(extra_dist)? as usize
                } else {
                    0
                };
            if dist == 0 || dist > out.len() {
                return Err(SwfMovieError::Zlib(format!(
                    "deflate distance {dist} exceeds output buffer ({})",
                    out.len()
                )));
            }
            if out.len().saturating_add(length) > max_out {
                return Err(SwfMovieError::Zlib(format!(
                    "decompressed size exceeds limit ({max_out} bytes)"
                )));
            }
            if dist == 1 {
                let b = out[out.len() - 1];
                out.resize(out.len() + length, b);
            } else if dist >= length {
                let start = out.len() - dist;
                out.extend_from_within(start..start + length);
            } else {
                out.reserve(length);
                let mut remaining = length;
                while remaining > 0 {
                    let take = remaining.min(dist);
                    let start = out.len() - dist;
                    out.extend_from_within(start..start + take);
                    remaining -= take;
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ 3. SWF container & tag framing

/// Decompresses (if `CFX`/`CWS`) and parses a SWF/GFX movie into `(version, uncompressed_body,
/// header_end_offset)`.
fn unpack_movie_body(raw: &[u8]) -> Result<(u8, Vec<u8>, usize), SwfMovieError> {
    if raw.len() < 8 {
        return Err(SwfMovieError::InvalidHeader(format!(
            "payload too short ({} bytes, need at least 8)",
            raw.len()
        )));
    }
    let compressed = match &raw[0..3] {
        b"FWS" | b"GFX" => false,
        b"CWS" | b"CFX" => true,
        other => {
            return Err(SwfMovieError::InvalidHeader(format!(
                "unsupported magic {:02X} {:02X} {:02X}",
                other[0], other[1], other[2]
            )));
        }
    };
    let version = raw[3];
    if version == 0 {
        return Err(SwfMovieError::InvalidHeader("SWF version is 0".to_string()));
    }
    let declared_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    if declared_len < 12 || declared_len > MAX_DECOMPRESSED_SWF_BYTES + 8 {
        return Err(SwfMovieError::InvalidHeader(format!(
            "invalid uncompressed length {declared_len}"
        )));
    }

    let body = if compressed {
        // Bound speculative pre-allocation by compressed input size so a forged header length
        // never triggers an excessive allocation before deflate bounds validation.
        let safe_cap = declared_len
            .saturating_sub(8)
            .min(MAX_DECOMPRESSED_SWF_BYTES)
            .min(raw.len().saturating_mul(8).max(65_536));
        zlib_decompress_with_hint(&raw[8..], MAX_DECOMPRESSED_SWF_BYTES, safe_cap)?
    } else {
        if raw.len() < declared_len {
            return Err(SwfMovieError::InvalidHeader(format!(
                "truncated uncompressed SWF: have {} bytes, header claims {declared_len}",
                raw.len()
            )));
        }
        raw[8..declared_len].to_vec()
    };

    if body.is_empty() {
        return Err(SwfMovieError::InvalidHeader(
            "empty SWF body after 8-byte header".to_string(),
        ));
    }
    let nbits = usize::from(body[0] >> 3);
    let rect_bytes = (5 + 4 * nbits).div_ceil(8);
    let header_end = rect_bytes + 4; // frame RECT + u16 frame_rate + u16 frame_count
    if header_end > body.len() {
        return Err(SwfMovieError::InvalidHeader(format!(
            "truncated SWF header (need {header_end} bytes, have {})",
            body.len()
        )));
    }
    Ok((version, body, header_end))
}

/// Reads all SWF tags from `data[start..end]`, stopping after `End` (tag 0).
fn read_tags<'a>(data: &'a [u8], start: usize, end: usize) -> Result<Vec<(u16, &'a [u8])>, SwfMovieError> {
    let est = (end.saturating_sub(start) / 64).clamp(16, 4096);
    let mut tags = Vec::with_capacity(est);
    let mut pos = start;
    while pos < end {
        if pos + 2 > end {
            return Err(SwfMovieError::MalformedTag {
                tag_code: 0,
                reason: "truncated 2-byte tag header".to_string(),
            });
        }
        let code_len = u16::from_le_bytes([data[pos], data[pos + 1]]);
        pos += 2;
        let code = code_len >> 6;
        let short_len = usize::from(code_len & 0x3F);
        let length = if short_len == 0x3F {
            if pos + 4 > end {
                return Err(SwfMovieError::MalformedTag {
                    tag_code: code,
                    reason: "truncated 4-byte long tag length".to_string(),
                });
            }
            let len = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
                as usize;
            pos += 4;
            len
        } else {
            short_len
        };
        let next = pos.checked_add(length).ok_or_else(|| SwfMovieError::MalformedTag {
            tag_code: code,
            reason: "tag length overflow".to_string(),
        })?;
        if next > end {
            return Err(SwfMovieError::MalformedTag {
                tag_code: code,
                reason: format!(
                    "tag body truncated (needs {length} bytes, only {} remain)",
                    end - pos
                ),
            });
        }
        tags.push((code, &data[pos..next]));
        pos = next;
        if code == TAG_END {
            break;
        }
    }
    Ok(tags)
}

fn write_tag(out: &mut Vec<u8>, code: u16, body: &[u8]) {
    // Match `tools/gfx_to_swf.py`: DefineBitsLossless2 always uses the long record header.
    if body.len() < 0x3F && code != TAG_BITS_LOSSLESS2 {
        let header = (code << 6) | (body.len() as u16);
        out.extend_from_slice(&header.to_le_bytes());
    } else {
        let header = (code << 6) | 0x3F;
        out.extend_from_slice(&header.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    }
    out.extend_from_slice(body);
}

pub(crate) fn decode_latin1(bytes: &[u8]) -> String {
    if bytes.is_ascii()
        && let Ok(s) = std::str::from_utf8(bytes)
    {
        return s.to_owned();
    }
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        out.push(char::from(b));
    }
    out
}

fn encode_latin1(text: &str) -> Vec<u8> {
    if text.is_ascii() {
        return text.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let cp = u32::from(c);
        out.push(if cp <= 0xFF { cp as u8 } else { b'?' });
    }
    out
}

// ------------------------------------------------------------------------------------------------ 4. DefineCompactedFont (1005) -> DefineFont3 (75)

#[derive(Debug, Clone)]
enum CompactedEdge {
    Line(i32, i32),
    Curve(i32, i32, i32, i32),
}

#[derive(Debug, Clone)]
struct CompactedGlyph {
    code: u16,
    advance: u16,
    contours: Vec<(i32, i32, Vec<CompactedEdge>)>,
    bounds: (i32, i32, i32, i32),
}

#[derive(Debug, Clone)]
struct CompactedFont {
    id: u16,
    name: String,
    ascent: u16,
    descent: u16,
    leading: i16,
    glyphs: Vec<CompactedGlyph>,
    kerning: Vec<(u16, u16, i16)>,
    skipped: Vec<u16>,
}

struct CompactedReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> CompactedReader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn u8(&mut self) -> Result<u8, ()> {
        let b = *self.data.get(self.pos).ok_or(())?;
        self.pos += 1;
        Ok(b)
    }

    fn ui15(&mut self) -> Result<u16, ()> {
        let first = self.u8()?;
        if (first & 1) != 0 {
            let second = self.u8()?;
            Ok((u16::from(first) | (u16::from(second) << 8)) >> 1)
        } else {
            Ok(u16::from(first >> 1))
        }
    }

    fn si15(&mut self) -> Result<i32, ()> {
        let first = self.u8()?;
        if (first & 1) != 0 {
            let second = self.u8()?;
            let v = (i32::from(first) | (i32::from(second) << 8)) >> 1;
            Ok(if (v & 0x4000) != 0 { v - 0x8000 } else { v })
        } else {
            let v = i32::from(first >> 1);
            Ok(if (v & 0x40) != 0 { v - 0x80 } else { v })
        }
    }
}

fn sign_extend_u128(value: u128, bits: u32) -> i32 {
    if bits == 0 || bits >= 128 {
        return 0;
    }
    let sign_bit = 1u128 << (bits - 1);
    if (value & sign_bit) != 0 {
        (value as i128 - (1i128 << bits)) as i32
    } else {
        value as i32
    }
}

fn read_compacted_edges(
    reader: &mut CompactedReader<'_>,
    count: usize,
) -> Result<Vec<CompactedEdge>, ()> {
    const LINE_BITS: [u32; 4] = [6, 10, 14, 18];
    const CURVE_BITS: [u32; 8] = [5, 7, 9, 11, 13, 15, 17, 19];

    let mut edges = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        let first = *reader.data.get(reader.pos).ok_or(())?;
        let kind = first & 0x0F;
        let bits: u32 = if kind < 4 {
            if kind == 0 || kind == 2 { 12 } else { 20 }
        } else if kind < 8 {
            2 * LINE_BITS[(kind - 4) as usize]
        } else {
            4 * CURVE_BITS[(kind - 8) as usize]
        };
        let size = ((4 + bits) / 8) as usize;
        let end = reader.pos.checked_add(size).ok_or(())?;
        if end > reader.data.len() || size > 16 {
            return Err(());
        }
        let mut word: u128 = 0;
        for (i, &b) in reader.data[reader.pos..end].iter().enumerate() {
            word |= u128::from(b) << (8 * i);
        }
        word >>= 4;
        reader.pos = end;

        if kind < 4 {
            let val = sign_extend_u128(word, bits);
            if kind == 0 || kind == 1 {
                edges.push(CompactedEdge::Line(val, 0));
            } else {
                edges.push(CompactedEdge::Line(0, val));
            }
        } else if kind < 8 {
            let b = LINE_BITS[(kind - 4) as usize];
            let mask = (1u128 << b) - 1;
            let dx = sign_extend_u128(word & mask, b);
            let dy = sign_extend_u128((word >> b) & mask, b);
            edges.push(CompactedEdge::Line(dx, dy));
        } else {
            let b = CURVE_BITS[(kind - 8) as usize];
            let mask = (1u128 << b) - 1;
            let cx = sign_extend_u128(word & mask, b);
            let cy = sign_extend_u128((word >> b) & mask, b);
            let ax = sign_extend_u128((word >> (2 * b)) & mask, b);
            let ay = sign_extend_u128((word >> (3 * b)) & mask, b);
            edges.push(CompactedEdge::Curve(cx, cy, ax, ay));
        }
    }
    Ok(edges)
}

/// Decodes a Scaleform `DefineCompactedFont` (tag 1005) body (`tools/gfx_compacted_font.py`; UNVERIFIED).
fn decode_compacted_font(tag: &[u8]) -> Result<CompactedFont, SwfMovieError> {
    if tag.len() < 3 {
        return Err(SwfMovieError::MalformedCompactedFont(
            "tag body shorter than 3 bytes".to_string(),
        ));
    }
    let font_id = u16::from_le_bytes([tag[0], tag[1]]);
    let name_rel_end = tag[2..]
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| {
            SwfMovieError::MalformedCompactedFont("unterminated font name".to_string())
        })?;
    let name_end = 2 + name_rel_end;
    let name = decode_latin1(&tag[2..name_end]);
    let hdr_start = name_end + 1;
    let data_start = hdr_start
        .checked_add(18)
        .ok_or_else(|| SwfMovieError::MalformedCompactedFont("header offset overflow".to_string()))?;
    if data_start > tag.len() {
        return Err(SwfMovieError::MalformedCompactedFont(
            "truncated 18-byte font metrics header".to_string(),
        ));
    }

    let _flags = u16::from_le_bytes([tag[hdr_start], tag[hdr_start + 1]]);
    let _nominal = u16::from_le_bytes([tag[hdr_start + 2], tag[hdr_start + 3]]);
    let ascent = u16::from_le_bytes([tag[hdr_start + 4], tag[hdr_start + 5]]);
    let descent = u16::from_le_bytes([tag[hdr_start + 6], tag[hdr_start + 7]]);
    let leading = i16::from_le_bytes([tag[hdr_start + 8], tag[hdr_start + 9]]);
    let count = u32::from_le_bytes([
        tag[hdr_start + 10],
        tag[hdr_start + 11],
        tag[hdr_start + 12],
        tag[hdr_start + 13],
    ]) as usize;
    let glyph_data_size = u32::from_le_bytes([
        tag[hdr_start + 14],
        tag[hdr_start + 15],
        tag[hdr_start + 16],
        tag[hdr_start + 17],
    ]) as usize;

    if count > usize::from(u16::MAX) {
        return Err(SwfMovieError::MalformedCompactedFont(format!(
            "glyph count {count} exceeds DefineFont3 u16 limit"
        )));
    }
    let table = data_start
        .checked_add(glyph_data_size)
        .ok_or_else(|| SwfMovieError::MalformedCompactedFont("glyph table offset overflow".to_string()))?;
    let table_bytes = count
        .checked_mul(8)
        .ok_or_else(|| SwfMovieError::MalformedCompactedFont("glyph table size overflow".to_string()))?;
    let table_end = table
        .checked_add(table_bytes)
        .ok_or_else(|| SwfMovieError::MalformedCompactedFont("glyph table end overflow".to_string()))?;
    if table_end > tag.len() {
        return Err(SwfMovieError::MalformedCompactedFont(format!(
            "glyph table exceeds tag body (need {table_end}, have {})",
            tag.len()
        )));
    }

    let mut glyphs = Vec::new();
    glyphs.try_reserve_exact(count).map_err(|_| {
        SwfMovieError::MalformedCompactedFont(format!("glyph allocation failed for count {count}"))
    })?;
    let mut skipped = Vec::new();
    for i in 0..count {
        let entry_at = table + i * 8;
        let code = u16::from_le_bytes([tag[entry_at], tag[entry_at + 1]]);
        let advance = u16::from_le_bytes([tag[entry_at + 2], tag[entry_at + 3]]);
        let offset = u32::from_le_bytes([
            tag[entry_at + 4],
            tag[entry_at + 5],
            tag[entry_at + 6],
            tag[entry_at + 7],
        ]) as usize;
        let glyph_pos = 2usize.checked_add(offset).ok_or_else(|| {
            SwfMovieError::MalformedCompactedFont(format!("glyph {i} offset overflow"))
        })?;
        let mut reader = CompactedReader::new(tag, glyph_pos);
        let x1 = reader.si15().map_err(|_| {
            SwfMovieError::MalformedCompactedFont(format!("glyph {i} bounds truncated"))
        })?;
        let y1 = reader.si15().map_err(|_| {
            SwfMovieError::MalformedCompactedFont(format!("glyph {i} bounds truncated"))
        })?;
        let x2 = reader.si15().map_err(|_| {
            SwfMovieError::MalformedCompactedFont(format!("glyph {i} bounds truncated"))
        })?;
        let y2 = reader.si15().map_err(|_| {
            SwfMovieError::MalformedCompactedFont(format!("glyph {i} bounds truncated"))
        })?;

        let contours = match read_glyph_contours(tag, &mut reader) {
            Ok(c) => c,
            Err(()) => {
                // UNVERIFIED: edge-word bit 0 (seen on accented Latin glyphs) is unsupported;
                // emit an empty outline and record the skipped code point.
                skipped.push(code);
                Vec::new()
            }
        };
        let bounds = if x1 > x2 { (0, 0, 0, 0) } else { (x1, y1, x2, y2) };
        glyphs.push(CompactedGlyph {
            code,
            advance,
            contours,
            bounds,
        });
    }

    // Kerning records: (u16 code1, u16 code2, s16 adjust) aligned to the tag body's end.
    let rest = &tag[table_end..];
    let usable = rest.len() - (rest.len() % 6);
    let kern_start = rest.len() - usable;
    let mut kerning = Vec::new();
    kerning.try_reserve_exact(usable / 6).map_err(|_| {
        SwfMovieError::MalformedCompactedFont("kerning allocation failed".to_string())
    })?;
    let mut at = kern_start;
    while at < rest.len() {
        let a = u16::from_le_bytes([rest[at], rest[at + 1]]);
        let b = u16::from_le_bytes([rest[at + 2], rest[at + 3]]);
        let adj = i16::from_le_bytes([rest[at + 4], rest[at + 5]]);
        kerning.push((a, b, adj));
        at += 6;
    }

    Ok(CompactedFont {
        id: font_id,
        name,
        ascent,
        descent,
        leading,
        glyphs,
        kerning,
        skipped,
    })
}

fn read_glyph_contours(
    tag: &[u8],
    reader: &mut CompactedReader<'_>,
) -> Result<Vec<(i32, i32, Vec<CompactedEdge>)>, ()> {
    let contour_count = usize::from(reader.ui15()?);
    let mut contours = Vec::with_capacity(contour_count.min(64));
    for _ in 0..contour_count {
        let x = reader.si15()?;
        let y = reader.si15()?;
        let word = reader.ui15()?;
        if (word & 1) != 0 {
            return Err(());
        }
        let edges = if (word & 2) != 0 {
            let shared_offset = 2usize.checked_add(usize::from(word >> 2)).ok_or(())?;
            let mut shared = CompactedReader::new(tag, shared_offset);
            let shared_word = shared.ui15()?;
            read_compacted_edges(&mut shared, usize::from(shared_word >> 2))?
        } else {
            read_compacted_edges(reader, usize::from(word >> 2))?
        };
        contours.push((x, y, edges));
    }
    Ok(contours)
}

/// MSB-first bit writer for Adobe SWF `SHAPE` and `RECT` records using a 64-bit bit accumulator.
struct SwfBitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl SwfBitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            acc: 0,
            n: 0,
        }
    }

    #[inline]
    fn put_unsigned(&mut self, value: u32, bits: u32) {
        if bits == 0 {
            return;
        }
        let mask = if bits >= 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << bits) - 1
        };
        self.acc = (self.acc << bits) | (u64::from(value) & mask);
        self.n += bits;
        while self.n >= 8 {
            self.n -= 8;
            self.out.push((self.acc >> self.n) as u8);
        }
        self.acc &= (1u64 << self.n) - 1;
    }

    #[inline]
    fn put_signed(&mut self, value: i32, bits: u32) {
        self.put_unsigned(value as u32, bits);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(((self.acc << (8 - self.n)) & 0xFF) as u8);
        }
        self.out
    }
}

/// Minimum two's-complement bit count needed to represent every signed integer in `values`, at
/// least `min_bits`.
#[inline]
fn signed_bits_needed(values: &[i32], min_bits: u32) -> u32 {
    let mut best = min_bits;
    for &v in values {
        let bits = if v == 0 {
            1
        } else if v > 0 {
            (64 - (v as u64).leading_zeros()) + 1
        } else {
            let inv = !(v as i64) as u64;
            if inv == 0 {
                1
            } else {
                (64 - inv.leading_zeros()) + 1
            }
        };
        if bits > best {
            best = bits;
        }
    }
    best
}

fn encode_font_shape(contours: &[(i32, i32, Vec<CompactedEdge>)]) -> Vec<u8> {
    let total_edges: usize = contours.iter().map(|(_, _, e)| e.len()).sum();
    let est_bytes = 2 + contours.len() * 8 + total_edges * 6;
    let mut bits = SwfBitWriter::with_capacity(est_bytes);
    bits.put_unsigned(1, 4); // NumFillBits = 1
    bits.put_unsigned(0, 4); // NumLineBits = 0
    let mut first = true;
    for (x, y, edges) in contours {
        let mx = x.saturating_mul(COMPACTED_FONT_EM_SCALE);
        let my = y.saturating_mul(COMPACTED_FONT_EM_SCALE);
        let n = signed_bits_needed(&[mx, my], 2).min(31);
        bits.put_unsigned(0, 1); // style change record
        bits.put_unsigned(0, 1); // StateNewStyles
        bits.put_unsigned(0, 1); // StateLineStyle
        bits.put_unsigned(u32::from(first), 1); // StateFillStyle1
        bits.put_unsigned(0, 1); // StateFillStyle0
        bits.put_unsigned(1, 1); // StateMoveTo
        bits.put_unsigned(n, 5);
        bits.put_signed(mx, n);
        bits.put_signed(my, n);
        if first {
            bits.put_unsigned(1, 1); // FillStyle1 = 1
            first = false;
        }
        for edge in edges {
            match *edge {
                CompactedEdge::Line(dx, dy) => {
                    let sdx = dx.saturating_mul(COMPACTED_FONT_EM_SCALE);
                    let sdy = dy.saturating_mul(COMPACTED_FONT_EM_SCALE);
                    let n = signed_bits_needed(&[sdx, sdy], 2).min(17);
                    bits.put_unsigned(1, 1); // edge record
                    bits.put_unsigned(1, 1); // straight edge
                    bits.put_unsigned(n - 2, 4);
                    bits.put_unsigned(1, 1); // general line
                    bits.put_signed(sdx, n);
                    bits.put_signed(sdy, n);
                }
                CompactedEdge::Curve(cx, cy, ax, ay) => {
                    let scx = cx.saturating_mul(COMPACTED_FONT_EM_SCALE);
                    let scy = cy.saturating_mul(COMPACTED_FONT_EM_SCALE);
                    let sax = ax.saturating_mul(COMPACTED_FONT_EM_SCALE);
                    let say = ay.saturating_mul(COMPACTED_FONT_EM_SCALE);
                    let n = signed_bits_needed(&[scx, scy, sax, say], 2).min(17);
                    bits.put_unsigned(1, 1); // edge record
                    bits.put_unsigned(0, 1); // curved edge
                    bits.put_unsigned(n - 2, 4);
                    bits.put_signed(scx, n);
                    bits.put_signed(scy, n);
                    bits.put_signed(sax, n);
                    bits.put_signed(say, n);
                }
            }
        }
    }
    bits.put_unsigned(0, 6); // EndShapeRecord
    bits.finish()
}

fn write_swf_rect_into(out: &mut Vec<u8>, x1: i32, y1: i32, x2: i32, y2: i32) {
    // SWF RECT field order: Xmin, Xmax, Ymin, Ymax.
    let values = [x1, x2, y1, y2];
    let n = signed_bits_needed(&values, 1).min(31);
    let mask = if n >= 32 {
        u64::from(u32::MAX)
    } else {
        (1u64 << n) - 1
    };
    let mut acc: u64 = u64::from(n);
    let mut bit_count: u32 = 5;
    for v in values {
        acc = (acc << n) | (u64::from(v as u32) & mask);
        bit_count += n;
        while bit_count >= 8 {
            bit_count -= 8;
            out.push((acc >> bit_count) as u8);
        }
        acc &= (1u64 << bit_count) - 1;
    }
    if bit_count > 0 {
        out.push(((acc << (8 - bit_count)) & 0xFF) as u8);
    }
}

/// Encodes a decoded [`CompactedFont`] into a standard Adobe SWF `DefineFont3` (tag 75) body,
/// sorting `font.glyphs` by Unicode code point in place.
fn encode_define_font3(font: &mut CompactedFont) -> Vec<u8> {
    font.glyphs.sort_by_key(|g| g.code);
    let glyphs = &font.glyphs;

    let shapes: Vec<Vec<u8>> = glyphs
        .iter()
        .map(|g| encode_font_shape(&g.contours))
        .collect();
    let count = glyphs.len();
    let mut offsets = Vec::with_capacity(count);
    let mut pos: u32 = (4 * count + 4) as u32;
    let mut shapes_bytes: usize = 0;
    for s in &shapes {
        offsets.push(pos);
        pos = pos.saturating_add(s.len() as u32);
        shapes_bytes += s.len();
    }

    let name_bytes = encode_latin1(&font.name);
    let name_len = name_bytes.len().min(255);
    let kerning_cap = font.kerning.len().min(usize::from(u16::MAX));
    let est_body = 15
        + name_len
        + (4 * count + 4)
        + shapes_bytes
        + count * 16
        + kerning_cap * 6;
    let mut body = Vec::with_capacity(est_body);
    body.extend_from_slice(&font.id.to_le_bytes());
    body.push(0x8C); // HasLayout (0x80) | WideOffsets (0x08) | WideCodes (0x04)
    body.push(1); // LanguageCode = Latin
    body.push(name_len as u8);
    body.extend_from_slice(&name_bytes[..name_len]);
    body.extend_from_slice(&(count as u16).to_le_bytes());

    for o in offsets {
        body.extend_from_slice(&o.to_le_bytes());
    }
    body.extend_from_slice(&pos.to_le_bytes());
    for s in &shapes {
        body.extend_from_slice(s);
    }
    for g in glyphs {
        body.extend_from_slice(&g.code.to_le_bytes());
    }

    let ascent = (i32::from(font.ascent).saturating_mul(COMPACTED_FONT_EM_SCALE))
        .clamp(0, i32::from(u16::MAX)) as u16;
    let descent = (i32::from(font.descent).saturating_mul(COMPACTED_FONT_EM_SCALE))
        .clamp(0, i32::from(u16::MAX)) as u16;
    let leading = (i32::from(font.leading).saturating_mul(COMPACTED_FONT_EM_SCALE))
        .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    body.extend_from_slice(&ascent.to_le_bytes());
    body.extend_from_slice(&descent.to_le_bytes());
    body.extend_from_slice(&leading.to_le_bytes());

    for g in glyphs {
        let adv = (i32::from(g.advance).saturating_mul(COMPACTED_FONT_EM_SCALE))
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        body.extend_from_slice(&adv.to_le_bytes());
    }
    for g in glyphs {
        let (x1, y1, x2, y2) = g.bounds;
        write_swf_rect_into(
            &mut body,
            x1.saturating_mul(COMPACTED_FONT_EM_SCALE),
            y1.saturating_mul(COMPACTED_FONT_EM_SCALE),
            x2.saturating_mul(COMPACTED_FONT_EM_SCALE),
            y2.saturating_mul(COMPACTED_FONT_EM_SCALE),
        );
    }

    let mut kerning: Vec<(u16, u16, i16)> = Vec::with_capacity(kerning_cap);
    for &(a, b, adj) in &font.kerning {
        if kerning.len() >= usize::from(u16::MAX) {
            break;
        }
        if glyphs.binary_search_by_key(&a, |g| g.code).is_ok()
            && glyphs.binary_search_by_key(&b, |g| g.code).is_ok()
        {
            kerning.push((a, b, adj));
        }
    }
    body.extend_from_slice(&(kerning.len() as u16).to_le_bytes());
    for (a, b, adj) in kerning {
        let scaled = (i32::from(adj).saturating_mul(COMPACTED_FONT_EM_SCALE))
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        body.extend_from_slice(&a.to_le_bytes());
        body.extend_from_slice(&b.to_le_bytes());
        body.extend_from_slice(&scaled.to_le_bytes());
    }
    body
}

// ------------------------------------------------------------------------------------------------ 5. Images, imports, aliases

/// Borrowed, shared, or all-transparent image backing an atlas or external bitmap during GFX -> SWF
/// conversion, avoiding full-image clones and crops when dimensions already match.
#[derive(Clone)]
enum AtlasImage<'a> {
    Borrowed(&'a RgbaImage),
    Owned(Arc<RgbaImage>),
    Transparent,
}

impl<'a> AtlasImage<'a> {
    #[inline]
    fn as_rgba(&self) -> Option<&RgbaImage> {
        match self {
            AtlasImage::Borrowed(img) => Some(img),
            AtlasImage::Owned(img) => Some(img.as_ref()),
            AtlasImage::Transparent => None,
        }
    }
}

/// Premultiplies RGBA8 pixels from `src` in rectangle `(x1, y1)..(x2, y2)` into a zero-initialized
/// ARGB8 destination buffer of width `out_w` (`dst.len() == out_w * out_h * 4`), matching Pillow's
/// `Image.crop` semantics for out-of-bounds pixels (transparent zeros).
fn premultiply_crop_into(
    src: &RgbaImage,
    x1: u32,
    y1: u32,
    x2: u32,
    y2: u32,
    out_w: u32,
    dst: &mut [u8],
) {
    let copy_w = (x2.min(src.width) - x1) as usize;
    let copy_h = (y2.min(src.height) - y1) as usize;
    let src_stride = (src.width as usize) * 4;
    let dst_stride = (out_w as usize) * 4;
    let row_bytes = copy_w * 4;
    let x1_bytes = (x1 as usize) * 4;
    for row in 0..copy_h {
        let src_start = ((y1 as usize) + row) * src_stride + x1_bytes;
        let dst_start = row * dst_stride;
        let src_row = &src.rgba[src_start..src_start + row_bytes];
        let dst_row = &mut dst[dst_start..dst_start + row_bytes];
        for (s, d) in src_row.chunks_exact(4).zip(dst_row.chunks_exact_mut(4)) {
            let a = s[3];
            if a == 0 {
                // `dst` is already zero-initialized.
                continue;
            } else if a == 255 {
                d[0] = 255;
                d[1] = s[0];
                d[2] = s[1];
                d[3] = s[2];
            } else {
                let a16 = u16::from(a);
                d[0] = a;
                d[1] = ((u16::from(s[0]) * a16) / 255) as u8;
                d[2] = ((u16::from(s[1]) * a16) / 255) as u8;
                d[3] = ((u16::from(s[2]) * a16) / 255) as u8;
            }
        }
    }
}

/// Encodes crop rectangle `(x1, y1)..(x2, y2)` from `source` directly into a standard Adobe SWF
/// `DefineBitsLossless2` (tag 36, format 5: zlib-compressed premultiplied ARGB) body with exact
/// pre-allocated capacity and no intermediate crop or compressed-buffer copies.
fn encode_bits_lossless2_crop(
    character: u16,
    source: &AtlasImage<'_>,
    x1: u32,
    y1: u32,
    x2: u32,
    y2: u32,
) -> Vec<u8> {
    let out_w = x2.saturating_sub(x1).max(1);
    let out_h = y2.saturating_sub(y1).max(1);
    let total_bytes = (out_w as usize) * (out_h as usize) * 4;
    let encoded_len = 7 + zlib_stored_encoded_len(total_bytes);
    let mut body = Vec::with_capacity(encoded_len);
    body.extend_from_slice(&character.to_le_bytes());
    body.push(5); // BitmapFormat 5 = 32-bit ARGB
    body.extend_from_slice(&(out_w as u16).to_le_bytes());
    body.extend_from_slice(&(out_h as u16).to_le_bytes());

    let Some(src) = source.as_rgba() else {
        append_zlib_stored_zeros(&mut body, total_bytes);
        return body;
    };
    if x1 >= src.width || y1 >= src.height || x2 <= x1 || y2 <= y1 {
        append_zlib_stored_zeros(&mut body, total_bytes);
        return body;
    }

    if total_bytes <= 65535 {
        // Single stored DEFLATE block: premultiply directly into `body` (1 allocation total).
        body.extend_from_slice(&[0x78, 0x01, 0x01]);
        let len16 = total_bytes as u16;
        body.extend_from_slice(&len16.to_le_bytes());
        body.extend_from_slice(&(!len16).to_le_bytes());
        let pixel_start = body.len();
        body.resize(pixel_start + total_bytes, 0);
        premultiply_crop_into(
            src,
            x1,
            y1,
            x2,
            y2,
            out_w,
            &mut body[pixel_start..pixel_start + total_bytes],
        );
        let checksum = adler32(&body[pixel_start..pixel_start + total_bytes]);
        body.extend_from_slice(&checksum.to_be_bytes());
    } else {
        // Multi-block stored DEFLATE: premultiply directly from `src` (no `crop` copy) and write
        // stored blocks directly into `body` (no intermediate `compressed` copy).
        let mut premul = vec![0u8; total_bytes];
        premultiply_crop_into(src, x1, y1, x2, y2, out_w, &mut premul);
        append_zlib_stored(&mut body, &premul);
    }
    body
}

struct ExternalImage2Info {
    character_id: u32,
    width: u16,
    height: u16,
    export_name: String,
    file_name: String,
}

fn parse_external_image2(body: &[u8]) -> Result<ExternalImage2Info, SwfMovieError> {
    if body.len() < 12 {
        return Err(SwfMovieError::MalformedTag {
            tag_code: TAG_EXTERNAL_IMAGE2,
            reason: format!("body too short ({} bytes, need at least 12)", body.len()),
        });
    }
    let character_id = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
    let _fmt = u16::from_le_bytes([body[4], body[5]]);
    let width = u16::from_le_bytes([body[6], body[7]]);
    let height = u16::from_le_bytes([body[8], body[9]]);
    let export_len = usize::from(body[10]);
    let export_end = 11 + export_len;
    if export_end >= body.len() {
        return Err(SwfMovieError::MalformedTag {
            tag_code: TAG_EXTERNAL_IMAGE2,
            reason: "export name exceeds tag body".to_string(),
        });
    }
    let export_name = decode_latin1(&body[11..export_end]);
    let file_len = usize::from(body[export_end]);
    let file_start = export_end + 1;
    let file_end = file_start + file_len;
    if file_end > body.len() {
        return Err(SwfMovieError::MalformedTag {
            tag_code: TAG_EXTERNAL_IMAGE2,
            reason: "file name exceeds tag body".to_string(),
        });
    }
    let file_name = decode_latin1(&body[file_start..file_end]);
    Ok(ExternalImage2Info {
        character_id,
        width,
        height,
        export_name,
        file_name,
    })
}

fn file_stem_lower(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = match base.rfind('.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base,
    };
    stem.to_ascii_lowercase()
}

fn parse_assets_tag(
    code: u16,
    body: &[u8],
) -> Result<(Option<String>, Vec<(u16, String)>), SwfMovieError> {
    let mut pos = 0usize;
    let url = if code != TAG_EXPORT_ASSETS {
        let nul = body.iter().position(|&b| b == 0).ok_or_else(|| {
            SwfMovieError::MalformedTag {
                tag_code: code,
                reason: "unterminated import URL".to_string(),
            }
        })?;
        let s = decode_latin1(&body[..nul]);
        pos = nul + 1;
        if code == TAG_IMPORT_ASSETS2 {
            pos += 2; // reserved bytes
        }
        Some(s)
    } else {
        None
    };

    if pos + 2 > body.len() {
        return Err(SwfMovieError::MalformedTag {
            tag_code: code,
            reason: "truncated asset count".to_string(),
        });
    }
    let count = usize::from(u16::from_le_bytes([body[pos], body[pos + 1]]));
    pos += 2;
    let mut items = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        if pos + 2 > body.len() {
            return Err(SwfMovieError::MalformedTag {
                tag_code: code,
                reason: "truncated asset character id".to_string(),
            });
        }
        let character = u16::from_le_bytes([body[pos], body[pos + 1]]);
        pos += 2;
        let nul_rel = body[pos..].iter().position(|&b| b == 0).ok_or_else(|| {
            SwfMovieError::MalformedTag {
                tag_code: code,
                reason: "unterminated asset export name".to_string(),
            }
        })?;
        let name = decode_latin1(&body[pos..pos + nul_rel]);
        pos += nul_rel + 1;
        items.push((character, name));
    }
    Ok((url, items))
}

fn normalize_import_url(body: &[u8]) -> Vec<u8> {
    let Some(nul) = body.iter().position(|&b| b == 0) else {
        return body.to_vec();
    };
    let mut out = Vec::with_capacity(body.len());
    for &b in &body[..nul] {
        out.push(if b == b'\\' { b'/' } else { b });
    }
    out.extend_from_slice(&body[nul..]);
    out
}

fn encode_export_assets(items: &[(u16, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&(items.len() as u16).to_le_bytes());
    for &(id, name) in items {
        body.extend_from_slice(&id.to_le_bytes());
        body.extend_from_slice(&encode_latin1(name));
        body.push(0);
    }
    body
}

/// Extracts `{ export_name -> DefineFont3 body }` from an already-converted standard SWF movie.
pub fn extract_exported_fonts(swf_bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, SwfMovieError> {
    let (_version, body, header_end) = unpack_movie_body(swf_bytes)?;
    let tags = read_tags(&body, header_end, body.len())?;
    let mut fonts: BTreeMap<u16, Vec<u8>> = BTreeMap::new();
    let mut exports: Vec<(u16, String)> = Vec::new();
    for (code, tag_body) in tags {
        if code == TAG_DEFINE_FONT3 && tag_body.len() >= 2 {
            let id = u16::from_le_bytes([tag_body[0], tag_body[1]]);
            fonts.insert(id, tag_body.to_vec());
        } else if code == TAG_EXPORT_ASSETS {
            let (_, items) = parse_assets_tag(code, tag_body)?;
            exports.extend(items);
        }
    }
    let mut result = BTreeMap::new();
    for (id, name) in exports {
        if let Some(font_body) = fonts.get(&id) {
            result.insert(name, font_body.clone());
        }
    }
    Ok(result)
}

/// Detects `{ font_name -> [alias] }` from `"$Alias = Font Name"` sample `DefineEditText` tags
/// (`tools/gfx_to_swf.py:font_aliases`; UNVERIFIED).
fn detect_font_aliases(tags: &[(u16, &[u8])]) -> BTreeMap<String, Vec<String>> {
    let mut aliases: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &(code, body) in tags {
        if code != TAG_EDIT_TEXT || !body.contains(&b'$') {
            continue;
        }
        let latin = decode_latin1(body);
        let html_stripped = strip_html_tags(&latin);
        let stripped: Cow<'_, str> = if html_stripped.contains("&nbsp;") {
            Cow::Owned(html_stripped.replace("&nbsp;", " "))
        } else {
            Cow::Borrowed(&html_stripped)
        };
        let bytes = stripped.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'$' {
                let alias_start = i;
                i += 1;
                while i < bytes.len() && is_word_byte(bytes[i]) {
                    i += 1;
                }
                if i > alias_start + 1 {
                    let alias = &stripped[alias_start..i];
                    let mut j = i;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == b'=' {
                        j += 1;
                        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        let name_start = j;
                        while j < bytes.len() && bytes[j] != 0 && bytes[j] != b'<' {
                            j += 1;
                        }
                        let font_name = stripped[name_start..j].trim();
                        if !font_name.is_empty() {
                            aliases
                                .entry(font_name.to_string())
                                .or_default()
                                .push(alias.to_string());
                        }
                        i = j;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }
    aliases
}

/// Removes `<[^>]+>` HTML tags (only when a closing `>` is present), matching `re.sub(r'<[^>]+>', '', s)`.
fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find('>') {
            if close == 0 {
                // Empty `<>` is not matched by `<[^>]+>`
                out.push_str("<>");
            }
            rest = &after_open[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

// ------------------------------------------------------------------------------------------------ 6. Localization (.int + DefineEditText + DoAction)

/// Loads UE3 `*.int` localization files from `dir` into a lowercase `"file.section.key"` -> value
/// map, applying `Patched*.int` overrides after their base files (`tools/gfx_to_swf.py:load_localization`).
pub fn load_localization(dir: &Path) -> Result<BTreeMap<String, String>, SwfMovieError> {
    load_localization_cached(dir).map(|cached| cached.table.clone())
}

fn load_localization_cached(dir: &Path) -> Result<Arc<CachedLocalization>, SwfMovieError> {
    let entries = std::fs::read_dir(dir).map_err(|e| SwfMovieError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })?;
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| SwfMovieError::Io {
            path: dir.display().to_string(),
            message: e.to_string(),
        })?;
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("int"))
        {
            let lower_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            files.push((path, lower_name));
        }
    }
    // Sort base files first, `Patched*` files second (lexicographically within each group).
    files.sort_by(|(_, an), (_, bn)| {
        let ap = an.starts_with("patched");
        let bp = bn.starts_with("patched");
        ap.cmp(&bp).then_with(|| an.cmp(bn))
    });

    const SMALL_INT_HASH_LIMIT: u64 = 4 * 1024;
    let mut key_files: Vec<(String, u64, Option<u128>, (u64, u64))> =
        Vec::with_capacity(files.len());
    let mut pre_read: Vec<Option<Vec<u8>>> = Vec::with_capacity(files.len());
    let mut can_cache = true;
    for (path, lower_name) in &files {
        match std::fs::metadata(path) {
            Ok(meta) => {
                let len = meta.len();
                let mtime_nanos = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos());
                let small_digest = if len <= SMALL_INT_HASH_LIMIT {
                    match std::fs::read(path) {
                        Ok(raw) => {
                            let d = hash128_bytes(&raw);
                            pre_read.push(Some(raw));
                            d
                        }
                        Err(_) => {
                            can_cache = false;
                            pre_read.push(None);
                            (0, 0)
                        }
                    }
                } else {
                    pre_read.push(None);
                    (0, 0)
                };
                key_files.push((lower_name.clone(), len, mtime_nanos, small_digest));
            }
            Err(_) => {
                can_cache = false;
                pre_read.push(None);
            }
        }
    }

    let parse_all = || -> Result<(CachedLocalization, usize), SwfMovieError> {
        let mut table = BTreeMap::new();
        let mut approx_bytes: usize = 64;
        for (idx, (path, _)) in files.iter().enumerate() {
            let owned_raw;
            let raw: &[u8] = if let Some(ref bytes) = pre_read[idx] {
                bytes.as_slice()
            } else {
                owned_raw = std::fs::read(path).map_err(|e| SwfMovieError::Io {
                    path: path.display().to_string(),
                    message: e.to_string(),
                })?;
                &owned_raw
            };
            let text = decode_int_text(raw);
            let raw_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let stem = if raw_stem.len() >= 7 && raw_stem[..7].eq_ignore_ascii_case("patched") {
                &raw_stem[7..]
            } else {
                raw_stem
            };
            let stem_lower = stem.to_ascii_lowercase();
            let mut section_prefix: Option<String> = None;
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
                    let sec = &line[1..line.len() - 1];
                    let mut prefix = String::with_capacity(stem_lower.len() + 1 + sec.len() + 1);
                    prefix.push_str(&stem_lower);
                    prefix.push('.');
                    for ch in sec.chars() {
                        prefix.push(ch.to_ascii_lowercase());
                    }
                    prefix.push('.');
                    section_prefix = Some(prefix);
                } else if let Some(prefix) = section_prefix.as_deref()
                    && !line.starts_with(';')
                    && let Some((key, val)) = line.split_once('=')
                {
                    let key_trimmed = key.trim();
                    let mut full_key = String::with_capacity(prefix.len() + key_trimmed.len());
                    full_key.push_str(prefix);
                    for ch in key_trimmed.chars() {
                        full_key.push(ch.to_ascii_lowercase());
                    }
                    let cleaned = val.trim().trim_matches('"').to_string();
                    approx_bytes = approx_bytes
                        .saturating_add(full_key.len() + cleaned.len() + 64);
                    table.insert(full_key, cleaned);
                }
            }
        }
        let digest = (!table.is_empty()).then(|| localization_digest(&table));
        Ok((CachedLocalization { table, digest }, approx_bytes))
    };

    if !can_cache {
        return parse_all().map(|(loc, _)| Arc::new(loc));
    }

    let key = LocalizationCacheKey {
        dir: normalize_path_key(dir),
        files: key_files,
    };
    localization_cache().get_or_try_insert_with(key, parse_all)
}

pub(crate) fn decode_int_text(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        decode_latin1(raw)
    }
}

/// Replaces `$File.Section.Key` tokens in `raw` UTF-8 bytes using `table`.
fn translate_tokens(
    raw: &[u8],
    table: &BTreeMap<String, String>,
    counts: &mut LocalizationCounts,
) -> Vec<u8> {
    if !raw.contains(&b'$') {
        return raw.to_vec();
    }
    let text = String::from_utf8_lossy(raw);
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$'
            && let Some(end) = match_token_end(bytes, i + 1)
        {
            let key = text[i + 1..end].to_ascii_lowercase();
            if let Some(value) = table.get(&key) {
                counts.translated += 1;
                out.push_str(value);
            } else {
                counts.untranslated += 1;
                out.push_str(&text[i..end]);
            }
            i = end;
            continue;
        }
        // Advance one UTF-8 char.
        let ch = text[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out.into_bytes()
}

/// If `bytes[start..]` begins with `[A-Za-z0-9_]+\.[A-Za-z0-9_]+\.[A-Za-z0-9_]+`, returns the end
/// index of the 3-segment token.
fn match_token_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    for seg in 0..3 {
        let seg_start = pos;
        while pos < bytes.len() && is_word_byte(bytes[pos]) {
            pos += 1;
        }
        if pos == seg_start {
            return None;
        }
        if seg < 2 {
            if pos >= bytes.len() || bytes[pos] != b'.' {
                return None;
            }
            pos += 1;
        }
    }
    Some(pos)
}

fn count_tokens_in_bytes(data: &[u8]) -> usize {
    let mut count = 0usize;
    let mut i = 0usize;
    while i < data.len() {
        if data[i] == b'$'
            && let Some(end) = match_token_end(data, i + 1)
        {
            count += 1;
            i = end;
            continue;
        }
        i += 1;
    }
    count
}

/// Replaces `$File.Section.Key` tokens in a `DefineEditText` (tag 37) initial text string.
fn localize_edit_text(
    body: &[u8],
    table: &BTreeMap<String, String>,
    counts: &mut LocalizationCounts,
) -> Vec<u8> {
    if table.is_empty() || body.len() < 4 || body.last() != Some(&0) {
        return body.to_vec();
    }
    let rect_bits = usize::from(body[2] >> 3);
    let flags_at = 2 + (5 + 4 * rect_bits).div_ceil(8);
    if flags_at >= body.len() || (body[flags_at] & 0x80) == 0 {
        return body.to_vec();
    }
    let Some(prev_nul) = body[..body.len() - 1].iter().rposition(|&b| b == 0) else {
        return body.to_vec();
    };
    let start = prev_nul + 1;
    let translated = translate_tokens(&body[start..body.len() - 1], table, counts);
    let mut out = Vec::with_capacity(start + translated.len() + 1);
    out.extend_from_slice(&body[..start]);
    out.extend_from_slice(&translated);
    out.push(0);
    out
}

/// Translates `$File.Section.Key` strings in AVM1 `ConstantPool` (`0x88`) and `Push` (`0x96`)
/// payloads, re-measuring branch/function/`With`/`Try` distances (`tools/gfx_to_swf.py:localize_actions`).
fn localize_actions(
    code: &[u8],
    table: &BTreeMap<String, String>,
    counts: &mut LocalizationCounts,
) -> Vec<u8> {
    if table.is_empty() || !code.contains(&b'$') {
        return code.to_vec();
    }

    let mut records: Vec<(usize, u8, Option<&[u8]>)> =
        Vec::with_capacity((code.len() / 4).clamp(8, 8192));
    let mut pos = 0usize;
    while pos < code.len() && code[pos] != 0 {
        let op = code[pos];
        if op >= 0x80 {
            if pos + 3 > code.len() {
                counts.script_skipped += count_tokens_in_bytes(code);
                return code.to_vec();
            }
            let size = usize::from(u16::from_le_bytes([code[pos + 1], code[pos + 2]]));
            let end = pos + 3 + size;
            if end > code.len() {
                counts.script_skipped += count_tokens_in_bytes(code);
                return code.to_vec();
            }
            records.push((pos, op, Some(&code[pos + 3..end])));
            pos = end;
        } else {
            records.push((pos, op, None));
            pos += 1;
        }
    }
    let tail = pos;

    let mut local = LocalizationCounts::default();
    let mut payloads: Vec<Option<Cow<'_, [u8]>>> = Vec::with_capacity(records.len());
    for &(_, op, data) in &records {
        match (op, data) {
            (0x88 | 0x96, Some(bytes)) => {
                let Some(updated) = translate_action_strings(op, bytes, table, &mut local) else {
                    counts.script_skipped += count_tokens_in_bytes(code);
                    return code.to_vec();
                };
                if updated.len() > usize::from(u16::MAX) {
                    counts.script_skipped += count_tokens_in_bytes(code);
                    return code.to_vec();
                }
                payloads.push(Some(Cow::Owned(updated)));
            }
            (_, Some(bytes)) => payloads.push(Some(Cow::Borrowed(bytes))),
            (_, None) => payloads.push(None),
        }
    }

    if local.translated == 0 && local.untranslated == 0 {
        return code.to_vec();
    }

    // `records` offsets are strictly increasing; store a flat sorted table for O(log N) lookup
    // with one allocation instead of a BTreeMap.
    let mut moved: Vec<(usize, usize)> = Vec::with_capacity(records.len() + 1);
    let mut new_pos = 0usize;
    for (&(old, _, _), data) in records.iter().zip(&payloads) {
        moved.push((old, new_pos));
        new_pos += match data {
            None => 1,
            Some(b) => 3 + b.len(),
        };
    }
    moved.push((tail, new_pos));

    let lookup_moved = |old_to: usize| -> Option<usize> {
        moved
            .binary_search_by_key(&old_to, |&(old, _)| old)
            .ok()
            .map(|idx| moved[idx].1)
    };

    let distance = |old_to: usize, new_from: usize| -> Option<isize> {
        let new_to = lookup_moved(old_to)?;
        Some(new_to as isize - new_from as isize)
    };

    for i in 0..records.len() {
        let (old, op, orig) = records[i];
        let Some(orig_bytes) = orig else { continue };
        let Some(payload_cow) = payloads[i].as_mut() else {
            continue;
        };
        let old_end = old + 3 + orig_bytes.len();
        let new_end = moved[i].1 + 3 + payload_cow.len();
        let ok = match op {
            // Jump / If: s16 offset from action's end.
            0x99 | 0x9D => {
                if orig_bytes.len() < 2 {
                    false
                } else {
                    let off = i16::from_le_bytes([orig_bytes[0], orig_bytes[1]]);
                    let target = (old_end as isize).checked_add(isize::from(off));
                    if let Some(t) = target
                        && t >= 0
                        && let Some(delta) = distance(t as usize, new_end)
                        && let Ok(d16) = i16::try_from(delta)
                    {
                        payload_cow.to_mut()[0..2].copy_from_slice(&d16.to_le_bytes());
                        true
                    } else {
                        false
                    }
                }
            }
            // DefineFunction / DefineFunction2 / With: trailing u16 body size.
            0x9B | 0x8E | 0x94 => {
                if payload_cow.len() < 2 {
                    false
                } else {
                    let n = payload_cow.len();
                    let size = usize::from(u16::from_le_bytes([
                        payload_cow[n - 2],
                        payload_cow[n - 1],
                    ]));
                    if let Some(target) = old_end.checked_add(size)
                        && let Some(delta) = distance(target, new_end)
                        && let Ok(d16) = u16::try_from(delta)
                    {
                        payload_cow.to_mut()[n - 2..n].copy_from_slice(&d16.to_le_bytes());
                        true
                    } else {
                        false
                    }
                }
            }
            // Try: three u16 block sizes at bytes 1..7.
            0x8F => {
                if payload_cow.len() < 7 {
                    false
                } else {
                    let s0 = usize::from(u16::from_le_bytes([payload_cow[1], payload_cow[2]]));
                    let s1 = usize::from(u16::from_le_bytes([payload_cow[3], payload_cow[4]]));
                    let s2 = usize::from(u16::from_le_bytes([payload_cow[5], payload_cow[6]]));
                    let b0 = old_end.checked_add(s0);
                    let b1 = b0.and_then(|v| v.checked_add(s1));
                    let b2 = b1.and_then(|v| v.checked_add(s2));
                    if let (Some(b0), Some(b1), Some(b2)) = (b0, b1, b2)
                        && let Some(n1) = lookup_moved(b0)
                        && let Some(n2) = lookup_moved(b1)
                        && let Some(d0) = distance(b0, new_end)
                        && let Some(d1) = distance(b1, n1)
                        && let Some(d2) = distance(b2, n2)
                        && let (Ok(u0), Ok(u1), Ok(u2)) =
                            (u16::try_from(d0), u16::try_from(d1), u16::try_from(d2))
                    {
                        let new_bytes = payload_cow.to_mut();
                        new_bytes[1..3].copy_from_slice(&u0.to_le_bytes());
                        new_bytes[3..5].copy_from_slice(&u1.to_le_bytes());
                        new_bytes[5..7].copy_from_slice(&u2.to_le_bytes());
                        true
                    } else {
                        false
                    }
                }
            }
            _ => true,
        };
        if !ok {
            counts.script_skipped += count_tokens_in_bytes(code);
            return code.to_vec();
        }
    }

    counts.translated += local.translated;
    counts.untranslated += local.untranslated;

    let mut out = Vec::with_capacity(new_pos + (code.len() - tail));
    for (&(_, op, _), data) in records.iter().zip(&payloads) {
        out.push(op);
        if let Some(bytes) = data {
            out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(bytes);
        }
    }
    out.extend_from_slice(&code[tail..]);
    out
}

fn translate_action_strings(
    op: u8,
    data: &[u8],
    table: &BTreeMap<String, String>,
    counts: &mut LocalizationCounts,
) -> Option<Vec<u8>> {
    if op == 0x88 {
        if data.len() < 2 {
            return None;
        }
        let mut out = Vec::with_capacity(data.len());
        out.extend_from_slice(&data[..2]);
        let mut pos = 2usize;
        while pos < data.len() {
            let nul_rel = data[pos..].iter().position(|&b| b == 0)?;
            let translated = translate_tokens(&data[pos..pos + nul_rel], table, counts);
            out.extend_from_slice(&translated);
            out.push(0);
            pos += nul_rel + 1;
        }
        return Some(out);
    }

    // ActionPush (0x96)
    let mut out = Vec::with_capacity(data.len());
    let mut pos = 0usize;
    while pos < data.len() {
        let kind = data[pos];
        if kind == 0 {
            let nul_rel = data[pos + 1..].iter().position(|&b| b == 0)?;
            let translated = translate_tokens(&data[pos + 1..pos + 1 + nul_rel], table, counts);
            out.push(0);
            out.extend_from_slice(&translated);
            out.push(0);
            pos += 1 + nul_rel + 1;
        } else {
            let extra = match kind {
                1 => 4, // float
                2 => 0, // null
                3 => 0, // undefined
                4 => 1, // register
                5 => 1, // boolean
                6 => 8, // double
                7 => 4, // integer
                8 => 1, // constant8
                9 => 2, // constant16
                _ => return None,
            };
            let end = pos + 1 + extra;
            if end > data.len() {
                return None;
            }
            out.extend_from_slice(&data[pos..end]);
            pos = end;
        }
    }
    Some(out)
}

// ------------------------------------------------------------------------------------------------ 7. GFX/CFX -> FWS converter

struct ImageEncodeJob<'a> {
    tag_idx: usize,
    character: u16,
    source: AtlasImage<'a>,
    x1: u32,
    y1: u32,
    x2: u32,
    y2: u32,
}

struct PlannedImageBatch<'a> {
    atlases: BTreeMap<usize, (ExternalImage2Info, u16, AtlasImage<'a>, bool)>,
    ext_meta: BTreeMap<usize, (ExternalImage2Info, bool)>,
    jobs: Vec<ImageEncodeJob<'a>>,
}

fn sprite_may_define_atlas(body: &[u8]) -> bool {
    if body.len() < 4 {
        return true;
    }
    let Ok(inner) = read_tags(body, 4, body.len()) else {
        return true;
    };
    inner
        .iter()
        .any(|&(c, _)| c == TAG_EXTERNAL_IMAGE2 || c == TAG_DEFINE_SPRITE)
}

fn encode_image_jobs(
    jobs: &[ImageEncodeJob<'_>],
    tag_count: usize,
    force_workers: Option<usize>,
) -> Result<Vec<Option<Vec<u8>>>, SwfMovieError> {
    let mut precomputed: Vec<Option<Vec<u8>>> = (0..tag_count).map(|_| None).collect();
    if jobs.is_empty() {
        return Ok(precomputed);
    }
    let workers = force_workers
        .unwrap_or_else(|| parallel_worker_count(jobs.len()))
        .min(jobs.len())
        .max(1);
    if workers <= 1 {
        for job in jobs {
            let body = encode_bits_lossless2_crop(
                job.character,
                &job.source,
                job.x1,
                job.y1,
                job.x2,
                job.y2,
            );
            if let Some(slot) = precomputed.get_mut(job.tag_idx) {
                *slot = Some(body);
            }
        }
        return Ok(precomputed);
    }

    let next = AtomicUsize::new(0);
    let mut worker_err: Option<SwfMovieError> = None;
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next_ref = &next;
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= jobs.len() {
                        break;
                    }
                    let job = &jobs[idx];
                    let body = encode_bits_lossless2_crop(
                        job.character,
                        &job.source,
                        job.x1,
                        job.y1,
                        job.x2,
                        job.y2,
                    );
                    local.push((job.tag_idx, body));
                }
                local
            }));
        }
        for handle in handles {
            match handle.join() {
                Ok(chunk) => {
                    for (tag_idx, body) in chunk {
                        if let Some(slot) = precomputed.get_mut(tag_idx) {
                            *slot = Some(body);
                        }
                    }
                }
                Err(_) => {
                    worker_err = Some(SwfMovieError::Io {
                        path: "swf_image_worker".to_string(),
                        message: "SWF image conversion worker panicked".to_string(),
                    });
                }
            }
        }
    });
    if let Some(err) = worker_err {
        return Err(err);
    }
    Ok(precomputed)
}

struct Converter<'a> {
    options: &'a ConvertOptions<'a>,
    aliases: BTreeMap<String, Vec<String>>,
    atlases: BTreeMap<u16, AtlasImage<'a>>,
    report: ConvertReport,
    force_image_workers: Option<usize>,
}

impl<'a> Converter<'a> {
    fn new(
        options: &'a ConvertOptions<'a>,
        aliases: BTreeMap<String, Vec<String>>,
        force_image_workers: Option<usize>,
    ) -> Self {
        Self {
            options,
            aliases,
            atlases: BTreeMap::new(),
            report: ConvertReport::default(),
            force_image_workers,
        }
    }

    fn load_atlas_image(
        &self,
        file_name: &str,
        export_name: &str,
        width: u16,
        height: u16,
    ) -> (AtlasImage<'a>, bool) {
        let out_w = u32::from(width.max(1));
        let out_h = u32::from(height.max(1));
        let stem = file_stem_lower(file_name);
        let found = self.options.textures.get(&stem).or_else(|| {
            if export_name.is_empty() {
                None
            } else {
                self.options.textures.get(&export_name.to_ascii_lowercase())
            }
        });
        match found {
            Some(img) if img.width == out_w && img.height == out_h => {
                (AtlasImage::Borrowed(img), true)
            }
            Some(img) => (AtlasImage::Owned(Arc::new(img.crop(0, 0, out_w, out_h))), true),
            None => (AtlasImage::Transparent, false),
        }
    }

    fn plan_image_batch(&self, tags: &[(u16, &[u8])]) -> PlannedImageBatch<'a> {
        let mut plan_atlases = self.atlases.clone();
        let mut atlases = BTreeMap::new();
        let mut ext_meta = BTreeMap::new();
        let mut jobs = Vec::new();

        for (tag_idx, &(code, body)) in tags.iter().enumerate() {
            match code {
                TAG_EXTERNAL_IMAGE2 => {
                    let Ok(info) = parse_external_image2(body) else {
                        break;
                    };
                    if body[2..4] == ATLAS_MARKER {
                        let atlas_index = u16::from_le_bytes([body[0], body[1]]);
                        let (atlas, found) = self.load_atlas_image(
                            &info.file_name,
                            &info.export_name,
                            info.width,
                            info.height,
                        );
                        plan_atlases.insert(atlas_index, atlas.clone());
                        atlases.insert(tag_idx, (info, atlas_index, atlas, found));
                    } else {
                        let (source, found) = self.load_atlas_image(
                            &info.file_name,
                            &info.export_name,
                            info.width,
                            info.height,
                        );
                        let character = (info.character_id & 0xFFFF) as u16;
                        let out_w = u32::from(info.width.max(1));
                        let out_h = u32::from(info.height.max(1));
                        ext_meta.insert(tag_idx, (info, found));
                        jobs.push(ImageEncodeJob {
                            tag_idx,
                            character,
                            source,
                            x1: 0,
                            y1: 0,
                            x2: out_w,
                            y2: out_h,
                        });
                    }
                }
                TAG_SUB_IMAGE => {
                    if body.len() < 12 {
                        break;
                    }
                    let character = u16::from_le_bytes([body[0], body[1]]);
                    let atlas_index = u16::from_le_bytes([body[2], body[3]]);
                    let x1 = u16::from_le_bytes([body[4], body[5]]);
                    let y1 = u16::from_le_bytes([body[6], body[7]]);
                    let x2 = u16::from_le_bytes([body[8], body[9]]);
                    let y2 = u16::from_le_bytes([body[10], body[11]]);
                    if x2 <= x1 || y2 <= y1 {
                        break;
                    }
                    let Some(atlas) = plan_atlases.get(&atlas_index) else {
                        break;
                    };
                    jobs.push(ImageEncodeJob {
                        tag_idx,
                        character,
                        source: atlas.clone(),
                        x1: u32::from(x1),
                        y1: u32::from(y1),
                        x2: u32::from(x2),
                        y2: u32::from(y2),
                    });
                }
                TAG_DEFINE_SPRITE => {
                    if sprite_may_define_atlas(body) {
                        break;
                    }
                }
                _ => {}
            }
        }

        PlannedImageBatch {
            atlases,
            ext_meta,
            jobs,
        }
    }

    fn convert_import(&mut self, out: &mut Vec<u8>, code: u16, raw_body: &[u8]) -> Result<(), SwfMovieError> {
        let body = normalize_import_url(raw_body);
        let Some(libs) = self.options.font_libraries else {
            write_tag(out, code, &body);
            return Ok(());
        };
        let (url_opt, items) = parse_assets_tag(code, &body)?;
        let url = url_opt.unwrap_or_default();
        let lower = url.to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower);
        let Some(fonts) = libs.get(&lower).or_else(|| libs.get(base)) else {
            write_tag(out, code, &body);
            return Ok(());
        };
        if items.is_empty() || items.iter().any(|(_, name)| !fonts.contains_key(name)) {
            write_tag(out, code, &body);
            return Ok(());
        }

        // Inline font-only import (avoids Ruffle stopping preload on nested library imports).
        for &(character, ref name) in &items {
            let font_body = &fonts[name];
            if font_body.len() < 2 {
                continue;
            }
            let mut rebound = Vec::with_capacity(font_body.len());
            rebound.extend_from_slice(&character.to_le_bytes());
            rebound.extend_from_slice(&font_body[2..]);
            write_tag(out, TAG_DEFINE_FONT3, &rebound);
            self.report.inlined_fonts.push(InlinedFontReport {
                character_id: character,
                name: name.clone(),
                from_url: url.clone(),
            });
        }
        let export_refs: Vec<(u16, &str)> = items.iter().map(|(id, n)| (*id, n.as_str())).collect();
        write_tag(out, TAG_EXPORT_ASSETS, &encode_export_assets(&export_refs));
        Ok(())
    }

    fn convert_tags(&mut self, tags: &[(u16, &[u8])], depth: usize) -> Result<Vec<u8>, SwfMovieError> {
        const MAX_SPRITE_DEPTH: usize = 8;

        let mut planned_atlases: BTreeMap<usize, (ExternalImage2Info, u16, AtlasImage<'a>, bool)> =
            BTreeMap::new();
        let mut planned_ext_meta: BTreeMap<usize, (ExternalImage2Info, bool)> = BTreeMap::new();
        let mut precomputed_images: Vec<Option<Vec<u8>>> = Vec::new();

        if depth == 0 {
            let image_tag_count = tags
                .iter()
                .filter(|&&(c, _)| c == TAG_EXTERNAL_IMAGE2 || c == TAG_SUB_IMAGE)
                .count();
            let want_batch = image_tag_count >= PARALLEL_IMAGE_THRESHOLD
                || self.force_image_workers.is_some_and(|w| w > 1);
            if want_batch && image_tag_count > 0 {
                let batch = self.plan_image_batch(tags);
                let workers = self
                    .force_image_workers
                    .unwrap_or_else(|| parallel_worker_count(batch.jobs.len()));
                if batch.jobs.len() >= PARALLEL_IMAGE_THRESHOLD || workers > 1 {
                    precomputed_images =
                        encode_image_jobs(&batch.jobs, tags.len(), self.force_image_workers)?;
                    planned_atlases = batch.atlases;
                    planned_ext_meta = batch.ext_meta;
                }
            }
        }

        // Pre-allocate validated output capacity from input tag sizes + already-encoded bitmaps.
        let mut est_out: usize = 0;
        for (idx, &(code, body)) in tags.iter().enumerate() {
            if let Some(Some(pre)) = precomputed_images.get(idx) {
                est_out = est_out.saturating_add(6 + pre.len());
            } else if code < 1000 {
                est_out = est_out.saturating_add(6 + body.len());
            }
        }
        let mut out = Vec::with_capacity(est_out);

        for (tag_idx, &(code, body)) in tags.iter().enumerate() {
            match code {
                TAG_EXTERNAL_IMAGE2 => {
                    if let Some((info, atlas_index, atlas, found)) = planned_atlases.remove(&tag_idx)
                    {
                        self.atlases.insert(atlas_index, atlas);
                        self.report.external_images.push(ExternalImageReport {
                            character_id: info.character_id,
                            is_atlas: true,
                            atlas_index: Some(atlas_index),
                            width: info.width,
                            height: info.height,
                            export_name: info.export_name,
                            file_name: info.file_name,
                            found,
                        });
                        continue;
                    }
                    if let Some(lossless) =
                        precomputed_images.get_mut(tag_idx).and_then(Option::take)
                        && let Some((info, found)) = planned_ext_meta.remove(&tag_idx)
                    {
                        write_tag(&mut out, TAG_BITS_LOSSLESS2, &lossless);
                        self.report.external_images.push(ExternalImageReport {
                            character_id: info.character_id,
                            is_atlas: false,
                            atlas_index: None,
                            width: info.width,
                            height: info.height,
                            export_name: info.export_name,
                            file_name: info.file_name,
                            found,
                        });
                        continue;
                    }
                    let info = parse_external_image2(body)?;
                    if body[2..4] == ATLAS_MARKER {
                        let atlas_index = u16::from_le_bytes([body[0], body[1]]);
                        let (atlas, found) = self.load_atlas_image(
                            &info.file_name,
                            &info.export_name,
                            info.width,
                            info.height,
                        );
                        self.atlases.insert(atlas_index, atlas);
                        self.report.external_images.push(ExternalImageReport {
                            character_id: info.character_id,
                            is_atlas: true,
                            atlas_index: Some(atlas_index),
                            width: info.width,
                            height: info.height,
                            export_name: info.export_name,
                            file_name: info.file_name,
                            found,
                        });
                    } else {
                        let (source, found) = self.load_atlas_image(
                            &info.file_name,
                            &info.export_name,
                            info.width,
                            info.height,
                        );
                        let character = (info.character_id & 0xFFFF) as u16;
                        let out_w = u32::from(info.width.max(1));
                        let out_h = u32::from(info.height.max(1));
                        let lossless =
                            encode_bits_lossless2_crop(character, &source, 0, 0, out_w, out_h);
                        write_tag(&mut out, TAG_BITS_LOSSLESS2, &lossless);
                        self.report.external_images.push(ExternalImageReport {
                            character_id: info.character_id,
                            is_atlas: false,
                            atlas_index: None,
                            width: info.width,
                            height: info.height,
                            export_name: info.export_name,
                            file_name: info.file_name,
                            found,
                        });
                    }
                }
                TAG_SUB_IMAGE => {
                    if let Some(lossless) =
                        precomputed_images.get_mut(tag_idx).and_then(Option::take)
                    {
                        write_tag(&mut out, TAG_BITS_LOSSLESS2, &lossless);
                        self.report.sub_images += 1;
                        continue;
                    }
                    if body.len() < 12 {
                        return Err(SwfMovieError::MalformedTag {
                            tag_code: TAG_SUB_IMAGE,
                            reason: format!(
                                "DefineSubImage body too short ({} bytes, need 12)",
                                body.len()
                            ),
                        });
                    }
                    let character = u16::from_le_bytes([body[0], body[1]]);
                    let atlas_index = u16::from_le_bytes([body[2], body[3]]);
                    let x1 = u16::from_le_bytes([body[4], body[5]]);
                    let y1 = u16::from_le_bytes([body[6], body[7]]);
                    let x2 = u16::from_le_bytes([body[8], body[9]]);
                    let y2 = u16::from_le_bytes([body[10], body[11]]);
                    if x2 <= x1 || y2 <= y1 {
                        return Err(SwfMovieError::InvalidSubImageRect {
                            character,
                            x1,
                            y1,
                            x2,
                            y2,
                        });
                    }
                    let atlas = self.atlases.get(&atlas_index).ok_or(
                        SwfMovieError::UnknownAtlas {
                            character,
                            atlas: atlas_index,
                        },
                    )?;
                    let lossless = encode_bits_lossless2_crop(
                        character,
                        atlas,
                        u32::from(x1),
                        u32::from(y1),
                        u32::from(x2),
                        u32::from(y2),
                    );
                    write_tag(&mut out, TAG_BITS_LOSSLESS2, &lossless);
                    self.report.sub_images += 1;
                }
                TAG_DEFINE_SPRITE => {
                    if depth >= MAX_SPRITE_DEPTH {
                        return Err(SwfMovieError::MalformedTag {
                            tag_code: TAG_DEFINE_SPRITE,
                            reason: format!(
                                "DefineSprite nesting depth exceeds maximum ({MAX_SPRITE_DEPTH})"
                            ),
                        });
                    }
                    if body.len() < 4 {
                        return Err(SwfMovieError::MalformedTag {
                            tag_code: TAG_DEFINE_SPRITE,
                            reason: "DefineSprite body shorter than 4 bytes".to_string(),
                        });
                    }
                    let inner_tags = read_tags(body, 4, body.len())?;
                    let inner_bytes = self.convert_tags(&inner_tags, depth + 1)?;
                    let mut sprite = Vec::with_capacity(4 + inner_bytes.len());
                    sprite.extend_from_slice(&body[..4]);
                    sprite.extend_from_slice(&inner_bytes);
                    write_tag(&mut out, TAG_DEFINE_SPRITE, &sprite);
                }
                TAG_COMPACTED_FONT => {
                    let mut font = decode_compacted_font(body)?;
                    let font3 = encode_define_font3(&mut font);
                    write_tag(&mut out, TAG_DEFINE_FONT3, &font3);
                    let exported_aliases = self
                        .aliases
                        .get(&font.name)
                        .cloned()
                        .unwrap_or_default();
                    if !exported_aliases.is_empty() {
                        let items: Vec<(u16, &str)> = exported_aliases
                            .iter()
                            .map(|a| (font.id, a.as_str()))
                            .collect();
                        write_tag(&mut out, TAG_EXPORT_ASSETS, &encode_export_assets(&items));
                    }
                    self.report.fonts.push(ConvertedFontReport {
                        font_id: font.id,
                        name: font.name,
                        glyph_count: font.glyphs.len(),
                        skipped_glyphs: font.skipped,
                        exported_aliases,
                    });
                }
                TAG_EDIT_TEXT => {
                    if let Some(table) = self.options.localization {
                        let localized =
                            localize_edit_text(body, table, &mut self.report.localization);
                        write_tag(&mut out, code, &localized);
                    } else {
                        write_tag(&mut out, code, body);
                    }
                }
                TAG_DO_ACTION => {
                    if let Some(table) = self.options.localization {
                        let localized =
                            localize_actions(body, table, &mut self.report.localization);
                        write_tag(&mut out, code, &localized);
                    } else {
                        write_tag(&mut out, code, body);
                    }
                }
                TAG_DO_INIT_ACTION => {
                    if let Some(table) = self.options.localization
                        && body.len() >= 2
                    {
                        let localized =
                            localize_actions(&body[2..], table, &mut self.report.localization);
                        let mut combined = Vec::with_capacity(2 + localized.len());
                        combined.extend_from_slice(&body[..2]);
                        combined.extend_from_slice(&localized);
                        write_tag(&mut out, code, &combined);
                    } else {
                        write_tag(&mut out, code, body);
                    }
                }
                TAG_IMPORT_ASSETS | TAG_IMPORT_ASSETS2 => {
                    self.convert_import(&mut out, code, body)?;
                }
                c if c >= 1000 => {
                    *self.report.dropped_scaleform_tags.entry(c).or_insert(0) += 1;
                }
                _ => {
                    write_tag(&mut out, code, body);
                }
            }
        }
        Ok(out)
    }
}

/// Converts a raw Scaleform (`CFX`/`GFX`) or Flash (`CWS`/`FWS`) movie into standard uncompressed
/// `FWS` bytes ready for Ruffle, rewriting Scaleform compacted fonts, external images, sub-images,
/// font-only imports, and `$File.Section.Key` localization tokens.
pub fn convert_gfx_to_swf(
    raw: &[u8],
    options: &ConvertOptions<'_>,
) -> Result<ConvertedSwf, SwfMovieError> {
    convert_gfx_to_swf_internal(raw, options, None)
}

fn convert_gfx_to_swf_internal(
    raw: &[u8],
    options: &ConvertOptions<'_>,
    force_image_workers: Option<usize>,
) -> Result<ConvertedSwf, SwfMovieError> {
    let (version, body, header_end) = unpack_movie_body(raw)?;
    let tags = read_tags(&body, header_end, body.len())?;
    let aliases = if tags
        .iter()
        .any(|&(c, _)| c == TAG_COMPACTED_FONT || c == TAG_DEFINE_SPRITE)
    {
        detect_font_aliases(&tags)
    } else {
        BTreeMap::new()
    };

    let mut converter = Converter::new(options, aliases, force_image_workers);
    let converted_tags = converter.convert_tags(&tags, 0)?;

    let total_len = 8usize
        .checked_add(header_end)
        .and_then(|n| n.checked_add(converted_tags.len()))
        .ok_or_else(|| SwfMovieError::InvalidHeader("converted SWF length overflow".to_string()))?;
    let total_u32 = u32::try_from(total_len).map_err(|_| {
        SwfMovieError::InvalidHeader(format!("converted SWF too large ({total_len} bytes)"))
    })?;

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"FWS");
    out.push(version);
    out.extend_from_slice(&total_u32.to_le_bytes());
    out.extend_from_slice(&body[..header_end]);
    out.extend_from_slice(&converted_tags);

    converter.report.swf_version = version;
    converter.report.output_bytes = total_len;
    Ok(ConvertedSwf {
        bytes: out,
        report: converter.report,
    })
}

fn convert_extracted_movie_cached(
    package: &Package,
    package_fp: &PackageFingerprint,
    movie: &ExtractedSwfMovie,
    texture_exports: &[i32],
    tfc_root: &Path,
    localization: Option<(&BTreeMap<String, String>, (usize, u64, u64))>,
    font_libraries: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
) -> Result<Arc<ConvertedSwf>, SwfMovieError> {
    let loc_table = localization.map(|(t, _)| t);
    let font_libs = font_libraries.map(|(f, _)| f);
    let Some((textures_hi, textures_lo)) = textures_payload_digest(package, texture_exports) else {
        let textures = extract_swf_texture_exports(package, texture_exports, tfc_root, None)?;
        let opts = ConvertOptions {
            textures: &textures,
            localization: loc_table,
            font_libraries: font_libs,
        };
        return convert_gfx_to_swf(&movie.raw_data, &opts).map(Arc::new);
    };
    let (raw_hi, raw_lo) = hash128_bytes(&movie.raw_data);
    let key = ConvertedSwfCacheKey {
        package: package_fp.clone(),
        export_index: movie.export_index,
        raw_hi,
        raw_lo,
        textures_hi,
        textures_lo,
        tfc_root: normalize_path_key(tfc_root),
        loc_digest: localization.map(|(_, d)| d),
        font_libs_digest: font_libraries.map(|(_, d)| d),
    };
    converted_swf_cache().get_or_try_insert_with(key, || {
        let textures = extract_swf_texture_exports(package, texture_exports, tfc_root, None)?;
        let opts = ConvertOptions {
            textures: &textures,
            localization: loc_table,
            font_libraries: font_libs,
        };
        let converted = convert_gfx_to_swf(&movie.raw_data, &opts)?;
        let approx_bytes = converted.bytes.len() + 256;
        Ok((converted, approx_bytes))
    })
}

fn convert_package_movie_cached_arc(
    package: &Package,
    package_fp: &PackageFingerprint,
    export_path: &str,
    tfc_root: &Path,
    localization: Option<(&BTreeMap<String, String>, (usize, u64, u64))>,
    font_libraries: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
) -> Result<Arc<ConvertedSwf>, SwfMovieError> {
    let idx = find_swf_movie_with_fp(package, package_fp, export_path)?.ok_or_else(|| {
        SwfMovieError::MovieNotFound {
            movie_path: export_path.to_string(),
            package: package.name.clone(),
        }
    })?;
    let movie = extract_swf_movie_with_offset_fp(
        package,
        package_fp,
        idx,
        SWF_MOVIE_PROPERTY_OFFSET,
    )?;
    convert_extracted_movie_cached(
        package,
        package_fp,
        &movie,
        &movie.texture_exports,
        tfc_root,
        localization,
        font_libraries,
    )
}

fn load_font_library_cached(
    startup: &Package,
    startup_fp: &PackageFingerprint,
    cooked: &Path,
) -> Result<(Arc<ConvertedSwf>, Arc<CachedFontLibrary>), SwfMovieError> {
    let fonts_swf = convert_package_movie_cached_arc(
        startup,
        startup_fp,
        "UI_FontsEn.FontsEn",
        cooked,
        None,
        None,
    )?;
    let (digest_hi, digest_lo) = hash128_bytes(&fonts_swf.bytes);
    let key = FontLibraryCacheKey {
        bytes_len: fonts_swf.bytes.len(),
        digest_hi,
        digest_lo,
    };
    let lib = font_library_cache().get_or_try_insert_with(key, || -> Result<_, SwfMovieError> {
        let exported_fonts = extract_exported_fonts(&fonts_swf.bytes)?;
        let mut approx_bytes: usize = 128;
        for (name, body) in &exported_fonts {
            approx_bytes = approx_bytes.saturating_add(name.len() + body.len() + 64);
        }
        let mut font_libs: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
        font_libs.insert(FONT_LIBRARY_NAME.to_string(), exported_fonts);
        let font_libs_digest = font_libraries_digest(&font_libs);
        Ok((
            CachedFontLibrary {
                font_libs,
                font_libs_digest,
            },
            approx_bytes,
        ))
    })?;
    Ok((fonts_swf, lib))
}

/// Convenience helper: finds `export_path` in `package`, extracts its `RawData` and decoded
/// `Texture2D` exports, and converts it to standard uncompressed `FWS` bytes.
pub fn convert_package_movie(
    package: &Package,
    export_path: &str,
    tfc_root: &Path,
    localization: Option<&BTreeMap<String, String>>,
    font_libraries: Option<&BTreeMap<String, BTreeMap<String, Vec<u8>>>>,
) -> Result<ConvertedSwf, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    convert_package_movie_with_cache_dir(
        package,
        export_path,
        tfc_root,
        localization,
        font_libraries,
        default_dir.as_deref(),
    )
}

/// Like [`convert_package_movie`], with an explicit on-disk cache directory (`None` disables
/// disk caching; `OPENWILLOW_DISABLE_DISK_CACHE=1` also bypasses disk caching).
pub fn convert_package_movie_with_cache_dir(
    package: &Package,
    export_path: &str,
    tfc_root: &Path,
    localization: Option<&BTreeMap<String, String>>,
    font_libraries: Option<&BTreeMap<String, BTreeMap<String, Vec<u8>>>>,
    cache_dir: Option<&Path>,
) -> Result<ConvertedSwf, SwfMovieError> {
    let loc_with_digest = localization
        .filter(|t| !t.is_empty())
        .map(|t| (t, localization_digest(t)));
    let fonts_with_digest = font_libraries
        .filter(|f| !f.is_empty())
        .map(|f| (f, font_libraries_digest(f)));

    let fp = package_fingerprint(package);
    if let Ok(Some(idx)) = find_swf_movie_with_fp(package, &fp, export_path)
        && let Ok(movie) =
            extract_swf_movie_with_offset_fp(package, &fp, idx, SWF_MOVIE_PROPERTY_OFFSET)
        && let Some((textures_hi, textures_lo)) =
            textures_payload_digest(package, &movie.texture_exports)
    {
        let (raw_hi, raw_lo) = hash128_bytes(&movie.raw_data);
        let mem_key = ConvertedSwfCacheKey {
            package: fp.clone(),
            export_index: movie.export_index,
            raw_hi,
            raw_lo,
            textures_hi,
            textures_lo,
            tfc_root: normalize_path_key(tfc_root),
            loc_digest: loc_with_digest.map(|(_, d)| d),
            font_libs_digest: fonts_with_digest.map(|(_, d)| d),
        };
        if let Some(hit) = converted_swf_cache().get(&mem_key) {
            return Ok((*hit).clone());
        }
    }

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        build_single_movie_disk_key(
            package,
            export_path,
            tfc_root,
            loc_with_digest.map(|(_, d)| d),
            fonts_with_digest.map(|(_, d)| d),
        )
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(hit) = read_cached_single_movie(dir, &stable_refs, key) {
            return Ok(hit);
        }
    }

    let converted = convert_package_movie_cached_arc(
        package,
        &fp,
        export_path,
        tfc_root,
        loc_with_digest,
        fonts_with_digest,
    )?;

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_single_movie(dir, &stable_refs, key, &converted);
    }

    Ok((*converted).clone())
}

// ------------------------------------------------------------------------------------------------ 8. High-level HUD bundle loader

/// Optional base-game Vault Hunter action-skill icon SWFs present in `Startup.upk` alongside
/// required `UI_HUD_AAIcons.AA-Siren` (AI-assisted (Antigravity / Gemini 4 Neon), Lane WE4;
/// live in-game parity for non-Siren classes is **UNVERIFIED**).
const OPTIONAL_BASE_AA_ICONS: &[(&str, &str, &str)] = &[
    (
        "UI_HUD_AAIcons.AA-Commando",
        "UI_HUD_AAIcons/AA-Commando.swf",
        "/ package/UI_HUD_AAIcons/AA-Commando",
    ),
    (
        "UI_HUD_AAIcons.AA-Gunzerker",
        "UI_HUD_AAIcons/AA-Gunzerker.swf",
        "/ package/UI_HUD_AAIcons/AA-Gunzerker",
    ),
    (
        "UI_HUD_AAIcons.AA-Assassin",
        "UI_HUD_AAIcons/AA-Assassin.swf",
        "/ package/UI_HUD_AAIcons/AA-Assassin",
    ),
];

/// Descriptor for an opportunistic DLC Vault Hunter action-skill icon SWF staged into
/// [`HudSwfBundle::virtual_assets`] when the corresponding DLC package is installed.
struct OptionalDlcAaIconSpec {
    package_hints: &'static [&'static str],
    export_path: &'static str,
    virtual_path: &'static str,
    package_alias: &'static str,
}

/// Optional base-game Vault Hunter `PlayerListClip` class icon SWFs present in `Startup.upk`
/// (`UI_CharacterIcons.*Icon`, plus `UI_CharacterIcons.DLCIcon` fallback; AI-assisted
/// (Antigravity / Gemini 4 Neon), Lane UI-PARITY-B; **UNVERIFIED** live).
const OPTIONAL_BASE_CHARACTER_ICONS: &[(&str, &str, &str)] = &[
    (
        "UI_CharacterIcons.SirenIcon",
        "UI_CharacterIcons/SirenIcon.swf",
        "/ package/UI_CharacterIcons/SirenIcon",
    ),
    (
        "UI_CharacterIcons.SoldierIcon",
        "UI_CharacterIcons/SoldierIcon.swf",
        "/ package/UI_CharacterIcons/SoldierIcon",
    ),
    (
        "UI_CharacterIcons.GunzerkerIcon",
        "UI_CharacterIcons/GunzerkerIcon.swf",
        "/ package/UI_CharacterIcons/GunzerkerIcon",
    ),
    (
        "UI_CharacterIcons.AssassinIcon",
        "UI_CharacterIcons/AssassinIcon.swf",
        "/ package/UI_CharacterIcons/AssassinIcon",
    ),
    (
        "UI_CharacterIcons.DLCIcon",
        "UI_CharacterIcons/DLCIcon.swf",
        "/ package/UI_CharacterIcons/DLCIcon",
    ),
];

/// Optional DLC Vault Hunter `PlayerListClip` class icon SWFs (Mechromancer / Tulip and
/// Psycho / Lilac; AI-assisted (Antigravity / Gemini 4 Neon), Lane UI-PARITY-B; **UNVERIFIED**
/// live). Missing DLC packages fall back cleanly to `UI_CharacterIcons.DLCIcon` when present.
const OPTIONAL_DLC_CHARACTER_ICONS: &[OptionalDlcAaIconSpec] = &[
    OptionalDlcAaIconSpec {
        package_hints: &[
            "Tulip_Startup_SF.upk",
            "DLC/Tulip/Compat/Content/Tulip_Startup_SF.upk",
        ],
        export_path: "UI_Tulip_CharacterIcons.MechromancerIcon",
        virtual_path: "UI_Tulip_CharacterIcons/MechromancerIcon.swf",
        package_alias: "/ package/UI_Tulip_CharacterIcons/MechromancerIcon",
    },
    OptionalDlcAaIconSpec {
        package_hints: &[
            "Lilac_Startup_SF.upk",
            "DLC/Lilac/Compat/Content/Lilac_Startup_SF.upk",
        ],
        export_path: "UI_Lilac_CharacterIcons.PsychoIcon",
        virtual_path: "UI_Lilac_CharacterIcons/PsychoIcon.swf",
        package_alias: "/ package/UI_Lilac_CharacterIcons/PsychoIcon",
    },
];

/// Optional DLC Vault Hunter action-skill icon SWFs (Mechromancer / Tulip and Psycho / Lilac;
/// **UNVERIFIED** live in the running game). Missing DLCs are skipped silently.
const OPTIONAL_DLC_AA_ICONS: &[OptionalDlcAaIconSpec] = &[
    OptionalDlcAaIconSpec {
        package_hints: &[
            "GD_Tulip_Mechro_Streaming_SF.upk",
            "DLC/Tulip/Compat/Content/GD_Tulip_Mechro_Streaming_SF.upk",
            "Tulip_Startup_SF.upk",
            "DLC/Tulip/Compat/Content/Tulip_Startup_SF.upk",
        ],
        export_path: "UI_Tulip_SharedSkillIcons_Mech.AAIcon-MechroAA",
        virtual_path: "UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA.swf",
        package_alias: "/ package/UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA",
    },
    OptionalDlcAaIconSpec {
        package_hints: &[
            "GD_Lilac_Psycho_Streaming_SF.upk",
            "DLC/Lilac/Compat/Content/GD_Lilac_Psycho_Streaming_SF.upk",
            "Lilac_Startup_SF.upk",
            "DLC/Lilac/Compat/Content/Lilac_Startup_SF.upk",
        ],
        export_path: "UI_Lilac_SharedSkillIcons_Psyc.AAIcon-PsychoAA",
        virtual_path: "UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA.swf",
        package_alias: "/ package/UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA",
    },
];

/// Opportunistically resolves an optional DLC `.upk` package relative to `cooked`, checking:
/// 1. Direct children of `cooked` (supports flat synthetic test directories),
/// 2. Relative subpaths under `cooked`'s ancestors (`WillowGame/`, game install root),
/// 3. Case-insensitive filenames inside [`install::dlc_content_roots`] (supports Windows `DLC/`
///    and lowercase Aspyr Linux `steamassets/dlc/` layouts).
///
/// Never errors when DLC directories or packages are absent.
fn resolve_optional_dlc_package(cooked: &Path, hints: &[&str]) -> Option<PathBuf> {
    for hint in hints {
        if let Ok(Some(found)) = install::resolve(cooked, hint)
            && found.is_file()
        {
            return Some(found);
        }
    }
    let mut ancestor = cooked.parent();
    for _ in 0..3 {
        let Some(dir) = ancestor else {
            break;
        };
        for hint in hints {
            if hint.contains('/')
                && let Ok(Some(found)) = install::resolve(dir, hint)
                && found.is_file()
            {
                return Some(found);
            }
        }
        ancestor = dir.parent();
    }
    let dlc_roots = install::dlc_content_roots(cooked);
    for dlc_root in &dlc_roots {
        for hint in hints {
            let file_name = hint.rsplit('/').next().unwrap_or(hint);
            if let Ok(Some(found)) = install::resolve_child(dlc_root, file_name)
                && found.is_file()
            {
                return Some(found);
            }
        }
    }
    None
}

fn convert_optional_action_skill_icon(
    package: &Package,
    package_fp: &PackageFingerprint,
    export_path: &str,
    tfc_root: &Path,
    font_libs: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
) -> Option<Arc<ConvertedSwf>> {
    let idx = find_swf_movie_with_fp(package, package_fp, export_path).ok()??;
    let movie = extract_swf_movie_with_offset_fp(
        package,
        package_fp,
        idx,
        SWF_MOVIE_PROPERTY_OFFSET,
    )
    .ok()?;
    let movie_leaf = export_path
        .rsplit('.')
        .next()
        .unwrap_or(export_path)
        .to_ascii_lowercase();
    let matching_textures: Vec<i32> = movie
        .texture_exports
        .iter()
        .copied()
        .filter(|&tex_idx| {
            package
                .object(tex_idx)
                .map(|obj| obj.name.to_ascii_lowercase().starts_with(&movie_leaf))
                .unwrap_or(false)
        })
        .collect();
    let texture_slice = if matching_textures.is_empty() {
        movie.texture_exports.as_slice()
    } else {
        matching_textures.as_slice()
    };
    convert_extracted_movie_cached(
        package,
        package_fp,
        &movie,
        texture_slice,
        tfc_root,
        None,
        font_libs,
    )
    .ok()
}

/// Attempts to convert one optional action-skill icon `SwfMovie` from `package` and insert both
/// its canonical `virtual_path` (`*.swf`) and Scaleform `"/ package/..."` alias into
/// `virtual_assets`. Returns `true` if staged, or `false` cleanly if the export is absent or
/// cannot be decoded.
///
/// When `movie.texture_exports` includes many unrelated sibling `Texture2D` exports from a shared
/// outer group (such as DLC `UI_Tulip_SharedSkillIcons_Mech` / `UI_Lilac_SharedSkillIcons_Psyc`
/// with 37 skill icons), narrows decoding to textures whose leaf name starts with this movie's
/// leaf name (e.g. `AAIcon-MechroAA_I1`) when at least one matches, falling back to all collected
/// texture exports otherwise.
fn stage_optional_action_skill_icon_with_fp(
    package: &Package,
    package_fp: &PackageFingerprint,
    export_path: &str,
    virtual_path: &str,
    package_alias: &str,
    tfc_root: &Path,
    font_libs: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
    virtual_assets: &mut BTreeMap<String, Vec<u8>>,
) -> bool {
    let Some(converted) = convert_optional_action_skill_icon(
        package,
        package_fp,
        export_path,
        tfc_root,
        font_libs,
    ) else {
        return false;
    };
    virtual_assets.insert(virtual_path.to_string(), converted.bytes.clone());
    virtual_assets.insert(package_alias.to_string(), converted.bytes.clone());
    true
}

fn stage_optional_icon_specs_batch(
    package: &Package,
    package_fp: &PackageFingerprint,
    specs: &[(&str, &str, &str)],
    tfc_root: &Path,
    font_libs: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
    virtual_assets: &mut BTreeMap<String, Vec<u8>>,
) {
    let workers = parallel_worker_count(specs.len());
    if workers <= 1 {
        for &(export_path, virtual_path, package_alias) in specs {
            let _ = stage_optional_action_skill_icon_with_fp(
                package,
                package_fp,
                export_path,
                virtual_path,
                package_alias,
                tfc_root,
                font_libs,
                virtual_assets,
            );
        }
        return;
    }

    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<Arc<ConvertedSwf>>> = (0..specs.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next_ref = &next;
            handles.push(scope.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= specs.len() {
                        break;
                    }
                    let (export_path, _, _) = specs[idx];
                    local.push((
                        idx,
                        convert_optional_action_skill_icon(
                            package,
                            package_fp,
                            export_path,
                            tfc_root,
                            font_libs,
                        ),
                    ));
                }
                local
            }));
        }
        for handle in handles {
            if let Ok(chunk) = handle.join() {
                for (idx, res) in chunk {
                    if let Some(slot) = results.get_mut(idx) {
                        *slot = res;
                    }
                }
            }
        }
    });
    for (&(_, virtual_path, package_alias), converted_opt) in specs.iter().zip(results) {
        if let Some(converted) = converted_opt {
            virtual_assets.insert(virtual_path.to_string(), converted.bytes.clone());
            virtual_assets.insert(package_alias.to_string(), converted.bytes.clone());
        }
    }
}

/// Opportunistically extracts and converts every `UI_HUD_EchoPortraits.<Name>` `SwfMovie` export
/// present in `package` (e.g. `Startup.upk`'s 38 base-game ECHO caller portraits including
/// `Echo-Generic`, `Echo-Claptrap`, `Echo-Jack`, `Echo-SirHammerlock`, `Echo-Markus`,
/// `Echo-Roland`, `Echo-Lilith`), staging each under both `"UI_HUD_EchoPortraits/<Name>.swf"` and
/// `"/ package/UI_HUD_EchoPortraits/<Name>"`.
///
/// Narrows each portrait's sibling `Texture2D` list to textures matching `<Name>_*` (e.g.
/// `Echo-Claptrap_I1`) so sibling portraits sharing the `UI_HUD_EchoPortraits` outer group are not
/// redundantly decoded, and silently skips any missing/unreadable portrait so [`convert_hud_bundle`]
/// never fails on stripped or synthetic packages.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane STORY-A1. **UNVERIFIED** live.
#[cfg(test)]
fn stage_optional_echo_portraits(
    package: &Package,
    tfc_root: &Path,
    font_libs: &BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    virtual_assets: &mut BTreeMap<String, Vec<u8>>,
) -> usize {
    let fp = package_fingerprint(package);
    let fonts_opt = (!font_libs.is_empty()).then(|| (font_libs, font_libraries_digest(font_libs)));
    stage_optional_echo_portraits_with_fp(package, &fp, tfc_root, fonts_opt, virtual_assets)
}

fn convert_one_echo_portrait(
    package: &Package,
    package_fp: &PackageFingerprint,
    idx: i32,
    leaf: &str,
    tfc_root: &Path,
    font_libs: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
) -> Option<Arc<ConvertedSwf>> {
    let movie = extract_swf_movie_with_offset_fp(
        package,
        package_fp,
        idx,
        SWF_MOVIE_PROPERTY_OFFSET,
    )
    .ok()?;
    let leaf_lower = leaf.to_ascii_lowercase();
    let leaf_under = format!("{leaf_lower}_");
    let matching_textures: Vec<i32> = movie
        .texture_exports
        .iter()
        .copied()
        .filter(|&tex_idx| {
            package
                .object(tex_idx)
                .map(|obj| {
                    let lower = obj.name.to_ascii_lowercase();
                    lower == leaf_lower || lower.starts_with(&leaf_under)
                })
                .unwrap_or(false)
        })
        .collect();
    let texture_slice = if matching_textures.is_empty() {
        movie.texture_exports.as_slice()
    } else {
        matching_textures.as_slice()
    };
    convert_extracted_movie_cached(
        package,
        package_fp,
        &movie,
        texture_slice,
        tfc_root,
        None,
        font_libs,
    )
    .ok()
}

fn stage_optional_echo_portraits_with_fp(
    package: &Package,
    package_fp: &PackageFingerprint,
    tfc_root: &Path,
    font_libs: Option<(&BTreeMap<String, BTreeMap<String, Vec<u8>>>, (usize, u64, u64))>,
    virtual_assets: &mut BTreeMap<String, Vec<u8>>,
) -> usize {
    let prefix_lower = "ui_hud_echoportraits.";
    let mut candidates: Vec<(i32, String)> = Vec::new();

    let is_safe_leaf = |leaf: &str| -> bool {
        !leaf.is_empty()
            && !leaf.contains('/')
            && !leaf.contains('\\')
            && !leaf.contains("..")
            && !leaf
                .chars()
                .any(|c| matches!(c, ':' | '\0' | '?' | '#') || c.is_control())
    };

    if let Some(index) = get_or_build_package_swf_index(package, package_fp) {
        for (idx, export_path) in &index.swf_exports {
            if export_path
                .get(..prefix_lower.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix_lower))
                && let Some(leaf) = export_path.get(prefix_lower.len()..)
                && is_safe_leaf(leaf)
            {
                candidates.push((*idx, leaf.to_string()));
            }
        }
    } else {
        for raw_idx in 1..=package.exports.len() {
            let idx = raw_idx as i32;
            let Ok(cls) = class_name_str(package, idx) else {
                continue;
            };
            if cls != "SwfMovie" {
                continue;
            }
            let Ok(export_path) = package.path_of(idx) else {
                continue;
            };
            if export_path
                .get(..prefix_lower.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix_lower))
                && let Some(leaf) = export_path.get(prefix_lower.len()..)
                && is_safe_leaf(leaf)
            {
                candidates.push((idx, leaf.to_string()));
            }
        }
    }

    if candidates.is_empty() {
        return 0;
    }

    let workers = parallel_worker_count(candidates.len());
    let mut converted_slots: Vec<Option<Arc<ConvertedSwf>>> =
        (0..candidates.len()).map(|_| None).collect();
    if workers <= 1 {
        for (pos, (idx, leaf)) in candidates.iter().enumerate() {
            converted_slots[pos] = convert_one_echo_portrait(
                package,
                package_fp,
                *idx,
                leaf,
                tfc_root,
                font_libs,
            );
        }
    } else {
        let next = AtomicUsize::new(0);
        let candidates_ref = &candidates;
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                let next_ref = &next;
                handles.push(scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let pos = next_ref.fetch_add(1, Ordering::Relaxed);
                        if pos >= candidates_ref.len() {
                            break;
                        }
                        let (idx, ref leaf) = candidates_ref[pos];
                        let res = convert_one_echo_portrait(
                            package,
                            package_fp,
                            idx,
                            leaf,
                            tfc_root,
                            font_libs,
                        );
                        local.push((pos, res));
                    }
                    local
                }));
            }
            for handle in handles {
                if let Ok(chunk) = handle.join() {
                    for (pos, res) in chunk {
                        if let Some(slot) = converted_slots.get_mut(pos) {
                            *slot = res;
                        }
                    }
                }
            }
        });
    }

    let mut staged = 0usize;
    for ((_, leaf), converted_opt) in candidates.into_iter().zip(converted_slots) {
        let Some(converted) = converted_opt else {
            continue;
        };
        let virtual_path = format!("{ECHO_PORTRAIT_PACKAGE_PREFIX}/{leaf}.swf");
        let package_alias = format!("/ package/{ECHO_PORTRAIT_PACKAGE_PREFIX}/{leaf}");
        virtual_assets.insert(virtual_path, converted.bytes.clone());
        virtual_assets.insert(package_alias, converted.bytes.clone());
        staged += 1;
    }
    staged
}

/// Loads and converts Borderlands 2's core HUD Flash movies directly from the player's installed
/// `CookedPCConsole` packages (`Startup.upk` and `WillowGame.upk`) in memory, plus all optional
/// Vault Hunter action-skill icon SWFs present in `Startup.upk` and installed DLC packages:
///
/// Core required movies (recorded in [`HudSwfBundle::reports`]):
/// 1. `UI_FontsEn.FontsEn` -> `gfxfontlib.swf`
/// 2. `SharedWillowComponents.SharedWillowComponents` -> `SharedWillowComponents/SharedWillowComponents.swf` (fonts inlined)
/// 3. `SharedComponents.ConsoleComponents` -> `SharedComponents/ConsoleComponents.swf` (fonts inlined)
/// 4. `UI_HUD.HUD` -> `UI_HUD/HUD.swf` (fonts inlined + `.int` localization)
/// 5. `UI_HUD_AAIcons.AA-Siren` -> `UI_HUD_AAIcons/AA-Siren.swf` (with `AA-Siren_I1` texture)
///
/// Optional Vault Hunter action-skill icons opportunistically staged into
/// [`HudSwfBundle::virtual_assets`] (gracefully skipped when absent; **UNVERIFIED** live):
/// - `UI_HUD_AAIcons.AA-Commando` -> `UI_HUD_AAIcons/AA-Commando.swf` (`Startup.upk`)
/// - `UI_HUD_AAIcons.AA-Gunzerker` -> `UI_HUD_AAIcons/AA-Gunzerker.swf` (`Startup.upk`)
/// - `UI_HUD_AAIcons.AA-Assassin` -> `UI_HUD_AAIcons/AA-Assassin.swf` (`Startup.upk`)
/// - `UI_Tulip_SharedSkillIcons_Mech.AAIcon-MechroAA` -> `UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA.swf` (`DLC/Tulip`)
/// - `UI_Lilac_SharedSkillIcons_Psyc.AAIcon-PsychoAA` -> `UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA.swf` (`DLC/Lilac`)
///
/// If `loc_dir` is `Some(path)`, loads `.int` localization files from `path`. If `loc_dir` is
/// `None`, attempts to resolve `<install>/WillowGame/Localization/INT` relative to `cooked` and
/// proceeds without localization if absent.
pub fn convert_hud_bundle(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<HudSwfBundle, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    convert_hud_bundle_with_cache_dir(cooked, loc_dir, default_dir.as_deref())
}

/// Like [`convert_hud_bundle`], with an explicit on-disk binary cache directory (`None` disables
/// disk caching; `OPENWILLOW_DISABLE_DISK_CACHE=1` also bypasses disk caching).
pub fn convert_hud_bundle_with_cache_dir(
    cooked: &Path,
    loc_dir: Option<&Path>,
    cache_dir: Option<&Path>,
) -> Result<HudSwfBundle, SwfMovieError> {
    let startup_path = install::resolve_or_join(cooked, "Startup.upk")?;
    let willow_path = install::resolve_or_join(cooked, "WillowGame.upk")?;

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        let mut sources = Vec::new();
        let startup_st = stamp_required_file(&startup_path)?;
        let willow_st = stamp_required_file(&willow_path)?;
        let startup_norm = startup_st.normalized_path.clone();
        let willow_norm = willow_st.normalized_path.clone();
        sources.push(startup_st);
        sources.push(willow_st);
        for spec in OPTIONAL_DLC_AA_ICONS {
            let found = probe_optional_dlc_package_fast(cooked, spec.package_hints);
            sources.push(stamp_optional_file(spec.export_path, found.as_deref()));
        }
        append_known_tfc_stamps(cooked, &mut sources);
        let loc_norm = append_localization_stamps(cooked, loc_dir, &mut sources)?;
        Some((
            SwfDiskCacheKey {
                format_version: SWF_DISK_CACHE_FORMAT_VERSION,
                movie_export_path: "bundle:UI_HUD.HUD".to_string(),
                sources,
                extra_digest: (0, 0),
            },
            vec![startup_norm, willow_norm, loc_norm],
        ))
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(cached) =
            read_cached_bundle(dir, CACHE_KIND_HUD_BUNDLE, "hud", &stable_refs, key)
        {
            return Ok(HudSwfBundle {
                hud_swf: cached.main_swf,
                virtual_assets: cached.virtual_assets,
                reports: cached.reports,
            });
        }
    }

    let startup = Package::load(&startup_path)?;
    let willow = Package::load(&willow_path)?;
    let startup_fp = package_fingerprint(&startup);
    let willow_fp = package_fingerprint(&willow);

    let localization = load_auto_localization_cached(cooked, loc_dir)?;
    let loc_opt = localization
        .as_ref()
        .and_then(|l| l.digest.map(|d| (&l.table, d)));

    // 1. Font library (`UI_FontsEn.FontsEn` in `Startup.upk`)
    let (fonts_swf, font_lib) = load_font_library_cached(&startup, &startup_fp, cooked)?;
    let font_libs_arg = Some((&font_lib.font_libs, font_lib.font_libs_digest));

    // 2. SharedWillowComponents (`WillowGame.upk`), fonts inlined
    let shared_willow = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedWillowComponents.SharedWillowComponents",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 3. ConsoleComponents (`WillowGame.upk`), fonts inlined
    let console_components = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedComponents.ConsoleComponents",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 4. Main HUD (`UI_HUD.HUD` in `Startup.upk`), fonts inlined + localized
    let hud = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "UI_HUD.HUD",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 5. Siren Action Skill icon (`UI_HUD_AAIcons.AA-Siren` in `Startup.upk`)
    let aa_siren = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "UI_HUD_AAIcons.AA-Siren",
        cooked,
        None,
        font_libs_arg,
    )?;

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_swf.bytes.clone());
    virtual_assets.insert(
        format!("UI_HUD/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        format!("SharedWillowComponents/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        format!("SharedComponents/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
        shared_willow.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedComponents/ConsoleComponents.swf".to_string(),
        console_components.bytes.clone(),
    );
    virtual_assets.insert("UI_HUD/HUD.swf".to_string(), hud.bytes.clone());
    virtual_assets.insert(
        "UI_HUD_AAIcons/AA-Siren.swf".to_string(),
        aa_siren.bytes.clone(),
    );
    virtual_assets.insert(
        "/ package/UI_HUD_AAIcons/AA-Siren".to_string(),
        aa_siren.bytes.clone(),
    );

    // 6. Optional base-game Vault Hunter Action Skill icons in `Startup.upk`
    //    (Commando, Gunzerker, Assassin; gracefully skipped if absent in synthetic/stripped packages).
    stage_optional_icon_specs_batch(
        &startup,
        &startup_fp,
        OPTIONAL_BASE_AA_ICONS,
        cooked,
        font_libs_arg,
        &mut virtual_assets,
    );

    // 7. Opportunistic DLC Vault Hunter Action Skill icons (Mechromancer / Tulip, Psycho / Lilac).
    //    Missing DLCs never fail `convert_hud_bundle`.
    for spec in OPTIONAL_DLC_AA_ICONS {
        let Some(pkg_path) = resolve_optional_dlc_package(cooked, spec.package_hints) else {
            continue;
        };
        let Ok(dlc_pkg) = Package::load(&pkg_path) else {
            continue;
        };
        let dlc_fp = package_fingerprint(&dlc_pkg);
        let _ = stage_optional_action_skill_icon_with_fp(
            &dlc_pkg,
            &dlc_fp,
            spec.export_path,
            spec.virtual_path,
            spec.package_alias,
            cooked,
            font_libs_arg,
            &mut virtual_assets,
        );
    }

    // 8. Opportunistic ECHO caller portrait SWFs in `Startup.upk` (`UI_HUD_EchoPortraits.*`,
    //    including `Echo-Generic` fallback; gracefully skipped when absent in synthetic packages).
    let _ = stage_optional_echo_portraits_with_fp(
        &startup,
        &startup_fp,
        cooked,
        font_libs_arg,
        &mut virtual_assets,
    );

    let reports = vec![
        MovieConvertSummary {
            virtual_path: FONT_LIBRARY_NAME.to_string(),
            export_path: "UI_FontsEn.FontsEn".to_string(),
            source_package: "Startup.upk".to_string(),
            report: fonts_swf.report.clone(),
        },
        MovieConvertSummary {
            virtual_path: "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            export_path: "SharedWillowComponents.SharedWillowComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: shared_willow.report.clone(),
        },
        MovieConvertSummary {
            virtual_path: "SharedComponents/ConsoleComponents.swf".to_string(),
            export_path: "SharedComponents.ConsoleComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: console_components.report.clone(),
        },
        MovieConvertSummary {
            virtual_path: "UI_HUD/HUD.swf".to_string(),
            export_path: "UI_HUD.HUD".to_string(),
            source_package: "Startup.upk".to_string(),
            report: hud.report.clone(),
        },
        MovieConvertSummary {
            virtual_path: "UI_HUD_AAIcons/AA-Siren.swf".to_string(),
            export_path: "UI_HUD_AAIcons.AA-Siren".to_string(),
            source_package: "Startup.upk".to_string(),
            report: aa_siren.report.clone(),
        },
    ];

    let bundle = HudSwfBundle {
        hud_swf: hud.bytes.clone(),
        virtual_assets,
        reports,
    };
    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_bundle(
            dir,
            CACHE_KIND_HUD_BUNDLE,
            "hud",
            &stable_refs,
            key,
            &bundle.hud_swf,
            &bundle.virtual_assets,
            &bundle.reports,
            0,
        );
    }
    Ok(bundle)
}

// ------------------------------------------------------------------------------------------------ 9. Library import deferral & StatusMenu bundle loader

/// Moves all `ImportAssets` (57) and `ImportAssets2` (71) tags in a single-frame uncompressed
/// `FWS` SWF library after all other tags and immediately before `End` (0), preserving every tag
/// byte-for-byte and the exact file length.
///
/// Direct pure-Rust port of `tools/prepare_inventory_movie.py:defer_library_imports`. Required so
/// Ruffle 0.7.1 finishes loading `SharedWillowInventory.swf`'s definitions (backpack, weapon cells,
/// gear cells, `ItemCard`, ammo panel) instead of stopping preload at nested library imports
/// (`docs/verification/INVENTORY_MOVIE_PROTOTYPE.md`).
///
/// Refuses compressed/non-`FWS` inputs, header length mismatches, multi-frame movies
/// (`frame_count != 1`), truncated tags, non-empty `End` tags, trailing bytes after `End`, or a
/// missing `End` tag.
///
/// **Status (AGENTS.md rule 7):** Local Ruffle 0.7.1 workaround, **UNVERIFIED** as general
/// Scaleform equivalence. Use only on single-frame SWF libraries, not timeline movies.
pub fn defer_library_imports(raw: &[u8]) -> Result<(Vec<u8>, usize), SwfMovieError> {
    if raw.len() < 13 || &raw[0..3] != b"FWS" {
        return Err(SwfMovieError::InvalidHeader(
            "expected an uncompressed FWS SWF library (at least 13 bytes)".to_string(),
        ));
    }
    let declared_len = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    if declared_len != raw.len() {
        return Err(SwfMovieError::InvalidHeader(format!(
            "SWF length mismatch: header declares {declared_len}, got {} bytes",
            raw.len()
        )));
    }
    let nbits = usize::from(raw[8] >> 3);
    let rect_bytes = (5 + 4 * nbits).div_ceil(8);
    let start = 8usize + rect_bytes + 4;
    if start > raw.len() {
        return Err(SwfMovieError::InvalidHeader(format!(
            "truncated SWF movie header (need {start} bytes, have {})",
            raw.len()
        )));
    }
    let frame_count = u16::from_le_bytes([raw[start - 2], raw[start - 1]]);
    if frame_count != 1 {
        return Err(SwfMovieError::UnsupportedFrameCount {
            expected: 1,
            actual: frame_count,
        });
    }

    let mut imports: Vec<&[u8]> = Vec::new();
    let mut other: Vec<&[u8]> = Vec::with_capacity((raw.len() / 128).clamp(8, 1024));
    let mut pos = start;
    while pos < raw.len() {
        let begin = pos;
        if pos + 2 > raw.len() {
            return Err(SwfMovieError::MalformedTag {
                tag_code: 0,
                reason: "truncated tag header".to_string(),
            });
        }
        let tag_word = u16::from_le_bytes([raw[pos], raw[pos + 1]]);
        pos += 2;
        let code = tag_word >> 6;
        let mut size = usize::from(tag_word & 0x3F);
        if size == 0x3F {
            if pos + 4 > raw.len() {
                return Err(SwfMovieError::MalformedTag {
                    tag_code: code,
                    reason: "truncated long tag header".to_string(),
                });
            }
            size = u32::from_le_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]])
                as usize;
            pos += 4;
        }
        let next = pos.checked_add(size).ok_or_else(|| SwfMovieError::MalformedTag {
            tag_code: code,
            reason: "tag length overflow".to_string(),
        })?;
        if next > raw.len() {
            return Err(SwfMovieError::MalformedTag {
                tag_code: code,
                reason: format!(
                    "truncated tag body (needs {size} bytes, only {} remain)",
                    raw.len() - pos
                ),
            });
        }
        pos = next;
        let record = &raw[begin..pos];
        if code == TAG_END {
            if size != 0 || pos != raw.len() {
                return Err(SwfMovieError::MalformedTag {
                    tag_code: TAG_END,
                    reason: "invalid End tag or trailing bytes".to_string(),
                });
            }
            let deferred_count = imports.len();
            if deferred_count == 0 {
                return Ok((raw.to_vec(), 0));
            }
            let mut out = Vec::with_capacity(raw.len());
            out.extend_from_slice(&raw[..start]);
            for rec in other {
                out.extend_from_slice(rec);
            }
            for rec in imports {
                out.extend_from_slice(rec);
            }
            out.extend_from_slice(record);
            debug_assert_eq!(out.len(), raw.len());
            return Ok((out, deferred_count));
        }
        if code == TAG_IMPORT_ASSETS || code == TAG_IMPORT_ASSETS2 {
            imports.push(record);
        } else {
            other.push(record);
        }
    }

    Err(SwfMovieError::MalformedTag {
        tag_code: TAG_END,
        reason: "missing End tag".to_string(),
    })
}

/// Lists every `ImportAssets` (57) and `ImportAssets2` (71) URL declared in `swf_bytes`, in tag
/// order.
pub fn list_swf_import_urls(swf_bytes: &[u8]) -> Result<Vec<String>, SwfMovieError> {
    let (_version, body, header_end) = unpack_movie_body(swf_bytes)?;
    let tags = read_tags(&body, header_end, body.len())?;
    let mut urls = Vec::new();
    for (code, tag_body) in tags {
        if code == TAG_IMPORT_ASSETS || code == TAG_IMPORT_ASSETS2 {
            let (url_opt, _items) = parse_assets_tag(code, tag_body)?;
            if let Some(url) = url_opt {
                urls.push(url);
            }
        }
    }
    Ok(urls)
}

fn load_auto_localization_cached(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<Option<Arc<CachedLocalization>>, SwfMovieError> {
    match loc_dir {
        Some(dir) => load_localization_cached(dir).map(Some),
        None => {
            if let Some(parent) = cooked.parent()
                && let Some(auto_int) = install::resolve(parent, "Localization/INT")?
                && auto_int.is_dir()
            {
                load_localization_cached(&auto_int).map(Some)
            } else {
                Ok(None)
            }
        }
    }
}

/// Loads and converts Borderlands 2's native ECHO StatusMenu / Inventory Flash movie bundle
/// directly from the player's installed `CookedPCConsole` packages (`Startup.upk` and
/// `WillowGame.upk`) in memory, resolving `<install>/WillowGame/Localization/INT` automatically
/// when present.
///
/// Converts:
/// 1. `UI_FontsEn.FontsEn` (`Startup.upk`) -> `gfxfontlib.swf` (plus per-folder aliases)
/// 2. `SharedWillowComponents.SharedWillowComponents` (`WillowGame.upk`) ->
///    `SharedWillowComponents/SharedWillowComponents.swf` (fonts inlined)
/// 3. `SharedComponents.ConsoleComponents` (`WillowGame.upk`) ->
///    `SharedComponents/ConsoleComponents.swf` (fonts inlined)
/// 4. `SharedWillowInventory.SharedWillowInventory` (`Startup.upk`) ->
///    `SharedWillowInventory/SharedWillowInventory.swf` (textures + `.int` localization +
///    [`defer_library_imports`] applied for Ruffle 0.7.1)
/// 5. `UI_StatusMenu.StatusMenu` (`Startup.upk`) ->
///    `UI_StatusMenu/StatusMenu.swf` (textures + fonts inlined + `.int` localization)
///
/// **Status (AGENTS.md rule 7):** Conversion rules and Ruffle nested-import deferral are
/// **UNVERIFIED** in the running game.
pub fn convert_status_menu_bundle(cooked: &Path) -> Result<StatusMenuSwfBundle, SwfMovieError> {
    convert_status_menu_bundle_with_loc(cooked, None)
}

/// Like [`convert_status_menu_bundle`], with an optional explicit `.int` localization directory.
pub fn convert_status_menu_bundle_with_loc(
    cooked: &Path,
    loc_dir: Option<&Path>,
) -> Result<StatusMenuSwfBundle, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    convert_status_menu_bundle_with_cache_dir(cooked, loc_dir, default_dir.as_deref())
}

/// Like [`convert_status_menu_bundle_with_loc`], with an explicit on-disk binary cache directory
/// (`None` disables disk caching; `OPENWILLOW_DISABLE_DISK_CACHE=1` also bypasses disk caching).
pub fn convert_status_menu_bundle_with_cache_dir(
    cooked: &Path,
    loc_dir: Option<&Path>,
    cache_dir: Option<&Path>,
) -> Result<StatusMenuSwfBundle, SwfMovieError> {
    let startup_path = install::resolve_or_join(cooked, "Startup.upk")?;
    let willow_path = install::resolve_or_join(cooked, "WillowGame.upk")?;

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        let mut sources = Vec::new();
        let startup_st = stamp_required_file(&startup_path)?;
        let willow_st = stamp_required_file(&willow_path)?;
        let startup_norm = startup_st.normalized_path.clone();
        let willow_norm = willow_st.normalized_path.clone();
        sources.push(startup_st);
        sources.push(willow_st);
        append_known_tfc_stamps(cooked, &mut sources);
        let loc_norm = append_localization_stamps(cooked, loc_dir, &mut sources)?;
        Some((
            SwfDiskCacheKey {
                format_version: SWF_DISK_CACHE_FORMAT_VERSION,
                movie_export_path: "bundle:UI_StatusMenu.StatusMenu".to_string(),
                sources,
                extra_digest: (0, 0),
            },
            vec![startup_norm, willow_norm, loc_norm],
        ))
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(cached) = read_cached_bundle(
            dir,
            CACHE_KIND_STATUS_MENU_BUNDLE,
            "status_menu",
            &stable_refs,
            key,
        ) {
            return Ok(StatusMenuSwfBundle {
                status_menu_swf: cached.main_swf,
                virtual_assets: cached.virtual_assets,
                movies: cached.reports,
                deferred_inventory_imports: cached.deferred_inventory_imports,
            });
        }
    }

    let startup = Package::load(&startup_path)?;
    let willow = Package::load(&willow_path)?;
    let startup_fp = package_fingerprint(&startup);
    let willow_fp = package_fingerprint(&willow);

    let localization = load_auto_localization_cached(cooked, loc_dir)?;
    let loc_opt = localization
        .as_ref()
        .and_then(|l| l.digest.map(|d| (&l.table, d)));

    // 1. Font library (`UI_FontsEn.FontsEn` in `Startup.upk`)
    let (fonts_swf, font_lib) = load_font_library_cached(&startup, &startup_fp, cooked)?;
    let font_libs_arg = Some((&font_lib.font_libs, font_lib.font_libs_digest));

    // 2. SharedWillowComponents (`WillowGame.upk`), fonts inlined
    let shared_willow = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedWillowComponents.SharedWillowComponents",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 3. ConsoleComponents (`WillowGame.upk`), fonts inlined
    let console_components = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedComponents.ConsoleComponents",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 4. SharedWillowInventory (`Startup.upk`), textures + `.int` localization + fonts inlined +
    //    `defer_library_imports` applied so Ruffle 0.7.1 loads all definitions before nested imports.
    let shared_inventory_raw = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "SharedWillowInventory.SharedWillowInventory",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;
    let (shared_inventory_bytes, deferred_inventory_imports) =
        defer_library_imports(&shared_inventory_raw.bytes)?;

    // 5. StatusMenu (`Startup.upk`), textures + fonts inlined + `.int` localization
    let status_menu = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "UI_StatusMenu.StatusMenu",
        cooked,
        loc_opt,
        font_libs_arg,
    )?;

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_swf.bytes.clone());
    virtual_assets.insert(
        format!("UI_StatusMenu/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        format!("SharedWillowInventory/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        format!("SharedWillowComponents/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        format!("SharedComponents/{FONT_LIBRARY_NAME}"),
        fonts_swf.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
        shared_willow.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedComponents/ConsoleComponents.swf".to_string(),
        console_components.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
        shared_inventory_bytes,
    );
    virtual_assets.insert(
        "UI_StatusMenu/StatusMenu.swf".to_string(),
        status_menu.bytes.clone(),
    );

    let movies = vec![
        ConvertedMovieMeta {
            virtual_path: FONT_LIBRARY_NAME.to_string(),
            export_path: "UI_FontsEn.FontsEn".to_string(),
            source_package: "Startup.upk".to_string(),
            report: fonts_swf.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            export_path: "SharedWillowComponents.SharedWillowComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: shared_willow.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedComponents/ConsoleComponents.swf".to_string(),
            export_path: "SharedComponents.ConsoleComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: console_components.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
            export_path: "SharedWillowInventory.SharedWillowInventory".to_string(),
            source_package: "Startup.upk".to_string(),
            report: shared_inventory_raw.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "UI_StatusMenu/StatusMenu.swf".to_string(),
            export_path: "UI_StatusMenu.StatusMenu".to_string(),
            source_package: "Startup.upk".to_string(),
            report: status_menu.report.clone(),
        },
    ];

    let bundle = StatusMenuSwfBundle {
        status_menu_swf: status_menu.bytes.clone(),
        virtual_assets,
        movies,
        deferred_inventory_imports,
    };
    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_bundle(
            dir,
            CACHE_KIND_STATUS_MENU_BUNDLE,
            "status_menu",
            &stable_refs,
            key,
            &bundle.status_menu_swf,
            &bundle.virtual_assets,
            &bundle.movies,
            bundle.deferred_inventory_imports,
        );
    }
    Ok(bundle)
}

// ------------------------------------------------------------------------------------------------ 10. Vending Machine & Pause Menu bundle loaders (Lane MENU-VP1)

fn resolve_cooked_from_game_root(game_root: &Path) -> Result<PathBuf, SwfMovieError> {
    if let Some(cooked) = install::cooked_folder(game_root)? {
        return Ok(cooked);
    }
    if install::resolve_child(game_root, "Startup.upk")?.is_some() {
        return Ok(game_root.to_path_buf());
    }
    Err(SwfMovieError::Io {
        path: game_root.display().to_string(),
        message: "WillowGame/CookedPCConsole folder not found under game_root".to_string(),
    })
}

/// Loads and converts Borderlands 2's native Vending Machine Flash movie bundle directly from the
/// player's installed packages (`Startup.upk`, `WillowGame.upk`, and `map_upk_path` — defaulting
/// to `Sanctuary_P.upk` inside `CookedPCConsole`) in memory.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane MENU-VP1.
///
/// Converts:
/// 1. `UI_FontsEn.FontsEn` (`Startup.upk`) -> `gfxfontlib.swf` (plus per-folder aliases)
/// 2. `SharedWillowComponents.SharedWillowComponents` (`WillowGame.upk`) ->
///    `SharedWillowComponents/SharedWillowComponents.swf` (fonts inlined + `.int` localization)
/// 3. `SharedComponents.ConsoleComponents` (`WillowGame.upk`) ->
///    `SharedComponents/ConsoleComponents.swf` (fonts inlined + `.int` localization)
/// 4. `SharedWillowInventory.SharedWillowInventory` (`Startup.upk`) ->
///    `SharedWillowInventory/SharedWillowInventory.swf` (textures + fonts inlined + `.int`
///    localization + [`defer_library_imports`] for Ruffle 0.7.1)
/// 5. `UI_TwoPanelInterface.TwoPanelInterface` (`map_upk_path` / `Sanctuary_P.upk`) ->
///    `UI_TwoPanelInterface/TwoPanelInterface.swf` (textures + fonts inlined + `.int`
///    localization + [`defer_library_imports`] when single-frame for Ruffle 0.7.1)
/// 6. `UI_VendingMachine.VendingMachineInterface` (`map_upk_path` / `Sanctuary_P.upk`) ->
///    `UI_VendingMachine/VendingMachineInterface.swf` (textures + fonts inlined + `.int`
///    localization)
///
/// **Status (AGENTS.md rule 7):** Scaleform conversion rules and Ruffle nested-import deferral
/// are **UNVERIFIED** in the running game.
pub fn prepare_vending_machine_swf_bundle(
    game_root: &Path,
    map_upk_path: Option<&Path>,
) -> Result<VendingMachineSwfBundle, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    prepare_vending_machine_swf_bundle_with_cache_dir(game_root, map_upk_path, default_dir.as_deref())
}

/// Like [`prepare_vending_machine_swf_bundle`], with an explicit on-disk binary cache directory.
pub fn prepare_vending_machine_swf_bundle_with_cache_dir(
    game_root: &Path,
    map_upk_path: Option<&Path>,
    cache_dir: Option<&Path>,
) -> Result<VendingMachineSwfBundle, SwfMovieError> {
    let cooked = resolve_cooked_from_game_root(game_root)?;
    let startup_path = install::resolve_or_join(&cooked, "Startup.upk")?;
    let willow_path = install::resolve_or_join(&cooked, "WillowGame.upk")?;
    let map_path = match map_upk_path {
        Some(path) => path.to_path_buf(),
        None => install::resolve_or_join(&cooked, "Sanctuary_P.upk")?,
    };
    let map_pkg_name = map_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Sanctuary_P.upk")
        .to_string();

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        let mut sources = Vec::new();
        let startup_st = stamp_required_file(&startup_path)?;
        let willow_st = stamp_required_file(&willow_path)?;
        let map_st = stamp_required_file(&map_path)?;
        let startup_norm = startup_st.normalized_path.clone();
        let willow_norm = willow_st.normalized_path.clone();
        let map_norm = map_st.normalized_path.clone();
        sources.push(startup_st);
        sources.push(willow_st);
        sources.push(map_st);
        append_known_tfc_stamps(&cooked, &mut sources);
        let loc_norm = append_localization_stamps(&cooked, None, &mut sources)?;
        Some((
            SwfDiskCacheKey {
                format_version: SWF_DISK_CACHE_FORMAT_VERSION,
                movie_export_path: "bundle:UI_VendingMachine.VendingMachineInterface".to_string(),
                sources,
                extra_digest: (0, 0),
            },
            vec![startup_norm, willow_norm, map_norm, loc_norm],
        ))
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(cached) =
            read_cached_bundle(dir, CACHE_KIND_VENDING_BUNDLE, "vending", &stable_refs, key)
        {
            return Ok(VendingMachineSwfBundle {
                vending_swf: cached.main_swf,
                virtual_assets: cached.virtual_assets,
                movies: cached.reports,
            });
        }
    }

    let startup = Package::load(&startup_path)?;
    let willow = Package::load(&willow_path)?;
    let map_pkg = Package::load(&map_path)?;
    let startup_fp = package_fingerprint(&startup);
    let willow_fp = package_fingerprint(&willow);
    let map_fp = package_fingerprint(&map_pkg);

    let localization = load_auto_localization_cached(&cooked, None)?;
    let loc_opt = localization
        .as_ref()
        .and_then(|l| l.digest.map(|d| (&l.table, d)));

    // 1. Font library (`UI_FontsEn.FontsEn` in `Startup.upk`)
    let (fonts_swf, font_lib) = load_font_library_cached(&startup, &startup_fp, &cooked)?;
    let font_libs_arg = Some((&font_lib.font_libs, font_lib.font_libs_digest));

    // 2. SharedWillowComponents (`WillowGame.upk`)
    let shared_willow = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedWillowComponents.SharedWillowComponents",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 3. ConsoleComponents (`WillowGame.upk`)
    let console_components = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedComponents.ConsoleComponents",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 4. SharedWillowInventory (`Startup.upk`) + `defer_library_imports` for Ruffle 0.7.1
    let shared_inventory_raw = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "SharedWillowInventory.SharedWillowInventory",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;
    let (shared_inventory_bytes, _deferred_inv) =
        defer_library_imports(&shared_inventory_raw.bytes)?;

    // 5. TwoPanelInterface (`Sanctuary_P.upk` or caller-specified map package).
    // Apply `defer_library_imports` when single-frame so Ruffle 0.7.1 parses all definitions
    // before nested imports (`SharedWillowComponents` / `SharedWillowInventory`).
    let two_panel_raw = convert_package_movie_cached_arc(
        &map_pkg,
        &map_fp,
        "UI_TwoPanelInterface.TwoPanelInterface",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;
    let two_panel_bytes = match defer_library_imports(&two_panel_raw.bytes) {
        Ok((deferred, _)) => deferred,
        Err(SwfMovieError::UnsupportedFrameCount { .. }) => two_panel_raw.bytes.clone(),
        Err(e) => return Err(e),
    };

    // 6. VendingMachineInterface (`Sanctuary_P.upk` or caller-specified map package)
    let vending = convert_package_movie_cached_arc(
        &map_pkg,
        &map_fp,
        "UI_VendingMachine.VendingMachineInterface",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_swf.bytes.clone());
    for folder in [
        "UI_VendingMachine",
        "UI_TwoPanelInterface",
        "SharedWillowInventory",
        "SharedWillowComponents",
        "SharedComponents",
    ] {
        virtual_assets.insert(
            format!("{folder}/{FONT_LIBRARY_NAME}"),
            fonts_swf.bytes.clone(),
        );
    }
    virtual_assets.insert(
        "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
        shared_willow.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedComponents/ConsoleComponents.swf".to_string(),
        console_components.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
        shared_inventory_bytes,
    );
    virtual_assets.insert(
        "UI_TwoPanelInterface/TwoPanelInterface.swf".to_string(),
        two_panel_bytes,
    );
    virtual_assets.insert(
        "UI_VendingMachine/VendingMachineInterface.swf".to_string(),
        vending.bytes.clone(),
    );

    let movies = vec![
        ConvertedMovieMeta {
            virtual_path: FONT_LIBRARY_NAME.to_string(),
            export_path: "UI_FontsEn.FontsEn".to_string(),
            source_package: "Startup.upk".to_string(),
            report: fonts_swf.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            export_path: "SharedWillowComponents.SharedWillowComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: shared_willow.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedComponents/ConsoleComponents.swf".to_string(),
            export_path: "SharedComponents.ConsoleComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: console_components.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
            export_path: "SharedWillowInventory.SharedWillowInventory".to_string(),
            source_package: "Startup.upk".to_string(),
            report: shared_inventory_raw.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "UI_TwoPanelInterface/TwoPanelInterface.swf".to_string(),
            export_path: "UI_TwoPanelInterface.TwoPanelInterface".to_string(),
            source_package: map_pkg_name.clone(),
            report: two_panel_raw.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "UI_VendingMachine/VendingMachineInterface.swf".to_string(),
            export_path: "UI_VendingMachine.VendingMachineInterface".to_string(),
            source_package: map_pkg_name,
            report: vending.report.clone(),
        },
    ];

    let bundle = VendingMachineSwfBundle {
        vending_swf: vending.bytes.clone(),
        virtual_assets,
        movies,
    };
    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_bundle(
            dir,
            CACHE_KIND_VENDING_BUNDLE,
            "vending",
            &stable_refs,
            key,
            &bundle.vending_swf,
            &bundle.virtual_assets,
            &bundle.movies,
            0,
        );
    }
    Ok(bundle)
}

/// Loads and converts Borderlands 2's native Pause / Front-End Menu Flash movie bundle directly
/// from the player's installed `Startup.upk` and `WillowGame.upk` packages in memory.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane MENU-VP1.
///
/// Converts:
/// 1. `UI_FontsEn.FontsEn` (`Startup.upk`) -> `gfxfontlib.swf` (plus per-folder aliases)
/// 2. `SharedWillowComponents.SharedWillowComponents` (`WillowGame.upk`) ->
///    `SharedWillowComponents/SharedWillowComponents.swf` (fonts inlined + `.int` localization)
/// 3. `SharedComponents.ConsoleComponents` (`WillowGame.upk`) ->
///    `SharedComponents/ConsoleComponents.swf` (fonts inlined + `.int` localization)
/// 4. `SharedWillowFrontEnd.SharedWillowFrontEnd` (`Startup.upk`) ->
///    `SharedWillowFrontEnd/SharedWillowFrontEnd.swf` (textures + fonts inlined + `.int`
///    localization)
/// 5. `UI_FrontEnd_TitleMenusClik.TitleMenusClik` (`Startup.upk`) ->
///    `UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf` (textures + fonts inlined + `.int`
///    localization)
///
/// **Status (AGENTS.md rule 7):** All Scaleform conversion rules are **UNVERIFIED** in the running
/// game.
pub fn prepare_pause_menu_swf_bundle(game_root: &Path) -> Result<PauseMenuSwfBundle, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    prepare_pause_menu_swf_bundle_with_cache_dir(game_root, default_dir.as_deref())
}

/// Like [`prepare_pause_menu_swf_bundle`], with an explicit on-disk binary cache directory.
pub fn prepare_pause_menu_swf_bundle_with_cache_dir(
    game_root: &Path,
    cache_dir: Option<&Path>,
) -> Result<PauseMenuSwfBundle, SwfMovieError> {
    let cooked = resolve_cooked_from_game_root(game_root)?;
    let startup_path = install::resolve_or_join(&cooked, "Startup.upk")?;
    let willow_path = install::resolve_or_join(&cooked, "WillowGame.upk")?;

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        let mut sources = Vec::new();
        let startup_st = stamp_required_file(&startup_path)?;
        let willow_st = stamp_required_file(&willow_path)?;
        let startup_norm = startup_st.normalized_path.clone();
        let willow_norm = willow_st.normalized_path.clone();
        sources.push(startup_st);
        sources.push(willow_st);
        for spec in OPTIONAL_DLC_CHARACTER_ICONS {
            let found = probe_optional_dlc_package_fast(&cooked, spec.package_hints);
            sources.push(stamp_optional_file(spec.export_path, found.as_deref()));
        }
        append_known_tfc_stamps(&cooked, &mut sources);
        let loc_norm = append_localization_stamps(&cooked, None, &mut sources)?;
        Some((
            SwfDiskCacheKey {
                format_version: SWF_DISK_CACHE_FORMAT_VERSION,
                movie_export_path: "bundle:UI_FrontEnd_TitleMenusClik.TitleMenusClik".to_string(),
                sources,
                extra_digest: (0, 0),
            },
            vec![startup_norm, willow_norm, loc_norm],
        ))
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(cached) =
            read_cached_bundle(dir, CACHE_KIND_PAUSE_BUNDLE, "pause", &stable_refs, key)
        {
            return Ok(PauseMenuSwfBundle {
                pause_swf: cached.main_swf,
                virtual_assets: cached.virtual_assets,
                movies: cached.reports,
            });
        }
    }

    let startup = Package::load(&startup_path)?;
    let willow = Package::load(&willow_path)?;
    let startup_fp = package_fingerprint(&startup);
    let willow_fp = package_fingerprint(&willow);

    let localization = load_auto_localization_cached(&cooked, None)?;
    let loc_opt = localization
        .as_ref()
        .and_then(|l| l.digest.map(|d| (&l.table, d)));

    // 1. Font library (`UI_FontsEn.FontsEn` in `Startup.upk`)
    let (fonts_swf, font_lib) = load_font_library_cached(&startup, &startup_fp, &cooked)?;
    let font_libs_arg = Some((&font_lib.font_libs, font_lib.font_libs_digest));

    // 2. SharedWillowComponents (`WillowGame.upk`)
    let shared_willow = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedWillowComponents.SharedWillowComponents",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 3. ConsoleComponents (`WillowGame.upk`)
    let console_components = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedComponents.ConsoleComponents",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 4. SharedWillowFrontEnd (`Startup.upk`)
    let shared_frontend = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "SharedWillowFrontEnd.SharedWillowFrontEnd",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    // 5. TitleMenusClik (`Startup.upk`)
    let pause_menu = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "UI_FrontEnd_TitleMenusClik.TitleMenusClik",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_swf.bytes.clone());
    for folder in [
        "UI_FrontEnd_TitleMenusClik",
        "SharedWillowFrontEnd",
        "SharedWillowComponents",
        "SharedComponents",
    ] {
        virtual_assets.insert(
            format!("{folder}/{FONT_LIBRARY_NAME}"),
            fonts_swf.bytes.clone(),
        );
    }
    virtual_assets.insert(
        "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
        shared_willow.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedComponents/ConsoleComponents.swf".to_string(),
        console_components.bytes.clone(),
    );
    virtual_assets.insert(
        "SharedWillowFrontEnd/SharedWillowFrontEnd.swf".to_string(),
        shared_frontend.bytes.clone(),
    );
    virtual_assets.insert(
        "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf".to_string(),
        pause_menu.bytes.clone(),
    );

    // 6. Optional base-game Vault Hunter class icon SWFs (`UI_CharacterIcons.*Icon` + `DLCIcon`
    //    in `Startup.upk`) for `PlayerInfoClip.setClassIcon` (Lane UI-PARITY-B, AI-assisted
    //    (Antigravity / Gemini 4 Neon); gracefully skipped if absent in stripped/synthetic packages).
    stage_optional_icon_specs_batch(
        &startup,
        &startup_fp,
        OPTIONAL_BASE_CHARACTER_ICONS,
        &cooked,
        font_libs_arg,
        &mut virtual_assets,
    );

    // 7. Opportunistic DLC Vault Hunter class icon SWFs (`Tulip_Startup_SF.upk` MechromancerIcon
    //    and `Lilac_Startup_SF.upk` PsychoIcon). Missing DLCs never fail bundle preparation and
    //    gracefully fall back to `UI_CharacterIcons/DLCIcon.swf` when available.
    let dlc_fallback_bytes = virtual_assets.get("UI_CharacterIcons/DLCIcon.swf").cloned();
    for spec in OPTIONAL_DLC_CHARACTER_ICONS {
        let staged = resolve_optional_dlc_package(&cooked, spec.package_hints)
            .and_then(|pkg_path| Package::load(&pkg_path).ok())
            .is_some_and(|dlc_pkg| {
                let dlc_fp = package_fingerprint(&dlc_pkg);
                stage_optional_action_skill_icon_with_fp(
                    &dlc_pkg,
                    &dlc_fp,
                    spec.export_path,
                    spec.virtual_path,
                    spec.package_alias,
                    &cooked,
                    font_libs_arg,
                    &mut virtual_assets,
                )
            });
        if !staged
            && let Some(ref fallback) = dlc_fallback_bytes
        {
            virtual_assets.insert(spec.virtual_path.to_string(), fallback.clone());
            virtual_assets.insert(spec.package_alias.to_string(), fallback.clone());
        }
    }

    let movies = vec![
        ConvertedMovieMeta {
            virtual_path: FONT_LIBRARY_NAME.to_string(),
            export_path: "UI_FontsEn.FontsEn".to_string(),
            source_package: "Startup.upk".to_string(),
            report: fonts_swf.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            export_path: "SharedWillowComponents.SharedWillowComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: shared_willow.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedComponents/ConsoleComponents.swf".to_string(),
            export_path: "SharedComponents.ConsoleComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: console_components.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowFrontEnd/SharedWillowFrontEnd.swf".to_string(),
            export_path: "SharedWillowFrontEnd.SharedWillowFrontEnd".to_string(),
            source_package: "Startup.upk".to_string(),
            report: shared_frontend.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf".to_string(),
            export_path: "UI_FrontEnd_TitleMenusClik.TitleMenusClik".to_string(),
            source_package: "Startup.upk".to_string(),
            report: pause_menu.report.clone(),
        },
    ];

    let bundle = PauseMenuSwfBundle {
        pause_swf: pause_menu.bytes.clone(),
        virtual_assets,
        movies,
    };
    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_bundle(
            dir,
            CACHE_KIND_PAUSE_BUNDLE,
            "pause",
            &stable_refs,
            key,
            &bundle.pause_swf,
            &bundle.virtual_assets,
            &bundle.movies,
            0,
        );
    }
    Ok(bundle)
}

/// Loads and converts Borderlands 2's native Fast Travel Station Flash movie bundle directly from
/// the player's installed packages (`Startup.upk`, `WillowGame.upk`, and `map_upk_path`, e.g.
/// `Sanctuary_P.upk`) in memory.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane P1-FAST-TRAVEL-STATION-AND-MENU.
///
/// Observed imports of `UI_FastTravelStation.FastTravelStation` (`Sanctuary_P.upk`):
/// - `../gfxfontlib.swf` (`$WillowBody`, `$WillowCompact`) — inlined + provided per folder
/// - `../SharedWillowComponents/SharedWillowComponents.swf` (`generic-window c`, `sortButton`,
///   `closeButton`, `scanlines`, `ring of unification`)
/// - `../SharedComponents/ConsoleComponents.swf` (`AllButtonGlyphs`)
/// - Texture atlas `UI_FastTravelStation.FastTravelStation_I3` (`FastTravelStation_I3.tga`)
///
/// Converts:
/// 1. `UI_FontsEn.FontsEn` (`Startup.upk`) -> `gfxfontlib.swf` (plus per-folder aliases)
/// 2. `SharedWillowComponents.SharedWillowComponents` (`WillowGame.upk`) ->
///    `SharedWillowComponents/SharedWillowComponents.swf` (fonts inlined + `.int` localization +
///    [`defer_library_imports`] when single-frame for Ruffle 0.7.1)
/// 3. `SharedComponents.ConsoleComponents` (`WillowGame.upk`) ->
///    `SharedComponents/ConsoleComponents.swf` (fonts inlined + `.int` localization +
///    [`defer_library_imports`] when single-frame for Ruffle 0.7.1)
/// 4. `UI_FastTravelStation.FastTravelStation` (`map_upk_path`, falling back to `Startup.upk`) ->
///    `UI_FastTravelStation/FastTravelStation.swf` (textures + fonts inlined + `.int` localization)
///
/// **Status (AGENTS.md rule 7):** Scaleform conversion rules and Ruffle single-frame library
/// import deferral are **UNVERIFIED** in the running game.
pub fn prepare_fast_travel_swf_bundle(
    game_root: &Path,
    map_upk_path: &Path,
) -> Result<FastTravelSwfBundle, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    prepare_fast_travel_swf_bundle_with_cache_dir(game_root, map_upk_path, default_dir.as_deref())
}

/// Like [`prepare_fast_travel_swf_bundle`], with an explicit on-disk binary cache directory.
pub fn prepare_fast_travel_swf_bundle_with_cache_dir(
    game_root: &Path,
    map_upk_path: &Path,
    cache_dir: Option<&Path>,
) -> Result<FastTravelSwfBundle, SwfMovieError> {
    let cooked = resolve_cooked_from_game_root(game_root)?;
    let startup_path = install::resolve_or_join(&cooked, "Startup.upk")?;
    let willow_path = install::resolve_or_join(&cooked, "WillowGame.upk")?;
    let resolved_map_path = if map_upk_path.is_file() {
        map_upk_path.to_path_buf()
    } else if map_upk_path.is_relative() {
        let name = map_upk_path.to_string_lossy();
        install::resolve_or_join(&cooked, &name)?
    } else {
        map_upk_path.to_path_buf()
    };
    let map_pkg_name = resolved_map_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Sanctuary_P.upk")
        .to_string();

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        let mut sources = Vec::new();
        let startup_st = stamp_required_file(&startup_path)?;
        let willow_st = stamp_required_file(&willow_path)?;
        let map_st = stamp_required_file(&resolved_map_path)?;
        let startup_norm = startup_st.normalized_path.clone();
        let willow_norm = willow_st.normalized_path.clone();
        let map_norm = map_st.normalized_path.clone();
        sources.push(startup_st);
        sources.push(willow_st);
        sources.push(map_st);
        append_known_tfc_stamps(&cooked, &mut sources);
        let loc_norm = append_localization_stamps(&cooked, None, &mut sources)?;
        Some((
            SwfDiskCacheKey {
                format_version: SWF_DISK_CACHE_FORMAT_VERSION,
                movie_export_path: "bundle:UI_FastTravelStation.FastTravelStation".to_string(),
                sources,
                extra_digest: (0, 0),
            },
            vec![startup_norm, willow_norm, map_norm, loc_norm],
        ))
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(cached) = read_cached_bundle(
            dir,
            CACHE_KIND_FAST_TRAVEL_BUNDLE,
            "fast_travel",
            &stable_refs,
            key,
        ) {
            return Ok(FastTravelSwfBundle {
                fast_travel_swf: cached.main_swf,
                virtual_assets: cached.virtual_assets,
                movies: cached.reports,
            });
        }
    }

    let startup = Package::load(&startup_path)?;
    let willow = Package::load(&willow_path)?;
    let map_pkg = Package::load(&resolved_map_path)?;
    let startup_fp = package_fingerprint(&startup);
    let willow_fp = package_fingerprint(&willow);
    let map_fp = package_fingerprint(&map_pkg);

    let localization = load_auto_localization_cached(&cooked, None)?;
    let loc_opt = localization
        .as_ref()
        .and_then(|l| l.digest.map(|d| (&l.table, d)));

    // 1. Font library (`UI_FontsEn.FontsEn` in `Startup.upk`)
    let (fonts_swf, font_lib) = load_font_library_cached(&startup, &startup_fp, &cooked)?;
    let font_libs_arg = Some((&font_lib.font_libs, font_lib.font_libs_digest));

    // 2. SharedWillowComponents (`WillowGame.upk`), fonts inlined + single-frame import deferral.
    let shared_willow_raw = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedWillowComponents.SharedWillowComponents",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;
    let shared_willow_bytes = match defer_library_imports(&shared_willow_raw.bytes) {
        Ok((deferred, _)) => deferred,
        Err(SwfMovieError::UnsupportedFrameCount { .. }) => shared_willow_raw.bytes.clone(),
        Err(e) => return Err(e),
    };

    // 3. ConsoleComponents (`WillowGame.upk`), fonts inlined + single-frame import deferral.
    let console_components_raw = convert_package_movie_cached_arc(
        &willow,
        &willow_fp,
        "SharedComponents.ConsoleComponents",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;
    let console_components_bytes = match defer_library_imports(&console_components_raw.bytes) {
        Ok((deferred, _)) => deferred,
        Err(SwfMovieError::UnsupportedFrameCount { .. }) => console_components_raw.bytes.clone(),
        Err(e) => return Err(e),
    };

    // 4. FastTravelStation (`map_upk_path`, e.g. `Sanctuary_P.upk`; fallback to `Startup.upk` if
    //    a caller passes a map without an inline copy).
    let (fast_travel, fast_travel_source_pkg) =
        if find_swf_movie_with_fp(&map_pkg, &map_fp, "UI_FastTravelStation.FastTravelStation")?
            .is_some()
        {
            (
                convert_package_movie_cached_arc(
                    &map_pkg,
                    &map_fp,
                    "UI_FastTravelStation.FastTravelStation",
                    &cooked,
                    loc_opt,
                    font_libs_arg,
                )?,
                map_pkg_name,
            )
        } else {
            (
                convert_package_movie_cached_arc(
                    &startup,
                    &startup_fp,
                    "UI_FastTravelStation.FastTravelStation",
                    &cooked,
                    loc_opt,
                    font_libs_arg,
                )?,
                "Startup.upk".to_string(),
            )
        };

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_swf.bytes.clone());
    for folder in [
        "UI_FastTravelStation",
        "SharedWillowComponents",
        "SharedComponents",
    ] {
        virtual_assets.insert(
            format!("{folder}/{FONT_LIBRARY_NAME}"),
            fonts_swf.bytes.clone(),
        );
    }
    virtual_assets.insert(
        "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
        shared_willow_bytes,
    );
    virtual_assets.insert(
        "SharedComponents/ConsoleComponents.swf".to_string(),
        console_components_bytes,
    );
    virtual_assets.insert(
        "UI_FastTravelStation/FastTravelStation.swf".to_string(),
        fast_travel.bytes.clone(),
    );

    let movies = vec![
        ConvertedMovieMeta {
            virtual_path: FONT_LIBRARY_NAME.to_string(),
            export_path: "UI_FontsEn.FontsEn".to_string(),
            source_package: "Startup.upk".to_string(),
            report: fonts_swf.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            export_path: "SharedWillowComponents.SharedWillowComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: shared_willow_raw.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "SharedComponents/ConsoleComponents.swf".to_string(),
            export_path: "SharedComponents.ConsoleComponents".to_string(),
            source_package: "WillowGame.upk".to_string(),
            report: console_components_raw.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "UI_FastTravelStation/FastTravelStation.swf".to_string(),
            export_path: "UI_FastTravelStation.FastTravelStation".to_string(),
            source_package: fast_travel_source_pkg,
            report: fast_travel.report.clone(),
        },
    ];

    let bundle = FastTravelSwfBundle {
        fast_travel_swf: fast_travel.bytes.clone(),
        virtual_assets,
        movies,
    };
    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_bundle(
            dir,
            CACHE_KIND_FAST_TRAVEL_BUNDLE,
            "fast_travel",
            &stable_refs,
            key,
            &bundle.fast_travel_swf,
            &bundle.virtual_assets,
            &bundle.movies,
            0,
        );
    }
    Ok(bundle)
}

/// Loads and converts Borderlands 2's native Weapon Scope Flash movie bundle (`UI_Scopes.Scopes`,
/// driven by `WillowGame.WeaponScopeGFxMovie` via `UI_Scopes.Scopes_Definition`) directly from
/// the player's installed `Startup.upk` package in memory.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (`lane/wf1-native-scopes-and-ads-parity`).
///
/// Converts:
/// 1. `UI_FontsEn.FontsEn` (`Startup.upk`) -> `gfxfontlib.swf` (plus `UI_Scopes/gfxfontlib.swf`
///    alias; [`defer_library_imports`] applied when single-frame for Ruffle 0.7.1)
/// 2. `UI_Scopes.Scopes` (`Startup.upk`) -> `UI_Scopes/Scopes.swf` (all referenced & sibling
///    `Texture2D` external images / packed atlases decoded and `DefineSubImage` crops inlined,
///    fonts inlined if imported, `.int` localization applied if present, and
///    [`defer_library_imports`] applied when single-frame for Ruffle 0.7.1)
///
/// **Status (AGENTS.md rule 7):** Scaleform GFX->FWS conversion rules and single-frame library
/// import deferral are **UNVERIFIED** in the running game.
pub fn prepare_scope_swf_bundle(game_root: &Path) -> Result<ScopeSwfBundle, SwfMovieError> {
    let default_dir = default_swf_disk_cache_dir();
    prepare_scope_swf_bundle_with_cache_dir(game_root, default_dir.as_deref())
}

/// Like [`prepare_scope_swf_bundle`], with an explicit on-disk binary cache directory.
pub fn prepare_scope_swf_bundle_with_cache_dir(
    game_root: &Path,
    cache_dir: Option<&Path>,
) -> Result<ScopeSwfBundle, SwfMovieError> {
    let cooked = resolve_cooked_from_game_root(game_root)?;
    let startup_path = install::resolve_or_join(&cooked, "Startup.upk")?;

    let disk_dir = effective_disk_cache_dir(cache_dir);
    let disk_key = disk_dir.and_then(|_| {
        let mut sources = Vec::new();
        let startup_st = stamp_required_file(&startup_path)?;
        let startup_norm = startup_st.normalized_path.clone();
        sources.push(startup_st);
        append_known_tfc_stamps(&cooked, &mut sources);
        let loc_norm = append_localization_stamps(&cooked, None, &mut sources)?;
        Some((
            SwfDiskCacheKey {
                format_version: SWF_DISK_CACHE_FORMAT_VERSION,
                movie_export_path: "bundle:UI_Scopes.Scopes".to_string(),
                sources,
                extra_digest: (0, 0),
            },
            vec![startup_norm, loc_norm],
        ))
    });

    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        if let Some(cached) =
            read_cached_bundle(dir, CACHE_KIND_SCOPE_BUNDLE, "scope", &stable_refs, key)
        {
            return Ok(ScopeSwfBundle {
                scope_swf: cached.main_swf,
                virtual_assets: cached.virtual_assets,
                movies: cached.reports,
            });
        }
    }

    let startup = Package::load(&startup_path)?;
    let startup_fp = package_fingerprint(&startup);

    let localization = load_auto_localization_cached(&cooked, None)?;
    let loc_opt = localization
        .as_ref()
        .and_then(|l| l.digest.map(|d| (&l.table, d)));

    // 1. Font library (`UI_FontsEn.FontsEn` in `Startup.upk`) + single-frame import deferral.
    let (fonts_raw, font_lib) = load_font_library_cached(&startup, &startup_fp, &cooked)?;
    let font_libs_arg = Some((&font_lib.font_libs, font_lib.font_libs_digest));
    let fonts_bytes = match defer_library_imports(&fonts_raw.bytes) {
        Ok((deferred, _)) => deferred,
        Err(SwfMovieError::UnsupportedFrameCount { .. }) => fonts_raw.bytes.clone(),
        Err(e) => return Err(e),
    };

    // 2. Weapon Scope movie (`UI_Scopes.Scopes` in `Startup.upk`), resolving all 6 Texture2D
    //    references / siblings, atlases, sub-images, fonts, and optional localization.
    let scope_raw = convert_package_movie_cached_arc(
        &startup,
        &startup_fp,
        "UI_Scopes.Scopes",
        &cooked,
        loc_opt,
        font_libs_arg,
    )?;
    let scope_bytes = match defer_library_imports(&scope_raw.bytes) {
        Ok((deferred, _)) => deferred,
        Err(SwfMovieError::UnsupportedFrameCount { .. }) => scope_raw.bytes.clone(),
        Err(e) => return Err(e),
    };

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(FONT_LIBRARY_NAME.to_string(), fonts_bytes.clone());
    virtual_assets.insert(format!("UI_Scopes/{FONT_LIBRARY_NAME}"), fonts_bytes);
    virtual_assets.insert("UI_Scopes/Scopes.swf".to_string(), scope_bytes.clone());

    let movies = vec![
        ConvertedMovieMeta {
            virtual_path: FONT_LIBRARY_NAME.to_string(),
            export_path: "UI_FontsEn.FontsEn".to_string(),
            source_package: "Startup.upk".to_string(),
            report: fonts_raw.report.clone(),
        },
        ConvertedMovieMeta {
            virtual_path: "UI_Scopes/Scopes.swf".to_string(),
            export_path: "UI_Scopes.Scopes".to_string(),
            source_package: "Startup.upk".to_string(),
            report: scope_raw.report.clone(),
        },
    ];

    let bundle = ScopeSwfBundle {
        scope_swf: scope_bytes,
        virtual_assets,
        movies,
    };
    if let (Some(dir), Some((key, stable_owned))) = (disk_dir, disk_key.as_ref()) {
        let stable_refs: Vec<&str> = stable_owned.iter().map(String::as_str).collect();
        let _ = write_cached_bundle(
            dir,
            CACHE_KIND_SCOPE_BUNDLE,
            "scope",
            &stable_refs,
            key,
            &bundle.scope_swf,
            &bundle.virtual_assets,
            &bundle.movies,
            0,
        );
    }
    Ok(bundle)
}

#[cfg(test)]
static SWF_CACHE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
fn lock_swf_cache_for_test() -> std::sync::MutexGuard<'static, ()> {
    SWF_CACHE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod menu_vp1_tests {
    use super::*;

    fn find_real_game_root() -> Option<PathBuf> {
        std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
    }

    #[test]
    fn vending_and_pause_bundles_resolve_normalized_virtual_assets() {
        let mut vendor_assets = BTreeMap::new();
        vendor_assets.insert(
            "UI_VendingMachine/VendingMachineInterface.swf".to_string(),
            b"FWS\x09vending".to_vec(),
        );
        vendor_assets.insert(
            "UI_TwoPanelInterface/TwoPanelInterface.swf".to_string(),
            b"FWS\x09twopanel".to_vec(),
        );
        vendor_assets.insert(
            "SharedWillowInventory/SharedWillowInventory.swf".to_string(),
            b"FWS\x09inv".to_vec(),
        );
        vendor_assets.insert(
            "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            b"FWS\x09comp".to_vec(),
        );
        vendor_assets.insert(
            "SharedComponents/ConsoleComponents.swf".to_string(),
            b"FWS\x09console".to_vec(),
        );
        vendor_assets.insert(FONT_LIBRARY_NAME.to_string(), b"FWS\x09font".to_vec());
        vendor_assets.insert(
            format!("UI_VendingMachine/{FONT_LIBRARY_NAME}"),
            b"FWS\x09font".to_vec(),
        );

        let vending_bundle = VendingMachineSwfBundle {
            vending_swf: b"FWS\x09vending".to_vec(),
            virtual_assets: vendor_assets,
            movies: Vec::new(),
        };
        assert_eq!(
            vending_bundle.resolve_asset("..\\UI_TwoPanelInterface\\TwoPanelInterface.swf"),
            Some(b"FWS\x09twopanel".as_slice())
        );
        assert_eq!(
            vending_bundle.resolve_asset("./UI_VendingMachine/gfxfontlib.swf"),
            Some(b"FWS\x09font".as_slice())
        );
        assert_eq!(vending_bundle.resolve_asset("missing.swf"), None);

        let mut pause_assets = BTreeMap::new();
        pause_assets.insert(
            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf".to_string(),
            b"FWS\x09pause".to_vec(),
        );
        pause_assets.insert(
            "SharedWillowFrontEnd/SharedWillowFrontEnd.swf".to_string(),
            b"FWS\x09fe".to_vec(),
        );
        pause_assets.insert(FONT_LIBRARY_NAME.to_string(), b"FWS\x09font".to_vec());
        let pause_bundle = PauseMenuSwfBundle {
            pause_swf: b"FWS\x09pause".to_vec(),
            virtual_assets: pause_assets,
            movies: Vec::new(),
        };
        assert_eq!(
            pause_bundle.resolve_asset("..\\SharedWillowFrontEnd\\SharedWillowFrontEnd.swf"),
            Some(b"FWS\x09fe".as_slice())
        );
        assert_eq!(
            pause_bundle.resolve_asset("/gfxfontlib.swf"),
            Some(b"FWS\x09font".as_slice())
        );
        assert_eq!(pause_bundle.resolve_asset("nope.swf"), None);
    }

    #[test]
    fn missing_game_root_returns_io_error_cleanly() {
        let bogus = std::env::temp_dir().join(format!("ow-missing-bl2-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&bogus);
        assert!(matches!(
            prepare_vending_machine_swf_bundle(&bogus, None),
            Err(SwfMovieError::Io { .. })
        ));
        assert!(matches!(
            prepare_pause_menu_swf_bundle(&bogus),
            Err(SwfMovieError::Io { .. })
        ));
        assert!(matches!(
            prepare_fast_travel_swf_bundle(&bogus, Path::new("Sanctuary_P.upk")),
            Err(SwfMovieError::Io { .. })
        ));
    }

    #[test]
    fn fast_travel_bundle_resolves_normalized_virtual_assets() {
        let mut assets = BTreeMap::new();
        assets.insert(
            "UI_FastTravelStation/FastTravelStation.swf".to_string(),
            b"FWS\x09fasttravel".to_vec(),
        );
        assets.insert(
            "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
            b"FWS\x09comp".to_vec(),
        );
        assets.insert(
            "SharedComponents/ConsoleComponents.swf".to_string(),
            b"FWS\x09console".to_vec(),
        );
        assets.insert(FONT_LIBRARY_NAME.to_string(), b"FWS\x09font".to_vec());
        assets.insert(
            format!("UI_FastTravelStation/{FONT_LIBRARY_NAME}"),
            b"FWS\x09font".to_vec(),
        );
        assets.insert(
            format!("SharedWillowComponents/{FONT_LIBRARY_NAME}"),
            b"FWS\x09font".to_vec(),
        );
        assets.insert(
            format!("SharedComponents/{FONT_LIBRARY_NAME}"),
            b"FWS\x09font".to_vec(),
        );

        let bundle = FastTravelSwfBundle {
            fast_travel_swf: b"FWS\x09fasttravel".to_vec(),
            virtual_assets: assets,
            movies: Vec::new(),
        };
        assert_eq!(
            bundle.resolve_asset("..\\SharedWillowComponents\\SharedWillowComponents.swf"),
            Some(b"FWS\x09comp".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("../SharedComponents/ConsoleComponents.swf"),
            Some(b"FWS\x09console".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("./UI_FastTravelStation/gfxfontlib.swf"),
            Some(b"FWS\x09font".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("../gfxfontlib.swf"),
            Some(b"FWS\x09font".as_slice())
        );
        assert_eq!(bundle.resolve_asset("missing_fast_travel.swf"), None);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages (Startup.upk, WillowGame.upk, Sanctuary_P.upk)"]
    fn real_install_prepare_fast_travel_swf_bundle() {
        let _guard = lock_swf_cache_for_test();
        let game_root = find_real_game_root()
            .expect("Borderlands 2 install not found (set OPENWILLOW_BL2)");
        let map_upk = game_root
            .join("WillowGame")
            .join("CookedPCConsole")
            .join("Sanctuary_P.upk");
        let bundle = prepare_fast_travel_swf_bundle(&game_root, &map_upk)
            .expect("prepare_fast_travel_swf_bundle must succeed on real install");
        assert!(bundle.fast_travel_swf.len() > 1024);
        assert_eq!(&bundle.fast_travel_swf[0..3], b"FWS");
        assert_eq!(bundle.movies.len(), 4);

        let ft_meta = bundle
            .movies
            .iter()
            .find(|m| m.export_path == "UI_FastTravelStation.FastTravelStation")
            .expect("FastTravelStation movie metadata");
        assert!(
            ft_meta
                .report
                .external_images
                .iter()
                .any(|img| img.found && img.file_name.eq_ignore_ascii_case("FastTravelStation_I3.tga")),
            "expected FastTravelStation_I3.tga external image to decode from Sanctuary_P.upk"
        );
        assert!(
            ft_meta.report.sub_images > 0,
            "expected DefineSubImage crops from FastTravelStation_I3 atlas"
        );

        let import_urls = list_swf_import_urls(&bundle.fast_travel_swf)
            .expect("list_swf_import_urls on converted FastTravelStation.swf");
        for url in &import_urls {
            assert!(
                bundle.resolve_asset(url).is_some(),
                "every remaining ImportAssets URL must resolve in FastTravelSwfBundle: {url}"
            );
        }

        for key in [
            "UI_FastTravelStation/FastTravelStation.swf",
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_FastTravelStation/gfxfontlib.swf",
            "SharedWillowComponents/gfxfontlib.swf",
            "SharedComponents/gfxfontlib.swf",
        ] {
            let bytes = bundle
                .resolve_asset(key)
                .unwrap_or_else(|| panic!("missing virtual asset {key}"));
            assert!(bytes.len() > 64, "asset {key} unexpectedly small");
            assert_eq!(&bytes[0..3], b"FWS", "asset {key} must be FWS");
        }
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages (Startup.upk, WillowGame.upk, Sanctuary_P.upk)"]
    fn real_install_prepares_vending_machine_swf_bundle() {
        let _guard = lock_swf_cache_for_test();
        let game_root = find_real_game_root()
            .expect("Borderlands 2 install not found (set OPENWILLOW_BL2)");
        let bundle = prepare_vending_machine_swf_bundle(&game_root, None)
            .expect("prepare_vending_machine_swf_bundle must succeed on real install");
        assert!(bundle.vending_swf.len() > 1024);
        assert_eq!(&bundle.vending_swf[0..3], b"FWS");
        assert_eq!(bundle.movies.len(), 6);
        for key in [
            "UI_VendingMachine/VendingMachineInterface.swf",
            "UI_TwoPanelInterface/TwoPanelInterface.swf",
            "SharedWillowInventory/SharedWillowInventory.swf",
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_VendingMachine/gfxfontlib.swf",
            "UI_TwoPanelInterface/gfxfontlib.swf",
        ] {
            let bytes = bundle
                .resolve_asset(key)
                .unwrap_or_else(|| panic!("missing virtual asset {key}"));
            assert!(bytes.len() > 64, "asset {key} unexpectedly small");
            assert_eq!(&bytes[0..3], b"FWS", "asset {key} must be FWS");
        }
    }

    #[test]
    fn pause_bundle_resolves_all_six_vault_hunter_class_icons_and_dlc_fallback() {
        let icon_specs: &[(&str, &str, &[u8])] = &[
            (
                "UI_CharacterIcons/SirenIcon.swf",
                "/ package/UI_CharacterIcons/SirenIcon",
                b"FWS\x08siren-icon",
            ),
            (
                "UI_CharacterIcons/SoldierIcon.swf",
                "/ package/UI_CharacterIcons/SoldierIcon",
                b"FWS\x08soldier-icon",
            ),
            (
                "UI_CharacterIcons/GunzerkerIcon.swf",
                "/ package/UI_CharacterIcons/GunzerkerIcon",
                b"FWS\x08gunzerker-icon",
            ),
            (
                "UI_CharacterIcons/AssassinIcon.swf",
                "/ package/UI_CharacterIcons/AssassinIcon",
                b"FWS\x08assassin-icon",
            ),
            (
                "UI_CharacterIcons/DLCIcon.swf",
                "/ package/UI_CharacterIcons/DLCIcon",
                b"FWS\x08dlc-icon",
            ),
            (
                "UI_Tulip_CharacterIcons/MechromancerIcon.swf",
                "/ package/UI_Tulip_CharacterIcons/MechromancerIcon",
                b"FWS\x08mechro-icon",
            ),
            (
                "UI_Lilac_CharacterIcons/PsychoIcon.swf",
                "/ package/UI_Lilac_CharacterIcons/PsychoIcon",
                b"FWS\x08psycho-icon",
            ),
        ];

        let mut virtual_assets = BTreeMap::new();
        for &(swf_key, pkg_key, payload) in icon_specs {
            virtual_assets.insert(swf_key.to_string(), payload.to_vec());
            virtual_assets.insert(pkg_key.to_string(), payload.to_vec());
        }
        let bundle = PauseMenuSwfBundle {
            pause_swf: b"FWS\x09pause".to_vec(),
            virtual_assets,
            movies: Vec::new(),
        };

        for &(swf_key, pkg_key, payload) in icon_specs {
            assert_eq!(bundle.resolve_asset(swf_key), Some(payload), "swf_key={swf_key}");
            assert_eq!(bundle.resolve_asset(pkg_key), Some(payload), "pkg_key={pkg_key}");
            let rel_lower = format!("../{}", swf_key.to_ascii_lowercase());
            assert_eq!(bundle.resolve_asset(&rel_lower), Some(payload), "rel={rel_lower}");
        }
        assert_eq!(bundle.resolve_asset("UI_CharacterIcons/MissingIcon.swf"), None);

        // Verify DLC package resolution hints match both Windows and flat layouts without panicking.
        let base = std::env::temp_dir().join(format!("ow-ui-parity-b-dlc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let win_root = base.join("win_bl2");
        let win_cooked = win_root.join("WillowGame").join("CookedPCConsole");
        let win_tulip = win_root
            .join("DLC")
            .join("Tulip")
            .join("Compat")
            .join("Content")
            .join("Tulip_Startup_SF.upk");
        let win_lilac = win_root
            .join("DLC")
            .join("Lilac")
            .join("Compat")
            .join("Content")
            .join("Lilac_Startup_SF.upk");
        std::fs::create_dir_all(&win_cooked).unwrap();
        std::fs::create_dir_all(win_tulip.parent().unwrap()).unwrap();
        std::fs::create_dir_all(win_lilac.parent().unwrap()).unwrap();
        std::fs::write(&win_tulip, b"synth-tulip").unwrap();
        std::fs::write(&win_lilac, b"synth-lilac").unwrap();
        assert_eq!(
            resolve_optional_dlc_package(&win_cooked, OPTIONAL_DLC_CHARACTER_ICONS[0].package_hints),
            Some(win_tulip)
        );
        assert_eq!(
            resolve_optional_dlc_package(&win_cooked, OPTIONAL_DLC_CHARACTER_ICONS[1].package_hints),
            Some(win_lilac)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages (Startup.upk, WillowGame.upk)"]
    fn real_install_prepares_pause_menu_swf_bundle() {
        let _guard = lock_swf_cache_for_test();
        let Some(game_root) = find_real_game_root() else {
            eprintln!(
                "skipping real_install_prepares_pause_menu_swf_bundle: Borderlands 2 install not found (set OPENWILLOW_BL2)"
            );
            return;
        };
        let bundle = prepare_pause_menu_swf_bundle(&game_root)
            .expect("prepare_pause_menu_swf_bundle must succeed on real install");
        assert!(bundle.pause_swf.len() > 1024);
        assert_eq!(&bundle.pause_swf[0..3], b"FWS");
        assert_eq!(bundle.movies.len(), 5);
        for key in [
            "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf",
            "SharedWillowFrontEnd/SharedWillowFrontEnd.swf",
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_FrontEnd_TitleMenusClik/gfxfontlib.swf",
            "SharedWillowFrontEnd/gfxfontlib.swf",
            "UI_CharacterIcons/SirenIcon.swf",
            "/ package/UI_CharacterIcons/SirenIcon",
            "UI_CharacterIcons/SoldierIcon.swf",
            "UI_CharacterIcons/GunzerkerIcon.swf",
            "UI_CharacterIcons/AssassinIcon.swf",
            "UI_CharacterIcons/DLCIcon.swf",
            "UI_Tulip_CharacterIcons/MechromancerIcon.swf",
            "UI_Lilac_CharacterIcons/PsychoIcon.swf",
        ] {
            let bytes = bundle
                .resolve_asset(key)
                .unwrap_or_else(|| panic!("missing virtual asset {key}"));
            assert!(bytes.len() > 64, "asset {key} unexpectedly small");
            assert_eq!(&bytes[0..3], b"FWS", "asset {key} must be FWS");
        }
    }
}

#[cfg(test)]
mod we4_aa_icon_tests {
    use super::*;

    fn find_real_game_root() -> Option<PathBuf> {
        std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
    }

    #[test]
    fn hud_bundle_resolves_all_six_vault_hunter_aa_icons_and_aliases() {
        let icon_specs: &[(&str, &str, &[u8])] = &[
            (
                "UI_HUD_AAIcons/AA-Siren.swf",
                "/ package/UI_HUD_AAIcons/AA-Siren",
                b"FWS\x09siren",
            ),
            (
                "UI_HUD_AAIcons/AA-Commando.swf",
                "/ package/UI_HUD_AAIcons/AA-Commando",
                b"FWS\x09commando",
            ),
            (
                "UI_HUD_AAIcons/AA-Gunzerker.swf",
                "/ package/UI_HUD_AAIcons/AA-Gunzerker",
                b"FWS\x09gunzerker",
            ),
            (
                "UI_HUD_AAIcons/AA-Assassin.swf",
                "/ package/UI_HUD_AAIcons/AA-Assassin",
                b"FWS\x09assassin",
            ),
            (
                "UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA.swf",
                "/ package/UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA",
                b"FWS\x09mechro",
            ),
            (
                "UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA.swf",
                "/ package/UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA",
                b"FWS\x09psycho",
            ),
        ];

        let mut virtual_assets = BTreeMap::new();
        for &(swf_key, pkg_key, payload) in icon_specs {
            virtual_assets.insert(swf_key.to_string(), payload.to_vec());
            virtual_assets.insert(pkg_key.to_string(), payload.to_vec());
        }
        let bundle = HudSwfBundle {
            hud_swf: b"FWS\x09hud".to_vec(),
            virtual_assets,
            reports: Vec::new(),
        };

        for &(swf_key, pkg_key, payload) in icon_specs {
            assert_eq!(bundle.resolve_asset(swf_key), Some(payload), "swf_key={swf_key}");
            assert_eq!(bundle.resolve_asset(pkg_key), Some(payload), "pkg_key={pkg_key}");
            let relative = format!("../{}", swf_key.replace('/', "\\"));
            assert_eq!(bundle.resolve_asset(&relative), Some(payload), "rel={relative}");
            assert_eq!(
                bundle.resolve_asset(&swf_key.to_ascii_lowercase()),
                Some(payload),
                "lowercase={swf_key}"
            );
        }
        assert_eq!(bundle.resolve_asset("UI_HUD_AAIcons/AA-Missing.swf"), None);
    }

    #[test]
    fn resolve_optional_dlc_package_handles_missing_flat_windows_and_linux_layouts() {
        let base = std::env::temp_dir().join(format!("ow-we4-dlc-resolve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);

        let tulip_hints = OPTIONAL_DLC_AA_ICONS[0].package_hints;
        let lilac_hints = OPTIONAL_DLC_AA_ICONS[1].package_hints;

        // 1. Missing DLC directories return None cleanly (never panic or error).
        let empty_cooked = base.join("empty_install").join("WillowGame").join("CookedPCConsole");
        std::fs::create_dir_all(&empty_cooked).unwrap();
        assert_eq!(resolve_optional_dlc_package(&empty_cooked, tulip_hints), None);
        assert_eq!(resolve_optional_dlc_package(&empty_cooked, lilac_hints), None);

        // 2. Flat synthetic cooked directory resolves directly.
        let flat_cooked = base.join("flat_cooked");
        std::fs::create_dir_all(&flat_cooked).unwrap();
        let flat_tulip = flat_cooked.join("GD_Tulip_Mechro_Streaming_SF.upk");
        std::fs::write(&flat_tulip, b"synth").unwrap();
        assert_eq!(
            resolve_optional_dlc_package(&flat_cooked, tulip_hints),
            Some(flat_tulip)
        );
        assert_eq!(resolve_optional_dlc_package(&flat_cooked, lilac_hints), None);

        // 3. Windows layout: <root>/WillowGame/CookedPCConsole + <root>/DLC/{Tulip,Lilac}/Compat/Content/*.upk
        let win_root = base.join("win_bl2");
        let win_cooked = win_root.join("WillowGame").join("CookedPCConsole");
        let win_tulip = win_root
            .join("DLC")
            .join("Tulip")
            .join("Compat")
            .join("Content")
            .join("GD_Tulip_Mechro_Streaming_SF.upk");
        let win_lilac = win_root
            .join("DLC")
            .join("Lilac")
            .join("Compat")
            .join("Content")
            .join("GD_Lilac_Psycho_Streaming_SF.upk");
        std::fs::create_dir_all(&win_cooked).unwrap();
        std::fs::create_dir_all(win_tulip.parent().unwrap()).unwrap();
        std::fs::create_dir_all(win_lilac.parent().unwrap()).unwrap();
        std::fs::write(&win_tulip, b"synth-tulip").unwrap();
        std::fs::write(&win_lilac, b"synth-lilac").unwrap();
        assert_eq!(
            resolve_optional_dlc_package(&win_cooked, tulip_hints),
            Some(win_tulip)
        );
        assert_eq!(
            resolve_optional_dlc_package(&win_cooked, lilac_hints),
            Some(win_lilac)
        );

        // 4. Lowercase Aspyr Linux layout: <root>/steamassets/willowgame/cookedpcconsole + dlc/lilac/compat/content/...
        let linux_root = base.join("linux_bl2").join("steamassets");
        let linux_cooked = linux_root.join("willowgame").join("cookedpcconsole");
        let linux_lilac = linux_root
            .join("dlc")
            .join("lilac")
            .join("compat")
            .join("content")
            .join("gd_lilac_psycho_streaming_sf.upk");
        std::fs::create_dir_all(&linux_cooked).unwrap();
        std::fs::create_dir_all(linux_lilac.parent().unwrap()).unwrap();
        std::fs::write(&linux_lilac, b"synth-linux-lilac").unwrap();
        assert_eq!(resolve_optional_dlc_package(&linux_cooked, tulip_hints), None);
        let found_linux = resolve_optional_dlc_package(&linux_cooked, lilac_hints)
            .expect("lowercase Aspyr Linux DLC layout must resolve");
        assert_eq!(
            std::fs::canonicalize(&found_linux).unwrap(),
            std::fs::canonicalize(&linux_lilac).unwrap()
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages (Startup.upk, WillowGame.upk, optional Tulip/Lilac DLCs)"]
    fn real_install_convert_hud_bundle_stages_all_six_vault_hunter_aa_icons() {
        let _guard = lock_swf_cache_for_test();
        let game_root = find_real_game_root()
            .expect("Borderlands 2 install not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
        let cooked = install::cooked_or_join(&game_root).expect("resolve CookedPCConsole");
        assert!(cooked.is_dir(), "CookedPCConsole missing at {}", cooked.display());

        let bundle =
            convert_hud_bundle(&cooked, None).expect("convert_hud_bundle must succeed on BL2");
        assert_eq!(
            bundle.reports.len(),
            5,
            "core HUD reports length must stay 5 for backwards compatibility"
        );

        let verify_swf = |key: &str, bytes: &[u8]| {
            assert_eq!(&bytes[0..3], b"FWS", "{key} must be FWS");
            let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
            assert_eq!(declared, bytes.len(), "{key} declared length mismatch");
            let (_v, body, hdr_end) = unpack_movie_body(bytes).unwrap();
            let tags = read_tags(&body, hdr_end, body.len()).unwrap();
            assert!(
                tags.iter().all(|(c, _)| *c < 1000),
                "{key} still contains Scaleform private tags"
            );
            assert!(
                tags.iter().any(|(c, _)| *c == TAG_BITS_LOSSLESS2),
                "{key} must contain a decoded DefineBitsLossless2 icon bitmap"
            );
        };

        let base_icons: &[(&str, &str)] = &[
            ("UI_HUD_AAIcons/AA-Siren.swf", "/ package/UI_HUD_AAIcons/AA-Siren"),
            ("UI_HUD_AAIcons/AA-Commando.swf", "/ package/UI_HUD_AAIcons/AA-Commando"),
            ("UI_HUD_AAIcons/AA-Gunzerker.swf", "/ package/UI_HUD_AAIcons/AA-Gunzerker"),
            ("UI_HUD_AAIcons/AA-Assassin.swf", "/ package/UI_HUD_AAIcons/AA-Assassin"),
        ];

        let mut staged_icons = Vec::new();
        for &(swf_key, pkg_key) in base_icons {
            let swf_bytes = bundle
                .virtual_assets
                .get(swf_key)
                .unwrap_or_else(|| panic!("missing required base AA icon {swf_key}"));
            let pkg_bytes = bundle
                .virtual_assets
                .get(pkg_key)
                .unwrap_or_else(|| panic!("missing required base AA icon alias {pkg_key}"));
            assert_eq!(swf_bytes, pkg_bytes, "{swf_key} alias bytes mismatch");
            verify_swf(swf_key, swf_bytes);
            staged_icons.push((swf_key, swf_bytes.len()));
        }

        for spec in OPTIONAL_DLC_AA_ICONS {
            let dlc_installed = resolve_optional_dlc_package(&cooked, spec.package_hints).is_some();
            if dlc_installed {
                let swf_bytes = bundle
                    .virtual_assets
                    .get(spec.virtual_path)
                    .unwrap_or_else(|| {
                        panic!("DLC installed but missing AA icon {}", spec.virtual_path)
                    });
                let pkg_bytes = bundle
                    .virtual_assets
                    .get(spec.package_alias)
                    .unwrap_or_else(|| {
                        panic!("DLC installed but missing AA icon alias {}", spec.package_alias)
                    });
                assert_eq!(swf_bytes, pkg_bytes, "{} alias bytes mismatch", spec.virtual_path);
                verify_swf(spec.virtual_path, swf_bytes);
                staged_icons.push((spec.virtual_path, swf_bytes.len()));
            }
        }

        println!(
            "WE4 staged {} class AA icon SWFs (total virtual_assets entries = {}):",
            staged_icons.len(),
            bundle.virtual_assets.len()
        );
        for (key, len) in &staged_icons {
            println!("  - {key}: {len} bytes");
        }
        assert!(
            staged_icons.len() >= 4,
            "expected at least 4 base class AA icons, got {}",
            staged_icons.len()
        );
    }
}

#[cfg(test)]
mod wf1_scope_tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder, words};

    fn find_real_game_root() -> Option<PathBuf> {
        std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
    }

    fn make_tag(code: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_tag(&mut out, code, body);
        out
    }

    fn make_swf_with_frames(magic: &[u8; 3], version: u8, frame_count: u16, tags: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00); // 1-byte empty RECT (nbits = 0)
        body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24.0 fps
        body.extend_from_slice(&frame_count.to_le_bytes());
        for t in tags {
            body.extend_from_slice(t);
        }
        body.extend_from_slice(&make_tag(TAG_END, &[]));

        let uncompressed_len = (8 + body.len()) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(magic);
        out.push(version);
        out.extend_from_slice(&uncompressed_len.to_le_bytes());
        if magic == b"CWS" || magic == b"CFX" {
            out.extend_from_slice(&zlib_compress_stored(&body));
        } else {
            out.extend_from_slice(&body);
        }
        out
    }

    fn make_external_image2(
        raw_id: [u8; 4],
        width: u16,
        height: u16,
        export_name: &str,
        file_name: &str,
    ) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&raw_id);
        b.extend_from_slice(&13u16.to_le_bytes());
        b.extend_from_slice(&width.to_le_bytes());
        b.extend_from_slice(&height.to_le_bytes());
        b.push(export_name.len() as u8);
        b.extend_from_slice(export_name.as_bytes());
        b.push(file_name.len() as u8);
        b.extend_from_slice(file_name.as_bytes());
        b
    }

    fn make_sub_image(character: u16, atlas: u16, x1: u16, y1: u16, x2: u16, y2: u16) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [character, atlas, x1, y1, x2, y2] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    fn make_import_assets2(url: &str, items: &[(u16, &str)]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(url.as_bytes());
        b.push(0);
        b.push(1); // reserved
        b.push(0); // reserved
        b.extend_from_slice(&(items.len() as u16).to_le_bytes());
        for &(id, name) in items {
            b.extend_from_slice(&id.to_le_bytes());
            b.extend_from_slice(name.as_bytes());
            b.push(0);
        }
        b
    }

    /// Builds a minimal synthetic `Engine.Texture2D` export payload (`PF_A8R8G8B8`, 1 inline mip).
    fn build_synthetic_texture2d_payload(b: &mut PackageBuilder, width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
        assert_eq!(bgra.len(), (width as usize) * (height as usize) * 4);
        let mut out = vec![0u8; SWF_MOVIE_PROPERTY_OFFSET];
        out.extend_from_slice(&b.enum_tag("Format", "EPixelFormat", "PF_A8R8G8B8"));
        out.extend_from_slice(&b.int_tag("SizeX", width as i32));
        out.extend_from_slice(&b.int_tag("SizeY", height as i32));
        out.extend_from_slice(&b.none());
        // SourceArt empty bulk data (flags = 0x20 unused, 0 elems, 0 disk, 0 file offset).
        out.extend_from_slice(&words(&[0x20, 0, 0, 0]));
        // Mip count = 1.
        out.extend_from_slice(&1i32.to_le_bytes());
        // Inline mip 0 bulk data (flags = 0, elem_count = len, disk_size = len, file_offset = 0).
        let n = bgra.len() as u32;
        out.extend_from_slice(&words(&[0, n, n, 0]));
        out.extend_from_slice(bgra);
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out
    }

    fn build_synthetic_swf_export_payload(
        b: &mut PackageBuilder,
        raw_swf: &[u8],
        tex_refs: &[i32],
    ) -> Vec<u8> {
        let mut out = vec![0u8; SWF_MOVIE_PROPERTY_OFFSET];
        let mut raw_body = Vec::with_capacity(4 + raw_swf.len());
        raw_body.extend_from_slice(&(raw_swf.len() as u32).to_le_bytes());
        raw_body.extend_from_slice(raw_swf);
        out.extend_from_slice(&b.tag("RawData", "ArrayProperty", &raw_body));
        if !tex_refs.is_empty() {
            let mut refs_body = Vec::with_capacity(4 + tex_refs.len() * 4);
            refs_body.extend_from_slice(&(tex_refs.len() as u32).to_le_bytes());
            for &r in tex_refs {
                refs_body.extend_from_slice(&r.to_le_bytes());
            }
            out.extend_from_slice(&b.tag("References", "ArrayProperty", &refs_body));
        }
        out.extend_from_slice(&b.none());
        out
    }

    #[test]
    fn scope_bundle_resolves_normalized_virtual_assets() {
        let mut assets = BTreeMap::new();
        assets.insert("UI_Scopes/Scopes.swf".to_string(), b"FWS\x09scope".to_vec());
        assets.insert(FONT_LIBRARY_NAME.to_string(), b"FWS\x09font".to_vec());
        assets.insert(
            format!("UI_Scopes/{FONT_LIBRARY_NAME}"),
            b"FWS\x09font".to_vec(),
        );

        let bundle = ScopeSwfBundle {
            scope_swf: b"FWS\x09scope".to_vec(),
            virtual_assets: assets,
            movies: Vec::new(),
        };
        assert_eq!(
            bundle.resolve_asset("UI_Scopes/Scopes.swf"),
            Some(b"FWS\x09scope".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("..\\UI_Scopes\\Scopes.swf"),
            Some(b"FWS\x09scope".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("ui_scopes/scopes.swf"),
            Some(b"FWS\x09scope".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("./UI_Scopes/gfxfontlib.swf"),
            Some(b"FWS\x09font".as_slice())
        );
        assert_eq!(
            bundle.resolve_asset("../gfxfontlib.swf"),
            Some(b"FWS\x09font".as_slice())
        );
        assert_eq!(bundle.resolve_asset("UI_Scopes/Missing.swf"), None);
    }

    #[test]
    fn prepare_scope_swf_bundle_missing_game_root_returns_io_error() {
        let bogus = std::env::temp_dir().join(format!(
            "ow-wf1-missing-bl2-scope-root-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&bogus);
        assert!(matches!(
            prepare_scope_swf_bundle(&bogus),
            Err(SwfMovieError::Io { .. })
        ));
    }

    #[test]
    fn prepare_scope_swf_bundle_converts_synthetic_startup_package() {
        let _guard = lock_swf_cache_for_test();
        let base = std::env::temp_dir().join(format!("ow-wf1-synth-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let cooked = base.join("WillowGame").join("CookedPCConsole");
        std::fs::create_dir_all(&cooked).unwrap();

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_gfx = b.add_import("Core", "Package", 0, "GFxUI");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_swf = b.add_import("Core", "Class", pkg_gfx, "SwfMovie");
        let cls_tex = b.add_import("Core", "Class", pkg_engine, "Texture2D");

        let grp_fonts = b.add_export(cls_pkg, "UI_FontsEn", Vec::new());
        let grp_scopes = b.add_export(cls_pkg, "UI_Scopes", Vec::new());

        // Synthetic 4x4 atlas texture (`UI_Scopes.Scopes_SynthAtlas`) with cyan outer pixels.
        let mut bgra = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            bgra.extend_from_slice(&[240, 200, 40, 255]); // B, G, R, A
        }
        let tex_payload = build_synthetic_texture2d_payload(&mut b, 4, 4, &bgra);
        let mut tex_exp = Export::new(cls_tex, "Scopes_SynthAtlas", tex_payload);
        tex_exp.outer = grp_scopes;
        let tex_ref = b.add_export_with(tex_exp);

        // Synthetic single-frame `UI_FontsEn.FontsEn` CFX movie.
        let fonts_cfx = make_swf_with_frames(b"CFX", 9, 1, &[make_tag(1, &[])]);
        let fonts_payload = build_synthetic_swf_export_payload(&mut b, &fonts_cfx, &[]);
        let mut fonts_exp = Export::new(cls_swf, "FontsEn", fonts_payload);
        fonts_exp.outer = grp_fonts;
        b.add_export_with(fonts_exp);

        // Synthetic single-frame `UI_Scopes.Scopes` CFX movie with:
        // - an ImportAssets2 tag (verifying single-frame `defer_library_imports` reorders it right before End)
        // - a packed atlas DefineExternalImage2 (`[0x00, 0x00, 0x09, 0x00]`)
        // - a DefineSubImage crop from atlas 0
        // - a ShowFrame tag
        let import_tag = make_tag(
            TAG_IMPORT_ASSETS2,
            &make_import_assets2("..\\gfxfontlib.swf", &[(50, "SyntheticSymbol")]),
        );
        let atlas_tag = make_tag(
            TAG_EXTERNAL_IMAGE2,
            &make_external_image2([0, 0, 9, 0], 4, 4, "", "Scopes_SynthAtlas.tga"),
        );
        let sub_tag = make_tag(TAG_SUB_IMAGE, &make_sub_image(7, 0, 0, 0, 2, 2));
        let show_frame = make_tag(1, &[]);
        let scopes_cfx = make_swf_with_frames(
            b"CFX",
            9,
            1,
            &[import_tag, atlas_tag, sub_tag, show_frame],
        );
        let scopes_payload = build_synthetic_swf_export_payload(&mut b, &scopes_cfx, &[tex_ref]);
        let mut scopes_exp = Export::new(cls_swf, "Scopes", scopes_payload);
        scopes_exp.outer = grp_scopes;
        b.add_export_with(scopes_exp);

        std::fs::write(cooked.join("Startup.upk"), b.build()).unwrap();

        let bundle = prepare_scope_swf_bundle(&base)
            .expect("prepare_scope_swf_bundle must convert synthetic Startup.upk");
        assert_eq!(&bundle.scope_swf[0..3], b"FWS");
        assert_eq!(bundle.movies.len(), 2);
        assert_eq!(bundle.movies[0].export_path, "UI_FontsEn.FontsEn");
        assert_eq!(bundle.movies[1].export_path, "UI_Scopes.Scopes");
        assert_eq!(bundle.movies[1].report.external_images.len(), 1);
        assert!(bundle.movies[1].report.external_images[0].found);
        assert!(bundle.movies[1].report.external_images[0].is_atlas);
        assert_eq!(bundle.movies[1].report.sub_images, 1);

        // Verify all Scaleform tags (>= 1000) were stripped, DefineBitsLossless2 was emitted,
        // and the single-frame ImportAssets2 tag was deferred right before End (0).
        let (_v, body, hdr_end) = unpack_movie_body(&bundle.scope_swf).unwrap();
        let tags = read_tags(&body, hdr_end, body.len()).unwrap();
        assert!(tags.iter().all(|(c, _)| *c < 1000));
        assert!(tags.iter().any(|(c, _)| *c == TAG_BITS_LOSSLESS2));
        assert!(tags.len() >= 2);
        assert_eq!(tags[tags.len() - 1].0, TAG_END);
        assert_eq!(
            tags[tags.len() - 2].0,
            TAG_IMPORT_ASSETS2,
            "single-frame ImportAssets2 must be deferred directly before End for Ruffle 0.7.1"
        );

        // Virtual asset lookups work with normalized relative paths and aliases.
        assert_eq!(
            bundle.resolve_asset("UI_Scopes/Scopes.swf"),
            Some(bundle.scope_swf.as_slice())
        );
        assert!(bundle.resolve_asset("../gfxfontlib.swf").is_some());
        assert!(bundle.resolve_asset("./UI_Scopes/gfxfontlib.swf").is_some());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Startup.upk (UI_Scopes.Scopes)"]
    fn real_install_prepare_scope_swf_bundle() {
        let _guard = lock_swf_cache_for_test();
        let game_root = find_real_game_root()
            .expect("Borderlands 2 install not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
        let bundle = prepare_scope_swf_bundle(&game_root)
            .expect("prepare_scope_swf_bundle must succeed on real Borderlands 2 install");

        assert!(bundle.scope_swf.len() > 1024);
        assert_eq!(&bundle.scope_swf[0..3], b"FWS");
        let declared = u32::from_le_bytes([
            bundle.scope_swf[4],
            bundle.scope_swf[5],
            bundle.scope_swf[6],
            bundle.scope_swf[7],
        ]) as usize;
        assert_eq!(declared, bundle.scope_swf.len());
        assert_eq!(bundle.movies.len(), 2);

        let scope_meta = bundle
            .movies
            .iter()
            .find(|m| m.export_path == "UI_Scopes.Scopes")
            .expect("UI_Scopes.Scopes movie metadata");
        let found_images = scope_meta
            .report
            .external_images
            .iter()
            .filter(|img| img.found)
            .count();
        assert_eq!(
            scope_meta.report.external_images.len(),
            6,
            "expected 6 external images in UI_Scopes.Scopes"
        );
        assert_eq!(
            found_images, 6,
            "all 6 UI_Scopes.Scopes external textures must decode from Startup.upk"
        );
        assert_eq!(
            scope_meta.report.sub_images, 14,
            "expected 14 DefineSubImage crops in UI_Scopes.Scopes"
        );

        let (_v, body, hdr_end) = unpack_movie_body(&bundle.scope_swf).unwrap();
        let tags = read_tags(&body, hdr_end, body.len()).unwrap();
        assert!(
            tags.iter().all(|(c, _)| *c < 1000),
            "converted UI_Scopes.Scopes must contain zero Scaleform private tags (>= 1000)"
        );
        let lossless_count = tags.iter().filter(|(c, _)| *c == TAG_BITS_LOSSLESS2).count();
        assert!(
            lossless_count >= 18,
            "expected >= 18 DefineBitsLossless2 bitmaps (14 sub-images + 4 standalone), got {lossless_count}"
        );

        let import_urls = list_swf_import_urls(&bundle.scope_swf)
            .expect("list_swf_import_urls on converted Scopes.swf");
        for url in &import_urls {
            assert!(
                bundle.resolve_asset(url).is_some(),
                "every remaining ImportAssets URL must resolve in ScopeSwfBundle: {url}"
            );
        }

        for key in [
            "UI_Scopes/Scopes.swf",
            "gfxfontlib.swf",
            "UI_Scopes/gfxfontlib.swf",
        ] {
            let bytes = bundle
                .resolve_asset(key)
                .unwrap_or_else(|| panic!("missing virtual asset {key}"));
            assert!(bytes.len() > 64, "asset {key} unexpectedly small");
            assert_eq!(&bytes[0..3], b"FWS", "asset {key} must be FWS");
        }

        println!(
            "WF1 UI_Scopes.Scopes: fws_bytes={} external_images={}/{} sub_images={} lossless_bitmaps={} imports={} virtual_assets={}",
            bundle.scope_swf.len(),
            found_images,
            scope_meta.report.external_images.len(),
            scope_meta.report.sub_images,
            lossless_count,
            import_urls.len(),
            bundle.virtual_assets.len(),
        );
    }
}

#[cfg(test)]
mod story_a1_echo_portrait_tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder};

    fn find_real_game_root() -> Option<PathBuf> {
        std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
    }

    fn make_minimal_fws_swf() -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00); // empty RECT
        body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24 fps
        body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
        write_tag(&mut body, TAG_END, &[]);
        let declared_len = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(b"FWS");
        out.push(9);
        out.extend_from_slice(&declared_len.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn build_synthetic_echo_package(portrait_leaves: &[&str]) -> Package {
        let swf_bytes = make_minimal_fws_swf();
        let mut pb = PackageBuilder::new_empty();
        let pkg_core = pb.add_import("Core", "Package", 0, "Core");
        let pkg_gfx = pb.add_import("Core", "Package", 0, "GFxUI");
        let cls_pkg = pb.add_import("Core", "Class", pkg_core, "Package");
        let cls_swf = pb.add_import("Core", "Class", pkg_gfx, "SwfMovie");

        let group_idx = pb.add_export(cls_pkg, "UI_HUD_EchoPortraits", Vec::new());

        let mut raw_body = Vec::with_capacity(4 + swf_bytes.len());
        raw_body.extend_from_slice(&(swf_bytes.len() as u32).to_le_bytes());
        raw_body.extend_from_slice(&swf_bytes);
        let mut raw_prop_payload = vec![0u8; SWF_MOVIE_PROPERTY_OFFSET];
        raw_prop_payload.extend_from_slice(&pb.tag("RawData", "ArrayProperty", &raw_body));
        raw_prop_payload.extend_from_slice(&pb.none());

        for leaf in portrait_leaves {
            let mut exp = Export::new(cls_swf, leaf, raw_prop_payload.clone());
            exp.outer = group_idx;
            pb.add_export_with(exp);
        }

        let raw = pb.build();
        Package::from_bytes(PathBuf::from("SynthEcho.upk"), "SynthEcho".to_string(), &raw)
            .expect("synthetic echo package must parse")
    }

    #[test]
    fn resolve_echo_portrait_url_maps_known_callers_and_falls_back_to_generic() {
        assert_eq!(
            resolve_echo_portrait_url("Claptrap"),
            "../ui_hud_echoportraits/echo-claptrap.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("CL4P-TP"),
            "../ui_hud_echoportraits/echo-claptrap.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("Handsome Jack"),
            "../ui_hud_echoportraits/echo-jack.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("Sir Hammerlock"),
            "../ui_hud_echoportraits/echo-sirhammerlock.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("Marcus"),
            "../ui_hud_echoportraits/echo-markus.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("Roland"),
            "../ui_hud_echoportraits/echo-roland.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("Lilith"),
            "../ui_hud_echoportraits/echo-lilith.swf"
        );
        assert_eq!(
            resolve_echo_portrait_url("Angel"),
            ECHO_GENERIC_PORTRAIT_REL_URL
        );
        assert_eq!(
            resolve_echo_portrait_url("Unknown Synth Speaker"),
            ECHO_GENERIC_PORTRAIT_REL_URL
        );
        assert_eq!(resolve_echo_portrait_url(""), ECHO_GENERIC_PORTRAIT_REL_URL);
    }

    #[test]
    fn validate_echo_portrait_rel_url_normalizes_valid_and_rejects_traversal_or_schemes() {
        assert_eq!(
            validate_echo_portrait_rel_url("UI_HUD_EchoPortraits/Echo-Claptrap.swf").as_deref(),
            Some("../ui_hud_echoportraits/echo-claptrap.swf")
        );
        assert_eq!(
            validate_echo_portrait_rel_url("../UI_HUD_EchoPortraits/Echo-Jack.swf").as_deref(),
            Some("../ui_hud_echoportraits/echo-jack.swf")
        );
        assert_eq!(
            validate_echo_portrait_rel_url("/ package/UI_HUD_EchoPortraits/Echo-SirHammerlock")
                .as_deref(),
            Some("../ui_hud_echoportraits/echo-sirhammerlock.swf")
        );
        assert_eq!(
            validate_echo_portrait_rel_url("/UI_HUD_EchoPortraits/Echo-Generic.swf").as_deref(),
            Some("../ui_hud_echoportraits/echo-generic.swf")
        );

        // Traversal, schemes, NUL, query, fragment, percent-encoding, non-SWF must all be rejected.
        for bad in [
            "",
            "   ",
            "../../etc/passwd.swf",
            "UI_HUD_EchoPortraits/../../escape.swf",
            "http://example.com/Echo-Jack.swf",
            "https://example.com/Echo-Jack.swf",
            "file:///C:/secret.swf",
            "C:\\Windows\\Echo-Jack.swf",
            "UI_HUD_EchoPortraits/Echo-Jack.swf?x=1",
            "UI_HUD_EchoPortraits/Echo-Jack.swf#frag",
            "UI_HUD_EchoPortraits/Echo\0Jack.swf",
            "UI_HUD_EchoPortraits/%2e%2e/escape.swf",
            "UI_HUD_EchoPortraits/Echo-Jack.png",
        ] {
            assert_eq!(
                validate_echo_portrait_rel_url(bad),
                None,
                "expected invalid portrait URL to be rejected: {bad:?}"
            );
        }
    }

    #[test]
    fn stage_optional_echo_portraits_stages_both_aliases_and_bundle_falls_back_to_generic() {
        let _guard = lock_swf_cache_for_test();
        let pkg = build_synthetic_echo_package(&["Echo-Generic", "Echo-Claptrap", "Echo-Jack"]);
        let font_libs = BTreeMap::new();
        let mut virtual_assets = BTreeMap::new();
        let staged = stage_optional_echo_portraits(
            &pkg,
            Path::new("."),
            &font_libs,
            &mut virtual_assets,
        );
        assert_eq!(staged, 3);
        for leaf in ["Echo-Generic", "Echo-Claptrap", "Echo-Jack"] {
            let swf_key = format!("UI_HUD_EchoPortraits/{leaf}.swf");
            let pkg_key = format!("/ package/UI_HUD_EchoPortraits/{leaf}");
            let a = virtual_assets
                .get(&swf_key)
                .unwrap_or_else(|| panic!("missing {swf_key}"));
            let b = virtual_assets
                .get(&pkg_key)
                .unwrap_or_else(|| panic!("missing {pkg_key}"));
            assert_eq!(a, b);
            assert_eq!(&a[0..3], b"FWS");
        }

        let bundle = HudSwfBundle {
            hud_swf: make_minimal_fws_swf(),
            virtual_assets,
            reports: Vec::new(),
        };
        assert_eq!(
            bundle.resolve_echo_portrait_url("Claptrap"),
            "../ui_hud_echoportraits/echo-claptrap.swf"
        );
        assert_eq!(
            bundle.resolve_echo_portrait_url("Handsome Jack"),
            "../ui_hud_echoportraits/echo-jack.swf"
        );
        // `Echo-SirHammerlock` is not in this synthetic bundle -> falls back to `Echo-Generic`.
        assert_eq!(
            bundle.resolve_echo_portrait_url("Sir Hammerlock"),
            ECHO_GENERIC_PORTRAIT_REL_URL
        );

        // Empty package stages 0 portraits without error.
        let empty_pkg = build_synthetic_echo_package(&[]);
        let mut empty_assets = BTreeMap::new();
        assert_eq!(
            stage_optional_echo_portraits(&empty_pkg, Path::new("."), &font_libs, &mut empty_assets),
            0
        );
        assert!(empty_assets.is_empty());
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Startup.upk and WillowGame.upk"]
    fn real_install_convert_hud_bundle_stages_echo_portraits() {
        let _guard = lock_swf_cache_for_test();
        let Some(game_root) = find_real_game_root() else {
            return;
        };
        let cooked = install::cooked_or_join(&game_root).expect("resolve CookedPCConsole");
        if !cooked.is_dir() {
            return;
        }
        let bundle =
            convert_hud_bundle(&cooked, None).expect("convert_hud_bundle must succeed on BL2");
        assert_eq!(bundle.reports.len(), 5);
        for leaf in [
            "Echo-Generic",
            "Echo-Claptrap",
            "Echo-Jack",
            "Echo-SirHammerlock",
            "Echo-Markus",
            "Echo-Roland",
            "Echo-Lilith",
        ] {
            let swf_key = format!("UI_HUD_EchoPortraits/{leaf}.swf");
            let pkg_key = format!("/ package/UI_HUD_EchoPortraits/{leaf}");
            let a = bundle
                .virtual_assets
                .get(&swf_key)
                .unwrap_or_else(|| panic!("missing staged portrait {swf_key}"));
            let b = bundle
                .virtual_assets
                .get(&pkg_key)
                .unwrap_or_else(|| panic!("missing staged portrait alias {pkg_key}"));
            assert_eq!(a, b);
            assert_eq!(&a[0..3], b"FWS");
            let (_v, body, hdr_end) = unpack_movie_body(a).unwrap();
            let tags = read_tags(&body, hdr_end, body.len()).unwrap();
            assert!(tags.iter().all(|(c, _)| *c < 1000));
            assert!(tags.iter().any(|(c, _)| *c == TAG_BITS_LOSSLESS2));
        }
        assert_eq!(
            bundle.resolve_echo_portrait_url("Claptrap"),
            "../ui_hud_echoportraits/echo-claptrap.swf"
        );
        assert_eq!(
            bundle.resolve_echo_portrait_url("Sir Hammerlock"),
            "../ui_hud_echoportraits/echo-sirhammerlock.swf"
        );
        assert_eq!(
            bundle.resolve_echo_portrait_url("Marcus"),
            "../ui_hud_echoportraits/echo-markus.swf"
        );
        assert_eq!(
            bundle.resolve_echo_portrait_url("Angel"),
            ECHO_GENERIC_PORTRAIT_REL_URL
        );
    }
}

#[cfg(test)]
mod disk_cache_tests {
    use super::*;
    use ow_package::testkit::{Export, PackageBuilder};
    use std::time::{Duration, Instant, SystemTime};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let seq = DISK_CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-swf-disk-cache-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn build_synthetic_cfx_with_text(initial_text: &str) -> Vec<u8> {
        let mut edit_body = Vec::new();
        edit_body.extend_from_slice(&1u16.to_le_bytes()); // CharacterID = 1
        edit_body.push(0x00); // empty RECT
        edit_body.push(0x80); // HasText
        edit_body.push(0x00);
        edit_body.push(0x00); // empty VariableName NUL
        edit_body.extend_from_slice(initial_text.as_bytes());
        edit_body.push(0x00);

        let mut swf_body = Vec::new();
        swf_body.push(0x00); // empty RECT
        swf_body.extend_from_slice(&0x1800u16.to_le_bytes()); // 24 fps
        swf_body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
        write_tag(&mut swf_body, TAG_EDIT_TEXT, &edit_body);
        write_tag(&mut swf_body, TAG_END, &[]);

        let total_len = (8 + swf_body.len()) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"CFX");
        out.push(9);
        out.extend_from_slice(&total_len.to_le_bytes());
        out.extend_from_slice(&zlib_compress_stored(&swf_body));
        out
    }

    fn build_synthetic_swf_package_bytes(movies: &[(&str, &str, Vec<u8>)]) -> Vec<u8> {
        let mut pb = PackageBuilder::new_empty();
        let core = pb.add_import("Core", "Package", 0, "Core");
        let cls_pkg = pb.add_import("Core", "Class", core, "Package");
        let gfxui = pb.add_import("Core", "Package", 0, "GFxUI");
        let cls_swf = pb.add_import("Core", "Class", gfxui, "SwfMovie");

        let mut groups: BTreeMap<String, i32> = BTreeMap::new();
        for (group, leaf, raw_swf) in movies {
            let group_idx = *groups
                .entry((*group).to_string())
                .or_insert_with(|| pb.add_export(cls_pkg, group, Vec::new()));
            let mut raw_body = Vec::with_capacity(4 + raw_swf.len());
            raw_body.extend_from_slice(&(raw_swf.len() as u32).to_le_bytes());
            raw_body.extend_from_slice(raw_swf);
            let mut payload = vec![0u8; SWF_MOVIE_PROPERTY_OFFSET];
            payload.extend_from_slice(&pb.tag("RawData", "ArrayProperty", &raw_body));
            payload.extend_from_slice(&pb.none());
            let mut exp = Export::new(cls_swf, leaf, payload);
            exp.outer = group_idx;
            pb.add_export_with(exp);
        }
        pb.build()
    }

    fn list_owswf_files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .expect("read cache dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(OsStr::to_str) == Some("owswf"))
            .collect()
    }

    fn list_tmp_files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .expect("read cache dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(OsStr::to_str) == Some("tmp"))
            .collect()
    }

    fn bump_mtime(path: &Path, extra_secs: u64) {
        let cur = std::fs::metadata(path)
            .expect("stat file")
            .modified()
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let next = cur
            .checked_add(Duration::from_secs(extra_secs))
            .unwrap_or_else(SystemTime::now);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("open file for set_modified");
        file.set_modified(next).expect("set_modified");
    }

    fn find_real_game_root_for_bench() -> Option<PathBuf> {
        std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
    }

    #[test]
    fn disk_cache_env_dir_and_disable_resolution() {
        // Default under #[cfg(test)] is disabled.
        assert_eq!(default_swf_disk_cache_dir(), None);

        // Explicitly disabled via OPENWILLOW_DISABLE_DISK_CACHE truthy values.
        for val in ["1", "true", "TRUE", "yes", "on"] {
            assert_eq!(
                resolve_swf_disk_cache_dir_from_env(
                    Some(OsStr::new("/tmp/custom_cache")),
                    Some(OsStr::new(val)),
                    false
                ),
                None
            );
        }

        // Disabled under test mode even if env dir is set.
        assert_eq!(
            resolve_swf_disk_cache_dir_from_env(
                Some(OsStr::new("/tmp/custom_cache")),
                None,
                true
            ),
            None
        );

        // OPENWILLOW_CACHE_DIR appends swf_v1 once (never swf_v1/swf_v1).
        let custom = resolve_swf_disk_cache_dir_from_env(
            Some(OsStr::new("/tmp/custom_cache")),
            Some(OsStr::new("0")),
            false,
        )
        .expect("custom cache dir");
        assert_eq!(custom, PathBuf::from("/tmp/custom_cache").join("swf_v1"));

        let already_versioned = resolve_swf_disk_cache_dir_from_env(
            Some(OsStr::new("/tmp/custom_cache/swf_v1")),
            None,
            false,
        )
        .expect("already versioned cache dir");
        assert_eq!(already_versioned, PathBuf::from("/tmp/custom_cache/swf_v1"));

        // Fallback resolves to <repo_root>/local/cache/swf_v1.
        let fallback = resolve_swf_disk_cache_dir_from_env(None, None, false)
            .expect("default fallback cache dir");
        assert!(fallback.ends_with(Path::new("local").join("cache").join("swf_v1")));
    }

    #[test]
    fn disk_cache_single_movie_round_trip_stale_mtime_and_corruption_recovery() {
        let _guard = lock_swf_cache_for_test();
        let root = unique_temp_dir("single");
        let cooked = root.join("cooked");
        let cache_dir = root.join("cache");
        std::fs::create_dir_all(&cooked).unwrap();

        let upk_path = cooked.join("SynthMovie.upk");
        let raw_pkg = build_synthetic_swf_package_bytes(&[(
            "UI_Synth",
            "Widget",
            build_synthetic_cfx_with_text("$Synth.UI.Title"),
        )]);
        std::fs::write(&upk_path, &raw_pkg).unwrap();

        let mut loc = BTreeMap::new();
        loc.insert("synth.ui.title".to_string(), "SYNTHETIC HEADER".to_string());

        let pkg = Package::load(&upk_path).expect("load synthetic package");
        clear_swf_extraction_cache();

        // 1. Cold convert populates disk cache atomically with zero lingering .tmp files.
        let cold = convert_package_movie_with_cache_dir(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(&loc),
            None,
            Some(&cache_dir),
        )
        .expect("cold convert");
        assert_eq!(&cold.bytes[0..3], b"FWS");
        assert_eq!(cold.report.localization.translated, 1);

        let files = list_owswf_files(&cache_dir);
        assert_eq!(files.len(), 1, "expected exactly 1 cached movie file");
        assert!(list_tmp_files(&cache_dir).is_empty(), "atomic rename must leave no .tmp files");

        // 2. Warm read after clearing all in-memory caches hits disk and is bit-for-bit identical.
        clear_swf_extraction_cache();
        let (key_before, stable_before) = build_single_movie_disk_key(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(localization_digest(&loc)),
            None,
        )
        .expect("disk key");
        let stable_refs: Vec<&str> = stable_before.iter().map(String::as_str).collect();
        let direct_hit =
            read_cached_single_movie(&cache_dir, &stable_refs, &key_before).expect("warm disk hit");
        assert_eq!(direct_hit, cold);

        let warm = convert_package_movie_with_cache_dir(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(&loc),
            None,
            Some(&cache_dir),
        )
        .expect("warm convert");
        assert_eq!(warm, cold);

        // 3. Stale mtime invalidation: modifying mtime forces cache miss, then recomputes & heals.
        bump_mtime(&upk_path, 120);
        clear_swf_extraction_cache();
        let (key_after_mtime, stable_after) = build_single_movie_disk_key(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(localization_digest(&loc)),
            None,
        )
        .expect("disk key after mtime");
        assert_ne!(key_after_mtime, key_before);
        let stable_after_refs: Vec<&str> = stable_after.iter().map(String::as_str).collect();
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            None,
            "stale mtime must invalidate on-disk cache"
        );
        let refreshed = convert_package_movie_with_cache_dir(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(&loc),
            None,
            Some(&cache_dir),
        )
        .expect("refresh after mtime bump");
        assert_eq!(refreshed, cold);
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            Some(cold.clone()),
            "refreshed entry must overwrite the same slot cleanly"
        );
        assert_eq!(list_owswf_files(&cache_dir).len(), 1);

        // 4. Corruption recovery: payload bit-flip, bad magic, version mismatch, truncation.
        let cache_file = files[0].clone();
        let valid_bytes = std::fs::read(&cache_file).unwrap();

        // 4a. Payload bit-flip -> checksum failure -> graceful recompute & self-heal.
        let mut flipped = valid_bytes.clone();
        let mid = SWF_DISK_CACHE_HEADER_BYTES + 4;
        flipped[mid] ^= 0x5A;
        std::fs::write(&cache_file, &flipped).unwrap();
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            None
        );
        clear_swf_extraction_cache();
        let healed = convert_package_movie_with_cache_dir(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(&loc),
            None,
            Some(&cache_dir),
        )
        .expect("recover from payload corruption");
        assert_eq!(healed, cold);
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            Some(cold.clone())
        );

        // 4b. Bad magic -> rejected & healed.
        let mut bad_magic = valid_bytes.clone();
        bad_magic[0..8].copy_from_slice(b"BADMAGIC");
        std::fs::write(&cache_file, &bad_magic).unwrap();
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            None
        );

        // 4c. Version mismatch -> rejected & healed.
        let mut bad_ver = valid_bytes.clone();
        bad_ver[8..12].copy_from_slice(&99u32.to_le_bytes());
        std::fs::write(&cache_file, &bad_ver).unwrap();
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            None
        );

        // 4d. Truncated file -> rejected & healed.
        std::fs::write(&cache_file, &valid_bytes[..12]).unwrap();
        assert_eq!(
            read_cached_single_movie(&cache_dir, &stable_after_refs, &key_after_mtime),
            None
        );
        clear_swf_extraction_cache();
        let healed_trunc = convert_package_movie_with_cache_dir(
            &pkg,
            "UI_Synth.Widget",
            &cooked,
            Some(&loc),
            None,
            Some(&cache_dir),
        )
        .expect("recover from truncated cache file");
        assert_eq!(healed_trunc, cold);
        assert!(list_tmp_files(&cache_dir).is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn disk_cache_bundle_round_trip_dedup_stale_mtime_and_corruption_recovery() {
        let _guard = lock_swf_cache_for_test();
        let root = unique_temp_dir("bundle");
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        let loc_dir = root.join("WillowGame").join("Localization").join("INT");
        let cache_dir = root.join("cache");
        std::fs::create_dir_all(&cooked).unwrap();
        std::fs::create_dir_all(&loc_dir).unwrap();

        let int_path = loc_dir.join("SynthHud.int");
        std::fs::write(&int_path, "[HUD]\nTitle=SYNTHETIC TITLE V1\n").unwrap();

        let startup_bytes = build_synthetic_swf_package_bytes(&[
            ("UI_FontsEn", "FontsEn", build_synthetic_cfx_with_text("FONT")),
            ("UI_HUD", "HUD", build_synthetic_cfx_with_text("$SynthHud.HUD.Title")),
            ("UI_HUD_AAIcons", "AA-Siren", build_synthetic_cfx_with_text("SIREN")),
            (
                "SharedWillowInventory",
                "SharedWillowInventory",
                build_synthetic_cfx_with_text("INVLIB"),
            ),
            (
                "UI_StatusMenu",
                "StatusMenu",
                build_synthetic_cfx_with_text("$SynthHud.HUD.Title"),
            ),
        ]);
        let willow_bytes = build_synthetic_swf_package_bytes(&[
            (
                "SharedWillowComponents",
                "SharedWillowComponents",
                build_synthetic_cfx_with_text("COMP"),
            ),
            (
                "SharedComponents",
                "ConsoleComponents",
                build_synthetic_cfx_with_text("CONSOLE"),
            ),
        ]);
        let startup_path = cooked.join("Startup.upk");
        let willow_path = cooked.join("WillowGame.upk");
        std::fs::write(&startup_path, &startup_bytes).unwrap();
        std::fs::write(&willow_path, &willow_bytes).unwrap();

        clear_swf_extraction_cache();
        let cold_hud = convert_hud_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
            .expect("cold hud bundle");
        let cold_status =
            convert_status_menu_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
                .expect("cold status bundle");

        assert_eq!(cold_hud.reports.len(), 5);
        assert_eq!(cold_status.movies.len(), 5);
        assert_eq!(list_owswf_files(&cache_dir).len(), 2);
        assert!(list_tmp_files(&cache_dir).is_empty());

        // Warm round-trip after clearing all in-memory caches returns bit-for-bit equal bundles.
        clear_swf_extraction_cache();
        let warm_hud = convert_hud_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
            .expect("warm hud bundle");
        let warm_status =
            convert_status_menu_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
                .expect("warm status bundle");
        assert_eq!(warm_hud, cold_hud);
        assert_eq!(warm_status, cold_status);

        // Updating .int localization file invalidates the bundle cache cleanly.
        std::fs::write(&int_path, "[HUD]\nTitle=SYNTHETIC TITLE V2 LONGER\n").unwrap();
        bump_mtime(&int_path, 60);
        clear_swf_extraction_cache();
        let updated_hud = convert_hud_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
            .expect("updated hud bundle after loc change");
        assert_ne!(updated_hud.hud_swf, cold_hud.hud_swf);
        assert!(
            updated_hud
                .hud_swf
                .windows(b"SYNTHETIC TITLE V2 LONGER".len())
                .any(|w| w == b"SYNTHETIC TITLE V2 LONGER")
        );

        // Corrupting every cache file in cache_dir recovers without error and rewrites cleanly.
        for path in list_owswf_files(&cache_dir) {
            std::fs::write(&path, b"CORRUPTED_SWF_CACHE_PAYLOAD").unwrap();
        }
        clear_swf_extraction_cache();
        let recovered_hud = convert_hud_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
            .expect("recovered hud bundle");
        let recovered_status =
            convert_status_menu_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
                .expect("recovered status bundle");
        assert_eq!(recovered_hud, updated_hud);
        assert!(
            recovered_status
                .status_menu_swf
                .windows(b"SYNTHETIC TITLE V2 LONGER".len())
                .any(|w| w == b"SYNTHETIC TITLE V2 LONGER")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages; run with --release -- --ignored --nocapture"]
    fn real_install_swf_disk_cache_cold_vs_warm_benchmark() {
        let _guard = lock_swf_cache_for_test();
        let Some(game_root) = find_real_game_root_for_bench() else {
            panic!("Borderlands 2 install not found (set OPENWILLOW_BL2)");
        };
        let cooked = install::cooked_or_join(&game_root).expect("resolve CookedPCConsole");
        assert!(cooked.is_dir(), "CookedPCConsole missing: {}", cooked.display());

        let cache_dir = unique_temp_dir("real-bench");

        // --- Cold pass (empty disk cache + empty in-memory cache) ---
        clear_swf_extraction_cache();
        let t_cold_hud = Instant::now();
        let cold_hud = convert_hud_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
            .expect("cold convert_hud_bundle");
        let cold_hud_ms = t_cold_hud.elapsed().as_millis();

        clear_swf_extraction_cache();
        let t_cold_status = Instant::now();
        let cold_status =
            convert_status_menu_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
                .expect("cold convert_status_menu_bundle");
        let cold_status_ms = t_cold_status.elapsed().as_millis();

        clear_swf_extraction_cache();
        let t_cold_pause = Instant::now();
        let cold_pause =
            prepare_pause_menu_swf_bundle_with_cache_dir(&game_root, Some(&cache_dir))
                .expect("cold prepare_pause_menu_swf_bundle");
        let cold_pause_ms = t_cold_pause.elapsed().as_millis();

        clear_swf_extraction_cache();
        let t_cold_scope = Instant::now();
        let cold_scope = prepare_scope_swf_bundle_with_cache_dir(&game_root, Some(&cache_dir))
            .expect("cold prepare_scope_swf_bundle");
        let cold_scope_ms = t_cold_scope.elapsed().as_millis();

        // --- Warm pass (fresh-process equivalent: in-memory cache cleared, disk cache warm) ---
        clear_swf_extraction_cache();
        let t_warm_hud = Instant::now();
        let warm_hud = convert_hud_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
            .expect("warm convert_hud_bundle");
        let warm_hud_ms = t_warm_hud.elapsed().as_millis();

        clear_swf_extraction_cache();
        let t_warm_status = Instant::now();
        let warm_status =
            convert_status_menu_bundle_with_cache_dir(&cooked, None, Some(&cache_dir))
                .expect("warm convert_status_menu_bundle");
        let warm_status_ms = t_warm_status.elapsed().as_millis();

        clear_swf_extraction_cache();
        let t_warm_pause = Instant::now();
        let warm_pause =
            prepare_pause_menu_swf_bundle_with_cache_dir(&game_root, Some(&cache_dir))
                .expect("warm prepare_pause_menu_swf_bundle");
        let warm_pause_ms = t_warm_pause.elapsed().as_millis();

        clear_swf_extraction_cache();
        let t_warm_scope = Instant::now();
        let warm_scope = prepare_scope_swf_bundle_with_cache_dir(&game_root, Some(&cache_dir))
            .expect("warm prepare_scope_swf_bundle");
        let warm_scope_ms = t_warm_scope.elapsed().as_millis();

        println!(
            "[SWF_DISK_CACHE_BENCH] UI_HUD.HUD ({} KiB, {} assets): cold={} ms -> warm={} ms",
            cold_hud.hud_swf.len() / 1024,
            cold_hud.virtual_assets.len(),
            cold_hud_ms,
            warm_hud_ms,
        );
        println!(
            "[SWF_DISK_CACHE_BENCH] UI_StatusMenu.StatusMenu ({} KiB, {} assets): cold={} ms -> warm={} ms",
            cold_status.status_menu_swf.len() / 1024,
            cold_status.virtual_assets.len(),
            cold_status_ms,
            warm_status_ms,
        );
        println!(
            "[SWF_DISK_CACHE_BENCH] TitleMenusClik ({} KiB, {} assets): cold={} ms -> warm={} ms",
            cold_pause.pause_swf.len() / 1024,
            cold_pause.virtual_assets.len(),
            cold_pause_ms,
            warm_pause_ms,
        );
        println!(
            "[SWF_DISK_CACHE_BENCH] UI_Scopes.Scopes ({} KiB, {} assets): cold={} ms -> warm={} ms",
            cold_scope.scope_swf.len() / 1024,
            cold_scope.virtual_assets.len(),
            cold_scope_ms,
            warm_scope_ms,
        );

        assert_eq!(warm_hud, cold_hud, "warm HUD bundle must be bit-for-bit identical");
        assert_eq!(
            warm_status, cold_status,
            "warm StatusMenu bundle must be bit-for-bit identical"
        );
        assert_eq!(
            warm_pause, cold_pause,
            "warm Pause bundle must be bit-for-bit identical"
        );
        assert_eq!(
            warm_scope, cold_scope,
            "warm Scope bundle must be bit-for-bit identical"
        );

        let _ = std::fs::remove_dir_all(&cache_dir);
    }
}
