//! Owner: lane SM1-MAP-AND-MISSIONS-ASSETS. Pure-Rust extraction of Borderlands 2 tactical map
//! bundles (`WillowMapInfo`, `WillowTacticalMapVolume` bounds centre, root `PlaceObject2`/`3`
//! fog-of-war blob names, placed + population-spawned map landmarks across persistent and streamed
//! levels, and converted uncompressed `FWS` tactical map + `SharedWillowTacMaps` movies).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room pure-Rust port of the project's
//! `tools/prepare_minimap.py` and the public Adobe SWF `PlaceObject2`/`PlaceObject3` tag layouts.
//! Reads the player's own installed Borderlands 2 packages at runtime; no game-derived payloads,
//! coordinates, or map strings are embedded in this module (`AGENTS.md` rule 1).
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Volume centre (`BrushComponent.BrushAggGeom.ConvexElems` box midpoint shifted by actor
//!   `Location`) matched the running game for Sanctuary (`docs/verification/HUD_MINIMAP.md`,
//!   2026-10-22); volumes carrying `Rotation`, `DrawScale`, `DrawScale3D`, or `PrePivot` are
//!   refused rather than guessed.
//! - Landmark icon kinds (`MapLandmarkKind`), StatusMenu landmark frames (`landmark_frame`),
//!   display name normalization, population-point factory resolution, and SWF fog-blob name
//!   discovery (`<ALNUM>_PWDA_<DIGITS>`) are **UNVERIFIED** for general maps/saves beyond the
//!   Sanctuary observations recorded in `docs/verification/HUD_MINIMAP.md` and
//!   `docs/verification/MAP_SCREEN.md`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_core::install::{self, PathCaseError};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropError, PropValue};

use crate::swf_movie::{
    MAX_DECOMPRESSED_SWF_BYTES, SwfMovieError, convert_package_movie, decode_latin1,
    resolve_virtual_asset, zlib_decompress,
};

/// Maximum file byte length hashed with FNV-1a 64-bit inside cache keys so synthetic same-size
/// in-place rewrites within one filesystem `mtime` tick never collide (`UNVERIFIED` host cache
/// tuning constant).
const SMALL_FILE_FINGERPRINT_LIMIT: u64 = 256 * 1024;

/// Maximum number of extracted tactical map bundles retained in the process-wide bounded cache
/// (`UNVERIFIED` host cache capacity constant).
const TACTICAL_MAP_CACHE_MAX_ENTRIES: usize = 16;

/// Established UE3 property-stream prefixes probed for level actors, streaming objects, and
/// definitions (`tools/prepare_slice_world.py`; `UNVERIFIED` semantics).
const ESTABLISHED_PREFIXES: [usize; 3] = [4, 8, 26];

/// Persistent-level actor path prefix scanned for placed interactive objects and population points.
const PERSISTENT_LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

/// Actor short class names whose `InteractiveObjectDefinition` is checked directly for a map
/// `CompassIcon` (`tools/prepare_minimap.py`).
const PLACED_ACTOR_CLASSES: [&str; 6] = [
    "WillowInteractiveObject",
    "FastTravelStation",
    "LevelTravelStation",
    "ResurrectTravelStation",
    "WillowVendingMachine",
    "WillowVendingMachineBlackMarket",
];

/// Actor transform properties refused on `WillowTacticalMapVolume` because their composition with
/// `BrushAggGeom` is not modelled (`tools/prepare_minimap.py::volume_centre`).
const UNSUPPORTED_VOLUME_TRANSFORMS: [&str; 4] = [
    "Rotation",
    "DrawScale",
    "DrawScale3D",
    "PrePivot",
];

/// SWF tag codes relevant to fog-of-war blob discovery.
const SWF_TAG_END: u16 = 0;
const SWF_TAG_PLACE_OBJECT2: u16 = 26;
const SWF_TAG_PLACE_OBJECT3: u16 = 70;

/// Default `WillowTacticalMapVolume.UnrealUnitsPerPixel` when omitted on the cooked actor
/// (`docs/verification/HUD_MINIMAP.md`, verified across `Glacial_P`, `Sanctuary_P`,
/// `SouthernShelf_P`, and `Ice_P`).
pub const DEFAULT_TACTICAL_MAP_UU_PER_PIXEL: f32 = 32.0;

/// Default `WillowTacticalMapVolume.NorthOffsetInDegreesClockwise` when omitted on the cooked actor
/// (`docs/verification/HUD_MINIMAP.md`).
pub const DEFAULT_TACTICAL_MAP_NORTH_OFFSET_DEGREES: f32 = 0.0;

// ------------------------------------------------------------------------------------------------ Errors

/// Why extracting or parsing a tactical map bundle failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TacticalMapError {
    Package(PackageError),
    Props(PropError),
    Swf(SwfMovieError),
    PathCase(PathCaseError),
    /// No `WillowMapInfo` with both `TacticalMapMovie` and `TacticalMapVolume` was found.
    MissingMapInfo {
        map_name: String,
    },
    /// `WillowMapInfo.TacticalMapMovie` did not have a `<Package>.<Movie>` dotted path.
    InvalidMoviePath {
        movie_path: String,
    },
    /// `WillowTacticalMapVolume` carried a transform property whose composition is not modelled.
    VolumeTransformUnsupported {
        volume_path: String,
        property: String,
    },
    /// `WillowTacticalMapVolume` lacked a readable `BrushComponent` or `BrushAggGeom.ConvexElems`.
    VolumeMissingBrush {
        volume_path: String,
        reason: String,
    },
    /// The converted map SWF header or tag framing was truncated or malformed.
    MalformedSwf {
        reason: String,
    },
}

impl fmt::Display for TacticalMapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TacticalMapError::Package(e) => write!(f, "{e}"),
            TacticalMapError::Props(e) => write!(f, "{e}"),
            TacticalMapError::Swf(e) => write!(f, "{e}"),
            TacticalMapError::PathCase(e) => write!(f, "{e}"),
            TacticalMapError::MissingMapInfo { map_name } => {
                write!(
                    f,
                    "{map_name}: no WillowMapInfo with a TacticalMapMovie and TacticalMapVolume"
                )
            }
            TacticalMapError::InvalidMoviePath { movie_path } => {
                write!(
                    f,
                    "TacticalMapMovie {movie_path:?} does not have a <Owner>.<Movie> path"
                )
            }
            TacticalMapError::VolumeTransformUnsupported {
                volume_path,
                property,
            } => write!(
                f,
                "{volume_path}: carries {property}; how it composes with BrushAggGeom is not modelled"
            ),
            TacticalMapError::VolumeMissingBrush {
                volume_path,
                reason,
            } => write!(f, "{volume_path}: {reason}"),
            TacticalMapError::MalformedSwf { reason } => write!(f, "malformed map SWF: {reason}"),
        }
    }
}

impl std::error::Error for TacticalMapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TacticalMapError::Package(e) => Some(e),
            TacticalMapError::Props(e) => Some(e),
            TacticalMapError::Swf(e) => Some(e),
            TacticalMapError::PathCase(e) => Some(e),
            _ => None,
        }
    }
}

impl From<PackageError> for TacticalMapError {
    fn from(e: PackageError) -> Self {
        TacticalMapError::Package(e)
    }
}

impl From<PropError> for TacticalMapError {
    fn from(e: PropError) -> Self {
        TacticalMapError::Props(e)
    }
}

impl From<SwfMovieError> for TacticalMapError {
    fn from(e: SwfMovieError) -> Self {
        TacticalMapError::Swf(e)
    }
}

impl From<PathCaseError> for TacticalMapError {
    fn from(e: PathCaseError) -> Self {
        TacticalMapError::PathCase(e)
    }
}

// ------------------------------------------------------------------------------------------------ Public data types

/// Map / minimap landmark category mapped from `InteractiveObjectDefinition.CompassIcon`
/// (`ERadarIconType`; `tools/prepare_minimap.py`, `docs/verification/MAP_SCREEN.md`; `UNVERIFIED`
/// for maps beyond Sanctuary).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapLandmarkKind {
    Shop,
    Health,
    FastTravel,
    Customize,
    LevelTravel,
}

impl MapLandmarkKind {
    /// Canonical lowercase kind string used by the minimap/map layer (`tools/prepare_minimap.py`).
    pub fn as_str(self) -> &'static str {
        match self {
            MapLandmarkKind::Shop => "shop",
            MapLandmarkKind::Health => "health",
            MapLandmarkKind::FastTravel => "fasttravel",
            MapLandmarkKind::Customize => "customize",
            MapLandmarkKind::LevelTravel => "leveltravel",
        }
    }

    /// StatusMenu Map landmark clip frame name (`StatusMenuMapGFxObject.CompassIconFrames`,
    /// `docs/verification/MAP_SCREEN.md`; `UNVERIFIED` in the running game).
    pub fn landmark_frame(self) -> &'static str {
        match self {
            MapLandmarkKind::Shop => "shop",
            MapLandmarkKind::Health => "health",
            MapLandmarkKind::FastTravel => "rstation",
            MapLandmarkKind::Customize => "customization",
            MapLandmarkKind::LevelTravel => "transition",
        }
    }

    /// Maps an `ERadarIconType` enum name from `InteractiveObjectDefinition.CompassIcon` to a
    /// [`MapLandmarkKind`].
    pub fn from_compass_icon(icon: &str) -> Option<Self> {
        match icon {
            "RadarIconType_Shop" => Some(MapLandmarkKind::Shop),
            "RadarIconType_Health" => Some(MapLandmarkKind::Health),
            "RadarIconType_TravelStation" => Some(MapLandmarkKind::FastTravel),
            "RadarIconType_CustomizationStation" => Some(MapLandmarkKind::Customize),
            "RadarIconType_LevelTransition" => Some(MapLandmarkKind::LevelTravel),
            _ => None,
        }
    }
}

/// One placed or population-spawned world landmark discovered in the map's level packages.
#[derive(Debug, Clone, PartialEq)]
pub struct MapLandmark {
    pub kind: MapLandmarkKind,
    /// World coordinates `[X, Y, Z]` in Unreal units (uu).
    pub location: [f32; 3],
    /// Export path of the `InteractiveObjectDefinition` providing `CompassIcon`.
    pub definition: String,
    /// Provenance label (`"<level>:<actor_path>"`, or `"<level>:<actor_path> (<popdef>)"`).
    pub source: String,
}

/// Parsed metadata from a `WillowTacticalMapVolume` actor: brush bounds world XY centre plus
/// optional `UnrealUnitsPerPixel` (defaults to [`DEFAULT_TACTICAL_MAP_UU_PER_PIXEL`] = `32.0`)
/// and `NorthOffsetInDegreesClockwise` (defaults to [`DEFAULT_TACTICAL_MAP_NORTH_OFFSET_DEGREES`] = `0.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TacticalMapVolumeMetadata {
    /// World XY centre `[cx, cy]` (uu) of `BrushComponent.BrushAggGeom.ConvexElems` shifted by `Location`.
    pub centre: [f32; 2],
    /// Optional `UnrealUnitsPerPixel` property on `WillowTacticalMapVolume` (defaults to `32.0`).
    pub unreal_units_per_pixel: f32,
    /// Optional `NorthOffsetInDegreesClockwise` property on `WillowTacticalMapVolume` (defaults to `0.0`).
    pub north_offset_in_degrees_clockwise: f32,
}

/// Complete extracted tactical map asset bundle ready for minimap and StatusMenu Map playback.
#[derive(Debug, Clone, PartialEq)]
pub struct TacticalMapBundle {
    /// Persistent map package stem (e.g. `"Sanctuary_P"`).
    pub map_name: String,
    /// Clean human-readable map title (derived from `WillowMapInfo` when present, else normalized
    /// from `map_name` by stripping `_P` and replacing underscores; `UNVERIFIED` host rule).
    pub display_name: String,
    /// Scaleform virtual movie URL (e.g. `"/ package/UI_TacticalMap_Sanctuary/Sanctuary_P"`).
    pub movie_url: String,
    /// World XY centre `[cx, cy]` (uu) of `WillowMapInfo.TacticalMapVolume`'s brush bounds.
    pub centre: [f32; 2],
    /// Sorted root `PlaceObject2`/`PlaceObject3` fog-of-war blob instance names
    /// (`<ALNUM>_PWDA_<DIGITS>`).
    pub fog_blobs: Vec<String>,
    /// Landmarks collected across the persistent level and its streamed sub-levels.
    pub landmarks: Vec<MapLandmark>,
    /// Virtual relative path -> uncompressed `FWS` SWF bytes (`"{owner}/{name}.swf"` and
    /// `"SharedWillowTacMaps/{name}.swf"`).
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
}

