//! Owner: lane P2-ANIMSEQ-AND-3D-PHASELOCK (Track P Wave 1). Pure-Rust native `.upk` `AnimSequence` and `AnimSet`
//! compressed-track decoder for version 832/46 Borderlands 2 packages.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision: `docs/decisions/2026-12/2026-12-08-07-native-animseq-and-3d-phaselock.md`.
//!
//! **Status: Fitted, UNVERIFIED in the running game** (AGENTS.md rules 4 & 7). The binary layout, enum numbering,
//! alignment rules, and Gearbox `ACF_PolarEncoded32` / `ACF_PolarEncoded48` bit encodings were recovered from cooked
//! installed packages (`Engine.upk`, `GD_Siren_Streaming_SF.upk`, `Startup.upk`, `Sanctuary_Dynamic.upk`) and verified
//! with structural oracles (exact byte exhaustion across all exports, finite unit quaternions, and frame-by-frame
//! comparison against `Char_Siren.Hands_Siren`'s native `RefSkeleton` and local ActorX exports).
//!
//! **Export binary layout after tagged properties (offset 4):**
//! 1. `RawAnimationData` count (`i32`; `0` in cooked packages; if positive and `CompressedByteStream` is empty,
//!    reads `count` `FRawAnimSequenceTrack` entries of `TArray<FVector> PosKeys` + `TArray<FQuat> RotKeys`).
//! 2. `CompressedByteStream` byte count (`i32`), followed by exactly that many bytes, ending at the export's last byte.
//!
//! **Output convention:** Every decoded [`AnimSequence`] outputs frame-major [`RawKey`]s in the exact convention
//! [`AnimSet::bind`] expects: game-frame translations (`[x, y, z]` in uu) and unit quaternions (`[x, y, z, w]`) stored
//! directly for track 0 (root) and conjugated for non-root tracks (`track > 0`), so [`AnimSet::bind`] produces
//! [`crate::skeletal::BoneTransform`] rotations (`p_parent = q p q* + t`) matching [`crate::skeletal_lods::lod0_to_skeletal_mesh`].

use std::fmt;
use std::path::Path;

use ow_core::install;
use ow_core::num::{acos_f64, cos_f64, sin_f64, sqrt_f64};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropError, PropValue};
use ow_package::reader::{ReadError, Reader};

use crate::animation::{AnimSequence, AnimSet, RawKey};
use crate::skeletal::conjugate;

/// Standard UE3 property stream byte offset for `AnimSet` and `AnimSequence` exports.
pub const ANIM_PROPERTY_OFFSET: usize = 4;

/// Maximum track count accepted for a single `AnimSet` / `AnimSequence`.
pub const MAX_ANIM_TRACKS: usize = 4096;

/// Maximum frame count accepted for a single `AnimSequence`.
pub const MAX_ANIM_FRAMES: usize = 100_000;

/// Maximum total decoded keys (`frame_count * track_count`) accepted for a single `AnimSequence` (~56 MiB).
pub const MAX_TOTAL_ANIM_KEYS: usize = 2_000_000;

/// Maximum sequence entries accepted for a single `AnimSet`.
pub const MAX_ANIM_SET_SEQUENCES: usize = 4_096;

/// Maximum cumulative decoded keys across all sequences in a single `AnimSet` (~224 MiB).
pub const MAX_ANIM_SET_TOTAL_KEYS: usize = 8_000_000;

/// Maximum compressed byte stream size accepted for a single `AnimSequence` (64 MiB).
pub const MAX_COMPRESSED_STREAM_BYTES: usize = 64 * 1024 * 1024;

/// Package holding Maya's first-person arms mesh and hands `AnimSet`s.
pub const SIREN_STREAMING_PACKAGE: &str = "GD_Siren_Streaming_SF.upk";

/// First-person hands `AnimSet` object paths inside [`SIREN_STREAMING_PACKAGE`] for `AnimTree_PlayerHands`,
/// ordered with the three base hands sets first, followed by starter and weapon-family hands sets.
/// (**UNVERIFIED** in the running game; matches `AnimTree_PlayerHands` and `GD_Siren_Streaming_SF.upk`.)
pub const SIREN_HANDS_ANIM_SETS: [&str; 9] = [
    "Anim_1st_Person.1st_Person_Unarmed",
    "Anim_Siren.Siren_1st",
    "Anim_1st_Person.1st_Person_Generic",
    "Anim_1st_Person.1st_Person_Pistol",
    "Anim_1st_Person.1st_Person_AssaultRifle",
    "Anim_1st_Person.1st_Person_Shotgun",
    "Anim_1st_Person.1st_Person_SMG",
    "Anim_1st_Person.1st_Person_SniperRifle",
    "Anim_1st_Person.1st_Person_RocketLauncher",
];

/// Angle scale for Gearbox's `ACF_PolarEncoded32` / `ACF_PolarEncoded48` octant polar grid
/// (`PI/2 + 0.001`; fitted to `1.47e-6` / `2e-8` against cooked BL2 packages, **UNVERIFIED** in game).
const POLAR_HALF_PI: f64 = std::f64::consts::FRAC_PI_2 + 0.001;

/// `AnimSequence.AnimationKeyFormat` (recovered from `Engine.upk`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEncodingFormat {
    ConstantKeyLerp = 0,
    VariableKeyLerp = 1,
    PerTrackCompression = 2,
}

impl KeyEncodingFormat {
    fn from_enum_name(name: &str) -> Option<Self> {
        match name {
            "AKF_ConstantKeyLerp" => Some(Self::ConstantKeyLerp),
            "AKF_VariableKeyLerp" => Some(Self::VariableKeyLerp),
            "AKF_PerTrackCompression" => Some(Self::PerTrackCompression),
            _ => None,
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::ConstantKeyLerp),
            1 => Some(Self::VariableKeyLerp),
            2 => Some(Self::PerTrackCompression),
            _ => None,
        }
    }
}

/// `AnimSequence.AnimationCompressionFormat` (recovered from `Engine.upk`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionFormat {
    None = 0,
    Float96NoW = 1,
    Fixed48NoW = 2,
    IntervalFixed32NoW = 3,
    Fixed32NoW = 4,
    Float32NoW = 5,
    Delta40NoW = 6,
    Delta48NoW = 7,
    Identity = 8,
    PolarEncoded32 = 9,
    PolarEncoded48 = 10,
}

impl CompressionFormat {
    fn from_enum_name(name: &str) -> Option<Self> {
        match name {
            "ACF_None" => Some(Self::None),
            "ACF_Float96NoW" => Some(Self::Float96NoW),
            "ACF_Fixed48NoW" => Some(Self::Fixed48NoW),
            "ACF_IntervalFixed32NoW" => Some(Self::IntervalFixed32NoW),
            "ACF_Fixed32NoW" => Some(Self::Fixed32NoW),
            "ACF_Float32NoW" => Some(Self::Float32NoW),
            "ACF_Delta40NoW" => Some(Self::Delta40NoW),
            "ACF_Delta48NoW" => Some(Self::Delta48NoW),
            "ACF_Identity" => Some(Self::Identity),
            "ACF_PolarEncoded32" => Some(Self::PolarEncoded32),
            "ACF_PolarEncoded48" => Some(Self::PolarEncoded48),
            _ => None,
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::None),
            1 => Some(Self::Float96NoW),
            2 => Some(Self::Fixed48NoW),
            3 => Some(Self::IntervalFixed32NoW),
            4 => Some(Self::Fixed32NoW),
            5 => Some(Self::Float32NoW),
            6 => Some(Self::Delta40NoW),
            7 => Some(Self::Delta48NoW),
            8 => Some(Self::Identity),
            9 => Some(Self::PolarEncoded32),
            10 => Some(Self::PolarEncoded48),
            _ => None,
        }
    }
}

/// Errors produced while decoding native `.upk` `AnimSet` and `AnimSequence` exports.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnimSeqError {
    Package(PackageError),
    Props(PropError),
    Read(ReadError),
    /// The export index is 0 or exceeds `pkg.exports.len()`.
    InvalidExportIndex(usize),
    /// The export's class is not what the loader expected.
    WrongClass {
        expected: &'static str,
        found: String,
    },
    /// An `AnimSet` path was not found in the package.
    AnimSetNotFound(String),
    /// Required package file could not be resolved under `cooked`.
    PackageNotFound {
        package: String,
        message: String,
    },
    /// A required tagged property is missing or has an unexpected type.
    MissingProperty(&'static str),
    /// `NumFrames`, `SequenceLength`, `RateScale`, or track count is invalid or out of bounds.
    InvalidMetadata(String),
    /// Unknown or unsupported key encoding / compression format.
    UnsupportedFormat(String),
    /// `CompressedTrackOffsets` length or entries do not match `track_bones` and `KeyEncodingFormat`.
    InvalidTrackOffsets(String),
    /// Compressed stream or raw track data is truncated or overflows bounds.
    TruncatedStream {
        context: &'static str,
        needed: usize,
        available: usize,
    },
    /// Export payload has unexpected trailing bytes after `CompressedByteStream`, or the stream was not consumed.
    TrailingBytes {
        context: &'static str,
        leftover: usize,
    },
    /// A decoded translation, quaternion, or key time is non-finite or malformed.
    MalformedTrackData {
        track: usize,
        reason: String,
    },
}

impl fmt::Display for AnimSeqError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnimSeqError::Package(e) => write!(f, "package error: {e}"),
            AnimSeqError::Props(e) => write!(f, "property error: {e}"),
            AnimSeqError::Read(e) => write!(f, "read error: {e}"),
            AnimSeqError::InvalidExportIndex(i) => write!(f, "invalid 1-based export index {i}"),
            AnimSeqError::WrongClass { expected, found } => {
                write!(f, "expected {expected} export, found {found}")
            }
            AnimSeqError::AnimSetNotFound(path) => write!(f, "AnimSet export not found: {path}"),
            AnimSeqError::PackageNotFound { package, message } => {
                write!(f, "package {package} not found: {message}")
            }
            AnimSeqError::MissingProperty(name) => write!(f, "missing or invalid property {name}"),
            AnimSeqError::InvalidMetadata(msg) => write!(f, "invalid AnimSequence metadata: {msg}"),
            AnimSeqError::UnsupportedFormat(msg) => {
                write!(f, "unsupported animation compression format: {msg}")
            }
            AnimSeqError::InvalidTrackOffsets(msg) => {
                write!(f, "invalid CompressedTrackOffsets: {msg}")
            }
            AnimSeqError::TruncatedStream {
                context,
                needed,
                available,
            } => write!(
                f,
                "truncated animation stream in {context}: needed {needed} bytes, {available} available"
            ),
            AnimSeqError::TrailingBytes { context, leftover } => {
                write!(f, "{leftover} unconsumed bytes after {context}")
            }
            AnimSeqError::MalformedTrackData { track, reason } => {
                write!(f, "malformed track {track}: {reason}")
            }
        }
    }
}

impl std::error::Error for AnimSeqError {}

impl From<PackageError> for AnimSeqError {
    fn from(e: PackageError) -> Self {
        AnimSeqError::Package(e)
    }
}

impl From<PropError> for AnimSeqError {
    fn from(e: PropError) -> Self {
        AnimSeqError::Props(e)
    }
}

impl From<ReadError> for AnimSeqError {
    fn from(e: ReadError) -> Self {
        AnimSeqError::Read(e)
    }
}

/// Array typer for `AnimSet` and `AnimSequence` tagged properties.
struct AnimArrayTyper;

impl ArrayTyper for AnimArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        match property {
            "TrackBoneNames"
            | "UseTranslationBoneNames"
            | "ForceMeshTranslationBoneNames" => Some(ElementType::Name),
            "Sequences" | "MetaData" => Some(ElementType::Object),
            "CompressedTrackOffsets" => Some(ElementType::Int),
            "CompressedByteStream" => Some(ElementType::Byte),
            "Notifies" => Some(ElementType::Struct("AnimNotifyEvent".into())),
            _ => None,
        }
    }
}