impl TacticalMapBundle {
    /// Resolves a virtual relative path or Scaleform `"/ package/<Owner>/<Name>"` movie URL
    /// against [`Self::virtual_assets`], rejecting `..` traversal segments after `"/ package/"`.
    pub fn resolve_asset(&self, url: &str) -> Option<&[u8]> {
        let normalized = url.replace('\\', "/");
        if normalized
            .as_bytes()
            .get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"/ package/"))
        {
            let trimmed = normalized[10..].trim_start_matches('/');
            if trimmed.is_empty() || trimmed.split('/').any(|seg| seg == "..") {
                return None;
            }
            if let Some(bytes) = resolve_virtual_asset(&self.virtual_assets, trimmed) {
                return Some(bytes);
            }
            if !trimmed.to_ascii_lowercase().ends_with(".swf") {
                let with_ext = format!("{trimmed}.swf");
                if let Some(bytes) = resolve_virtual_asset(&self.virtual_assets, &with_ext) {
                    return Some(bytes);
                }
            }
            return None;
        }
        resolve_virtual_asset(&self.virtual_assets, url)
    }
}

// ------------------------------------------------------------------------------------------------ Property & collision schema

/// Array element typer matching `tools/collision-arrays.schema`.
struct CollisionArrayTyper;

impl ArrayTyper for CollisionArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "ConvexElems" => Some(ElementType::Struct("KConvexElem".to_string())),
            "BoxElems" => Some(ElementType::Struct("KBoxElem".to_string())),
            "SphereElems" => Some(ElementType::Struct("KSphereElem".to_string())),
            "SphylElems" => Some(ElementType::Struct("KSphylElem".to_string())),
            "VertexData" | "EdgeDirections" | "FaceNormalDirections" => {
                Some(ElementType::Struct("Vector".to_string()))
            }
            "FaceTriData" => Some(ElementType::Int),
            "FacePlaneData" => Some(ElementType::Struct("Plane".to_string())),
            _ => None,
        }
    }
}

/// Probes [`ESTABLISHED_PREFIXES`] (`4`, `8`, `26`) for an export's tagged property stream,
/// matching `tools/prepare_slice_world.py::Reader.props`.
fn read_export_props(
    package: &Package,
    export_index: i32,
    allow_tail: bool,
) -> Result<Vec<PropEntry>, TacticalMapError> {
    let serial_size = package.object(export_index)?.size;
    let expected_end = usize::try_from(serial_size).unwrap_or(0);
    let mut last_err: Option<PropError> = None;

    for prefix in ESTABLISHED_PREFIXES {
        match props::read_tagged(package, export_index, prefix, &CollisionArrayTyper) {
            Ok(walked) => {
                if walked.end == expected_end || allow_tail {
                    return Ok(walked.entries);
                }
            }
            Err(err) => {
                last_err = Some(err);
            }
        }
    }

    if let Some(err) = last_err {
        Err(TacticalMapError::Props(err))
    } else {
        Err(TacticalMapError::VolumeMissingBrush {
            volume_path: package
                .path_of(export_index)
                .unwrap_or_else(|_| format!("export#{export_index}")),
            reason: "export did not decode with an established property prefix (4/8/26)".to_string(),
        })
    }
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .rev()
        .find(|e| e.name == name)
        .map(|e| &e.value)
}

fn find_prop_ci<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .rev()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn prop_value_finite_f32(val: &PropValue) -> Option<f32> {
    match val {
        PropValue::Float(v) if v.is_finite() => Some(*v),
        PropValue::Int(i) => Some(*i as f32),
        _ => None,
    }
}

fn prop_finite_f32_ci(entries: &[PropEntry], name: &str) -> Option<f32> {
    prop_value_finite_f32(find_prop_ci(entries, name)?)
}

/// Reads optional `UnrealUnitsPerPixel` and `NorthOffsetInDegreesClockwise` properties from a
/// `WillowTacticalMapVolume` property stream, defaulting cleanly to `32.0` and `0.0` when omitted
/// or invalid (`UnrealUnitsPerPixel <= 0.0` or non-finite).
fn parse_volume_scale_and_north(actor_props: &[PropEntry]) -> (f32, f32) {
    let uu_per_pixel = prop_finite_f32_ci(actor_props, "UnrealUnitsPerPixel")
        .filter(|&v| v > 0.0)
        .unwrap_or(DEFAULT_TACTICAL_MAP_UU_PER_PIXEL);
    let north_offset = prop_finite_f32_ci(actor_props, "NorthOffsetInDegreesClockwise")
        .unwrap_or(DEFAULT_TACTICAL_MAP_NORTH_OFFSET_DEGREES);
    (uu_per_pixel, north_offset)
}

fn prop_object_path(package: &Package, entries: &[PropEntry], name: &str) -> Option<String> {
    let PropValue::Object(obj_ref) = find_prop(entries, name)? else {
        return None;
    };
    if *obj_ref == 0 {
        return None;
    }
    package.path_of(*obj_ref).ok()
}

fn prop_string_like<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    match find_prop(entries, name)? {
        PropValue::Str(s) | PropValue::Name(s) | PropValue::Enum(s) => Some(s.as_str()),
        _ => None,
    }
}

fn prop_vector3(entries: &[PropEntry], name: &str) -> [f32; 3] {
    let Some(PropValue::Struct { fields, .. }) = find_prop(entries, name) else {
        return [0.0, 0.0, 0.0];
    };
    [
        struct_f32(fields, "X").unwrap_or(0.0),
        struct_f32(fields, "Y").unwrap_or(0.0),
        struct_f32(fields, "Z").unwrap_or(0.0),
    ]
}

fn validate_strict_float_axis(
    axis_val: Option<&PropValue>,
    name: &str,
    axis: &str,
    volume_path: &str,
) -> Result<f32, TacticalMapError> {
    match axis_val {
        None => Ok(0.0),
        Some(PropValue::Float(v)) if v.is_finite() => Ok(*v),
        Some(_) => Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: format!("{name}.{axis} is non-finite or not a float"),
        }),
    }
}

/// Reads an optional `Vector` property, returning `Err` if any present `X`/`Y`/`Z` axis is
/// non-finite (`NaN`/`Inf`) or of a non-float type (unlike [`prop_vector3`], never masks bad
/// coordinates as `0.0`).
fn prop_vector3_strict(
    entries: &[PropEntry],
    name: &str,
    volume_path: &str,
) -> Result<[f32; 3], TacticalMapError> {
    let Some(val) = find_prop(entries, name) else {
        return Ok([0.0, 0.0, 0.0]);
    };
    let PropValue::Struct { fields, .. } = val else {
        return Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: format!("{name} is not a Vector struct"),
        });
    };
    Ok([
        validate_strict_float_axis(find_prop(fields, "X"), name, "X", volume_path)?,
        validate_strict_float_axis(find_prop(fields, "Y"), name, "Y", volume_path)?,
        validate_strict_float_axis(find_prop(fields, "Z"), name, "Z", volume_path)?,
    ])
}

fn struct_f32(fields: &[PropEntry], axis: &str) -> Option<f32> {
    match find_prop(fields, axis)? {
        PropValue::Float(v) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn struct_f64(fields: &[PropEntry], axis: &str) -> Option<f64> {
    struct_f32(fields, axis).map(f64::from)
}

// ------------------------------------------------------------------------------------------------ SWF PlaceObject2/3 bit reader & fog blobs

/// Bounds-checked MSB-first bit cursor over a byte slice. Never panics on truncated input.
struct SwfBitCursor<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> SwfBitCursor<'a> {
    fn from_byte_offset(data: &'a [u8], byte_offset: usize) -> Option<Self> {
        if byte_offset > data.len() {
            return None;
        }
        let bit_pos = byte_offset.checked_mul(8)?;
        Some(Self { data, bit_pos })
    }

    fn total_bits(&self) -> usize {
        self.data.len().saturating_mul(8)
    }

    fn take_u32(&mut self, count: usize) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let end = self.bit_pos.checked_add(count)?;
        if end > self.total_bits() {
            return None;
        }
        let mut value = 0u32;
        for _ in 0..count {
            let byte = *self.data.get(self.bit_pos / 8)?;
            let shift = 7 - (self.bit_pos % 8);
            value = (value << 1) | u32::from((byte >> shift) & 1);
            self.bit_pos += 1;
        }
        Some(value)
    }

    fn skip_bits(&mut self, count: usize) -> Option<()> {
        let end = self.bit_pos.checked_add(count)?;
        if end > self.total_bits() {
            return None;
        }
        self.bit_pos = end;
        Some(())
    }

    fn byte_pos_aligned(&self) -> usize {
        self.bit_pos.div_ceil(8)
    }
}

fn skip_swf_matrix(body: &[u8], pos: usize) -> Option<usize> {
    let mut cursor = SwfBitCursor::from_byte_offset(body, pos)?;
    if cursor.take_u32(1)? != 0 {
        let n = cursor.take_u32(5)? as usize;
        cursor.skip_bits(n.checked_mul(2)?)?;
    }
    if cursor.take_u32(1)? != 0 {
        let n = cursor.take_u32(5)? as usize;
        cursor.skip_bits(n.checked_mul(2)?)?;
    }
    let n_translate = cursor.take_u32(5)? as usize;
    cursor.skip_bits(n_translate.checked_mul(2)?)?;
    let next = cursor.byte_pos_aligned();
    if next > body.len() {
        return None;
    }
    Some(next)
}

fn skip_swf_cxform_alpha(body: &[u8], pos: usize) -> Option<usize> {
    let mut cursor = SwfBitCursor::from_byte_offset(body, pos)?;
    let has_add = cursor.take_u32(1)? as usize;
    let has_mult = cursor.take_u32(1)? as usize;
    let nbits = cursor.take_u32(4)? as usize;
    let terms = has_add + has_mult;
    let total = nbits.checked_mul(4)?.checked_mul(terms)?;
    cursor.skip_bits(total)?;
    let next = cursor.byte_pos_aligned();
    if next > body.len() {
        return None;
    }
    Some(next)
}

/// Parses the instance `Name` of an Adobe SWF `PlaceObject2` (tag 26) or `PlaceObject3` (tag 70)
/// tag body. Returns `None` if the tag carries no instance name or is truncated. Never panics.
pub fn parse_place_object_name(body: &[u8], code: u16) -> Option<String> {
    if code != SWF_TAG_PLACE_OBJECT2 && code != SWF_TAG_PLACE_OBJECT3 {
        return None;
    }
    let flags = *body.first()?;
    let (flags3, mut pos) = if code == SWF_TAG_PLACE_OBJECT3 {
        (*body.get(1)?, 2usize)
    } else {
        (0u8, 1usize)
    };

    // Depth (UI16)
    pos = pos.checked_add(2)?;
    if pos > body.len() {
        return None;
    }

    // PlaceObject3 optional ClassName (STRING): present when HasClassName (0x08) or
    // (HasImage (0x10) && HasCharacter (0x02)).
    if code == SWF_TAG_PLACE_OBJECT3
        && ((flags3 & 0x08) != 0 || ((flags3 & 0x10) != 0 && (flags & 0x02) != 0))
    {
        let nul_rel = body.get(pos..)?.iter().position(|&b| b == 0)?;
        pos = pos.checked_add(nul_rel)?.checked_add(1)?;
    }

    // CharacterId (UI16)
    if (flags & 0x02) != 0 {
        pos = pos.checked_add(2)?;
        if pos > body.len() {
            return None;
        }
    }

    // Matrix (MATRIX, bit-packed)
    if (flags & 0x04) != 0 {
        pos = skip_swf_matrix(body, pos)?;
    }

    // ColorTransform (CXFORMWITHALPHA, bit-packed)
    if (flags & 0x08) != 0 {
        pos = skip_swf_cxform_alpha(body, pos)?;
    }

    // Ratio (UI16)
    if (flags & 0x10) != 0 {
        pos = pos.checked_add(2)?;
        if pos > body.len() {
            return None;
        }
    }

    // Name (STRING, NUL-terminated)
    if (flags & 0x20) != 0 {
        let rest = body.get(pos..)?;
        let nul_rel = rest.iter().position(|&b| b == 0)?;
        return Some(decode_latin1(&rest[..nul_rel]));
    }

    None
}