fn export_class_name(pkg: &Package, export_ref: i32) -> Result<String, AnimSeqError> {
    let entry = pkg.object(export_ref)?;
    if entry.class == 0 {
        return Ok("Class".to_string());
    }
    Ok(pkg.object(entry.class)?.name.clone())
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropEntry> {
    entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
}

fn parse_key_encoding(entries: &[PropEntry]) -> Result<KeyEncodingFormat, AnimSeqError> {
    match find_prop(entries, "KeyEncodingFormat") {
        None => Ok(KeyEncodingFormat::ConstantKeyLerp),
        Some(e) => match &e.value {
            PropValue::Enum(s) => KeyEncodingFormat::from_enum_name(s)
                .ok_or_else(|| AnimSeqError::UnsupportedFormat(format!("KeyEncodingFormat={s}"))),
            PropValue::Byte(b) => KeyEncodingFormat::from_u8(*b)
                .ok_or_else(|| AnimSeqError::UnsupportedFormat(format!("KeyEncodingFormat={b}"))),
            _ => Err(AnimSeqError::MissingProperty("KeyEncodingFormat")),
        },
    }
}

fn parse_compression_format(
    entries: &[PropEntry],
    prop: &'static str,
) -> Result<CompressionFormat, AnimSeqError> {
    match find_prop(entries, prop) {
        None => Ok(CompressionFormat::None),
        Some(e) => match &e.value {
            PropValue::Enum(s) => CompressionFormat::from_enum_name(s)
                .ok_or_else(|| AnimSeqError::UnsupportedFormat(format!("{prop}={s}"))),
            PropValue::Byte(b) => CompressionFormat::from_u8(*b)
                .ok_or_else(|| AnimSeqError::UnsupportedFormat(format!("{prop}={b}"))),
            _ => Err(AnimSeqError::MissingProperty(prop)),
        },
    }
}

/// Decodes one `AnimSequence` export (1-based `export_idx` matching [`Package::object`] and [`Package::find_export`])
/// directly from `pkg` into [`AnimSequence`], with `track_bones` supplying the parent `AnimSet`'s track count.
///
/// The returned `keys` are frame-major (`frame_count * track_bones.len()`) in [`AnimSet::bind`]'s convention
/// (game-frame translations; root rotation direct, non-root rotations conjugated).
pub fn decode_anim_sequence(
    pkg: &Package,
    export_idx: usize,
    track_bones: &[String],
) -> Result<AnimSequence, AnimSeqError> {
    if export_idx == 0 || export_idx > pkg.exports.len() {
        return Err(AnimSeqError::InvalidExportIndex(export_idx));
    }
    if track_bones.is_empty() || track_bones.len() > MAX_ANIM_TRACKS {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "track_bones length {} out of range 1..={MAX_ANIM_TRACKS}",
            track_bones.len()
        )));
    }
    let export_ref = i32::try_from(export_idx)
        .map_err(|_| AnimSeqError::InvalidExportIndex(export_idx))?;
    let cls = export_class_name(pkg, export_ref)?;
    if cls != "AnimSequence" {
        return Err(AnimSeqError::WrongClass {
            expected: "AnimSequence",
            found: cls,
        });
    }

    let obj = pkg.object(export_ref)?;
    let obj_start = usize::try_from(obj.offset)
        .map_err(|_| AnimSeqError::InvalidMetadata("negative export offset".into()))?;
    let obj_size = usize::try_from(obj.size)
        .map_err(|_| AnimSeqError::InvalidMetadata("negative export size".into()))?;
    let obj_end = obj_start
        .checked_add(obj_size)
        .filter(|&end| end <= pkg.data.len())
        .ok_or_else(|| AnimSeqError::InvalidMetadata("export payload exceeds package".into()))?;

    let walked = props::read_tagged(pkg, export_ref, ANIM_PROPERTY_OFFSET, &AnimArrayTyper)?;

    let name = match find_prop(&walked.entries, "SequenceName") {
        Some(PropEntry {
            value: PropValue::Name(s),
            ..
        }) if !s.is_empty() => s.clone(),
        _ => obj.name.clone(),
    };

    let num_frames_i32 = match find_prop(&walked.entries, "NumFrames") {
        Some(PropEntry {
            value: PropValue::Int(n),
            ..
        }) => *n,
        _ => return Err(AnimSeqError::MissingProperty("NumFrames")),
    };
    let frame_count = usize::try_from(num_frames_i32)
        .ok()
        .filter(|&n| n > 0 && n <= MAX_ANIM_FRAMES)
        .ok_or_else(|| {
            AnimSeqError::InvalidMetadata(format!(
                "NumFrames {num_frames_i32} out of range 1..={MAX_ANIM_FRAMES}"
            ))
        })?;

    let sequence_length = match find_prop(&walked.entries, "SequenceLength") {
        Some(PropEntry {
            value: PropValue::Float(v),
            ..
        }) if v.is_finite() && *v > 0.0 => *v,
        Some(PropEntry {
            value: PropValue::Float(v),
            ..
        }) => {
            return Err(AnimSeqError::InvalidMetadata(format!(
                "SequenceLength {v} must be finite and positive"
            )));
        }
        _ => return Err(AnimSeqError::MissingProperty("SequenceLength")),
    };

    let rate_scale = match find_prop(&walked.entries, "RateScale") {
        None => 1.0f32,
        Some(PropEntry {
            value: PropValue::Float(v),
            ..
        }) if v.is_finite() && *v > 0.0 => *v,
        Some(PropEntry {
            value: PropValue::Float(v),
            ..
        }) => {
            return Err(AnimSeqError::InvalidMetadata(format!(
                "RateScale {v} must be finite and positive"
            )));
        }
        _ => return Err(AnimSeqError::MissingProperty("RateScale")),
    };

    let frame_rate = (f64::from(frame_count as u32) / f64::from(sequence_length)
        * f64::from(rate_scale)) as f32;
    if !frame_rate.is_finite() || frame_rate <= 0.0 {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "computed frame_rate {frame_rate} is not finite and positive"
        )));
    }

    let key_encoding = parse_key_encoding(&walked.entries)?;
    let trans_format = parse_compression_format(&walked.entries, "TranslationCompressionFormat")?;
    let rot_format = parse_compression_format(&walked.entries, "RotationCompressionFormat")?;

    let mut offsets: Vec<i32> = Vec::new();
    if let Some(entry) = find_prop(&walked.entries, "CompressedTrackOffsets") {
        let PropValue::Array(items) = &entry.value else {
            return Err(AnimSeqError::InvalidTrackOffsets(
                "CompressedTrackOffsets is not an array".into(),
            ));
        };
        offsets.reserve(items.len());
        for item in items {
            let PropValue::Int(v) = *item else {
                return Err(AnimSeqError::InvalidTrackOffsets(
                    "CompressedTrackOffsets element is not IntProperty".into(),
                ));
            };
            offsets.push(v);
        }
    }

    let tail_start = obj_start
        .checked_add(walked.end)
        .filter(|&p| p <= obj_end)
        .ok_or_else(|| AnimSeqError::InvalidMetadata("tagged properties exceed export".into()))?;
    let mut r = Reader::new(&pkg.data);
    r.set_pos(tail_start);
    r.set_limit(obj_end);

    // 1. RawAnimationData: TArray<FRawAnimSequenceTrack>
    let raw_count_i32 = r.i32()?;
    let raw_count = usize::try_from(raw_count_i32).map_err(|_| {
        AnimSeqError::InvalidMetadata(format!("negative RawAnimationData count {raw_count_i32}"))
    })?;
    if raw_count > MAX_ANIM_TRACKS {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "RawAnimationData count {raw_count} exceeds {MAX_ANIM_TRACKS}"
        )));
    }
    let mut raw_tracks: Vec<(Vec<[f32; 3]>, Vec<[f32; 4]>)> = Vec::with_capacity(raw_count);
    for t in 0..raw_count {
        let pos_count = read_bounded_count(&mut r, MAX_ANIM_FRAMES, "RawAnimationData.PosKeys")?;
        let pos_bytes = pos_count.checked_mul(12).ok_or_else(|| {
            AnimSeqError::InvalidMetadata("RawAnimationData.PosKeys byte size overflow".into())
        })?;
        let avail_pos = obj_end.saturating_sub(r.pos());
        if pos_bytes > avail_pos {
            return Err(AnimSeqError::TruncatedStream {
                context: "RawAnimationData.PosKeys",
                needed: pos_bytes,
                available: avail_pos,
            });
        }
        let mut pos_keys = Vec::with_capacity(pos_count);
        for _ in 0..pos_count {
            let v = [read_f32(&mut r)?, read_f32(&mut r)?, read_f32(&mut r)?];
            if !all_finite_3(v) {
                return Err(AnimSeqError::MalformedTrackData {
                    track: t,
                    reason: "non-finite raw translation".into(),
                });
            }
            pos_keys.push(v);
        }
        let rot_count = read_bounded_count(&mut r, MAX_ANIM_FRAMES, "RawAnimationData.RotKeys")?;
        let rot_bytes = rot_count.checked_mul(16).ok_or_else(|| {
            AnimSeqError::InvalidMetadata("RawAnimationData.RotKeys byte size overflow".into())
        })?;
        let avail_rot = obj_end.saturating_sub(r.pos());
        if rot_bytes > avail_rot {
            return Err(AnimSeqError::TruncatedStream {
                context: "RawAnimationData.RotKeys",
                needed: rot_bytes,
                available: avail_rot,
            });
        }
        let mut rot_keys = Vec::with_capacity(rot_count);
        for _ in 0..rot_count {
            let q = [
                read_f32(&mut r)?,
                read_f32(&mut r)?,
                read_f32(&mut r)?,
                read_f32(&mut r)?,
            ];
            let unit = normalize_quat_f32(q).ok_or_else(|| AnimSeqError::MalformedTrackData {
                track: t,
                reason: "non-finite or zero raw rotation".into(),
            })?;
            rot_keys.push(unit);
        }
        raw_tracks.push((pos_keys, rot_keys));
    }

    // 2. CompressedByteStream: TArray<BYTE>
    let stream_len_i32 = r.i32()?;
    let stream_len = usize::try_from(stream_len_i32).map_err(|_| {
        AnimSeqError::InvalidMetadata(format!(
            "negative CompressedByteStream length {stream_len_i32}"
        ))
    })?;
    if stream_len > MAX_COMPRESSED_STREAM_BYTES {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "CompressedByteStream length {stream_len} exceeds {MAX_COMPRESSED_STREAM_BYTES}"
        )));
    }
    let stream_start = r.pos();
    let stream_end = stream_start.checked_add(stream_len).ok_or_else(|| {
        AnimSeqError::TruncatedStream {
            context: "CompressedByteStream",
            needed: stream_len,
            available: obj_end.saturating_sub(stream_start),
        }
    })?;
    if stream_end > obj_end {
        return Err(AnimSeqError::TruncatedStream {
            context: "CompressedByteStream",
            needed: stream_len,
            available: obj_end.saturating_sub(stream_start),
        });
    }
    if stream_end != obj_end {
        return Err(AnimSeqError::TrailingBytes {
            context: "CompressedByteStream",
            leftover: obj_end - stream_end,
        });
    }
    let stream = &pkg.data[stream_start..stream_end];

    let track_count = track_bones.len();
    let total_keys = frame_count.checked_mul(track_count).ok_or_else(|| {
        AnimSeqError::InvalidMetadata("frame_count * track_count overflow".into())
    })?;
    if total_keys > MAX_TOTAL_ANIM_KEYS {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "total key count {total_keys} ({frame_count} frames x {track_count} tracks) exceeds {MAX_TOTAL_ANIM_KEYS}"
        )));
    }
    let mut keys = vec![
        RawKey {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        };
        total_keys
    ];

    if stream.is_empty() && !raw_tracks.is_empty() {
        if raw_tracks.len() != track_count {
            return Err(AnimSeqError::InvalidMetadata(format!(
                "RawAnimationData track count {} != track_bones count {track_count}",
                raw_tracks.len()
            )));
        }
        for (track, (pos_keys, rot_keys)) in raw_tracks.iter().enumerate() {
            let resampled_pos = resample_translations(pos_keys, None, frame_count, track)?;
            let resampled_rot = resample_rotations(rot_keys, None, frame_count, track)?;
            write_track_keys(&mut keys, track, track_count, frame_count, &resampled_pos, &resampled_rot);
        }
    } else if !offsets.is_empty() {
        decode_compressed_tracks(
            stream,
            &offsets,
            key_encoding,
            trans_format,
            rot_format,
            track_count,
            frame_count,
            &mut keys,
        )?;
    } else if !stream.is_empty() {
        return Err(AnimSeqError::InvalidTrackOffsets(
            "non-empty CompressedByteStream with empty CompressedTrackOffsets".into(),
        ));
    }

    Ok(AnimSequence {
        name,
        group: "None".to_string(),
        frame_rate,
        frame_count,
        track_time: frame_count as f32,
        keys,
    })
}

/// Loads an `AnimSet` export at `anim_set_path` from `pkg`, decoding every referenced `AnimSequence` export.
pub fn load_anim_set(pkg: &Package, anim_set_path: &str) -> Result<AnimSet, AnimSeqError> {
    let export_ref = pkg
        .find_export(anim_set_path)?
        .ok_or_else(|| AnimSeqError::AnimSetNotFound(anim_set_path.to_string()))?;
    let cls = export_class_name(pkg, export_ref)?;
    if cls != "AnimSet" {
        return Err(AnimSeqError::WrongClass {
            expected: "AnimSet",
            found: cls,
        });
    }

    let walked = props::read_tagged(pkg, export_ref, ANIM_PROPERTY_OFFSET, &AnimArrayTyper)?;
    let mut track_bones = Vec::new();
    match find_prop(&walked.entries, "TrackBoneNames") {
        Some(PropEntry {
            value: PropValue::Array(items),
            ..
        }) => {
            if items.is_empty() || items.len() > MAX_ANIM_TRACKS {
                return Err(AnimSeqError::InvalidMetadata(format!(
                    "TrackBoneNames length {} out of range",
                    items.len()
                )));
            }
            track_bones.reserve(items.len());
            for item in items {
                let PropValue::Name(bone) = item else {
                    return Err(AnimSeqError::MissingProperty("TrackBoneNames"));
                };
                track_bones.push(bone.clone());
            }
        }
        _ => return Err(AnimSeqError::MissingProperty("TrackBoneNames")),
    }

    let mut seq_refs = Vec::new();
    if let Some(PropEntry {
        value: PropValue::Array(items),
        ..
    }) = find_prop(&walked.entries, "Sequences")
    {
        if items.len() > MAX_ANIM_SET_SEQUENCES {
            return Err(AnimSeqError::InvalidMetadata(format!(
                "AnimSet Sequences count {} exceeds {MAX_ANIM_SET_SEQUENCES}",
                items.len()
            )));
        }
        seq_refs.reserve(items.len());
        for item in items {
            let PropValue::Object(obj_ref) = *item else {
                return Err(AnimSeqError::MissingProperty("Sequences"));
            };
            if obj_ref > 0 {
                seq_refs.push(obj_ref as usize);
            }
        }
    }

    let mut sequences = Vec::with_capacity(seq_refs.len());
    let mut cumulative_keys: usize = 0;
    for seq_export_idx in seq_refs {
        let seq = decode_anim_sequence(pkg, seq_export_idx, &track_bones)?;
        cumulative_keys = cumulative_keys.saturating_add(seq.keys.len());
        if cumulative_keys > MAX_ANIM_SET_TOTAL_KEYS {
            return Err(AnimSeqError::InvalidMetadata(format!(
                "AnimSet cumulative key count {cumulative_keys} exceeds {MAX_ANIM_SET_TOTAL_KEYS}"
            )));
        }
        sequences.push(seq);
    }

    Ok(AnimSet {
        version: 0,
        track_bones,
        sequences,
        ignored_chunks: Vec::new(),
    })
}

/// Loads Maya's first-person hands `AnimSet`s and starter/weapon-family hands `AnimSet`s from `cooked`
/// (`GD_Siren_Streaming_SF.upk`) for `AnimTree_PlayerHands` (idle, fire, reload, equip, and `Phase_Lock_Lift`).
///
/// Returns `(anim_set_path, AnimSet)` pairs in [`SIREN_HANDS_ANIM_SETS`] order.
pub fn load_siren_hands_anim_sets(cooked: &Path) -> Result<Vec<(String, AnimSet)>, AnimSeqError> {
    let pkg_path = install::resolve_or_join(cooked, SIREN_STREAMING_PACKAGE).map_err(|e| {
        AnimSeqError::PackageNotFound {
            package: SIREN_STREAMING_PACKAGE.to_string(),
            message: e.to_string(),
        }
    })?;
    let pkg = Package::load(&pkg_path)?;
    let mut out = Vec::with_capacity(SIREN_HANDS_ANIM_SETS.len());
    for &set_path in &SIREN_HANDS_ANIM_SETS {
        let set = load_anim_set(&pkg, set_path)?;
        out.push((set_path.to_string(), set));
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn decode_compressed_tracks(
    stream: &[u8],
    offsets: &[i32],
    key_encoding: KeyEncodingFormat,
    trans_format: CompressionFormat,
    rot_format: CompressionFormat,
    track_count: usize,
    frame_count: usize,
    out_keys: &mut [RawKey],
) -> Result<(), AnimSeqError> {
    let mut max_consumed = 0usize;

    match key_encoding {
        KeyEncodingFormat::ConstantKeyLerp | KeyEncodingFormat::VariableKeyLerp => {
            let expected = track_count.checked_mul(4).ok_or_else(|| {
                AnimSeqError::InvalidTrackOffsets("track_count * 4 overflow".into())
            })?;
            if offsets.len() != expected {
                return Err(AnimSeqError::InvalidTrackOffsets(format!(
                    "expected {expected} entries for {track_count} tracks ({key_encoding:?}), found {}",
                    offsets.len()
                )));
            }
            let has_time_table = key_encoding == KeyEncodingFormat::VariableKeyLerp;
            for track in 0..track_count {
                let trans_off = offsets[track * 4];
                let num_trans = offsets[track * 4 + 1];
                let rot_off = offsets[track * 4 + 2];
                let num_rot = offsets[track * 4 + 3];

                let (pos_keys, pos_times, pos_end) = decode_uniform_translation_track(
                    stream,
                    trans_off,
                    num_trans,
                    trans_format,
                    has_time_table,
                    frame_count,
                    track,
                )?;
                max_consumed = max_consumed.max(pos_end);

                let (rot_keys, rot_times, rot_end) = decode_uniform_rotation_track(
                    stream,
                    rot_off,
                    num_rot,
                    rot_format,
                    has_time_table,
                    frame_count,
                    track,
                )?;
                max_consumed = max_consumed.max(rot_end);

                let resampled_pos =
                    resample_translations(&pos_keys, pos_times.as_deref(), frame_count, track)?;
                let resampled_rot =
                    resample_rotations(&rot_keys, rot_times.as_deref(), frame_count, track)?;
                write_track_keys(
                    out_keys,
                    track,
                    track_count,
                    frame_count,
                    &resampled_pos,
                    &resampled_rot,
                );
            }
        }
        KeyEncodingFormat::PerTrackCompression => {
            let expected = track_count.checked_mul(2).ok_or_else(|| {
                AnimSeqError::InvalidTrackOffsets("track_count * 2 overflow".into())
            })?;
            if offsets.len() != expected {
                return Err(AnimSeqError::InvalidTrackOffsets(format!(
                    "expected {expected} entries for {track_count} tracks (PerTrackCompression), found {}",
                    offsets.len()
                )));
            }
            for track in 0..track_count {
                let trans_off = offsets[track * 2];
                let rot_off = offsets[track * 2 + 1];

                let (pos_keys, pos_times, pos_end) =
                    decode_per_track_translation(stream, trans_off, frame_count, track)?;
                max_consumed = max_consumed.max(pos_end);

                let (rot_keys, rot_times, rot_end) =
                    decode_per_track_rotation(stream, rot_off, frame_count, track)?;
                max_consumed = max_consumed.max(rot_end);

                let resampled_pos =
                    resample_translations(&pos_keys, pos_times.as_deref(), frame_count, track)?;
                let resampled_rot =
                    resample_rotations(&rot_keys, rot_times.as_deref(), frame_count, track)?;
                write_track_keys(
                    out_keys,
                    track,
                    track_count,
                    frame_count,
                    &resampled_pos,
                    &resampled_rot,
                );
            }
        }
    }

    if max_consumed != stream.len() {
        return Err(AnimSeqError::TrailingBytes {
            context: "CompressedByteStream tracks",
            leftover: stream.len().saturating_sub(max_consumed),
        });
    }
    Ok(())
}

fn write_track_keys(
    out_keys: &mut [RawKey],
    track: usize,
    track_count: usize,
    frame_count: usize,
    pos: &[[f32; 3]],
    rot: &[[f32; 4]],
) {
    for frame in 0..frame_count {
        // AnimSet::bind keeps track 0 (root) as-is and conjugates every non-root bone (track > 0).
        let stored_rot = if track == 0 {
            rot[frame]
        } else {
            conjugate(rot[frame])
        };
        out_keys[frame * track_count + track] = RawKey {
            translation: pos[frame],
            rotation: stored_rot,
        };
    }
}

fn align4(offset: usize) -> Result<usize, AnimSeqError> {
    offset
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or_else(|| AnimSeqError::InvalidMetadata("offset alignment overflow".into()))
}

fn checked_slice<'a>(
    stream: &'a [u8],
    offset: usize,
    len: usize,
    context: &'static str,
) -> Result<&'a [u8], AnimSeqError> {
    let end = offset.checked_add(len).ok_or(AnimSeqError::TruncatedStream {
        context,
        needed: len,
        available: stream.len().saturating_sub(offset),
    })?;
    if end > stream.len() {
        return Err(AnimSeqError::TruncatedStream {
            context,
            needed: len,
            available: stream.len().saturating_sub(offset),
        });
    }
    Ok(&stream[offset..end])
}

fn read_u32_le(stream: &[u8], offset: usize, context: &'static str) -> Result<u32, AnimSeqError> {
    let b = checked_slice(stream, offset, 4, context)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u16_le(stream: &[u8], offset: usize, context: &'static str) -> Result<u16, AnimSeqError> {
    let b = checked_slice(stream, offset, 2, context)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn read_f32_le(stream: &[u8], offset: usize, context: &'static str) -> Result<f32, AnimSeqError> {
    let v = f32::from_bits(read_u32_le(stream, offset, context)?);
    if !v.is_finite() {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "non-finite float in {context}"
        )));
    }
    Ok(v)
}