/// Returns `true` when `name` matches `<ALNUM>_PWDA_<DIGITS>` (`tools/prepare_minimap.py::fog_blobs`).
pub fn is_fog_blob_name(name: &str) -> bool {
    let Some((prefix, suffix)) = name.split_once("_PWDA_") else {
        return false;
    };
    !prefix.is_empty()
        && prefix.bytes().all(|b| b.is_ascii_alphanumeric())
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
}

/// Extracts sorted root fog-of-war blob instance names (`<ALNUM>_PWDA_<DIGITS>`) from the
/// `PlaceObject2` (26) and `PlaceObject3` (70) tags of an uncompressed (`FWS`/`GFX`) or
/// compressed (`CWS`/`CFX`) SWF movie. Never panics on truncated tags.
pub fn parse_fog_blobs(swf_bytes: &[u8]) -> Result<Vec<String>, TacticalMapError> {
    if swf_bytes.len() < 8 {
        return Err(TacticalMapError::MalformedSwf {
            reason: format!("SWF too short ({} bytes, need at least 8)", swf_bytes.len()),
        });
    }
    let compressed = match &swf_bytes[0..3] {
        b"FWS" | b"GFX" => false,
        b"CWS" | b"CFX" => true,
        other => {
            return Err(TacticalMapError::MalformedSwf {
                reason: format!(
                    "unsupported SWF magic {:02X} {:02X} {:02X}",
                    other[0], other[1], other[2]
                ),
            });
        }
    };
    let declared_len =
        u32::from_le_bytes([swf_bytes[4], swf_bytes[5], swf_bytes[6], swf_bytes[7]]) as usize;
    if declared_len < 12 || declared_len > MAX_DECOMPRESSED_SWF_BYTES + 8 {
        return Err(TacticalMapError::MalformedSwf {
            reason: format!("invalid declared SWF length {declared_len}"),
        });
    }

    let body: Vec<u8> = if compressed {
        zlib_decompress(&swf_bytes[8..], MAX_DECOMPRESSED_SWF_BYTES)?
    } else {
        if swf_bytes.len() < declared_len {
            return Err(TacticalMapError::MalformedSwf {
                reason: format!(
                    "truncated uncompressed SWF (have {} bytes, header claims {declared_len})",
                    swf_bytes.len()
                ),
            });
        }
        swf_bytes[8..declared_len].to_vec()
    };

    if body.is_empty() {
        return Err(TacticalMapError::MalformedSwf {
            reason: "empty SWF body after 8-byte header".to_string(),
        });
    }
    let nbits = usize::from(body[0] >> 3);
    let rect_bytes = (5usize + 4 * nbits).div_ceil(8);
    let header_end = rect_bytes + 4; // RECT + frame_rate (u16) + frame_count (u16)
    if header_end > body.len() {
        return Err(TacticalMapError::MalformedSwf {
            reason: format!(
                "truncated SWF header (need {header_end} bytes, have {})",
                body.len()
            ),
        });
    }

    let mut blobs = BTreeSet::new();
    let mut pos = header_end;
    while pos < body.len() {
        if pos.checked_add(2).is_none_or(|e| e > body.len()) {
            return Err(TacticalMapError::MalformedSwf {
                reason: "truncated 2-byte SWF tag header".to_string(),
            });
        }
        let tag_word = u16::from_le_bytes([body[pos], body[pos + 1]]);
        pos += 2;
        let code = tag_word >> 6;
        let short_len = usize::from(tag_word & 0x3F);
        let len = if short_len == 0x3F {
            if pos.checked_add(4).is_none_or(|e| e > body.len()) {
                return Err(TacticalMapError::MalformedSwf {
                    reason: format!("truncated long length for SWF tag {code}"),
                });
            }
            let l = u32::from_le_bytes([body[pos], body[pos + 1], body[pos + 2], body[pos + 3]])
                as usize;
            pos += 4;
            l
        } else {
            short_len
        };
        let next = pos.checked_add(len).ok_or_else(|| TacticalMapError::MalformedSwf {
            reason: format!("SWF tag {code} length overflow"),
        })?;
        if next > body.len() {
            return Err(TacticalMapError::MalformedSwf {
                reason: format!(
                    "truncated body for SWF tag {code} (needs {len} bytes, {} remain)",
                    body.len() - pos
                ),
            });
        }
        let tag_body = &body[pos..next];
        pos = next;

        if code == SWF_TAG_END {
            break;
        }
        if (code == SWF_TAG_PLACE_OBJECT2 || code == SWF_TAG_PLACE_OBJECT3)
            && let Some(name) = parse_place_object_name(tag_body, code)
            && is_fog_blob_name(&name)
        {
            blobs.insert(name);
        }
    }

    Ok(blobs.into_iter().collect())
}

// ------------------------------------------------------------------------------------------------ Level discovery & collection

/// Strips an optional trailing `.upk` extension (case-insensitive, UTF-8 safe) from a map name.
pub fn normalize_map_name(map_name: &str) -> &str {
    let trimmed = map_name.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() > 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".upk") {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    }
}

/// Produces a clean readable title from a map package stem (strips trailing `_P` / `_p` safely on
/// byte boundaries and converts underscores to spaces; `UNVERIFIED` host display-name rule).
pub fn normalize_display_name(map_name: &str) -> String {
    let stem = normalize_map_name(map_name);
    let bytes = stem.as_bytes();
    let without_p = if bytes.len() > 2 && bytes[bytes.len() - 2..].eq_ignore_ascii_case(b"_p") {
        &stem[..stem.len() - 2]
    } else {
        stem
    };
    without_p.replace('_', " ").trim().to_string()
}

/// Returns `true` only when `stem` is a single safe package filename stem (no path separators,
/// no `.` / `..` traversal, no drive colons, no NUL/control bytes).
fn is_safe_package_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem != "."
        && stem != ".."
        && !stem.contains("..")
        && !stem.bytes().any(|b| matches!(b, b'/' | b'\\' | b':' | 0x00..=0x1F))
}

// ------------------------------------------------------------------------------------------------ Bounded thread-safe cache

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FileFingerprint {
    path: PathBuf,
    file_len: u64,
    modified_nanos: i128,
    content_hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TacticalMapCacheKey {
    cooked_dir: PathBuf,
    stem: String,
    persistent: FileFingerprint,
}

struct CachedTacticalMap {
    last_used: AtomicU64,
    streamed_levels: Vec<(String, Option<FileFingerprint>)>,
    bundle: Arc<TacticalMapBundle>,
    volume_meta: TacticalMapVolumeMetadata,
}

static TACTICAL_MAP_CACHE: OnceLock<RwLock<BTreeMap<TacticalMapCacheKey, CachedTacticalMap>>> =
    OnceLock::new();
static TACTICAL_MAP_CACHE_SEQ: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
static TACTICAL_MAP_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

fn tactical_map_cache() -> &'static RwLock<BTreeMap<TacticalMapCacheKey, CachedTacticalMap>> {
    TACTICAL_MAP_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn next_cache_seq() -> u64 {
    TACTICAL_MAP_CACHE_SEQ.fetch_add(1, AtomicOrdering::Relaxed)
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

fn normalize_cache_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn fingerprint_file(path: &Path) -> Option<FileFingerprint> {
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
    Some(FileFingerprint {
        path: normalize_cache_path(path),
        file_len,
        modified_nanos: system_time_to_nanos(modified),
        content_hash,
    })
}

fn cache_get_tactical_map(
    cooked: &Path,
    key: &TacticalMapCacheKey,
) -> Result<Option<(TacticalMapBundle, TacticalMapVolumeMetadata)>, TacticalMapError> {
    let candidate = {
        let guard = tactical_map_cache()
            .read()
            .unwrap_or_else(|e| e.into_inner());
        guard.get(key).map(|entry| {
            (
                entry.streamed_levels.clone(),
                Arc::clone(&entry.bundle),
                entry.volume_meta,
            )
        })
    };
    let Some((streamed_levels, bundle, volume_meta)) = candidate else {
        return Ok(None);
    };
    for (sub_stem, expected_fp) in &streamed_levels {
        let sub_file = format!("{sub_stem}.upk");
        let current_fp = match install::resolve_child(cooked, &sub_file)? {
            Some(path) if path.is_file() => {
                let Some(fp) = fingerprint_file(&path) else {
                    return Ok(None);
                };
                Some(fp)
            }
            _ => None,
        };
        if current_fp != *expected_fp {
            return Ok(None);
        }
    }
    {
        let guard = tactical_map_cache()
            .read()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(key) {
            entry
                .last_used
                .store(next_cache_seq(), AtomicOrdering::Relaxed);
        }
    }
    #[cfg(test)]
    TACTICAL_MAP_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Ok(Some(((*bundle).clone(), volume_meta)))
}

fn cache_insert_tactical_map(
    key: TacticalMapCacheKey,
    streamed_levels: Vec<(String, Option<FileFingerprint>)>,
    bundle: Arc<TacticalMapBundle>,
    volume_meta: TacticalMapVolumeMetadata,
) {
    let mut guard = tactical_map_cache()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    while guard.len() >= TACTICAL_MAP_CACHE_MAX_ENTRIES && !guard.contains_key(&key) {
        let Some(oldest_key) = guard
            .iter()
            .min_by_key(|(_, entry)| entry.last_used.load(AtomicOrdering::Relaxed))
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        guard.remove(&oldest_key);
    }
    guard.insert(
        key,
        CachedTacticalMap {
            last_used: AtomicU64::new(next_cache_seq()),
            streamed_levels,
            bundle,
            volume_meta,
        },
    );
}

/// Clears the process-wide bounded cache used by [`extract_tactical_map_bundle`] and
/// [`extract_tactical_map_bundle_with_metadata`].
pub fn clear_tactical_map_cache() {
    if let Some(lock) = TACTICAL_MAP_CACHE.get() {
        lock.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
    #[cfg(test)]
    TACTICAL_MAP_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandmarkActorKind {
    Placed,
    PopulationPoint,
}

struct ExportIndex {
    by_path: BTreeMap<String, i32>,
    level_streaming: Vec<i32>,
    landmark_candidates: Vec<(i32, String, LandmarkActorKind)>,
    map_infos: Vec<i32>,
    shared_tac_map_swfs: Vec<(String, String)>,
    population_factories_by_prefix: BTreeMap<String, Vec<i32>>,
}

impl ExportIndex {
    fn build(package: &Package) -> Result<Self, TacticalMapError> {
        let mut by_path = BTreeMap::new();
        let mut level_streaming = Vec::new();
        let mut landmark_candidates = Vec::new();
        let mut map_infos = Vec::new();
        let mut shared_tac_map_swfs = Vec::new();
        let mut population_factories_by_prefix: BTreeMap<String, Vec<i32>> = BTreeMap::new();

        // Resolve each distinct `obj.class` reference once instead of walking outer chains on every
        // export in the package.
        let mut class_names: Vec<(String, String)> = Vec::new();
        let mut class_ref_to_id: BTreeMap<i32, usize> = BTreeMap::new();

        for raw_idx in 1..=package.exports.len() {
            let idx = raw_idx as i32;
            let obj = package.object(idx)?;
            let path = package.path_of(idx)?;
            let class_id = if let Some(&id) = class_ref_to_id.get(&obj.class) {
                id
            } else {
                let full_class = if obj.class == 0 {
                    "Class".to_string()
                } else {
                    package.path_of(obj.class)?
                };
                let short_class = full_class
                    .rsplit_once('.')
                    .map_or(full_class.as_str(), |(_, tail)| tail)
                    .to_string();
                let id = class_names.len();
                class_names.push((full_class, short_class));
                class_ref_to_id.insert(obj.class, id);
                id
            };
            let (full_class, short_class) = &class_names[class_id];

            if full_class.starts_with("Engine.LevelStreaming") {
                level_streaming.push(idx);
            }
            if full_class == "WillowGame.WillowMapInfo" {
                map_infos.push(idx);
            }
            if full_class == "GFxUI.SwfMovie"
                && let Some(shared_name) = path.strip_prefix("SharedWillowTacMaps.")
                && !shared_name.is_empty()
            {
                shared_tac_map_swfs.push((path.clone(), shared_name.to_string()));
            }
            if full_class.contains("PopulationFactory") {
                for (dot_pos, byte) in path.bytes().enumerate() {
                    if byte == b'.' {
                        population_factories_by_prefix
                            .entry(path[..dot_pos].to_string())
                            .or_default()
                            .push(idx);
                    }
                }
            }
            if path.starts_with(PERSISTENT_LEVEL_PREFIX)
                && path.bytes().filter(|&b| b == b'.').count() == 2
            {
                if PLACED_ACTOR_CLASSES.contains(&short_class.as_str()) {
                    landmark_candidates.push((idx, path.clone(), LandmarkActorKind::Placed));
                } else if short_class == "WillowPopulationOpportunityPoint" {
                    landmark_candidates.push((
                        idx,
                        path.clone(),
                        LandmarkActorKind::PopulationPoint,
                    ));
                }
            }

            by_path.insert(path, idx);
        }
        Ok(Self {
            by_path,
            level_streaming,
            landmark_candidates,
            map_infos,
            shared_tac_map_swfs,
            population_factories_by_prefix,
        })
    }
}

struct LoadedLevelPackages {
    levels: Vec<(String, Arc<Package>, ExportIndex)>,
    streamed_level_fps: Vec<(String, Option<FileFingerprint>)>,
    all_fingerprints_valid: bool,
}

/// Discovers the persistent level plus all streamed sub-levels named by `Engine.LevelStreaming*`
/// exports (`PackageName`) via BFS, building each level's single-pass [`ExportIndex`] once and
/// skipping missing optional packages cleanly.
fn load_level_packages(
    cooked: &Path,
    persistent_name: &str,
    persistent: Arc<Package>,
) -> Result<LoadedLevelPackages, TacticalMapError> {
    let mut loaded: Vec<(String, Arc<Package>, ExportIndex)> = Vec::new();
    let mut streamed_level_fps: Vec<(String, Option<FileFingerprint>)> = Vec::new();
    let mut all_fingerprints_valid = true;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<(String, Arc<Package>)> = VecDeque::new();

    seen.insert(persistent_name.to_ascii_lowercase());
    queue.push_back((persistent_name.to_string(), persistent));

    while let Some((level_name, pkg)) = queue.pop_front() {
        let exports = ExportIndex::build(&pkg)?;
        for &idx in &exports.level_streaming {
            let Ok(props) = read_export_props(&pkg, idx, false) else {
                continue;
            };
            let Some(stream_name) = prop_string_like(&props, "PackageName") else {
                continue;
            };
            if !is_safe_package_stem(stream_name) || stream_name.eq_ignore_ascii_case("None") {
                continue;
            }
            let folded = stream_name.to_ascii_lowercase();
            if !seen.insert(folded) {
                continue;
            }
            let file_name = format!("{stream_name}.upk");
            if let Some(path) = install::resolve_child(cooked, &file_name)?
                && path.is_file()
            {
                match fingerprint_file(&path) {
                    Some(fp) => streamed_level_fps.push((stream_name.to_string(), Some(fp))),
                    None => all_fingerprints_valid = false,
                }
                let sub_pkg = Package::load(&path)?;
                queue.push_back((stream_name.to_string(), sub_pkg));
            } else {
                streamed_level_fps.push((stream_name.to_string(), None));
            }
        }
        loaded.push((level_name, pkg, exports));
    }

    Ok(LoadedLevelPackages {
        levels: loaded,
        streamed_level_fps,
        all_fingerprints_valid,
    })
}

/// Computes the world XY centre and optional scale/north metadata (`UnrealUnitsPerPixel`,
/// `NorthOffsetInDegreesClockwise`) of `WillowMapInfo.TacticalMapVolume`.
fn compute_volume_metadata(
    package: &Package,
    exports: &ExportIndex,
    volume_path: &str,
) -> Result<TacticalMapVolumeMetadata, TacticalMapError> {
    let &vol_idx = exports
        .by_path
        .get(volume_path)
        .ok_or_else(|| TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "TacticalMapVolume export not found in package".to_string(),
        })?;
    let actor_props = read_export_props(package, vol_idx, false)?;
    for forbidden in UNSUPPORTED_VOLUME_TRANSFORMS {
        if find_prop(&actor_props, forbidden).is_some() {
            return Err(TacticalMapError::VolumeTransformUnsupported {
                volume_path: volume_path.to_string(),
                property: forbidden.to_string(),
            });
        }
    }
    let (unreal_units_per_pixel, north_offset_in_degrees_clockwise) =
        parse_volume_scale_and_north(&actor_props);

    let brush_path = prop_object_path(package, &actor_props, "BrushComponent").ok_or_else(|| {
        TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "missing BrushComponent reference".to_string(),
        }
    })?;
    let &brush_idx = exports
        .by_path
        .get(&brush_path)
        .ok_or_else(|| TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: format!("BrushComponent {brush_path} not found in package"),
        })?;
    let brush_props = read_export_props(package, brush_idx, true)?;

    let Some(PropValue::Struct {
        fields: agg_fields, ..
    }) = find_prop(&brush_props, "BrushAggGeom")
    else {
        return Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "no BrushAggGeom struct on BrushComponent".to_string(),
        });
    };
    let Some(PropValue::Array(elems)) = find_prop(agg_fields, "ConvexElems") else {
        return Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "no ConvexElems array in BrushAggGeom".to_string(),
        });
    };
    if elems.is_empty() {
        return Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "no convex element in BrushAggGeom".to_string(),
        });
    }

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for elem in elems {
        let PropValue::Struct {
            fields: elem_fields,
            ..
        } = elem
        else {
            continue;
        };
        let Some(PropValue::Struct {
            fields: box_fields, ..
        }) = find_prop(elem_fields, "ElemBox")
        else {
            return Err(TacticalMapError::VolumeMissingBrush {
                volume_path: volume_path.to_string(),
                reason: "ConvexElem missing ElemBox".to_string(),
            });
        };
        let Some(PropValue::Struct {
            fields: min_fields, ..
        }) = find_prop(box_fields, "Min")
        else {
            return Err(TacticalMapError::VolumeMissingBrush {
                volume_path: volume_path.to_string(),
                reason: "ElemBox missing Min".to_string(),
            });
        };
        let Some(PropValue::Struct {
            fields: max_fields, ..
        }) = find_prop(box_fields, "Max")
        else {
            return Err(TacticalMapError::VolumeMissingBrush {
                volume_path: volume_path.to_string(),
                reason: "ElemBox missing Max".to_string(),
            });
        };
        let (Some(lx), Some(ly), Some(hx), Some(hy)) = (
            struct_f64(min_fields, "X"),
            struct_f64(min_fields, "Y"),
            struct_f64(max_fields, "X"),
            struct_f64(max_fields, "Y"),
        ) else {
            return Err(TacticalMapError::VolumeMissingBrush {
                volume_path: volume_path.to_string(),
                reason: "ElemBox has non-finite or missing Min/Max XY".to_string(),
            });
        };
        if lx > hx || ly > hy {
            return Err(TacticalMapError::VolumeMissingBrush {
                volume_path: volume_path.to_string(),
                reason: "ElemBox has inverted Min/Max XY bounds".to_string(),
            });
        }
        if lx < min_x {
            min_x = lx;
        }
        if ly < min_y {
            min_y = ly;
        }
        if hx > max_x {
            max_x = hx;
        }
        if hy > max_y {
            max_y = hy;
        }
    }

    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "no valid ElemBox bounds in BrushAggGeom.ConvexElems".to_string(),
        });
    }

    let loc = prop_vector3_strict(&actor_props, "Location", volume_path)?;
    let centre = combine_volume_centre(loc, min_x, max_x, min_y, max_y, volume_path)?;
    Ok(TacticalMapVolumeMetadata {
        centre,
        unreal_units_per_pixel,
        north_offset_in_degrees_clockwise,
    })
}

/// Computes the world XY centre of `WillowMapInfo.TacticalMapVolume`'s `BrushComponent`'s
/// `BrushAggGeom.ConvexElems` shifted by the actor's `Location`
/// (`tools/prepare_minimap.py::volume_centre`).
#[cfg(test)]
fn compute_volume_centre(
    package: &Package,
    exports: &ExportIndex,
    volume_path: &str,
) -> Result<[f32; 2], TacticalMapError> {
    compute_volume_metadata(package, exports, volume_path).map(|m| m.centre)
}

/// Parses [`TacticalMapVolumeMetadata`] (bounds centre plus optional `UnrealUnitsPerPixel` and
/// `NorthOffsetInDegreesClockwise`) for a single `WillowTacticalMapVolume` export path in `package`.
pub fn extract_tactical_map_volume_metadata(
    package: &Package,
    volume_path: &str,
) -> Result<TacticalMapVolumeMetadata, TacticalMapError> {
    let exports = ExportIndex::build(package)?;
    compute_volume_metadata(package, &exports, volume_path)
}

fn combine_volume_centre(
    loc: [f32; 3],
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    volume_path: &str,
) -> Result<[f32; 2], TacticalMapError> {
    let cx = (f64::from(loc[0]) + (min_x + max_x) * 0.5) as f32;
    let cy = (f64::from(loc[1]) + (min_y + max_y) * 0.5) as f32;
    if !cx.is_finite() || !cy.is_finite() {
        return Err(TacticalMapError::VolumeMissingBrush {
            volume_path: volume_path.to_string(),
            reason: "computed volume centre overflows f32 or is non-finite".to_string(),
        });
    }
    Ok([cx, cy])
}

/// Resolves `PopulationDef` -> `PopulationFactory*` -> `InteractiveObjectDefinition` (or
/// `ObjectBalanceDefinition.DefaultInteractiveObject`), matching
/// `tools/prepare_minimap.py::population_definition` via the prebuilt prefix index.
fn population_definition(
    package: &Package,
    exports: &ExportIndex,
    popdef: &str,
) -> Option<String> {
    let candidates = exports.population_factories_by_prefix.get(popdef)?;
    for &idx in candidates {
        let Ok(props) = read_export_props(package, idx, false) else {
            continue;
        };
        let mut definition = prop_object_path(package, &props, "InteractiveObjectDefinition");
        if definition.is_none()
            && let Some(balance) = prop_object_path(package, &props, "ObjectBalanceDefinition")
            && let Some(&bal_idx) = exports.by_path.get(&balance)
            && let Ok(bal_props) = read_export_props(package, bal_idx, false)
        {
            definition = prop_object_path(package, &bal_props, "DefaultInteractiveObject");
        }
        if definition.is_some() {
            return definition;
        }
    }
    None
}

fn compass_icon_for_definition(
    package: &Package,
    exports: &ExportIndex,
    definition: &str,
) -> Option<MapLandmarkKind> {
    let &def_idx = exports.by_path.get(definition)?;
    let props = read_export_props(package, def_idx, false).ok()?;
    let icon = prop_string_like(&props, "CompassIcon")?;
    MapLandmarkKind::from_compass_icon(icon)
}

/// Extracts a complete [`TacticalMapBundle`] for `map_name` (with or without `.upk` suffix) from
/// the player's installed `CookedPCConsole` directory (`cooked`).
pub fn extract_tactical_map_bundle(
    cooked: &Path,
    map_name: &str,
) -> Result<TacticalMapBundle, TacticalMapError> {
    extract_tactical_map_bundle_with_metadata(cooked, map_name).map(|(bundle, _)| bundle)
}