fn read_f32(r: &mut Reader<'_>) -> Result<f32, AnimSeqError> {
    let v = f32::from_bits(r.u32()?);
    if !v.is_finite() {
        return Err(AnimSeqError::InvalidMetadata("non-finite float".into()));
    }
    Ok(v)
}

fn read_bounded_count(
    r: &mut Reader<'_>,
    max: usize,
    context: &'static str,
) -> Result<usize, AnimSeqError> {
    let raw = r.i32()?;
    usize::try_from(raw)
        .ok()
        .filter(|&n| n <= max)
        .ok_or_else(|| AnimSeqError::InvalidMetadata(format!("{context} count {raw} out of range")))
}

fn decode_time_table(
    stream: &[u8],
    start: usize,
    num_keys: usize,
    frame_count: usize,
    track: usize,
) -> Result<(Vec<u16>, usize), AnimSeqError> {
    let aligned = align4(start)?;
    let use_u16 = frame_count > 255;
    let byte_len = num_keys
        .checked_mul(if use_u16 { 2 } else { 1 })
        .ok_or_else(|| AnimSeqError::InvalidMetadata("time table size overflow".into()))?;
    let bytes = checked_slice(stream, aligned, byte_len, "key time table")?;
    let mut times = Vec::with_capacity(num_keys);
    let mut prev = 0u16;
    for k in 0..num_keys {
        let t = if use_u16 {
            u16::from_le_bytes([bytes[k * 2], bytes[k * 2 + 1]])
        } else {
            u16::from(bytes[k])
        };
        if usize::from(t) >= frame_count {
            return Err(AnimSeqError::MalformedTrackData {
                track,
                reason: format!("key time {t} >= frame_count {frame_count}"),
            });
        }
        if k > 0 && t < prev {
            return Err(AnimSeqError::MalformedTrackData {
                track,
                reason: format!("non-monotonic key time {t} < {prev}"),
            });
        }
        prev = t;
        times.push(t);
    }
    let end = align4(aligned + byte_len)?;
    if end > stream.len() {
        return Err(AnimSeqError::TruncatedStream {
            context: "key time table padding",
            needed: end - aligned,
            available: stream.len().saturating_sub(aligned),
        });
    }
    Ok((times, end))
}

#[allow(clippy::too_many_arguments)]
fn decode_uniform_translation_track(
    stream: &[u8],
    offset: i32,
    num_keys: i32,
    format: CompressionFormat,
    has_time_table: bool,
    frame_count: usize,
    track: usize,
) -> Result<(Vec<[f32; 3]>, Option<Vec<u16>>, usize), AnimSeqError> {
    let n = usize::try_from(num_keys).map_err(|_| {
        AnimSeqError::InvalidTrackOffsets(format!("negative translation key count {num_keys}"))
    })?;
    if n == 0 || offset < 0 {
        return Ok((Vec::new(), None, 0));
    }
    if n > MAX_ANIM_FRAMES {
        return Err(AnimSeqError::InvalidTrackOffsets(format!(
            "translation key count {n} exceeds {MAX_ANIM_FRAMES}"
        )));
    }
    let mut pos = offset as usize;
    let effective_fmt = if n == 1 {
        CompressionFormat::None
    } else {
        format
    };
    let mut keys = Vec::with_capacity(n);

    match effective_fmt {
        CompressionFormat::Identity => {
            keys.resize(n, [0.0; 3]);
        }
        CompressionFormat::None | CompressionFormat::Float96NoW => {
            for _ in 0..n {
                let v = [
                    read_f32_le(stream, pos, "translation Float96")?,
                    read_f32_le(stream, pos + 4, "translation Float96")?,
                    read_f32_le(stream, pos + 8, "translation Float96")?,
                ];
                pos += 12;
                keys.push(v);
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            // Non-per-track layout: [origin_x, origin_y, origin_z, extent_x, extent_y, extent_z]
            let origins = [
                read_f32_le(stream, pos, "translation IntervalFixed32 origin")?,
                read_f32_le(stream, pos + 4, "translation IntervalFixed32 origin")?,
                read_f32_le(stream, pos + 8, "translation IntervalFixed32 origin")?,
            ];
            let extents = [
                read_f32_le(stream, pos + 12, "translation IntervalFixed32 extent")?,
                read_f32_le(stream, pos + 16, "translation IntervalFixed32 extent")?,
                read_f32_le(stream, pos + 20, "translation IntervalFixed32 extent")?,
            ];
            pos += 24;
            for _ in 0..n {
                let packed = read_u32_le(stream, pos, "translation IntervalFixed32 key")?;
                pos += 4;
                keys.push(unpack_interval_vec3(packed, origins, extents, 0x7));
            }
        }
        CompressionFormat::Fixed48NoW => {
            for _ in 0..n {
                let x = decode_fixed16_signed(read_u16_le(stream, pos, "translation Fixed48")?);
                let y = decode_fixed16_signed(read_u16_le(stream, pos + 2, "translation Fixed48")?);
                let z = decode_fixed16_signed(read_u16_le(stream, pos + 4, "translation Fixed48")?);
                pos += 6;
                keys.push([x, y, z]);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!(
                "translation {other:?}"
            )));
        }
    }

    let (times, end) = if has_time_table && n > 1 {
        let (t, e) = decode_time_table(stream, pos, n, frame_count, track)?;
        (Some(t), e)
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "translation track padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        (None, e)
    };
    Ok((keys, times, end))
}

#[allow(clippy::too_many_arguments)]
fn decode_uniform_rotation_track(
    stream: &[u8],
    offset: i32,
    num_keys: i32,
    format: CompressionFormat,
    has_time_table: bool,
    frame_count: usize,
    track: usize,
) -> Result<(Vec<[f32; 4]>, Option<Vec<u16>>, usize), AnimSeqError> {
    let n = usize::try_from(num_keys).map_err(|_| {
        AnimSeqError::InvalidTrackOffsets(format!("negative rotation key count {num_keys}"))
    })?;
    if n == 0 || offset < 0 {
        return Ok((Vec::new(), None, 0));
    }
    if n > MAX_ANIM_FRAMES {
        return Err(AnimSeqError::InvalidTrackOffsets(format!(
            "rotation key count {n} exceeds {MAX_ANIM_FRAMES}"
        )));
    }
    let mut pos = offset as usize;
    // In UE3 ConstantKeyLerp/VariableKeyLerp, single-key compressed rotation tracks are stored as ACF_Float96NoW (12 B).
    let effective_fmt = if n == 1 && !matches!(format, CompressionFormat::None | CompressionFormat::Identity) {
        CompressionFormat::Float96NoW
    } else {
        format
    };
    let mut keys = Vec::with_capacity(n);

    match effective_fmt {
        CompressionFormat::Identity => {
            keys.resize(n, [0.0, 0.0, 0.0, 1.0]);
        }
        CompressionFormat::None => {
            for _ in 0..n {
                let q = [
                    read_f32_le(stream, pos, "rotation None")?,
                    read_f32_le(stream, pos + 4, "rotation None")?,
                    read_f32_le(stream, pos + 8, "rotation None")?,
                    read_f32_le(stream, pos + 12, "rotation None")?,
                ];
                pos += 16;
                keys.push(normalize_quat_f32(q).ok_or_else(|| {
                    AnimSeqError::MalformedTrackData {
                        track,
                        reason: "non-unit ACF_None quaternion".into(),
                    }
                })?);
            }
        }
        CompressionFormat::Float96NoW => {
            for _ in 0..n {
                let x = read_f32_le(stream, pos, "rotation Float96NoW")?;
                let y = read_f32_le(stream, pos + 4, "rotation Float96NoW")?;
                let z = read_f32_le(stream, pos + 8, "rotation Float96NoW")?;
                pos += 12;
                keys.push(reconstruct_quat_neg_w(f64::from(x), f64::from(y), f64::from(z)));
            }
        }
        CompressionFormat::Fixed48NoW => {
            for _ in 0..n {
                let x = f64::from(decode_fixed16_signed(read_u16_le(
                    stream,
                    pos,
                    "rotation Fixed48NoW",
                )?));
                let y = f64::from(decode_fixed16_signed(read_u16_le(
                    stream,
                    pos + 2,
                    "rotation Fixed48NoW",
                )?));
                let z = f64::from(decode_fixed16_signed(read_u16_le(
                    stream,
                    pos + 4,
                    "rotation Fixed48NoW",
                )?));
                pos += 6;
                keys.push(reconstruct_quat_neg_w(x, y, z));
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            let origins = [
                read_f32_le(stream, pos, "rotation IntervalFixed32 origin")?,
                read_f32_le(stream, pos + 4, "rotation IntervalFixed32 origin")?,
                read_f32_le(stream, pos + 8, "rotation IntervalFixed32 origin")?,
            ];
            let extents = [
                read_f32_le(stream, pos + 12, "rotation IntervalFixed32 extent")?,
                read_f32_le(stream, pos + 16, "rotation IntervalFixed32 extent")?,
                read_f32_le(stream, pos + 20, "rotation IntervalFixed32 extent")?,
            ];
            pos += 24;
            for _ in 0..n {
                let packed = read_u32_le(stream, pos, "rotation IntervalFixed32 key")?;
                pos += 4;
                keys.push(unpack_interval_quat(packed, origins, extents, 0x7));
            }
        }
        CompressionFormat::Fixed32NoW => {
            for _ in 0..n {
                let packed = read_u32_le(stream, pos, "rotation Fixed32NoW")?;
                pos += 4;
                keys.push(unpack_fixed32_quat(packed));
            }
        }
        CompressionFormat::Float32NoW => {
            for _ in 0..n {
                let packed = read_u32_le(stream, pos, "rotation Float32NoW")?;
                pos += 4;
                keys.push(unpack_float32_quat(packed));
            }
        }
        CompressionFormat::PolarEncoded32 => {
            for _ in 0..n {
                let packed = read_u32_le(stream, pos, "rotation PolarEncoded32")?;
                pos += 4;
                keys.push(decode_polar32(packed));
            }
        }
        CompressionFormat::PolarEncoded48 => {
            for _ in 0..n {
                let b = checked_slice(stream, pos, 6, "rotation PolarEncoded48")?;
                pos += 6;
                keys.push(decode_polar48(b, track)?);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!("rotation {other:?}")));
        }
    }

    let (times, end) = if has_time_table && n > 1 {
        let (t, e) = decode_time_table(stream, pos, n, frame_count, track)?;
        (Some(t), e)
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "rotation track padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        (None, e)
    };
    Ok((keys, times, end))
}