/// Extracts both [`TacticalMapBundle`] and [`TacticalMapVolumeMetadata`] (including optional
/// `UnrealUnitsPerPixel` and `NorthOffsetInDegreesClockwise` properties on
/// `WillowTacticalMapVolume`) for `map_name`.
///
/// Results are cached in a bounded thread-safe process-wide table keyed by normalized `cooked`
/// directory, normalized map stem, persistent package fingerprint (path, length, `mtime`, and
/// FNV-1a 64-bit digest for files `<= 256 KiB`), and validated against all discovered streamed
/// sub-level fingerprints. Errors are never cached.
pub fn extract_tactical_map_bundle_with_metadata(
    cooked: &Path,
    map_name: &str,
) -> Result<(TacticalMapBundle, TacticalMapVolumeMetadata), TacticalMapError> {
    let stem = normalize_map_name(map_name);
    if !is_safe_package_stem(stem) {
        return Err(TacticalMapError::MissingMapInfo {
            map_name: map_name.to_string(),
        });
    }
    let file_name = format!("{stem}.upk");
    let persistent_path =
        install::resolve_child(cooked, &file_name)?.unwrap_or_else(|| cooked.join(&file_name));
    let cache_key = fingerprint_file(&persistent_path).map(|persistent| TacticalMapCacheKey {
        cooked_dir: normalize_cache_path(cooked),
        stem: stem.to_string(),
        persistent,
    });
    if let Some(ref key) = cache_key
        && let Some(cached) = cache_get_tactical_map(cooked, key)?
    {
        return Ok(cached);
    }

    let persistent = Package::load(&persistent_path)?;
    let loaded_levels = load_level_packages(cooked, stem, Arc::clone(&persistent))?;

    let mut landmarks: Vec<MapLandmark> = Vec::new();
    let mut movie_path: Option<String> = None;
    let mut volume_meta: Option<TacticalMapVolumeMetadata> = None;
    let mut display_name: Option<String> = None;

    for (level_name, pkg, exports) in &loaded_levels.levels {
        let mut popdef_cache: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut icon_cache: BTreeMap<String, Option<MapLandmarkKind>> = BTreeMap::new();

        // 1. Collect placed interactive objects and population opportunity points from the
        //    single-pass export index.
        for (idx, path, actor_kind) in &exports.landmark_candidates {
            let (actor_props, definition, source) = match actor_kind {
                LandmarkActorKind::Placed => {
                    let Ok(props) = read_export_props(pkg, *idx, false) else {
                        continue;
                    };
                    let def = prop_object_path(pkg, &props, "InteractiveObjectDefinition");
                    (props, def, format!("{level_name}:{path}"))
                }
                LandmarkActorKind::PopulationPoint => {
                    let Ok(props) = read_export_props(pkg, *idx, false) else {
                        continue;
                    };
                    let popdef = prop_object_path(pkg, &props, "PopulationDef");
                    let def = popdef.as_deref().and_then(|pd| {
                        if let Some(cached) = popdef_cache.get(pd) {
                            return cached.clone();
                        }
                        let resolved = population_definition(pkg, exports, pd);
                        popdef_cache.insert(pd.to_string(), resolved.clone());
                        resolved
                    });
                    let pop_label = popdef.as_deref().unwrap_or("None");
                    (props, def, format!("{level_name}:{path} ({pop_label})"))
                }
            };

            let Some(def_path) = definition else {
                continue;
            };
            let kind = if let Some(&cached) = icon_cache.get(&def_path) {
                cached
            } else {
                let resolved = compass_icon_for_definition(pkg, exports, &def_path);
                icon_cache.insert(def_path.clone(), resolved);
                resolved
            };
            let Some(kind) = kind else {
                continue;
            };
            landmarks.push(MapLandmark {
                kind,
                location: prop_vector3(&actor_props, "Location"),
                definition: def_path,
                source,
            });
        }

        // 2. Locate WillowMapInfo (TacticalMapMovie + TacticalMapVolume).
        if movie_path.is_none() {
            for &idx in &exports.map_infos {
                let Ok(info_props) = read_export_props(pkg, idx, false) else {
                    continue;
                };
                let Some(movie) = prop_object_path(pkg, &info_props, "TacticalMapMovie") else {
                    continue;
                };
                let Some(volume) = prop_object_path(pkg, &info_props, "TacticalMapVolume") else {
                    continue;
                };
                let meta = compute_volume_metadata(pkg, exports, &volume)?;
                if display_name.is_none() {
                    for candidate in ["DisplayName", "FriendlyName", "LevelName"] {
                        if let Some(val) = prop_string_like(&info_props, candidate)
                            && !val.trim().is_empty()
                        {
                            display_name = Some(val.trim().to_string());
                            break;
                        }
                    }
                }
                movie_path = Some(movie);
                volume_meta = Some(meta);
                break;
            }
        }
    }

    let (Some(movie_path), Some(volume_meta)) = (movie_path, volume_meta) else {
        return Err(TacticalMapError::MissingMapInfo {
            map_name: stem.to_string(),
        });
    };

    let (owner, name) = movie_path
        .split_once('.')
        .ok_or_else(|| TacticalMapError::InvalidMoviePath {
            movie_path: movie_path.clone(),
        })?;
    if owner.is_empty() || name.is_empty() {
        return Err(TacticalMapError::InvalidMoviePath {
            movie_path: movie_path.clone(),
        });
    }

    // 3. Convert the tactical map SwfMovie (with its external <Movie>_I1 Texture2D embedded via
    //    `swf_movie::convert_package_movie`) and every `SharedWillowTacMaps.*` library movie using
    //    the already-built persistent level `ExportIndex` (`levels[0]`).
    let map_swf = convert_package_movie(&persistent, &movie_path, cooked, None, None)?;
    let fog_blobs = parse_fog_blobs(&map_swf.bytes)?;

    let mut virtual_assets = BTreeMap::new();
    virtual_assets.insert(format!("{owner}/{name}.swf"), map_swf.bytes);

    if let Some((_, _, persistent_exports)) = loaded_levels.levels.first() {
        for (path, shared_name) in &persistent_exports.shared_tac_map_swfs {
            let shared_swf = convert_package_movie(&persistent, path, cooked, None, None)?;
            virtual_assets.insert(
                format!("SharedWillowTacMaps/{shared_name}.swf"),
                shared_swf.bytes,
            );
        }
    }

    let display_name = display_name.unwrap_or_else(|| normalize_display_name(stem));
    let movie_url = format!("/ package/{owner}/{name}");

    let bundle = TacticalMapBundle {
        map_name: stem.to_string(),
        display_name,
        movie_url,
        centre: volume_meta.centre,
        fog_blobs,
        landmarks,
        virtual_assets,
    };
    if loaded_levels.all_fingerprints_valid
        && let Some(key) = cache_key
    {
        cache_insert_tactical_map(
            key,
            loaded_levels.streamed_level_fps,
            Arc::new(bundle.clone()),
            volume_meta,
        );
    }

    Ok((bundle, volume_meta))
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use ow_package::testkit::{Export, PackageBuilder};

    fn net_index_payload(tags: &[Vec<u8>], b: &mut PackageBuilder) -> Vec<u8> {
        let mut out = vec![0u8; 4];
        for t in tags {
            out.extend_from_slice(t);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn struct_body(tags: &[Vec<u8>], b: &mut PackageBuilder) -> Vec<u8> {
        let mut out = Vec::new();
        for t in tags {
            out.extend_from_slice(t);
        }
        out.extend_from_slice(&b.none());
        out
    }

    fn fixed_vector(x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&z.to_le_bytes());
        out
    }

    fn fixed_box(min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity(25);
        out.extend_from_slice(&fixed_vector(min[0], min[1], min[2]));
        out.extend_from_slice(&fixed_vector(max[0], max[1], max[2]));
        out.push(1); // IsValid
        out
    }

    #[test]
    fn synthetic_volume_centre_and_transform_refusal() {
        let build_pkg = |extra_actor_tag: Option<&str>| -> Package {
            let mut b = PackageBuilder::new_empty();
            let imp_engine = b.add_import("Core", "Package", 0, "Engine");
            let imp_willow = b.add_import("Core", "Package", 0, "WillowGame");
            let cls_vol = b.add_import("Core", "Class", imp_willow, "WillowTacticalMapVolume");
            let cls_brush = b.add_import("Core", "Class", imp_engine, "BrushComponent");

            // Export 1: BrushComponent with BrushAggGeom.ConvexElems = [ElemBox([-100,-200,0]..[300,600,10])]
            let elem_box = fixed_box([-100.0, -200.0, 0.0], [300.0, 600.0, 10.0]);
            let elem_tag = b.struct_tag("ElemBox", "Box", &elem_box);
            let elem_struct = struct_body(&[elem_tag], &mut b);
            let convex_arr = b.array_tag("ConvexElems", 1, &elem_struct);
            let agg_struct = struct_body(&[convex_arr], &mut b);
            let agg_tag = b.struct_tag("BrushAggGeom", "KAggregateGeom", &agg_struct);
            let brush_payload = net_index_payload(&[agg_tag], &mut b);
            let brush_idx = b.add_export(cls_brush, "BrushComponent_0", brush_payload);

            // Export 2: Volume actor at Location=(1000, -500, 0)
            let loc = fixed_vector(1000.0, -500.0, 0.0);
            let mut actor_tags = vec![
                b.object_tag("BrushComponent", brush_idx),
                b.struct_tag("Location", "Vector", &loc),
            ];
            if let Some(prop_name) = extra_actor_tag {
                actor_tags.push(b.float_tag(prop_name, 2.0));
            }
            let vol_payload = net_index_payload(&actor_tags, &mut b);
            let _ = b.add_export_with(Export::new(cls_vol, "WillowTacticalMapVolume_0", vol_payload));

            let raw = b.build();
            Package::from_bytes(PathBuf::from("TestVol.upk"), "TestVol".to_string(), &raw).unwrap()
        };

        // Valid volume: centre = [1000 + (-100 + 300)/2, -500 + (-200 + 600)/2] = [1100, -300]
        let ok_pkg = build_pkg(None);
        let ok_exports = ExportIndex::build(&ok_pkg).unwrap();
        let centre = compute_volume_centre(&ok_pkg, &ok_exports, "WillowTacticalMapVolume_0").unwrap();
        assert_eq!(centre, [1100.0, -300.0]);

        // Volume carrying DrawScale must be cleanly refused with VolumeTransformUnsupported.
        let bad_pkg = build_pkg(Some("DrawScale"));
        let bad_exports = ExportIndex::build(&bad_pkg).unwrap();
        let err = compute_volume_centre(&bad_pkg, &bad_exports, "WillowTacticalMapVolume_0").unwrap_err();
        assert_eq!(
            err,
            TacticalMapError::VolumeTransformUnsupported {
                volume_path: "WillowTacticalMapVolume_0".to_string(),
                property: "DrawScale".to_string(),
            }
        );
    }

    #[test]
    fn synthetic_volume_parses_optional_scale_and_north_properties_with_defaults() {
        let build_pkg = |uu_per_pixel: Option<f32>, north_deg: Option<f32>| -> Package {
            let mut b = PackageBuilder::new_empty();
            let imp_engine = b.add_import("Core", "Package", 0, "Engine");
            let imp_willow = b.add_import("Core", "Package", 0, "WillowGame");
            let cls_vol = b.add_import("Core", "Class", imp_willow, "WillowTacticalMapVolume");
            let cls_brush = b.add_import("Core", "Class", imp_engine, "BrushComponent");

            let elem_box = fixed_box([-50.0, -100.0, 0.0], [150.0, 300.0, 10.0]);
            let elem_tag = b.struct_tag("ElemBox", "Box", &elem_box);
            let elem_struct = struct_body(&[elem_tag], &mut b);
            let convex_arr = b.array_tag("ConvexElems", 1, &elem_struct);
            let agg_struct = struct_body(&[convex_arr], &mut b);
            let agg_tag = b.struct_tag("BrushAggGeom", "KAggregateGeom", &agg_struct);
            let brush_payload = net_index_payload(&[agg_tag], &mut b);
            let brush_idx = b.add_export(cls_brush, "BrushComponent_0", brush_payload);

            let loc = fixed_vector(200.0, -50.0, 0.0);
            let mut actor_tags = vec![
                b.object_tag("BrushComponent", brush_idx),
                b.struct_tag("Location", "Vector", &loc),
            ];
            if let Some(scale) = uu_per_pixel {
                actor_tags.push(b.float_tag("UnrealUnitsPerPixel", scale));
            }
            if let Some(north) = north_deg {
                actor_tags.push(b.float_tag("NorthOffsetInDegreesClockwise", north));
            }
            let vol_payload = net_index_payload(&actor_tags, &mut b);
            let _ = b.add_export_with(Export::new(cls_vol, "WillowTacticalMapVolume_0", vol_payload));

            let raw = b.build();
            Package::from_bytes(PathBuf::from("SynthTacMap.upk"), "SynthTacMap".to_string(), &raw)
                .unwrap()
        };

        // 1. Omitted scale/north default cleanly to 32.0 / 0.0.
        let default_pkg = build_pkg(None, None);
        let default_meta =
            extract_tactical_map_volume_metadata(&default_pkg, "WillowTacticalMapVolume_0")
                .expect("default tactical map metadata");
        assert_eq!(default_meta.centre, [250.0, 50.0]);
        assert_eq!(default_meta.unreal_units_per_pixel, DEFAULT_TACTICAL_MAP_UU_PER_PIXEL);
        assert_eq!(
            default_meta.north_offset_in_degrees_clockwise,
            DEFAULT_TACTICAL_MAP_NORTH_OFFSET_DEGREES
        );

        // 2. Explicit UnrealUnitsPerPixel & NorthOffsetInDegreesClockwise are preserved.
        let custom_pkg = build_pkg(Some(64.0), Some(-90.0));
        let custom_meta =
            extract_tactical_map_volume_metadata(&custom_pkg, "WillowTacticalMapVolume_0")
                .expect("custom tactical map metadata");
        assert_eq!(custom_meta.centre, [250.0, 50.0]);
        assert_eq!(custom_meta.unreal_units_per_pixel, 64.0);
        assert_eq!(custom_meta.north_offset_in_degrees_clockwise, -90.0);

        // 3. Non-positive UnrealUnitsPerPixel falls back safely to 32.0 while preserving valid north offset.
        for bad_scale in [0.0, -16.0] {
            let bad_pkg = build_pkg(Some(bad_scale), Some(45.0));
            let meta = extract_tactical_map_volume_metadata(&bad_pkg, "WillowTacticalMapVolume_0")
                .expect("non-positive scale falls back safely");
            assert_eq!(meta.unreal_units_per_pixel, DEFAULT_TACTICAL_MAP_UU_PER_PIXEL);
            assert_eq!(meta.north_offset_in_degrees_clockwise, 45.0);
        }

        // 4. Non-finite PropValue::Float values are rejected cleanly by prop_value_finite_f32.
        assert_eq!(prop_value_finite_f32(&PropValue::Float(f32::NAN)), None);
        assert_eq!(prop_value_finite_f32(&PropValue::Float(f32::INFINITY)), None);
        assert_eq!(prop_value_finite_f32(&PropValue::Int(64)), Some(64.0));
        assert_eq!(prop_value_finite_f32(&PropValue::Float(32.0)), Some(32.0));
    }

    /// Builds a minimal uncompressed `FWS` SWF from a sequence of `(tag_code, tag_body)` records.
    fn build_synthetic_swf(tags: &[(u16, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        // Minimal 1-byte RECT (nbits = 0 -> 5 zero bits padded to 1 byte) + frame rate + frame count.
        body.push(0x00);
        body.extend_from_slice(&0x1E00u16.to_le_bytes()); // 30 fps
        body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
        for &(code, payload) in tags {
            if payload.len() < 0x3F {
                let header = (code << 6) | (payload.len() as u16);
                body.extend_from_slice(&header.to_le_bytes());
            } else {
                let header = (code << 6) | 0x3F;
                body.extend_from_slice(&header.to_le_bytes());
                body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            }
            body.extend_from_slice(payload);
        }
        // End tag (0)
        body.extend_from_slice(&0u16.to_le_bytes());

        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(8 + body.len());
        swf.extend_from_slice(b"FWS");
        swf.push(9);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    /// Packs a list of `(value, bit_width)` fields MSB-first into bytes (synthetic SWF test helper).
    fn pack_bits_msb(fields: &[(u32, usize)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut acc = 0u8;
        let mut n = 0u8;
        for &(val, width) in fields {
            for i in (0..width).rev() {
                acc = (acc << 1) | (((val >> i) & 1) as u8);
                n += 1;
                if n == 8 {
                    out.push(acc);
                    acc = 0;
                    n = 0;
                }
            }
        }
        if n > 0 {
            out.push(acc << (8 - n));
        }
        out
    }

    #[test]
    fn landmark_kind_strings_frames_and_compass_mapping() {
        let cases = [
            (
                "RadarIconType_Shop",
                MapLandmarkKind::Shop,
                "shop",
                "shop",
            ),
            (
                "RadarIconType_Health",
                MapLandmarkKind::Health,
                "health",
                "health",
            ),
            (
                "RadarIconType_TravelStation",
                MapLandmarkKind::FastTravel,
                "fasttravel",
                "rstation",
            ),
            (
                "RadarIconType_CustomizationStation",
                MapLandmarkKind::Customize,
                "customize",
                "customization",
            ),
            (
                "RadarIconType_LevelTransition",
                MapLandmarkKind::LevelTravel,
                "leveltravel",
                "transition",
            ),
        ];
        for (icon, kind, expected_str, expected_frame) in cases {
            assert_eq!(MapLandmarkKind::from_compass_icon(icon), Some(kind));
            assert_eq!(kind.as_str(), expected_str);
            assert_eq!(kind.landmark_frame(), expected_frame);
        }
        assert_eq!(MapLandmarkKind::from_compass_icon("RadarIconType_None"), None);
        assert_eq!(MapLandmarkKind::from_compass_icon("UnknownIcon"), None);
    }

    #[test]
    fn map_name_and_display_name_normalization() {
        assert_eq!(normalize_map_name("HubZone_P"), "HubZone_P");
        assert_eq!(normalize_map_name("HubZone_P.upk"), "HubZone_P");
        assert_eq!(normalize_map_name("HubZone_P.UPK"), "HubZone_P");
        assert_eq!(normalize_display_name("HubZone_P"), "HubZone");
        assert_eq!(normalize_display_name("Hub_Zone_P.upk"), "Hub Zone");
        assert_eq!(normalize_display_name("ArenaMap"), "ArenaMap");
    }

    #[test]
    fn fog_blob_name_filter() {
        assert!(is_fog_blob_name("TESTMAP_PWDA_0"));
        assert!(is_fog_blob_name("Map2_PWDA_12"));
        assert!(!is_fog_blob_name("_PWDA_0"));
        assert!(!is_fog_blob_name("TESTMAP_PWDA_"));
        assert!(!is_fog_blob_name("TESTMAP_PWDA_A1"));
        assert!(!is_fog_blob_name("TEST_MAP_PWDA_0"));
        assert!(!is_fog_blob_name("background_clip"));
    }

    #[test]
    fn parse_place_object2_and_place_object3_with_matrix_and_cxform() {
        // 1. PlaceObject2 with HasCharacter (0x02) | HasMatrix (0x04) | HasColorTransform (0x08)
        //    | HasRatio (0x10) | HasName (0x20).
        let mut po2 = Vec::new();
        po2.push(0x02 | 0x04 | 0x08 | 0x10 | 0x20);
        po2.extend_from_slice(&5u16.to_le_bytes()); // depth
        po2.extend_from_slice(&12u16.to_le_bytes()); // character id
        // Matrix: HasScale=1 (nbits=4, sx=1, sy=1), HasRotate=1 (nbits=3, r0=0, r1=0), NTranslate=5 (tx=3, ty=4)
        po2.extend_from_slice(&pack_bits_msb(&[
            (1, 1),
            (4, 5),
            (1, 4),
            (1, 4),
            (1, 1),
            (3, 5),
            (0, 3),
            (0, 3),
            (5, 5),
            (3, 5),
            (4, 5),
        ]));
        // CxFormWithAlpha: HasAdd=1, HasMult=1, Nbits=3 -> 4*3*2 = 24 bits
        po2.extend_from_slice(&pack_bits_msb(&[
            (1, 1),
            (1, 1),
            (3, 4),
            (0, 12),
            (0, 12),
        ]));
        po2.extend_from_slice(&0u16.to_le_bytes()); // ratio
        po2.extend_from_slice(b"DEMO_PWDA_2\0");
        assert_eq!(
            parse_place_object_name(&po2, SWF_TAG_PLACE_OBJECT2).as_deref(),
            Some("DEMO_PWDA_2")
        );

        // 2. PlaceObject3 with HasClassName (flags3 0x08) + HasMatrix (flags 0x04) + HasName (flags 0x20).
        let mut po3 = Vec::new();
        po3.push(0x04 | 0x20);
        po3.push(0x08); // HasClassName
        po3.extend_from_slice(&7u16.to_le_bytes()); // depth
        po3.extend_from_slice(b"FogClass\0"); // class name
        // Minimal Matrix: HasScale=0, HasRotate=0, NTranslate=0 -> 7 bits -> 1 byte
        po3.extend_from_slice(&pack_bits_msb(&[(0, 1), (0, 1), (0, 5)]));
        po3.extend_from_slice(b"DEMO_PWDA_0\0");
        assert_eq!(
            parse_place_object_name(&po3, SWF_TAG_PLACE_OBJECT3).as_deref(),
            Some("DEMO_PWDA_0")
        );

        // 3. Non-fog instance name should parse cleanly but be excluded by `parse_fog_blobs`.
        let mut other = Vec::new();
        other.push(0x20); // HasName only
        other.extend_from_slice(&1u16.to_le_bytes());
        other.extend_from_slice(b"mapRoot\0");

        let swf = build_synthetic_swf(&[
            (SWF_TAG_PLACE_OBJECT2, &po2),
            (SWF_TAG_PLACE_OBJECT3, &po3),
            (SWF_TAG_PLACE_OBJECT2, &other),
            // Duplicate to verify deduplication + sorting.
            (SWF_TAG_PLACE_OBJECT3, &po3),
        ]);
        let blobs = parse_fog_blobs(&swf).expect("parse_fog_blobs must succeed on synthetic SWF");
        assert_eq!(blobs, vec!["DEMO_PWDA_0".to_string(), "DEMO_PWDA_2".to_string()]);
    }

    #[test]
    fn truncated_place_object_tags_never_panic() {
        // Build a full PlaceObject3 payload, then test every truncated prefix from 0..len.
        let mut po3 = Vec::new();
        po3.push(0x02 | 0x04 | 0x08 | 0x10 | 0x20);
        po3.push(0x08);
        po3.extend_from_slice(&3u16.to_le_bytes());
        po3.extend_from_slice(b"Cls\0");
        po3.extend_from_slice(&9u16.to_le_bytes());
        po3.extend_from_slice(&pack_bits_msb(&[(1, 1), (31, 5), (0, 31), (0, 31), (0, 1), (0, 5)]));
        po3.extend_from_slice(&pack_bits_msb(&[(1, 1), (1, 1), (15, 4)])); // truncated cxform bits
        for cut in 0..=po3.len() {
            assert_eq!(parse_place_object_name(&po3[..cut], SWF_TAG_PLACE_OBJECT3), None);
            // Reinterpreting PlaceObject3 bytes as PlaceObject2 must also never panic.
            let _ = parse_place_object_name(&po3[..cut], SWF_TAG_PLACE_OBJECT2);
        }

        // Dedicated truncated PlaceObject2 payload must return None for every prefix.
        let mut po2 = Vec::new();
        po2.push(0x02 | 0x04 | 0x08 | 0x10 | 0x20);
        po2.extend_from_slice(&3u16.to_le_bytes());
        po2.extend_from_slice(&9u16.to_le_bytes());
        po2.extend_from_slice(&pack_bits_msb(&[(1, 1), (31, 5), (0, 31), (0, 31), (0, 1), (0, 5)]));
        po2.extend_from_slice(&pack_bits_msb(&[(1, 1), (1, 1), (15, 4)]));
        for cut in 0..=po2.len() {
            assert_eq!(parse_place_object_name(&po2[..cut], SWF_TAG_PLACE_OBJECT2), None);
        }

        // Also test truncated SWF payloads against `parse_fog_blobs` (must return Err, never panic).
        let swf = build_synthetic_swf(&[(SWF_TAG_PLACE_OBJECT2, &[0x20, 1, 0, b'A', 0])]);
        for cut in 0..swf.len() {
            assert!(parse_fog_blobs(&swf[..cut]).is_err());
        }
    }

    #[test]
    fn resolve_asset_handles_package_urls_and_rejects_traversal() {
        let mut virtual_assets = BTreeMap::new();
        virtual_assets.insert(
            "UI_TacticalMap_Test/Test_P.swf".to_string(),
            b"FWS\x09\x08\0\0\0".to_vec(),
        );
        virtual_assets.insert(
            "SharedWillowTacMaps/SharedWillowTacMaps.swf".to_string(),
            b"FWS\x09\x08\0\0\0".to_vec(),
        );
        let bundle = TacticalMapBundle {
            map_name: "Test_P".to_string(),
            display_name: "Test".to_string(),
            movie_url: "/ package/UI_TacticalMap_Test/Test_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
            virtual_assets,
        };
        assert!(bundle.resolve_asset(&bundle.movie_url).is_some());
        assert!(bundle.resolve_asset("../SharedWillowTacMaps/SharedWillowTacMaps.swf").is_some());
        assert!(bundle.resolve_asset("/ package/../UI_TacticalMap_Test/Test_P").is_none());
    }

    #[test]
    fn r1_regressions_utf8_names_path_traversal_and_volume_centre_finiteness() {
        // 1. Multi-byte UTF-8 inputs where `len - 4` / `len - 2` fall inside a char must not panic.
        assert_eq!(normalize_map_name("ab\u{1F600}a"), "ab\u{1F600}a");
        assert_eq!(normalize_display_name("a\u{1F600}"), "a\u{1F600}");
        assert_eq!(normalize_map_name("\u{00E9}\u{00E9}.UPK"), "\u{00E9}\u{00E9}");
        assert_eq!(normalize_display_name("Zone_\u{00E9}_P.upk"), "Zone \u{00E9}");

        // 2. Unsafe package stems (path separators, `..`, drive colons, empty) are rejected.
        assert!(is_safe_package_stem("SynthMap_P"));
        for bad in [
            "",
            ".",
            "..",
            "../Outside",
            "Sub/Map_P",
            r"Sub\Map_P",
            "C:Map_P",
            "Map..Evil",
        ] {
            assert!(!is_safe_package_stem(bad), "expected {bad:?} to be rejected");
            let err = extract_tactical_map_bundle(Path::new("."), bad)
                .expect_err("traversal map_name must be rejected before opening files");
            assert!(matches!(err, TacticalMapError::MissingMapInfo { .. }));
        }

        // 3. Non-finite `Location` and `f64 -> f32` overflow in volume centre return an error.
        assert!(matches!(
            validate_strict_float_axis(Some(&PropValue::Float(f32::NAN)), "Location", "X", "Synth.Volume"),
            Err(TacticalMapError::VolumeMissingBrush { .. })
        ));
        assert!(matches!(
            validate_strict_float_axis(Some(&PropValue::Float(f32::INFINITY)), "Location", "Y", "Synth.Volume"),
            Err(TacticalMapError::VolumeMissingBrush { .. })
        ));
        assert_eq!(
            validate_strict_float_axis(Some(&PropValue::Float(12.5)), "Location", "X", "Synth.Volume").unwrap(),
            12.5
        );
        assert!(matches!(
            combine_volume_centre(
                [f32::NAN, 0.0, 0.0],
                -4.0,
                6.0,
                10.0,
                30.0,
                "Synth.Volume",
            ),
            Err(TacticalMapError::VolumeMissingBrush { .. })
        ));
        assert!(matches!(
            combine_volume_centre(
                [f32::MAX, 0.0, 0.0],
                f64::from(f32::MAX),
                f64::from(f32::MAX),
                0.0,
                0.0,
                "Synth.Volume",
            ),
            Err(TacticalMapError::VolumeMissingBrush { .. })
        ));
        assert_eq!(
            combine_volume_centre([10.0, -20.0, 0.0], -4.0, 6.0, 10.0, 30.0, "Synth.Volume")
                .unwrap(),
            [11.0, 0.0]
        );
    }

    fn global_cache_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct ScratchDir(PathBuf);

    impl ScratchDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow_tactical_map_cache_{label}_{}_{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn build_synthetic_persistent_map_bytes(
        display_name: &str,
        vol_loc_x: f32,
        sub_level_name: Option<&str>,
        extra_volume_transform: Option<&str>,
    ) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let imp_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", imp_core, "Package");
        let imp_engine = b.add_import("Core", "Package", 0, "Engine");
        let imp_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let imp_gfx = b.add_import("Core", "Package", 0, "GFxUI");

        let cls_world = b.add_import("Core", "Class", imp_engine, "World");
        let cls_level = b.add_import("Core", "Class", imp_engine, "Level");
        let cls_brush = b.add_import("Core", "Class", imp_engine, "BrushComponent");
        let cls_stream = b.add_import("Core", "Class", imp_engine, "LevelStreamingKismet");
        let cls_vol = b.add_import("Core", "Class", imp_willow, "WillowTacticalMapVolume");
        let cls_info = b.add_import("Core", "Class", imp_willow, "WillowMapInfo");
        let cls_ft = b.add_import("Core", "Class", imp_willow, "FastTravelStation");
        let cls_iodef = b.add_import("Core", "Class", imp_willow, "InteractiveObjectDefinition");
        let cls_swf = b.add_import("Core", "Class", imp_gfx, "SwfMovie");

        let world = b.add_export(cls_world, "TheWorld", Vec::new());
        let plevel = b.add_export_with(Export {
            outer: world,
            ..Export::new(cls_level, "PersistentLevel", Vec::new())
        });

        // BrushComponent + WillowTacticalMapVolume
        let elem_box = fixed_box([-100.0, -200.0, 0.0], [300.0, 600.0, 10.0]);
        let elem_tag = b.struct_tag("ElemBox", "Box", &elem_box);
        let elem_struct = struct_body(&[elem_tag], &mut b);
        let convex_arr = b.array_tag("ConvexElems", 1, &elem_struct);
        let agg_struct = struct_body(&[convex_arr], &mut b);
        let agg_tag = b.struct_tag("BrushAggGeom", "KAggregateGeom", &agg_struct);
        let brush_payload = net_index_payload(&[agg_tag], &mut b);
        let brush_idx = b.add_export_with(Export {
            outer: plevel,
            ..Export::new(cls_brush, "BrushComponent_0", brush_payload)
        });

        let loc = fixed_vector(vol_loc_x, -500.0, 0.0);
        let mut vol_tags = vec![
            b.object_tag("BrushComponent", brush_idx),
            b.struct_tag("Location", "Vector", &loc),
            b.float_tag("UnrealUnitsPerPixel", 48.0),
            b.float_tag("NorthOffsetInDegreesClockwise", 15.0),
        ];
        if let Some(forbidden) = extra_volume_transform {
            vol_tags.push(b.float_tag(forbidden, 2.0));
        }
        let vol_payload = net_index_payload(&vol_tags, &mut b);
        let vol_idx = b.add_export_with(Export {
            outer: plevel,
            ..Export::new(cls_vol, "WillowTacticalMapVolume_0", vol_payload)
        });

        // Map SwfMovie with one PlaceObject2 fog blob ("SYNTH_PWDA_0") + SharedWillowTacMaps SWF
        let mut po2 = vec![0x20u8];
        po2.extend_from_slice(&1u16.to_le_bytes());
        po2.extend_from_slice(b"SYNTH_PWDA_0\0");
        let map_swf_raw = build_synthetic_swf(&[(SWF_TAG_PLACE_OBJECT2, &po2)]);
        let grp_map_ui = b.add_export(cls_pkg, "UI_TacticalMap_Synth", Vec::new());
        let map_swf_tag = b.array_tag("RawData", map_swf_raw.len() as i32, &map_swf_raw);
        let map_swf_payload = net_index_payload(&[map_swf_tag], &mut b);
        let map_swf_idx = b.add_export_with(Export {
            outer: grp_map_ui,
            ..Export::new(cls_swf, "SynthMap_P", map_swf_payload)
        });

        let shared_swf_raw = build_synthetic_swf(&[]);
        let grp_shared = b.add_export(cls_pkg, "SharedWillowTacMaps", Vec::new());
        let shared_swf_tag = b.array_tag("RawData", shared_swf_raw.len() as i32, &shared_swf_raw);
        let shared_swf_payload = net_index_payload(&[shared_swf_tag], &mut b);
        let _shared_swf_idx = b.add_export_with(Export {
            outer: grp_shared,
            ..Export::new(cls_swf, "SharedIcons", shared_swf_payload)
        });

        // WillowMapInfo pointing to the SwfMovie and TacticalMapVolume
        let info_payload = net_index_payload(
            &[
                b.object_tag("TacticalMapMovie", map_swf_idx),
                b.object_tag("TacticalMapVolume", vol_idx),
                b.str_tag("DisplayName", display_name),
            ],
            &mut b,
        );
        let _info_idx = b.add_export_with(Export {
            outer: plevel,
            ..Export::new(cls_info, "WillowMapInfo_0", info_payload)
        });

        // Placed FastTravelStation landmark
        let grp_defs = b.add_export(cls_pkg, "SynthDefs", Vec::new());
        let ft_def_payload = net_index_payload(
            &[b.enum_tag("CompassIcon", "ERadarIconType", "RadarIconType_TravelStation")],
            &mut b,
        );
        let ft_def_idx = b.add_export_with(Export {
            outer: grp_defs,
            ..Export::new(cls_iodef, "IODef_FastTravel", ft_def_payload)
        });
        let ft_loc = fixed_vector(10.0, 20.0, 30.0);
        let ft_payload = net_index_payload(
            &[
                b.object_tag("InteractiveObjectDefinition", ft_def_idx),
                b.struct_tag("Location", "Vector", &ft_loc),
            ],
            &mut b,
        );
        let _ft_actor = b.add_export_with(Export {
            outer: plevel,
            ..Export::new(cls_ft, "FastTravelStation_0", ft_payload)
        });

        if let Some(sub_name) = sub_level_name {
            let stream_payload =
                net_index_payload(&[b.name_tag("PackageName", sub_name)], &mut b);
            let _stream_idx = b.add_export_with(Export {
                outer: plevel,
                ..Export::new(cls_stream, "LevelStreamingKismet_0", stream_payload)
            });
        }

        b.build()
    }

    fn build_synthetic_sublevel_map_bytes(pop_loc_x: f32) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let imp_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", imp_core, "Package");
        let imp_engine = b.add_import("Core", "Package", 0, "Engine");
        let imp_willow = b.add_import("Core", "Package", 0, "WillowGame");

        let cls_world = b.add_import("Core", "Class", imp_engine, "World");
        let cls_level = b.add_import("Core", "Class", imp_engine, "Level");
        let cls_pop_pt = b.add_import("Core", "Class", imp_willow, "WillowPopulationOpportunityPoint");
        let cls_pop_def = b.add_import("Core", "Class", imp_willow, "PopulationDefinition");
        let cls_pop_fac = b.add_import(
            "Core",
            "Class",
            imp_willow,
            "PopulationFactoryInteractiveObject",
        );
        let cls_iodef = b.add_import("Core", "Class", imp_willow, "InteractiveObjectDefinition");

        let world = b.add_export(cls_world, "TheWorld", Vec::new());
        let plevel = b.add_export_with(Export {
            outer: world,
            ..Export::new(cls_level, "PersistentLevel", Vec::new())
        });

        let grp_pop = b.add_export(cls_pkg, "SynthPop", Vec::new());
        let shop_def_payload = net_index_payload(
            &[b.enum_tag("CompassIcon", "ERadarIconType", "RadarIconType_Shop")],
            &mut b,
        );
        let shop_def_idx = b.add_export_with(Export {
            outer: grp_pop,
            ..Export::new(cls_iodef, "IODef_Vendor", shop_def_payload)
        });

        let pop_def_payload = net_index_payload(&[], &mut b);
        let pop_def_idx = b.add_export_with(Export {
            outer: grp_pop,
            ..Export::new(cls_pop_def, "PopDef_Vendor", pop_def_payload)
        });
        let fac_payload = net_index_payload(
            &[b.object_tag("InteractiveObjectDefinition", shop_def_idx)],
            &mut b,
        );
        let _fac_idx = b.add_export_with(Export {
            outer: pop_def_idx,
            ..Export::new(cls_pop_fac, "PopulationFactoryInteractiveObject_0", fac_payload)
        });

        let pop_loc = fixed_vector(pop_loc_x, 40.0, 5.0);
        let pop_pt_payload = net_index_payload(
            &[
                b.object_tag("PopulationDef", pop_def_idx),
                b.struct_tag("Location", "Vector", &pop_loc),
            ],
            &mut b,
        );
        let _pop_pt = b.add_export_with(Export {
            outer: plevel,
            ..Export::new(cls_pop_pt, "WillowPopulationOpportunityPoint_0", pop_pt_payload)
        });

        b.build()
    }

    #[test]
    fn synthetic_tactical_map_cache_hit_identity_and_same_size_rewrite_invalidation() {
        let _guard = global_cache_test_guard();
        clear_tactical_map_cache();

        let dir = ScratchDir::new("hit_inval");
        std::fs::create_dir_all(dir.0.join("sub")).expect("create sub dir");
        let persistent_path = dir.0.join("SynthMap_P.upk");
        let sublevel_path = dir.0.join("SynthMap_Sub.upk");
        let unnormalized_cooked = dir.0.join("sub").join("..");

        let p_v1 = build_synthetic_persistent_map_bytes(
            "Synth Alpha",
            1000.0,
            Some("SynthMap_Sub"),
            None,
        );
        let p_v2 = build_synthetic_persistent_map_bytes(
            "Synth Omega",
            2000.0,
            Some("SynthMap_Sub"),
            None,
        );
        assert_eq!(p_v1.len(), p_v2.len(), "persistent rewrite must be same size");

        let s_v1 = build_synthetic_sublevel_map_bytes(50.0);
        let s_v2 = build_synthetic_sublevel_map_bytes(95.0);
        assert_eq!(s_v1.len(), s_v2.len(), "sublevel rewrite must be same size");

        std::fs::write(&persistent_path, &p_v1).expect("write persistent v1");
        std::fs::write(&sublevel_path, &s_v1).expect("write sublevel v1");

        let (first_bundle, first_meta) =
            extract_tactical_map_bundle_with_metadata(&dir.0, "SynthMap_P")
                .expect("first tactical map extract");
        assert_eq!(TACTICAL_MAP_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(first_bundle.display_name, "Synth Alpha");
        assert_eq!(first_bundle.centre, [1100.0, -300.0]);
        assert_eq!(first_meta.unreal_units_per_pixel, 48.0);
        assert_eq!(first_meta.north_offset_in_degrees_clockwise, 15.0);
        assert_eq!(first_bundle.fog_blobs, vec!["SYNTH_PWDA_0".to_string()]);
        assert_eq!(first_bundle.landmarks.len(), 2);
        assert_eq!(first_bundle.landmarks[0].kind, MapLandmarkKind::FastTravel);
        assert_eq!(first_bundle.landmarks[1].kind, MapLandmarkKind::Shop);
        assert_eq!(first_bundle.landmarks[1].location, [50.0, 40.0, 5.0]);
        assert!(
            first_bundle
                .virtual_assets
                .contains_key("SharedWillowTacMaps/SharedIcons.swf")
        );

        // Repeat call through unnormalized cooked dir + `.upk` suffix must hit cache identically.
        let second_bundle = extract_tactical_map_bundle(&unnormalized_cooked, "SynthMap_P.upk")
            .expect("second tactical map extract");
        assert_eq!(first_bundle, second_bundle);
        assert_eq!(TACTICAL_MAP_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);

        // Same-size in-place rewrite of persistent `.upk` invalidates immediately.
        std::fs::write(&persistent_path, &p_v2).expect("rewrite persistent v2");
        let (third_bundle, _) = extract_tactical_map_bundle_with_metadata(&dir.0, "SynthMap_P")
            .expect("third extract after persistent rewrite");
        assert_eq!(TACTICAL_MAP_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(third_bundle.display_name, "Synth Omega");
        assert_eq!(third_bundle.centre, [2100.0, -300.0]);

        // Same-size in-place rewrite of ONLY the streamed sub-level invalidates too.
        std::fs::write(&sublevel_path, &s_v2).expect("rewrite sublevel v2");
        let (fourth_bundle, _) = extract_tactical_map_bundle_with_metadata(&dir.0, "SynthMap_P")
            .expect("fourth extract after sublevel rewrite");
        assert_eq!(TACTICAL_MAP_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(fourth_bundle.landmarks[1].location, [95.0, 40.0, 5.0]);

        // Repeat call now hits with the updated sublevel state.
        let fifth_bundle =
            extract_tactical_map_bundle(&dir.0, "SynthMap_P").expect("fifth cached extract");
        assert_eq!(fourth_bundle, fifth_bundle);
        assert_eq!(TACTICAL_MAP_CACHE_HITS.load(AtomicOrdering::Relaxed), 2);

        clear_tactical_map_cache();
        assert_eq!(
            tactical_map_cache()
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            0
        );
    }

    #[test]
    fn synthetic_tactical_map_cache_preserves_strict_errors() {
        let _guard = global_cache_test_guard();
        clear_tactical_map_cache();

        let dir = ScratchDir::new("errors");
        let persistent_path = dir.0.join("SynthErr_P.upk");
        let sublevel_path = dir.0.join("SynthErr_Sub.upk");

        // 1. Missing persistent package fails cleanly without caching.
        let missing_err = extract_tactical_map_bundle(&dir.0, "SynthErr_P")
            .expect_err("missing map package must fail");
        assert_eq!(missing_err, TacticalMapError::Package(PackageError::Open));
        assert_eq!(
            tactical_map_cache()
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            0
        );

        // 2. Populate cache with valid persistent + sub-level packages.
        let valid_p = build_synthetic_persistent_map_bytes(
            "Valid Map",
            100.0,
            Some("SynthErr_Sub"),
            None,
        );
        let valid_s = build_synthetic_sublevel_map_bytes(25.0);
        std::fs::write(&persistent_path, &valid_p).expect("write valid persistent");
        std::fs::write(&sublevel_path, &valid_s).expect("write valid sublevel");
        let ok_bundle =
            extract_tactical_map_bundle(&dir.0, "SynthErr_P").expect("valid map must succeed");
        assert_eq!(ok_bundle.landmarks.len(), 2);

        // 3. Overwrite streamed sub-level with same-size corrupt bytes -> must fail strictly.
        let corrupt_sub = vec![0xBAu8; valid_s.len()];
        std::fs::write(&sublevel_path, &corrupt_sub).expect("write corrupt sublevel");
        let sub_err = extract_tactical_map_bundle(&dir.0, "SynthErr_P")
            .expect_err("corrupt streamed sub-level must fail strictly");
        assert!(
            matches!(sub_err, TacticalMapError::Package(_)),
            "expected Package error on corrupt sublevel, got {sub_err:?}"
        );

        // Restore valid sub-level, then overwrite persistent with same-size corrupt bytes.
        std::fs::write(&sublevel_path, &valid_s).expect("restore valid sublevel");
        let corrupt_p = vec![0xCDu8; valid_p.len()];
        std::fs::write(&persistent_path, &corrupt_p).expect("write corrupt persistent");
        let p_err = extract_tactical_map_bundle(&dir.0, "SynthErr_P")
            .expect_err("corrupt persistent package must fail strictly");
        assert!(
            matches!(p_err, TacticalMapError::Package(_)),
            "expected Package error on corrupt persistent, got {p_err:?}"
        );

        // 4. Unsupported volume transform (`DrawScale`) fails strictly and is never cached.
        let bad_vol = build_synthetic_persistent_map_bytes(
            "Bad Volume",
            100.0,
            None,
            Some("DrawScale"),
        );
        std::fs::write(&persistent_path, &bad_vol).expect("write unsupported volume map");
        let vol_err = extract_tactical_map_bundle(&dir.0, "SynthErr_P")
            .expect_err("unsupported DrawScale transform must fail strictly");
        assert!(
            matches!(
                vol_err,
                TacticalMapError::VolumeTransformUnsupported { ref property, .. }
                    if property == "DrawScale"
            ),
            "expected VolumeTransformUnsupported(DrawScale), got {vol_err:?}"
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 packages"]
    fn real_install_sanctuary_tactical_map() {
        let install_root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = install::cooked_or_join(&install_root).expect("resolve CookedPCConsole");
        assert!(
            cooked.is_dir(),
            "installed BL2 CookedPCConsole not found at {}",
            cooked.display()
        );

        let bundle = extract_tactical_map_bundle(&cooked, "Sanctuary_P")
            .expect("extract_tactical_map_bundle must succeed on Sanctuary_P");

        // Also confirm `.upk` suffix handling matches.
        let with_ext = extract_tactical_map_bundle(&cooked, "Sanctuary_P.upk")
            .expect("extract_tactical_map_bundle must accept .upk suffix");
        assert_eq!(bundle.map_name, with_ext.map_name);
        assert_eq!(bundle.centre, with_ext.centre);
        assert_eq!(bundle.fog_blobs.len(), with_ext.fog_blobs.len());
        assert_eq!(bundle.landmarks.len(), with_ext.landmarks.len());

        let mut kind_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for lm in &bundle.landmarks {
            *kind_counts.entry(lm.kind.as_str()).or_insert(0) += 1;
        }
        let map_swf = bundle
            .resolve_asset(&bundle.movie_url)
            .expect("movie_url must resolve in virtual_assets");
        let shared_count = bundle
            .virtual_assets
            .keys()
            .filter(|k| k.starts_with("SharedWillowTacMaps/"))
            .count();

        // Check that the converted map SWF contains an embedded DefineBitsLossless2 (tag 36) bitmap.
        let mut bits_tags = 0usize;
        let nbits = usize::from(map_swf[8] >> 3);
        let mut pos = 8 + (5 + 4 * nbits).div_ceil(8) + 4;
        while pos + 2 <= map_swf.len() {
            let word = u16::from_le_bytes([map_swf[pos], map_swf[pos + 1]]);
            pos += 2;
            let code = word >> 6;
            let mut len = usize::from(word & 0x3F);
            if len == 0x3F {
                assert!(pos + 4 <= map_swf.len(), "truncated long tag length in map SWF");
                len = u32::from_le_bytes([
                    map_swf[pos],
                    map_swf[pos + 1],
                    map_swf[pos + 2],
                    map_swf[pos + 3],
                ]) as usize;
                pos += 4;
            }
            assert!(
                pos.checked_add(len).is_some_and(|end| end <= map_swf.len()),
                "truncated tag body in map SWF"
            );
            pos += len;
            if code == 36 || code == 20 || code == 21 || code == 35 {
                bits_tags += 1;
            }
            if code == 0 {
                break;
            }
        }

        // Counts and numeric metadata only (AGENTS.md rule 1: no game prose or asset payloads).
        println!(
            "Sanctuary TacticalMapBundle census: map_swf_bytes={}, bits_tags={}, shared_swfs={}, virtual_assets={}, centre=[{}, {}], fog_blobs={}, landmarks={}, by_kind={:?}",
            map_swf.len(),
            bits_tags,
            shared_count,
            bundle.virtual_assets.len(),
            bundle.centre[0],
            bundle.centre[1],
            bundle.fog_blobs.len(),
            bundle.landmarks.len(),
            kind_counts,
        );

        assert!(bundle.centre[0].is_finite() && bundle.centre[1].is_finite());
        assert!(!bundle.display_name.is_empty());
        assert!(!bundle.fog_blobs.is_empty(), "expected at least one fog blob");
        assert!(!bundle.landmarks.is_empty(), "expected at least one landmark");
        assert!(shared_count > 0, "expected SharedWillowTacMaps SWF(s)");
        assert!(bits_tags > 0, "expected embedded DefineBits* tag in converted tactical map SWF");

        for (key, bytes) in &bundle.virtual_assets {
            assert!(bytes.len() >= 8, "SWF entry {key} too short");
            assert_eq!(&bytes[0..3], b"FWS", "SWF entry {key} must be uncompressed FWS");
            let declared = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
            assert_eq!(declared, bytes.len(), "SWF length mismatch for {key}");
        }

        // Verify every ImportAssets URL in the map SWF resolves inside `virtual_assets`.
        for url in crate::swf_movie::list_swf_import_urls(map_swf).expect("list_swf_import_urls") {
            assert!(
                bundle.resolve_asset(&url).is_some(),
                "tactical map ImportAssets URL did not resolve in virtual_assets"
            );
        }
    }
}