struct PerTrackHeader {
    format: CompressionFormat,
    has_time_table: bool,
    mask: u8,
    num_keys: usize,
}

fn parse_per_track_header(
    stream: &[u8],
    offset: usize,
    track: usize,
) -> Result<PerTrackHeader, AnimSeqError> {
    let packed = read_u32_le(stream, offset, "per-track header")?;
    let fmt_id = ((packed >> 28) & 0xF) as u8;
    let format = CompressionFormat::from_u8(fmt_id).ok_or_else(|| {
        AnimSeqError::UnsupportedFormat(format!("per-track format id {fmt_id} on track {track}"))
    })?;
    let has_time_table = ((packed >> 27) & 1) != 0;
    let mask = ((packed >> 24) & 0x7) as u8;
    let num_keys = (packed & 0x00FF_FFFF) as usize;
    if num_keys == 0 || num_keys > MAX_ANIM_FRAMES {
        return Err(AnimSeqError::MalformedTrackData {
            track,
            reason: format!("per-track num_keys {num_keys} out of range 1..={MAX_ANIM_FRAMES}"),
        });
    }
    Ok(PerTrackHeader {
        format,
        has_time_table,
        mask,
        num_keys,
    })
}

fn decode_per_track_translation(
    stream: &[u8],
    offset: i32,
    frame_count: usize,
    track: usize,
) -> Result<(Vec<[f32; 3]>, Option<Vec<u16>>, usize), AnimSeqError> {
    if offset < 0 {
        return Ok((Vec::new(), None, 0));
    }
    let start = offset as usize;
    let hdr = parse_per_track_header(stream, start, track)?;
    let mut pos = start + 4;
    let mut keys = Vec::with_capacity(hdr.num_keys);

    match hdr.format {
        CompressionFormat::Identity => {
            keys.resize(hdr.num_keys, [0.0; 3]);
        }
        CompressionFormat::None | CompressionFormat::Float96NoW => {
            for _ in 0..hdr.num_keys {
                let mut v = [0.0f32; 3];
                for axis in 0..3 {
                    if (hdr.mask & (1 << axis)) != 0 {
                        v[axis] = read_f32_le(stream, pos, "per-track translation Float96")?;
                        pos += 4;
                    }
                }
                keys.push(v);
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            // Per-track layout: interleaved (origin_c, extent_c) for each set bit in mask.
            let mut origins = [0.0f32; 3];
            let mut extents = [0.0f32; 3];
            for axis in 0..3 {
                if (hdr.mask & (1 << axis)) != 0 {
                    origins[axis] =
                        read_f32_le(stream, pos, "per-track translation IntervalFixed32 origin")?;
                    extents[axis] = read_f32_le(
                        stream,
                        pos + 4,
                        "per-track translation IntervalFixed32 extent",
                    )?;
                    pos += 8;
                }
            }
            for _ in 0..hdr.num_keys {
                let packed =
                    read_u32_le(stream, pos, "per-track translation IntervalFixed32 key")?;
                pos += 4;
                keys.push(unpack_interval_vec3(packed, origins, extents, hdr.mask));
            }
        }
        CompressionFormat::Fixed48NoW => {
            for _ in 0..hdr.num_keys {
                let mut v = [0.0f32; 3];
                for axis in 0..3 {
                    if (hdr.mask & (1 << axis)) != 0 {
                        v[axis] = decode_fixed16_signed(read_u16_le(
                            stream,
                            pos,
                            "per-track translation Fixed48",
                        )?);
                        pos += 2;
                    }
                }
                keys.push(v);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!(
                "per-track translation {other:?}"
            )));
        }
    }

    let (times, end) = if hdr.has_time_table {
        let (t, e) = decode_time_table(stream, pos, hdr.num_keys, frame_count, track)?;
        (Some(t), e)
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "per-track translation padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        (None, e)
    };
    Ok((keys, times, end))
}

fn decode_per_track_rotation(
    stream: &[u8],
    offset: i32,
    frame_count: usize,
    track: usize,
) -> Result<(Vec<[f32; 4]>, Option<Vec<u16>>, usize), AnimSeqError> {
    if offset < 0 {
        return Ok((Vec::new(), None, 0));
    }
    let start = offset as usize;
    let hdr = parse_per_track_header(stream, start, track)?;
    let mut pos = start + 4;
    let mut keys = Vec::with_capacity(hdr.num_keys);

    match hdr.format {
        CompressionFormat::Identity => {
            keys.resize(hdr.num_keys, [0.0, 0.0, 0.0, 1.0]);
        }
        CompressionFormat::None => {
            for _ in 0..hdr.num_keys {
                let q = [
                    read_f32_le(stream, pos, "per-track rotation None")?,
                    read_f32_le(stream, pos + 4, "per-track rotation None")?,
                    read_f32_le(stream, pos + 8, "per-track rotation None")?,
                    read_f32_le(stream, pos + 12, "per-track rotation None")?,
                ];
                pos += 16;
                keys.push(normalize_quat_f32(q).ok_or_else(|| {
                    AnimSeqError::MalformedTrackData {
                        track,
                        reason: "non-unit per-track ACF_None quaternion".into(),
                    }
                })?);
            }
        }
        CompressionFormat::Float96NoW => {
            for _ in 0..hdr.num_keys {
                let mut v = [0.0f64; 3];
                for axis in 0..3 {
                    if (hdr.mask & (1 << axis)) != 0 {
                        v[axis] = f64::from(read_f32_le(
                            stream,
                            pos,
                            "per-track rotation Float96NoW",
                        )?);
                        pos += 4;
                    }
                }
                keys.push(reconstruct_quat_neg_w(v[0], v[1], v[2]));
            }
        }
        CompressionFormat::Fixed48NoW => {
            for _ in 0..hdr.num_keys {
                let mut v = [0.0f64; 3];
                for axis in 0..3 {
                    if (hdr.mask & (1 << axis)) != 0 {
                        v[axis] = f64::from(decode_fixed16_signed(read_u16_le(
                            stream,
                            pos,
                            "per-track rotation Fixed48NoW",
                        )?));
                        pos += 2;
                    }
                }
                keys.push(reconstruct_quat_neg_w(v[0], v[1], v[2]));
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            let mut origins = [0.0f32; 3];
            let mut extents = [0.0f32; 3];
            for axis in 0..3 {
                if (hdr.mask & (1 << axis)) != 0 {
                    origins[axis] =
                        read_f32_le(stream, pos, "per-track rotation IntervalFixed32 origin")?;
                    extents[axis] = read_f32_le(
                        stream,
                        pos + 4,
                        "per-track rotation IntervalFixed32 extent",
                    )?;
                    pos += 8;
                }
            }
            for _ in 0..hdr.num_keys {
                let packed =
                    read_u32_le(stream, pos, "per-track rotation IntervalFixed32 key")?;
                pos += 4;
                keys.push(unpack_interval_quat(packed, origins, extents, hdr.mask));
            }
        }
        CompressionFormat::Fixed32NoW => {
            for _ in 0..hdr.num_keys {
                let packed = read_u32_le(stream, pos, "per-track rotation Fixed32NoW")?;
                pos += 4;
                keys.push(unpack_fixed32_quat(packed));
            }
        }
        CompressionFormat::Float32NoW => {
            for _ in 0..hdr.num_keys {
                let packed = read_u32_le(stream, pos, "per-track rotation Float32NoW")?;
                pos += 4;
                keys.push(unpack_float32_quat(packed));
            }
        }
        CompressionFormat::PolarEncoded32 => {
            for _ in 0..hdr.num_keys {
                let packed = read_u32_le(stream, pos, "per-track rotation PolarEncoded32")?;
                pos += 4;
                keys.push(decode_polar32(packed));
            }
        }
        CompressionFormat::PolarEncoded48 => {
            for _ in 0..hdr.num_keys {
                let b = checked_slice(stream, pos, 6, "per-track rotation PolarEncoded48")?;
                pos += 6;
                keys.push(decode_polar48(b, track)?);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!(
                "per-track rotation {other:?}"
            )));
        }
    }

    let (times, end) = if hdr.has_time_table {
        let (t, e) = decode_time_table(stream, pos, hdr.num_keys, frame_count, track)?;
        (Some(t), e)
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "per-track rotation padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        (None, e)
    };
    Ok((keys, times, end))
}

/// Unpacks `ACF_IntervalFixed32NoW` translation: X in bits 0..10 (10-bit), Y in bits 10..21 (11-bit),
/// Z in bits 21..32 (11-bit), each centered at `(2^(bits-1) - 1)` and scaled by `extent` around `origin`.
fn unpack_interval_vec3(packed: u32, origins: [f32; 3], extents: [f32; 3], mask: u8) -> [f32; 3] {
    let x10 = packed & 0x3FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z11 = (packed >> 21) & 0x7FF;
    let x = if (mask & 1) != 0 {
        (f64::from(origins[0]) + f64::from(extents[0]) * ((f64::from(x10) - 511.0) / 511.0)) as f32
    } else {
        0.0
    };
    let y = if (mask & 2) != 0 {
        (f64::from(origins[1]) + f64::from(extents[1]) * ((f64::from(y11) - 1023.0) / 1023.0))
            as f32
    } else {
        0.0
    };
    let z = if (mask & 4) != 0 {
        (f64::from(origins[2]) + f64::from(extents[2]) * ((f64::from(z11) - 1023.0) / 1023.0))
            as f32
    } else {
        0.0
    };
    [x, y, z]
}

/// Unpacks `ACF_IntervalFixed32NoW` rotation (**UNVERIFIED** in BL2 packages, which use `PolarEncoded32/48`):
/// X in bits 21..32 (11-bit), Y in bits 10..21 (11-bit), Z in bits 0..10 (10-bit).
fn unpack_interval_quat(packed: u32, origins: [f32; 3], extents: [f32; 3], mask: u8) -> [f32; 4] {
    let x11 = (packed >> 21) & 0x7FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z10 = packed & 0x3FF;
    let x = if (mask & 1) != 0 {
        f64::from(origins[0]) + f64::from(extents[0]) * ((f64::from(x11) - 1023.0) / 1023.0)
    } else {
        0.0
    };
    let y = if (mask & 2) != 0 {
        f64::from(origins[1]) + f64::from(extents[1]) * ((f64::from(y11) - 1023.0) / 1023.0)
    } else {
        0.0
    };
    let z = if (mask & 4) != 0 {
        f64::from(origins[2]) + f64::from(extents[2]) * ((f64::from(z10) - 511.0) / 511.0)
    } else {
        0.0
    };
    reconstruct_quat_neg_w(x, y, z)
}

/// Unpacks `ACF_Fixed32NoW` rotation (**UNVERIFIED** in BL2 packages): X=11, Y=11, Z=10 bits in `[-1, 1]`.
fn unpack_fixed32_quat(packed: u32) -> [f32; 4] {
    let x11 = (packed >> 21) & 0x7FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z10 = packed & 0x3FF;
    let x = (f64::from(x11) - 1023.0) / 1023.0;
    let y = (f64::from(y11) - 1023.0) / 1023.0;
    let z = (f64::from(z10) - 511.0) / 511.0;
    reconstruct_quat_neg_w(x, y, z)
}

/// Unpacks `ACF_Float32NoW` rotation (**UNVERIFIED** in BL2 packages): X=11 (1s+3e+7m), Y=11 (1s+3e+7m), Z=10 (1s+3e+6m).
fn unpack_float32_quat(packed: u32) -> [f32; 4] {
    let x = decode_quat_minifloat((packed >> 21) & 0x7FF, 7);
    let y = decode_quat_minifloat((packed >> 10) & 0x7FF, 7);
    let z = decode_quat_minifloat(packed & 0x3FF, 6);
    reconstruct_quat_neg_w(x, y, z)
}

fn decode_quat_minifloat(bits: u32, mantissa_bits: u32) -> f64 {
    let sign_shift = mantissa_bits + 3;
    let sign = if ((bits >> sign_shift) & 1) != 0 {
        -1.0
    } else {
        1.0
    };
    let exp = ((bits >> mantissa_bits) & 0x7) as i32;
    let mant_mask = (1u32 << mantissa_bits) - 1;
    let mant = f64::from(bits & mant_mask) / f64::from(1u32 << mantissa_bits);
    if exp == 0 {
        if bits & mant_mask == 0 {
            return 0.0;
        }
        // Subnormal with exponent bias 7 (values in (-1, 1)).
        return sign * mant * f64::from(f32::from_bits(((127 - 6) as u32) << 23));
    }
    let scale = f64::from(f32::from_bits(((exp + 127 - 7) as u32) << 23));
    sign * (1.0 + mant) * scale
}

fn decode_fixed16_signed(raw: u16) -> f32 {
    ((f64::from(raw) - 32767.0) / 32767.0) as f32
}

/// Reconstructs a unit quaternion from UE3 `*NoW` `(x, y, z)` where `w = -sqrt(max(0, 1 - x^2 - y^2 - z^2))`.
/// Canonicalizes the sign by negating to `[-x, -y, -z, +w]` (identical 3D rotation, `w >= 0`).
fn reconstruct_quat_neg_w(x: f64, y: f64, z: f64) -> [f32; 4] {
    let w_sq = (1.0 - (x * x + y * y + z * z)).max(0.0);
    let w = sqrt_f64(w_sq);
    normalize_quat_f64([-x, -y, -z, w])
}

/// Decodes Gearbox's `ACF_PolarEncoded32` (4 bytes `u32`):
/// - bits 31..29: sign bits of `(x, y, z)` (`1 => +`, `0 => -`)
/// - bits 28..11 (18 bits): concentric-ring polar index (`ring = isqrt(b18)` in `0..=511`, `rem = b18 - ring^2`)
/// - bits 10..0 (11 bits): `u_w = b11 / 2047.0`, `w = 1.0 - u_w^2`
///
/// Fitted to `1.47e-6` against cooked BL2 packages; **UNVERIFIED** in the running game.
pub fn decode_polar32(packed: u32) -> [f32; 4] {
    let sx = if ((packed >> 31) & 1) != 0 { 1.0 } else { -1.0 };
    let sy = if ((packed >> 30) & 1) != 0 { 1.0 } else { -1.0 };
    let sz = if ((packed >> 29) & 1) != 0 { 1.0 } else { -1.0 };
    let b18 = (packed >> 11) & 0x3_FFFF;
    let b11 = packed & 0x7FF;
    let ring = isqrt_u32(b18);
    let rem = b18 - ring * ring;
    let theta = (f64::from(ring) / 511.0) * POLAR_HALF_PI;
    let phi = if ring > 0 {
        (f64::from(rem) / f64::from(2 * ring)) * POLAR_HALF_PI
    } else {
        0.0
    };
    let uw = f64::from(b11) / 2047.0;
    let w = 1.0 - uw * uw;
    let rad = sqrt_f64((1.0 - w * w).max(0.0));
    let st = sin_f64(theta);
    let ct = cos_f64(theta);
    normalize_quat_f64([
        sx * rad * st * cos_f64(phi),
        sy * rad * st * sin_f64(phi),
        sz * rad * ct,
        w,
    ])
}

/// Decodes Gearbox's `ACF_PolarEncoded48` (6 bytes: `u16` low `w` + `u32` high signs & 28-bit ring index):
/// - low `u16`: `u_w = b16 / 65535.0`, `w = 1.0 - u_w^2`
/// - high `u32` bits 31..29: sign bits of `(x, y, z)` (`1 => +`, `0 => -`)
/// - high `u32` bits 28..0: concentric-ring polar index (`ring = isqrt(idx)` in `0..=16383`, `rem = idx - ring^2`)
///
/// Fitted to `2e-8` against cooked BL2 packages; **UNVERIFIED** in the running game.
pub fn decode_polar48(bytes: &[u8], track: usize) -> Result<[f32; 4], AnimSeqError> {
    if bytes.len() < 6 {
        return Err(AnimSeqError::TruncatedStream {
            context: "PolarEncoded48",
            needed: 6,
            available: bytes.len(),
        });
    }
    let b16 = u16::from_le_bytes([bytes[0], bytes[1]]);
    let hi = u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
    let sx = if ((hi >> 31) & 1) != 0 { 1.0 } else { -1.0 };
    let sy = if ((hi >> 30) & 1) != 0 { 1.0 } else { -1.0 };
    let sz = if ((hi >> 29) & 1) != 0 { 1.0 } else { -1.0 };
    let idx = hi & 0x1FFF_FFFF;
    let ring = isqrt_u32(idx);
    if ring > 16383 {
        return Err(AnimSeqError::MalformedTrackData {
            track,
            reason: format!("PolarEncoded48 ring {ring} exceeds 16383"),
        });
    }
    let rem = idx - ring * ring;
    let theta = (f64::from(ring) / 16383.0) * POLAR_HALF_PI;
    let phi = if ring > 0 {
        (f64::from(rem) / f64::from(2 * ring)) * POLAR_HALF_PI
    } else {
        0.0
    };
    let uw = f64::from(b16) / 65535.0;
    let w = 1.0 - uw * uw;
    let rad = sqrt_f64((1.0 - w * w).max(0.0));
    let st = sin_f64(theta);
    let ct = cos_f64(theta);
    Ok(normalize_quat_f64([
        sx * rad * st * cos_f64(phi),
        sy * rad * st * sin_f64(phi),
        sz * rad * ct,
        w,
    ]))
}

fn isqrt_u32(n: u32) -> u32 {
    n.isqrt()
}

fn all_finite_3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn normalize_quat_f32(q: [f32; 4]) -> Option<[f32; 4]> {
    if !q.iter().all(|c| c.is_finite()) {
        return None;
    }
    let sq = f64::from(q[0]) * f64::from(q[0])
        + f64::from(q[1]) * f64::from(q[1])
        + f64::from(q[2]) * f64::from(q[2])
        + f64::from(q[3]) * f64::from(q[3]);
    let len = sqrt_f64(sq);
    if !len.is_finite() || len <= 1e-12 {
        return None;
    }
    let out = [
        (f64::from(q[0]) / len) as f32,
        (f64::from(q[1]) / len) as f32,
        (f64::from(q[2]) / len) as f32,
        (f64::from(q[3]) / len) as f32,
    ];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

fn normalize_quat_f64(q: [f64; 4]) -> [f32; 4] {
    let sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    let len = sqrt_f64(sq);
    if !len.is_finite() || len <= 1e-12 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let out = [
        (q[0] / len) as f32,
        (q[1] / len) as f32,
        (q[2] / len) as f32,
        (q[3] / len) as f32,
    ];
    if out.iter().all(|c| c.is_finite()) {
        out
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn resample_translations(
    keys: &[[f32; 3]],
    times: Option<&[u16]>,
    frame_count: usize,
    track: usize,
) -> Result<Vec<[f32; 3]>, AnimSeqError> {
    if keys.is_empty() {
        return Ok(vec![[0.0; 3]; frame_count]);
    }
    if keys.len() == 1 {
        return Ok(vec![keys[0]; frame_count]);
    }
    if let Some(ts) = times {
        if ts.len() != keys.len() {
            return Err(AnimSeqError::MalformedTrackData {
                track,
                reason: "translation time table length mismatch".into(),
            });
        }
        let mut out = Vec::with_capacity(frame_count);
        for frame in 0..frame_count {
            let (i0, i1, alpha) = sample_time_table(ts, frame);
            out.push(lerp_vec3(keys[i0], keys[i1], alpha));
        }
        return Ok(out);
    }
    if keys.len() == frame_count {
        return Ok(keys.to_vec());
    }
    let mut out = Vec::with_capacity(frame_count);
    let last_frame = (frame_count - 1).max(1) as f64;
    let last_key = (keys.len() - 1) as f64;
    for frame in 0..frame_count {
        let pos = (frame as f64) * last_key / last_frame;
        let i0 = (pos as usize).min(keys.len() - 1);
        let i1 = (i0 + 1).min(keys.len() - 1);
        let alpha = (pos - i0 as f64).clamp(0.0, 1.0);
        out.push(lerp_vec3(keys[i0], keys[i1], alpha));
    }
    Ok(out)
}

fn resample_rotations(
    keys: &[[f32; 4]],
    times: Option<&[u16]>,
    frame_count: usize,
    track: usize,
) -> Result<Vec<[f32; 4]>, AnimSeqError> {
    if keys.is_empty() {
        return Ok(vec![[0.0, 0.0, 0.0, 1.0]; frame_count]);
    }
    if keys.len() == 1 {
        return Ok(vec![keys[0]; frame_count]);
    }
    if let Some(ts) = times {
        if ts.len() != keys.len() {
            return Err(AnimSeqError::MalformedTrackData {
                track,
                reason: "rotation time table length mismatch".into(),
            });
        }
        let mut out = Vec::with_capacity(frame_count);
        for frame in 0..frame_count {
            let (i0, i1, alpha) = sample_time_table(ts, frame);
            out.push(slerp_quat(keys[i0], keys[i1], alpha));
        }
        return Ok(out);
    }
    if keys.len() == frame_count {
        return Ok(keys.to_vec());
    }
    let mut out = Vec::with_capacity(frame_count);
    let last_frame = (frame_count - 1).max(1) as f64;
    let last_key = (keys.len() - 1) as f64;
    for frame in 0..frame_count {
        let pos = (frame as f64) * last_key / last_frame;
        let i0 = (pos as usize).min(keys.len() - 1);
        let i1 = (i0 + 1).min(keys.len() - 1);
        let alpha = (pos - i0 as f64).clamp(0.0, 1.0);
        out.push(slerp_quat(keys[i0], keys[i1], alpha));
    }
    Ok(out)
}

fn sample_time_table(times: &[u16], frame: usize) -> (usize, usize, f64) {
    let last = times.len() - 1;
    let t_first = usize::from(times[0]);
    if frame <= t_first {
        return (0, 0, 0.0);
    }
    let t_last = usize::from(times[last]);
    if frame >= t_last {
        return (last, last, 0.0);
    }
    // Binary search for first index with times[idx] >= frame.
    let idx = times.partition_point(|&t| usize::from(t) < frame);
    let t_hi = usize::from(times[idx]);
    if t_hi == frame {
        return (idx, idx, 0.0);
    }
    let i0 = idx - 1;
    let i1 = idx;
    let t_lo = usize::from(times[i0]);
    let span = (t_hi - t_lo) as f64;
    let alpha = if span > 0.0 {
        ((frame - t_lo) as f64) / span
    } else {
        0.0
    };
    (i0, i1, alpha.clamp(0.0, 1.0))
}

fn lerp_vec3(a: [f32; 3], b: [f32; 3], t: f64) -> [f32; 3] {
    let inv = 1.0 - t;
    [
        (f64::from(a[0]) * inv + f64::from(b[0]) * t) as f32,
        (f64::from(a[1]) * inv + f64::from(b[1]) * t) as f32,
        (f64::from(a[2]) * inv + f64::from(b[2]) * t) as f32,
    ]
}

fn slerp_quat(a: [f32; 4], b: [f32; 4], t: f64) -> [f32; 4] {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let qa = [
        f64::from(a[0]),
        f64::from(a[1]),
        f64::from(a[2]),
        f64::from(a[3]),
    ];
    let mut qb = [
        f64::from(b[0]),
        f64::from(b[1]),
        f64::from(b[2]),
        f64::from(b[3]),
    ];
    let mut dot = qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3];
    if dot < 0.0 {
        dot = -dot;
        for c in &mut qb {
            *c = -*c;
        }
    }
    if dot > 0.9995 {
        let inv = 1.0 - t;
        return normalize_quat_f64([
            qa[0] * inv + qb[0] * t,
            qa[1] * inv + qb[1] * t,
            qa[2] * inv + qb[2] * t,
            qa[3] * inv + qb[3] * t,
        ]);
    }
    let theta = acos_f64(dot.clamp(-1.0, 1.0));
    let sin_theta = sin_f64(theta);
    if sin_theta.abs() <= 1e-12 {
        return a;
    }
    let s0 = sin_f64((1.0 - t) * theta) / sin_theta;
    let s1 = sin_f64(t * theta) / sin_theta;
    normalize_quat_f64([
        qa[0] * s0 + qb[0] * s1,
        qa[1] * s0 + qb[1] * s1,
        qa[2] * s0 + qb[2] * s1,
        qa[3] * s0 + qb[3] * s1,
    ])
}

#[cfg(test)]
#[path = "anim_seq/tests.rs"]
mod tests;
