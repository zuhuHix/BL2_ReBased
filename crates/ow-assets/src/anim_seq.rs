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
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use ow_core::install;
use ow_core::num::{acos_f64, cos_f64, sin_f64, sqrt_f64};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropError, PropValue};
use ow_package::reader::{ReadError, Reader};

use crate::animation::{AnimSequence, AnimSet, RawKey};
use crate::skeletal::conjugate;

/// Minimum export batch length required before [`decode_anim_sequences_parallel`] fans out across
/// scoped worker threads.
pub const PARALLEL_ANIM_DECODE_MIN_EXPORTS: usize = 4;

/// Upper bound on concurrent scoped worker threads for [`decode_anim_sequences_parallel`]
/// (host heuristic, **UNVERIFIED**).
const MAX_ANIM_DECODE_WORKERS: usize = 8;

/// Wave size used by [`load_anim_set`] when calling [`decode_anim_sequences_parallel`] so parallel
/// workers stay saturated while capping peak in-flight key memory and stopping promptly on early
/// errors or cumulative key-budget overflow.
const LOAD_ANIM_SET_BATCH: usize = 16;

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

fn export_class_str(pkg: &Package, export_ref: i32) -> Result<&str, AnimSeqError> {
    let entry = pkg.object(export_ref)?;
    if entry.class == 0 {
        return Ok("Class");
    }
    Ok(pkg.object(entry.class)?.name.as_str())
}

#[cfg(test)]
fn export_class_name(pkg: &Package, export_ref: i32) -> Result<String, AnimSeqError> {
    Ok(export_class_str(pkg, export_ref)?.to_string())
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropEntry> {
    entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
}

fn parse_key_encoding_entry(entry: Option<&PropEntry>) -> Result<KeyEncodingFormat, AnimSeqError> {
    match entry {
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

fn parse_compression_format_entry(
    entry: Option<&PropEntry>,
    prop: &'static str,
) -> Result<CompressionFormat, AnimSeqError> {
    match entry {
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

/// Reusable per-worker scratch buffers for decoding compressed track keys and time tables across
/// tracks and sequences without per-track heap allocations.
#[derive(Default)]
struct TrackScratch {
    pos_keys: Vec<[f32; 3]>,
    pos_times: Vec<u16>,
    rot_keys: Vec<[f32; 4]>,
    rot_times: Vec<u16>,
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
    let mut scratch = TrackScratch::default();
    decode_anim_sequence_with_scratch(pkg, export_idx, track_bones, &mut scratch)
}

fn anim_decode_worker_count(work_items: usize) -> usize {
    if work_items < PARALLEL_ANIM_DECODE_MIN_EXPORTS {
        return 1;
    }
    let cpus = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    cpus.clamp(1, MAX_ANIM_DECODE_WORKERS).min(work_items)
}

fn export_serialized_size(pkg: &Package, export_idx: usize) -> i32 {
    i32::try_from(export_idx)
        .ok()
        .and_then(|r| pkg.object(r).ok())
        .map_or(0, |o| o.size)
}

/// Decodes multiple `AnimSequence` exports from `pkg` sharing `track_bones`, returning one
/// `Result<AnimSequence, AnimSeqError>` per entry in `exports` in exact input order.
///
/// When `exports.len() >= PARALLEL_ANIM_DECODE_MIN_EXPORTS` (4) and more than one hardware thread
/// is available, decoding fans out across bounded `std::thread::scope` workers with dynamic
/// longest-processing-time-first scheduling (by serialized export size, tie-broken by input index)
/// and per-worker reused scratch buffers. Below the threshold (or with 1 worker), exports are
/// decoded sequentially on the caller thread. Every `Ok(AnimSequence)` and `Err(AnimSeqError)`
/// matches calling [`decode_anim_sequence`] sequentially bit-for-bit.
pub fn decode_anim_sequences_parallel(
    pkg: &Package,
    exports: &[usize],
    track_bones: &[String],
) -> Vec<Result<AnimSequence, AnimSeqError>> {
    if exports.is_empty() {
        return Vec::new();
    }
    let workers = anim_decode_worker_count(exports.len());
    if workers <= 1 {
        let mut scratch = TrackScratch::default();
        let mut out = Vec::with_capacity(exports.len());
        for &export_idx in exports {
            out.push(decode_anim_sequence_with_scratch(
                pkg,
                export_idx,
                track_bones,
                &mut scratch,
            ));
        }
        return out;
    }

    // Longest-processing-time-first order by serialized export size (tie-broken by input index).
    let mut order: Vec<usize> = (0..exports.len()).collect();
    order.sort_by(|&a, &b| {
        let sa = export_serialized_size(pkg, exports[a]);
        let sb = export_serialized_size(pkg, exports[b]);
        sb.cmp(&sa).then_with(|| a.cmp(&b))
    });

    let next = AtomicUsize::new(0);
    let next_ref = &next;
    let order_ref = order.as_slice();
    let per_worker: Vec<Result<Vec<(usize, Result<AnimSequence, AnimSeqError>)>, AnimSeqError>> =
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    scope.spawn(move || {
                        let mut scratch = TrackScratch::default();
                        let mut local = Vec::new();
                        loop {
                            let slot = next_ref.fetch_add(1, Ordering::Relaxed);
                            if slot >= order_ref.len() {
                                break;
                            }
                            let Some(&orig_idx) = order_ref.get(slot) else {
                                break;
                            };
                            let Some(&export_idx) = exports.get(orig_idx) else {
                                break;
                            };
                            let res = decode_anim_sequence_with_scratch(
                                pkg,
                                export_idx,
                                track_bones,
                                &mut scratch,
                            );
                            local.push((orig_idx, res));
                        }
                        local
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().map_err(|_| {
                        AnimSeqError::InvalidMetadata(
                            "parallel animation decode worker panicked".into(),
                        )
                    })
                })
                .collect()
        });

    let mut slots: Vec<Option<Result<AnimSequence, AnimSeqError>>> =
        (0..exports.len()).map(|_| None).collect();
    let mut worker_err: Option<AnimSeqError> = None;
    for batch_res in per_worker {
        match batch_res {
            Ok(batch) => {
                for (orig_idx, res) in batch {
                    if let Some(slot) = slots.get_mut(orig_idx) {
                        *slot = Some(res);
                    }
                }
            }
            Err(e) => {
                if worker_err.is_none() {
                    worker_err = Some(e);
                }
            }
        }
    }
    slots
        .into_iter()
        .map(|s| {
            s.unwrap_or_else(|| {
                Err(worker_err.clone().unwrap_or_else(|| {
                    AnimSeqError::InvalidMetadata("parallel animation decode item missing".into())
                }))
            })
        })
        .collect()
}

fn decode_anim_sequence_with_scratch(
    pkg: &Package,
    export_idx: usize,
    track_bones: &[String],
    scratch: &mut TrackScratch,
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
    let cls = export_class_str(pkg, export_ref)?;
    if cls != "AnimSequence" {
        return Err(AnimSeqError::WrongClass {
            expected: "AnimSequence",
            found: cls.to_string(),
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

    // Single-pass scan over tagged properties (first index-0 match per property name, matching `find_prop`).
    let mut prop_seq_name: Option<&PropEntry> = None;
    let mut prop_num_frames: Option<&PropEntry> = None;
    let mut prop_seq_len: Option<&PropEntry> = None;
    let mut prop_rate_scale: Option<&PropEntry> = None;
    let mut prop_key_enc: Option<&PropEntry> = None;
    let mut prop_trans_fmt: Option<&PropEntry> = None;
    let mut prop_rot_fmt: Option<&PropEntry> = None;
    let mut prop_offsets: Option<&PropEntry> = None;
    for e in &walked.entries {
        if e.index != 0 {
            continue;
        }
        if prop_seq_name.is_none() && e.name.eq_ignore_ascii_case("SequenceName") {
            prop_seq_name = Some(e);
        } else if prop_num_frames.is_none() && e.name.eq_ignore_ascii_case("NumFrames") {
            prop_num_frames = Some(e);
        } else if prop_seq_len.is_none() && e.name.eq_ignore_ascii_case("SequenceLength") {
            prop_seq_len = Some(e);
        } else if prop_rate_scale.is_none() && e.name.eq_ignore_ascii_case("RateScale") {
            prop_rate_scale = Some(e);
        } else if prop_key_enc.is_none() && e.name.eq_ignore_ascii_case("KeyEncodingFormat") {
            prop_key_enc = Some(e);
        } else if prop_trans_fmt.is_none()
            && e.name.eq_ignore_ascii_case("TranslationCompressionFormat")
        {
            prop_trans_fmt = Some(e);
        } else if prop_rot_fmt.is_none() && e.name.eq_ignore_ascii_case("RotationCompressionFormat")
        {
            prop_rot_fmt = Some(e);
        } else if prop_offsets.is_none() && e.name.eq_ignore_ascii_case("CompressedTrackOffsets") {
            prop_offsets = Some(e);
        }
    }

    let name = match prop_seq_name {
        Some(PropEntry {
            value: PropValue::Name(s),
            ..
        }) if !s.is_empty() => s.clone(),
        _ => obj.name.clone(),
    };

    let num_frames_i32 = match prop_num_frames {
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

    let sequence_length = match prop_seq_len {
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

    let rate_scale = match prop_rate_scale {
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

    let key_encoding = parse_key_encoding_entry(prop_key_enc)?;
    let trans_format =
        parse_compression_format_entry(prop_trans_fmt, "TranslationCompressionFormat")?;
    let rot_format = parse_compression_format_entry(prop_rot_fmt, "RotationCompressionFormat")?;

    let mut offsets: Vec<i32> = Vec::new();
    if let Some(entry) = prop_offsets {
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
        let pos_slice = r.take(pos_bytes)?;
        let mut pos_keys = Vec::with_capacity(pos_count);
        for chunk in pos_slice.chunks_exact(12) {
            let x = f32::from_bits(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            let y = f32::from_bits(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            let z = f32::from_bits(u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]));
            if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                return Err(AnimSeqError::InvalidMetadata("non-finite float".into()));
            }
            pos_keys.push([x, y, z]);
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
        let rot_slice = r.take(rot_bytes)?;
        let mut rot_keys = Vec::with_capacity(rot_count);
        for chunk in rot_slice.chunks_exact(16) {
            let q0 = f32::from_bits(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            let q1 = f32::from_bits(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            let q2 = f32::from_bits(u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]));
            let q3 =
                f32::from_bits(u32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]));
            if !(q0.is_finite() && q1.is_finite() && q2.is_finite() && q3.is_finite()) {
                return Err(AnimSeqError::InvalidMetadata("non-finite float".into()));
            }
            let unit = normalize_quat_f32([q0, q1, q2, q3]).ok_or_else(|| {
                AnimSeqError::MalformedTrackData {
                    track: t,
                    reason: "non-finite or zero raw rotation".into(),
                }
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
            write_resampled_translations(&mut keys, track, track_count, frame_count, pos_keys, None)?;
            write_resampled_rotations(&mut keys, track, track_count, frame_count, rot_keys, None)?;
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
            scratch,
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
    let cls = export_class_str(pkg, export_ref)?;
    if cls != "AnimSet" {
        return Err(AnimSeqError::WrongClass {
            expected: "AnimSet",
            found: cls.to_string(),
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
    for batch in seq_refs.chunks(LOAD_ANIM_SET_BATCH) {
        let decoded_batch = decode_anim_sequences_parallel(pkg, batch, &track_bones);
        for res in decoded_batch {
            let seq = res?;
            cumulative_keys = cumulative_keys.saturating_add(seq.keys.len());
            if cumulative_keys > MAX_ANIM_SET_TOTAL_KEYS {
                return Err(AnimSeqError::InvalidMetadata(format!(
                    "AnimSet cumulative key count {cumulative_keys} exceeds {MAX_ANIM_SET_TOTAL_KEYS}"
                )));
            }
            sequences.push(seq);
        }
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
    scratch: &mut TrackScratch,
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

                let (has_pos_times, pos_end) = decode_uniform_translation_track_into(
                    stream,
                    trans_off,
                    num_trans,
                    trans_format,
                    has_time_table,
                    frame_count,
                    track,
                    &mut scratch.pos_keys,
                    &mut scratch.pos_times,
                )?;
                max_consumed = max_consumed.max(pos_end);

                let (has_rot_times, rot_end) = decode_uniform_rotation_track_into(
                    stream,
                    rot_off,
                    num_rot,
                    rot_format,
                    has_time_table,
                    frame_count,
                    track,
                    &mut scratch.rot_keys,
                    &mut scratch.rot_times,
                )?;
                max_consumed = max_consumed.max(rot_end);

                write_resampled_translations(
                    out_keys,
                    track,
                    track_count,
                    frame_count,
                    &scratch.pos_keys,
                    has_pos_times.then_some(scratch.pos_times.as_slice()),
                )?;
                write_resampled_rotations(
                    out_keys,
                    track,
                    track_count,
                    frame_count,
                    &scratch.rot_keys,
                    has_rot_times.then_some(scratch.rot_times.as_slice()),
                )?;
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

                let (has_pos_times, pos_end) = decode_per_track_translation_into(
                    stream,
                    trans_off,
                    frame_count,
                    track,
                    &mut scratch.pos_keys,
                    &mut scratch.pos_times,
                )?;
                max_consumed = max_consumed.max(pos_end);

                let (has_rot_times, rot_end) = decode_per_track_rotation_into(
                    stream,
                    rot_off,
                    frame_count,
                    track,
                    &mut scratch.rot_keys,
                    &mut scratch.rot_times,
                )?;
                max_consumed = max_consumed.max(rot_end);

                write_resampled_translations(
                    out_keys,
                    track,
                    track_count,
                    frame_count,
                    &scratch.pos_keys,
                    has_pos_times.then_some(scratch.pos_times.as_slice()),
                )?;
                write_resampled_rotations(
                    out_keys,
                    track,
                    track_count,
                    frame_count,
                    &scratch.rot_keys,
                    has_rot_times.then_some(scratch.rot_times.as_slice()),
                )?;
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

#[inline]
fn align4(offset: usize) -> Result<usize, AnimSeqError> {
    offset
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or_else(|| AnimSeqError::InvalidMetadata("offset alignment overflow".into()))
}

#[inline]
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

#[inline]
fn checked_key_bytes(
    count: usize,
    stride: usize,
    context: &'static str,
) -> Result<usize, AnimSeqError> {
    count
        .checked_mul(stride)
        .ok_or_else(|| AnimSeqError::InvalidMetadata(format!("{context} byte size overflow")))
}

#[inline]
fn read_u32_le(stream: &[u8], offset: usize, context: &'static str) -> Result<u32, AnimSeqError> {
    let b = checked_slice(stream, offset, 4, context)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[inline]
fn parse_f32_le(b: &[u8], context: &'static str) -> Result<f32, AnimSeqError> {
    let v = f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if !v.is_finite() {
        return Err(AnimSeqError::InvalidMetadata(format!(
            "non-finite float in {context}"
        )));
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

fn decode_time_table_into(
    stream: &[u8],
    start: usize,
    num_keys: usize,
    frame_count: usize,
    track: usize,
    out_times: &mut Vec<u16>,
) -> Result<usize, AnimSeqError> {
    out_times.clear();
    let aligned = align4(start)?;
    let use_u16 = frame_count > 255;
    let byte_len = num_keys
        .checked_mul(if use_u16 { 2 } else { 1 })
        .ok_or_else(|| AnimSeqError::InvalidMetadata("time table size overflow".into()))?;
    let bytes = checked_slice(stream, aligned, byte_len, "key time table")?;
    let end_raw = aligned
        .checked_add(byte_len)
        .ok_or_else(|| AnimSeqError::InvalidMetadata("time table end overflow".into()))?;
    let end = align4(end_raw)?;
    if end > stream.len() {
        return Err(AnimSeqError::TruncatedStream {
            context: "key time table padding",
            needed: end - aligned,
            available: stream.len().saturating_sub(aligned),
        });
    }
    out_times.reserve(num_keys);
    let mut prev = 0u16;
    if use_u16 {
        for (k, chunk) in bytes.chunks_exact(2).enumerate() {
            let t = u16::from_le_bytes([chunk[0], chunk[1]]);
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
            out_times.push(t);
        }
    } else {
        for (k, &raw) in bytes.iter().enumerate() {
            let t = u16::from(raw);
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
            out_times.push(t);
        }
    }
    Ok(end)
}

#[allow(clippy::too_many_arguments)]
fn decode_uniform_translation_track_into(
    stream: &[u8],
    offset: i32,
    num_keys: i32,
    format: CompressionFormat,
    has_time_table: bool,
    frame_count: usize,
    track: usize,
    out_keys: &mut Vec<[f32; 3]>,
    out_times: &mut Vec<u16>,
) -> Result<(bool, usize), AnimSeqError> {
    out_keys.clear();
    out_times.clear();
    let n = usize::try_from(num_keys).map_err(|_| {
        AnimSeqError::InvalidTrackOffsets(format!("negative translation key count {num_keys}"))
    })?;
    if n == 0 || offset < 0 {
        return Ok((false, 0));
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

    match effective_fmt {
        CompressionFormat::Identity => {
            if has_time_table && n > 1 {
                let aligned = align4(pos)?;
                let byte_len = checked_key_bytes(n, if frame_count > 255 { 2 } else { 1 }, "key time table")?;
                checked_slice(stream, aligned, byte_len, "key time table")?;
            } else {
                let e = align4(pos)?;
                if e > stream.len() {
                    return Err(AnimSeqError::TruncatedStream {
                        context: "translation track padding",
                        needed: e - pos,
                        available: stream.len().saturating_sub(pos),
                    });
                }
            }
            out_keys.resize(n, [0.0; 3]);
        }
        CompressionFormat::None | CompressionFormat::Float96NoW => {
            let total = checked_key_bytes(n, 12, "translation Float96")?;
            let payload = checked_slice(stream, pos, total, "translation Float96")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(12) {
                let v = [
                    parse_f32_le(&chunk[0..4], "translation Float96")?,
                    parse_f32_le(&chunk[4..8], "translation Float96")?,
                    parse_f32_le(&chunk[8..12], "translation Float96")?,
                ];
                out_keys.push(v);
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            // Non-per-track layout: [origin_x, origin_y, origin_z, extent_x, extent_y, extent_z]
            let header = checked_slice(stream, pos, 24, "translation IntervalFixed32 header")?;
            let origins = [
                f64::from(parse_f32_le(&header[0..4], "translation IntervalFixed32 origin")?),
                f64::from(parse_f32_le(&header[4..8], "translation IntervalFixed32 origin")?),
                f64::from(parse_f32_le(&header[8..12], "translation IntervalFixed32 origin")?),
            ];
            let extents = [
                f64::from(parse_f32_le(&header[12..16], "translation IntervalFixed32 extent")?),
                f64::from(parse_f32_le(&header[16..20], "translation IntervalFixed32 extent")?),
                f64::from(parse_f32_le(&header[20..24], "translation IntervalFixed32 extent")?),
            ];
            pos = pos.checked_add(24).ok_or_else(|| {
                AnimSeqError::InvalidMetadata("translation IntervalFixed32 offset overflow".into())
            })?;
            let total = checked_key_bytes(n, 4, "translation IntervalFixed32 key")?;
            let payload = checked_slice(stream, pos, total, "translation IntervalFixed32 key")?;
            pos = pos.checked_add(total).ok_or_else(|| {
                AnimSeqError::InvalidMetadata("translation IntervalFixed32 offset overflow".into())
            })?;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let v = unpack_interval_vec3_full(packed, origins, extents);
                if !(v[0].is_finite() && v[1].is_finite() && v[2].is_finite()) {
                    return Err(AnimSeqError::InvalidMetadata(
                        "non-finite float in translation IntervalFixed32".into(),
                    ));
                }
                out_keys.push(v);
            }
        }
        CompressionFormat::Fixed48NoW => {
            let total = checked_key_bytes(n, 6, "translation Fixed48")?;
            let payload = checked_slice(stream, pos, total, "translation Fixed48")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(6) {
                let x = decode_fixed16_signed(u16::from_le_bytes([chunk[0], chunk[1]]));
                let y = decode_fixed16_signed(u16::from_le_bytes([chunk[2], chunk[3]]));
                let z = decode_fixed16_signed(u16::from_le_bytes([chunk[4], chunk[5]]));
                out_keys.push([x, y, z]);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!(
                "translation {other:?}"
            )));
        }
    }

    if has_time_table && n > 1 {
        let e = decode_time_table_into(stream, pos, n, frame_count, track, out_times)?;
        Ok((true, e))
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "translation track padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        Ok((false, e))
    }
}

#[cfg(test)]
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
    let mut keys = Vec::new();
    let mut times = Vec::new();
    let (has_times, end) = decode_uniform_rotation_track_into(
        stream,
        offset,
        num_keys,
        format,
        has_time_table,
        frame_count,
        track,
        &mut keys,
        &mut times,
    )?;
    Ok((keys, has_times.then_some(times), end))
}

#[allow(clippy::too_many_arguments)]
fn decode_uniform_rotation_track_into(
    stream: &[u8],
    offset: i32,
    num_keys: i32,
    format: CompressionFormat,
    has_time_table: bool,
    frame_count: usize,
    track: usize,
    out_keys: &mut Vec<[f32; 4]>,
    out_times: &mut Vec<u16>,
) -> Result<(bool, usize), AnimSeqError> {
    out_keys.clear();
    out_times.clear();
    let n = usize::try_from(num_keys).map_err(|_| {
        AnimSeqError::InvalidTrackOffsets(format!("negative rotation key count {num_keys}"))
    })?;
    if n == 0 || offset < 0 {
        return Ok((false, 0));
    }
    if n > MAX_ANIM_FRAMES {
        return Err(AnimSeqError::InvalidTrackOffsets(format!(
            "rotation key count {n} exceeds {MAX_ANIM_FRAMES}"
        )));
    }
    let mut pos = offset as usize;
    // In UE3 ConstantKeyLerp/VariableKeyLerp, single-key compressed rotation tracks are stored as ACF_Float96NoW (12 B).
    let effective_fmt =
        if n == 1 && !matches!(format, CompressionFormat::None | CompressionFormat::Identity) {
            CompressionFormat::Float96NoW
        } else {
            format
        };

    match effective_fmt {
        CompressionFormat::Identity => {
            if has_time_table && n > 1 {
                let aligned = align4(pos)?;
                let byte_len = checked_key_bytes(n, if frame_count > 255 { 2 } else { 1 }, "key time table")?;
                checked_slice(stream, aligned, byte_len, "key time table")?;
            } else {
                let e = align4(pos)?;
                if e > stream.len() {
                    return Err(AnimSeqError::TruncatedStream {
                        context: "rotation track padding",
                        needed: e - pos,
                        available: stream.len().saturating_sub(pos),
                    });
                }
            }
            out_keys.resize(n, [0.0, 0.0, 0.0, 1.0]);
        }
        CompressionFormat::None => {
            let total = checked_key_bytes(n, 16, "rotation None")?;
            let payload = checked_slice(stream, pos, total, "rotation None")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(16) {
                let q = [
                    parse_f32_le(&chunk[0..4], "rotation None")?,
                    parse_f32_le(&chunk[4..8], "rotation None")?,
                    parse_f32_le(&chunk[8..12], "rotation None")?,
                    parse_f32_le(&chunk[12..16], "rotation None")?,
                ];
                out_keys.push(normalize_quat_f32(q).ok_or_else(|| {
                    AnimSeqError::MalformedTrackData {
                        track,
                        reason: "non-unit ACF_None quaternion".into(),
                    }
                })?);
            }
        }
        CompressionFormat::Float96NoW => {
            let total = checked_key_bytes(n, 12, "rotation Float96NoW")?;
            let payload = checked_slice(stream, pos, total, "rotation Float96NoW")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(12) {
                let x = parse_f32_le(&chunk[0..4], "rotation Float96NoW")?;
                let y = parse_f32_le(&chunk[4..8], "rotation Float96NoW")?;
                let z = parse_f32_le(&chunk[8..12], "rotation Float96NoW")?;
                out_keys.push(reconstruct_quat_neg_w(f64::from(x), f64::from(y), f64::from(z)));
            }
        }
        CompressionFormat::Fixed48NoW => {
            let total = checked_key_bytes(n, 6, "rotation Fixed48NoW")?;
            let payload = checked_slice(stream, pos, total, "rotation Fixed48NoW")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(6) {
                let x = f64::from(decode_fixed16_signed(u16::from_le_bytes([chunk[0], chunk[1]])));
                let y = f64::from(decode_fixed16_signed(u16::from_le_bytes([chunk[2], chunk[3]])));
                let z = f64::from(decode_fixed16_signed(u16::from_le_bytes([chunk[4], chunk[5]])));
                out_keys.push(reconstruct_quat_neg_w(x, y, z));
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            let header = checked_slice(stream, pos, 24, "rotation IntervalFixed32 header")?;
            let origins = [
                f64::from(parse_f32_le(&header[0..4], "rotation IntervalFixed32 origin")?),
                f64::from(parse_f32_le(&header[4..8], "rotation IntervalFixed32 origin")?),
                f64::from(parse_f32_le(&header[8..12], "rotation IntervalFixed32 origin")?),
            ];
            let extents = [
                f64::from(parse_f32_le(&header[12..16], "rotation IntervalFixed32 extent")?),
                f64::from(parse_f32_le(&header[16..20], "rotation IntervalFixed32 extent")?),
                f64::from(parse_f32_le(&header[20..24], "rotation IntervalFixed32 extent")?),
            ];
            pos = pos.checked_add(24).ok_or_else(|| {
                AnimSeqError::InvalidMetadata("rotation IntervalFixed32 offset overflow".into())
            })?;
            let total = checked_key_bytes(n, 4, "rotation IntervalFixed32 key")?;
            let payload = checked_slice(stream, pos, total, "rotation IntervalFixed32 key")?;
            pos = pos.checked_add(total).ok_or_else(|| {
                AnimSeqError::InvalidMetadata("rotation IntervalFixed32 offset overflow".into())
            })?;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(unpack_interval_quat_full(packed, origins, extents));
            }
        }
        CompressionFormat::Fixed32NoW => {
            let total = checked_key_bytes(n, 4, "rotation Fixed32NoW")?;
            let payload = checked_slice(stream, pos, total, "rotation Fixed32NoW")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(unpack_fixed32_quat(packed));
            }
        }
        CompressionFormat::Float32NoW => {
            let total = checked_key_bytes(n, 4, "rotation Float32NoW")?;
            let payload = checked_slice(stream, pos, total, "rotation Float32NoW")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(unpack_float32_quat(packed));
            }
        }
        CompressionFormat::PolarEncoded32 => {
            let total = checked_key_bytes(n, 4, "rotation PolarEncoded32")?;
            let payload = checked_slice(stream, pos, total, "rotation PolarEncoded32")?;
            pos += total;
            out_keys.reserve(n);
            let theta_lut = polar32_theta_lut();
            let w_lut = polar32_w_lut();
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(decode_polar32_with_luts(packed, theta_lut, w_lut));
            }
        }
        CompressionFormat::PolarEncoded48 => {
            let total = checked_key_bytes(n, 6, "rotation PolarEncoded48")?;
            let payload = checked_slice(stream, pos, total, "rotation PolarEncoded48")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(6) {
                out_keys.push(decode_polar48(chunk, track)?);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!("rotation {other:?}")));
        }
    }

    if has_time_table && n > 1 {
        let e = decode_time_table_into(stream, pos, n, frame_count, track, out_times)?;
        Ok((true, e))
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "rotation track padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        Ok((false, e))
    }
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

fn decode_per_track_translation_into(
    stream: &[u8],
    offset: i32,
    frame_count: usize,
    track: usize,
    out_keys: &mut Vec<[f32; 3]>,
    out_times: &mut Vec<u16>,
) -> Result<(bool, usize), AnimSeqError> {
    out_keys.clear();
    out_times.clear();
    if offset < 0 {
        return Ok((false, 0));
    }
    let start = offset as usize;
    let hdr = parse_per_track_header(stream, start, track)?;
    let n = hdr.num_keys;
    let mut pos = start + 4;

    match hdr.format {
        CompressionFormat::Identity => {
            if hdr.has_time_table {
                let aligned = align4(pos)?;
                let byte_len = checked_key_bytes(n, if frame_count > 255 { 2 } else { 1 }, "key time table")?;
                checked_slice(stream, aligned, byte_len, "key time table")?;
            } else {
                let e = align4(pos)?;
                if e > stream.len() {
                    return Err(AnimSeqError::TruncatedStream {
                        context: "per-track translation padding",
                        needed: e - pos,
                        available: stream.len().saturating_sub(pos),
                    });
                }
            }
            out_keys.resize(n, [0.0; 3]);
        }
        CompressionFormat::None | CompressionFormat::Float96NoW => {
            let active_axes = hdr.mask.count_ones() as usize;
            if active_axes == 0 {
                out_keys.resize(n, [0.0; 3]);
            } else if hdr.mask == 0x7 {
                let total = checked_key_bytes(n, 12, "per-track translation Float96")?;
                let payload = checked_slice(stream, pos, total, "per-track translation Float96")?;
                pos += total;
                out_keys.reserve(n);
                for chunk in payload.chunks_exact(12) {
                    out_keys.push([
                        parse_f32_le(&chunk[0..4], "per-track translation Float96")?,
                        parse_f32_le(&chunk[4..8], "per-track translation Float96")?,
                        parse_f32_le(&chunk[8..12], "per-track translation Float96")?,
                    ]);
                }
            } else {
                let stride = active_axes * 4;
                let total = checked_key_bytes(n, stride, "per-track translation Float96")?;
                let payload = checked_slice(stream, pos, total, "per-track translation Float96")?;
                pos += total;
                out_keys.reserve(n);
                let mx = (hdr.mask & 1) != 0;
                let my = (hdr.mask & 2) != 0;
                let mz = (hdr.mask & 4) != 0;
                for chunk in payload.chunks_exact(stride) {
                    let mut cur = 0usize;
                    let x = if mx {
                        let v = parse_f32_le(&chunk[cur..cur + 4], "per-track translation Float96")?;
                        cur += 4;
                        v
                    } else {
                        0.0
                    };
                    let y = if my {
                        let v = parse_f32_le(&chunk[cur..cur + 4], "per-track translation Float96")?;
                        cur += 4;
                        v
                    } else {
                        0.0
                    };
                    let z = if mz {
                        parse_f32_le(&chunk[cur..cur + 4], "per-track translation Float96")?
                    } else {
                        0.0
                    };
                    out_keys.push([x, y, z]);
                }
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            // Per-track layout: interleaved (origin_c, extent_c) for each set bit in mask.
            let mut origins = [0.0f64; 3];
            let mut extents = [0.0f64; 3];
            for axis in 0..3 {
                if (hdr.mask & (1 << axis)) != 0 {
                    let pair = checked_slice(
                        stream,
                        pos,
                        8,
                        "per-track translation IntervalFixed32 header",
                    )?;
                    origins[axis] = f64::from(parse_f32_le(
                        &pair[0..4],
                        "per-track translation IntervalFixed32 origin",
                    )?);
                    extents[axis] = f64::from(parse_f32_le(
                        &pair[4..8],
                        "per-track translation IntervalFixed32 extent",
                    )?);
                    pos = pos.checked_add(8).ok_or_else(|| {
                        AnimSeqError::InvalidMetadata(
                            "per-track translation IntervalFixed32 offset overflow".into(),
                        )
                    })?;
                }
            }
            let total = checked_key_bytes(n, 4, "per-track translation IntervalFixed32 key")?;
            let payload =
                checked_slice(stream, pos, total, "per-track translation IntervalFixed32 key")?;
            pos = pos.checked_add(total).ok_or_else(|| {
                AnimSeqError::InvalidMetadata(
                    "per-track translation IntervalFixed32 offset overflow".into(),
                )
            })?;
            out_keys.reserve(n);
            if hdr.mask == 0x7 {
                for chunk in payload.chunks_exact(4) {
                    let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let v = unpack_interval_vec3_full(packed, origins, extents);
                    if !(v[0].is_finite() && v[1].is_finite() && v[2].is_finite()) {
                        return Err(AnimSeqError::InvalidMetadata(
                            "non-finite float in per-track translation IntervalFixed32".into(),
                        ));
                    }
                    out_keys.push(v);
                }
            } else {
                for chunk in payload.chunks_exact(4) {
                    let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    let v = unpack_interval_vec3_f64(packed, origins, extents, hdr.mask);
                    if !(v[0].is_finite() && v[1].is_finite() && v[2].is_finite()) {
                        return Err(AnimSeqError::InvalidMetadata(
                            "non-finite float in per-track translation IntervalFixed32".into(),
                        ));
                    }
                    out_keys.push(v);
                }
            }
        }
        CompressionFormat::Fixed48NoW => {
            let active_axes = hdr.mask.count_ones() as usize;
            if active_axes == 0 {
                out_keys.resize(n, [0.0; 3]);
            } else if hdr.mask == 0x7 {
                let total = checked_key_bytes(n, 6, "per-track translation Fixed48")?;
                let payload = checked_slice(stream, pos, total, "per-track translation Fixed48")?;
                pos += total;
                out_keys.reserve(n);
                for chunk in payload.chunks_exact(6) {
                    out_keys.push([
                        decode_fixed16_signed(u16::from_le_bytes([chunk[0], chunk[1]])),
                        decode_fixed16_signed(u16::from_le_bytes([chunk[2], chunk[3]])),
                        decode_fixed16_signed(u16::from_le_bytes([chunk[4], chunk[5]])),
                    ]);
                }
            } else {
                let stride = active_axes * 2;
                let total = checked_key_bytes(n, stride, "per-track translation Fixed48")?;
                let payload = checked_slice(stream, pos, total, "per-track translation Fixed48")?;
                pos += total;
                out_keys.reserve(n);
                let mx = (hdr.mask & 1) != 0;
                let my = (hdr.mask & 2) != 0;
                let mz = (hdr.mask & 4) != 0;
                for chunk in payload.chunks_exact(stride) {
                    let mut cur = 0usize;
                    let x = if mx {
                        let v = decode_fixed16_signed(u16::from_le_bytes([chunk[cur], chunk[cur + 1]]));
                        cur += 2;
                        v
                    } else {
                        0.0
                    };
                    let y = if my {
                        let v = decode_fixed16_signed(u16::from_le_bytes([chunk[cur], chunk[cur + 1]]));
                        cur += 2;
                        v
                    } else {
                        0.0
                    };
                    let z = if mz {
                        decode_fixed16_signed(u16::from_le_bytes([chunk[cur], chunk[cur + 1]]))
                    } else {
                        0.0
                    };
                    out_keys.push([x, y, z]);
                }
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!(
                "per-track translation {other:?}"
            )));
        }
    }

    if hdr.has_time_table {
        let e = decode_time_table_into(stream, pos, n, frame_count, track, out_times)?;
        Ok((true, e))
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "per-track translation padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        Ok((false, e))
    }
}

fn decode_per_track_rotation_into(
    stream: &[u8],
    offset: i32,
    frame_count: usize,
    track: usize,
    out_keys: &mut Vec<[f32; 4]>,
    out_times: &mut Vec<u16>,
) -> Result<(bool, usize), AnimSeqError> {
    out_keys.clear();
    out_times.clear();
    if offset < 0 {
        return Ok((false, 0));
    }
    let start = offset as usize;
    let hdr = parse_per_track_header(stream, start, track)?;
    let n = hdr.num_keys;
    let mut pos = start + 4;

    match hdr.format {
        CompressionFormat::Identity => {
            if hdr.has_time_table {
                let aligned = align4(pos)?;
                let byte_len = checked_key_bytes(n, if frame_count > 255 { 2 } else { 1 }, "key time table")?;
                checked_slice(stream, aligned, byte_len, "key time table")?;
            } else {
                let e = align4(pos)?;
                if e > stream.len() {
                    return Err(AnimSeqError::TruncatedStream {
                        context: "per-track rotation padding",
                        needed: e - pos,
                        available: stream.len().saturating_sub(pos),
                    });
                }
            }
            out_keys.resize(n, [0.0, 0.0, 0.0, 1.0]);
        }
        CompressionFormat::None => {
            let total = checked_key_bytes(n, 16, "per-track rotation None")?;
            let payload = checked_slice(stream, pos, total, "per-track rotation None")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(16) {
                let q = [
                    parse_f32_le(&chunk[0..4], "per-track rotation None")?,
                    parse_f32_le(&chunk[4..8], "per-track rotation None")?,
                    parse_f32_le(&chunk[8..12], "per-track rotation None")?,
                    parse_f32_le(&chunk[12..16], "per-track rotation None")?,
                ];
                out_keys.push(normalize_quat_f32(q).ok_or_else(|| {
                    AnimSeqError::MalformedTrackData {
                        track,
                        reason: "non-unit per-track ACF_None quaternion".into(),
                    }
                })?);
            }
        }
        CompressionFormat::Float96NoW => {
            let active_axes = hdr.mask.count_ones() as usize;
            if active_axes == 0 {
                out_keys.resize(n, reconstruct_quat_neg_w(0.0, 0.0, 0.0));
            } else if hdr.mask == 0x7 {
                let total = checked_key_bytes(n, 12, "per-track rotation Float96NoW")?;
                let payload = checked_slice(stream, pos, total, "per-track rotation Float96NoW")?;
                pos += total;
                out_keys.reserve(n);
                for chunk in payload.chunks_exact(12) {
                    let x = f64::from(parse_f32_le(&chunk[0..4], "per-track rotation Float96NoW")?);
                    let y = f64::from(parse_f32_le(&chunk[4..8], "per-track rotation Float96NoW")?);
                    let z = f64::from(parse_f32_le(&chunk[8..12], "per-track rotation Float96NoW")?);
                    out_keys.push(reconstruct_quat_neg_w(x, y, z));
                }
            } else {
                let stride = active_axes * 4;
                let total = checked_key_bytes(n, stride, "per-track rotation Float96NoW")?;
                let payload = checked_slice(stream, pos, total, "per-track rotation Float96NoW")?;
                pos += total;
                out_keys.reserve(n);
                let mx = (hdr.mask & 1) != 0;
                let my = (hdr.mask & 2) != 0;
                let mz = (hdr.mask & 4) != 0;
                for chunk in payload.chunks_exact(stride) {
                    let mut cur = 0usize;
                    let x = if mx {
                        let v = f64::from(parse_f32_le(
                            &chunk[cur..cur + 4],
                            "per-track rotation Float96NoW",
                        )?);
                        cur += 4;
                        v
                    } else {
                        0.0
                    };
                    let y = if my {
                        let v = f64::from(parse_f32_le(
                            &chunk[cur..cur + 4],
                            "per-track rotation Float96NoW",
                        )?);
                        cur += 4;
                        v
                    } else {
                        0.0
                    };
                    let z = if mz {
                        f64::from(parse_f32_le(
                            &chunk[cur..cur + 4],
                            "per-track rotation Float96NoW",
                        )?)
                    } else {
                        0.0
                    };
                    out_keys.push(reconstruct_quat_neg_w(x, y, z));
                }
            }
        }
        CompressionFormat::Fixed48NoW => {
            let active_axes = hdr.mask.count_ones() as usize;
            if active_axes == 0 {
                out_keys.resize(n, reconstruct_quat_neg_w(0.0, 0.0, 0.0));
            } else if hdr.mask == 0x7 {
                let total = checked_key_bytes(n, 6, "per-track rotation Fixed48NoW")?;
                let payload = checked_slice(stream, pos, total, "per-track rotation Fixed48NoW")?;
                pos += total;
                out_keys.reserve(n);
                for chunk in payload.chunks_exact(6) {
                    let x = f64::from(decode_fixed16_signed(u16::from_le_bytes([chunk[0], chunk[1]])));
                    let y = f64::from(decode_fixed16_signed(u16::from_le_bytes([chunk[2], chunk[3]])));
                    let z = f64::from(decode_fixed16_signed(u16::from_le_bytes([chunk[4], chunk[5]])));
                    out_keys.push(reconstruct_quat_neg_w(x, y, z));
                }
            } else {
                let stride = active_axes * 2;
                let total = checked_key_bytes(n, stride, "per-track rotation Fixed48NoW")?;
                let payload = checked_slice(stream, pos, total, "per-track rotation Fixed48NoW")?;
                pos += total;
                out_keys.reserve(n);
                let mx = (hdr.mask & 1) != 0;
                let my = (hdr.mask & 2) != 0;
                let mz = (hdr.mask & 4) != 0;
                for chunk in payload.chunks_exact(stride) {
                    let mut cur = 0usize;
                    let x = if mx {
                        let v = f64::from(decode_fixed16_signed(u16::from_le_bytes([
                            chunk[cur],
                            chunk[cur + 1],
                        ])));
                        cur += 2;
                        v
                    } else {
                        0.0
                    };
                    let y = if my {
                        let v = f64::from(decode_fixed16_signed(u16::from_le_bytes([
                            chunk[cur],
                            chunk[cur + 1],
                        ])));
                        cur += 2;
                        v
                    } else {
                        0.0
                    };
                    let z = if mz {
                        f64::from(decode_fixed16_signed(u16::from_le_bytes([
                            chunk[cur],
                            chunk[cur + 1],
                        ])))
                    } else {
                        0.0
                    };
                    out_keys.push(reconstruct_quat_neg_w(x, y, z));
                }
            }
        }
        CompressionFormat::IntervalFixed32NoW => {
            let mut origins = [0.0f64; 3];
            let mut extents = [0.0f64; 3];
            for axis in 0..3 {
                if (hdr.mask & (1 << axis)) != 0 {
                    let pair = checked_slice(
                        stream,
                        pos,
                        8,
                        "per-track rotation IntervalFixed32 header",
                    )?;
                    origins[axis] = f64::from(parse_f32_le(
                        &pair[0..4],
                        "per-track rotation IntervalFixed32 origin",
                    )?);
                    extents[axis] = f64::from(parse_f32_le(
                        &pair[4..8],
                        "per-track rotation IntervalFixed32 extent",
                    )?);
                    pos = pos.checked_add(8).ok_or_else(|| {
                        AnimSeqError::InvalidMetadata(
                            "per-track rotation IntervalFixed32 offset overflow".into(),
                        )
                    })?;
                }
            }
            let total = checked_key_bytes(n, 4, "per-track rotation IntervalFixed32 key")?;
            let payload =
                checked_slice(stream, pos, total, "per-track rotation IntervalFixed32 key")?;
            pos = pos.checked_add(total).ok_or_else(|| {
                AnimSeqError::InvalidMetadata(
                    "per-track rotation IntervalFixed32 offset overflow".into(),
                )
            })?;
            out_keys.reserve(n);
            if hdr.mask == 0x7 {
                for chunk in payload.chunks_exact(4) {
                    let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    out_keys.push(unpack_interval_quat_full(packed, origins, extents));
                }
            } else {
                for chunk in payload.chunks_exact(4) {
                    let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    out_keys.push(unpack_interval_quat_f64(packed, origins, extents, hdr.mask));
                }
            }
        }
        CompressionFormat::Fixed32NoW => {
            let total = checked_key_bytes(n, 4, "per-track rotation Fixed32NoW")?;
            let payload = checked_slice(stream, pos, total, "per-track rotation Fixed32NoW")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(unpack_fixed32_quat(packed));
            }
        }
        CompressionFormat::Float32NoW => {
            let total = checked_key_bytes(n, 4, "per-track rotation Float32NoW")?;
            let payload = checked_slice(stream, pos, total, "per-track rotation Float32NoW")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(unpack_float32_quat(packed));
            }
        }
        CompressionFormat::PolarEncoded32 => {
            let total = checked_key_bytes(n, 4, "per-track rotation PolarEncoded32")?;
            let payload = checked_slice(stream, pos, total, "per-track rotation PolarEncoded32")?;
            pos += total;
            out_keys.reserve(n);
            let theta_lut = polar32_theta_lut();
            let w_lut = polar32_w_lut();
            for chunk in payload.chunks_exact(4) {
                let packed = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out_keys.push(decode_polar32_with_luts(packed, theta_lut, w_lut));
            }
        }
        CompressionFormat::PolarEncoded48 => {
            let total = checked_key_bytes(n, 6, "per-track rotation PolarEncoded48")?;
            let payload = checked_slice(stream, pos, total, "per-track rotation PolarEncoded48")?;
            pos += total;
            out_keys.reserve(n);
            for chunk in payload.chunks_exact(6) {
                out_keys.push(decode_polar48(chunk, track)?);
            }
        }
        other => {
            return Err(AnimSeqError::UnsupportedFormat(format!(
                "per-track rotation {other:?}"
            )));
        }
    }

    if hdr.has_time_table {
        let e = decode_time_table_into(stream, pos, n, frame_count, track, out_times)?;
        Ok((true, e))
    } else {
        let e = align4(pos)?;
        if e > stream.len() {
            return Err(AnimSeqError::TruncatedStream {
                context: "per-track rotation padding",
                needed: e - pos,
                available: stream.len().saturating_sub(pos),
            });
        }
        Ok((false, e))
    }
}

/// Unpacks `ACF_IntervalFixed32NoW` translation (all 3 axes active): X in bits 0..10 (10-bit),
/// Y in bits 10..21 (11-bit), Z in bits 21..32 (11-bit).
#[inline]
fn unpack_interval_vec3_full(packed: u32, origins: [f64; 3], extents: [f64; 3]) -> [f32; 3] {
    let x10 = packed & 0x3FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z11 = (packed >> 21) & 0x7FF;
    [
        (origins[0] + extents[0] * ((f64::from(x10) - 511.0) / 511.0)) as f32,
        (origins[1] + extents[1] * ((f64::from(y11) - 1023.0) / 1023.0)) as f32,
        (origins[2] + extents[2] * ((f64::from(z11) - 1023.0) / 1023.0)) as f32,
    ]
}

/// Unpacks `ACF_IntervalFixed32NoW` translation with partial axis `mask`.
#[inline]
fn unpack_interval_vec3_f64(
    packed: u32,
    origins: [f64; 3],
    extents: [f64; 3],
    mask: u8,
) -> [f32; 3] {
    let x10 = packed & 0x3FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z11 = (packed >> 21) & 0x7FF;
    let x = if (mask & 1) != 0 {
        (origins[0] + extents[0] * ((f64::from(x10) - 511.0) / 511.0)) as f32
    } else {
        0.0
    };
    let y = if (mask & 2) != 0 {
        (origins[1] + extents[1] * ((f64::from(y11) - 1023.0) / 1023.0)) as f32
    } else {
        0.0
    };
    let z = if (mask & 4) != 0 {
        (origins[2] + extents[2] * ((f64::from(z11) - 1023.0) / 1023.0)) as f32
    } else {
        0.0
    };
    [x, y, z]
}

/// Unpacks `ACF_IntervalFixed32NoW` rotation (all 3 axes active; **UNVERIFIED** in BL2 packages):
/// X in bits 21..32 (11-bit), Y in bits 10..21 (11-bit), Z in bits 0..10 (10-bit).
#[inline]
fn unpack_interval_quat_full(packed: u32, origins: [f64; 3], extents: [f64; 3]) -> [f32; 4] {
    let x11 = (packed >> 21) & 0x7FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z10 = packed & 0x3FF;
    let x = origins[0] + extents[0] * ((f64::from(x11) - 1023.0) / 1023.0);
    let y = origins[1] + extents[1] * ((f64::from(y11) - 1023.0) / 1023.0);
    let z = origins[2] + extents[2] * ((f64::from(z10) - 511.0) / 511.0);
    reconstruct_quat_neg_w(x, y, z)
}

/// Unpacks `ACF_IntervalFixed32NoW` rotation with partial axis `mask` (**UNVERIFIED** in BL2 packages).
#[inline]
fn unpack_interval_quat_f64(
    packed: u32,
    origins: [f64; 3],
    extents: [f64; 3],
    mask: u8,
) -> [f32; 4] {
    let x11 = (packed >> 21) & 0x7FF;
    let y11 = (packed >> 10) & 0x7FF;
    let z10 = packed & 0x3FF;
    let x = if (mask & 1) != 0 {
        origins[0] + extents[0] * ((f64::from(x11) - 1023.0) / 1023.0)
    } else {
        0.0
    };
    let y = if (mask & 2) != 0 {
        origins[1] + extents[1] * ((f64::from(y11) - 1023.0) / 1023.0)
    } else {
        0.0
    };
    let z = if (mask & 4) != 0 {
        origins[2] + extents[2] * ((f64::from(z10) - 511.0) / 511.0)
    } else {
        0.0
    };
    reconstruct_quat_neg_w(x, y, z)
}

/// Unpacks `ACF_Fixed32NoW` rotation (**UNVERIFIED** in BL2 packages): X=11, Y=11, Z=10 bits in `[-1, 1]`.
#[inline]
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
#[inline]
fn unpack_float32_quat(packed: u32) -> [f32; 4] {
    let x = decode_quat_minifloat((packed >> 21) & 0x7FF, 7);
    let y = decode_quat_minifloat((packed >> 10) & 0x7FF, 7);
    let z = decode_quat_minifloat(packed & 0x3FF, 6);
    reconstruct_quat_neg_w(x, y, z)
}

#[inline]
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

#[inline]
fn decode_fixed16_signed(raw: u16) -> f32 {
    ((f64::from(raw) - 32767.0) / 32767.0) as f32
}

/// Reconstructs a unit quaternion from UE3 `*NoW` `(x, y, z)` where `w = -sqrt(max(0, 1 - x^2 - y^2 - z^2))`.
/// Canonicalizes the sign by negating to `[-x, -y, -z, +w]` (identical 3D rotation, `w >= 0`).
#[inline]
fn reconstruct_quat_neg_w(x: f64, y: f64, z: f64) -> [f32; 4] {
    let w_sq = (1.0 - (x * x + y * y + z * z)).max(0.0);
    let w = sqrt_f64(w_sq);
    normalize_quat_f64([-x, -y, -z, w])
}

/// Cached `(sin(theta), cos(theta))` for every `ACF_PolarEncoded32` ring `0..=511` (8 KiB).
fn polar32_theta_lut() -> &'static [(f64, f64); 512] {
    static LUT: OnceLock<Box<[(f64, f64); 512]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = Box::new([(0.0f64, 0.0f64); 512]);
        for (ring, slot) in table.iter_mut().enumerate() {
            let theta = (f64::from(ring as u32) / 511.0) * POLAR_HALF_PI;
            *slot = (sin_f64(theta), cos_f64(theta));
        }
        table
    })
}

/// Cached `(w, rad)` for every `ACF_PolarEncoded32` 11-bit `w` code `0..=2047` (32 KiB).
fn polar32_w_lut() -> &'static [(f64, f64); 2048] {
    static LUT: OnceLock<Box<[(f64, f64); 2048]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = Box::new([(0.0f64, 0.0f64); 2048]);
        for (b11, slot) in table.iter_mut().enumerate() {
            let uw = f64::from(b11 as u32) / 2047.0;
            let w = 1.0 - uw * uw;
            let rad = sqrt_f64((1.0 - w * w).max(0.0));
            *slot = (w, rad);
        }
        table
    })
}

#[inline]
fn decode_polar32_with_luts(
    packed: u32,
    theta_lut: &[(f64, f64); 512],
    w_lut: &[(f64, f64); 2048],
) -> [f32; 4] {
    let sx = if ((packed >> 31) & 1) != 0 { 1.0 } else { -1.0 };
    let sy = if ((packed >> 30) & 1) != 0 { 1.0 } else { -1.0 };
    let sz = if ((packed >> 29) & 1) != 0 { 1.0 } else { -1.0 };
    let b18 = (packed >> 11) & 0x3_FFFF;
    let b11 = (packed & 0x7FF) as usize;
    if b11 == 0 && b18 == 0 {
        return [
            (sx * 0.0) as f32,
            (sy * 0.0) as f32,
            (sz * 0.0) as f32,
            1.0f32,
        ];
    }
    let (w, rad) = w_lut.get(b11).copied().unwrap_or((1.0, 0.0));
    let ring = isqrt_u32(b18);
    if ring == 0 {
        return normalize_quat_f64([sx * 0.0, sy * 0.0, sz * rad, w]);
    }
    let rem = b18 - ring * ring;
    let (st, ct) = theta_lut.get(ring as usize).copied().unwrap_or((0.0, 1.0));
    let (cp, sp) = if rem == 0 {
        (1.0, 0.0)
    } else {
        let phi = (f64::from(rem) / f64::from(2 * ring)) * POLAR_HALF_PI;
        (cos_f64(phi), sin_f64(phi))
    };
    let rad_st = rad * st;
    normalize_quat_f64([sx * rad_st * cp, sy * rad_st * sp, sz * rad * ct, w])
}

/// Decodes Gearbox's `ACF_PolarEncoded32` (4 bytes `u32`):
/// - bits 31..29: sign bits of `(x, y, z)` (`1 => +`, `0 => -`)
/// - bits 28..11 (18 bits): concentric-ring polar index (`ring = isqrt(b18)` in `0..=511`, `rem = b18 - ring^2`)
/// - bits 10..0 (11 bits): `u_w = b11 / 2047.0`, `w = 1.0 - u_w^2`
///
/// Fitted to `1.47e-6` against cooked BL2 packages; **UNVERIFIED** in the running game.
pub fn decode_polar32(packed: u32) -> [f32; 4] {
    decode_polar32_with_luts(packed, polar32_theta_lut(), polar32_w_lut())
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
    if b16 == 0 && idx == 0 {
        return Ok([
            (sx * 0.0) as f32,
            (sy * 0.0) as f32,
            (sz * 0.0) as f32,
            1.0f32,
        ]);
    }
    let ring = isqrt_u32(idx);
    if ring > 16383 {
        return Err(AnimSeqError::MalformedTrackData {
            track,
            reason: format!("PolarEncoded48 ring {ring} exceeds 16383"),
        });
    }
    let uw = f64::from(b16) / 65535.0;
    let w = 1.0 - uw * uw;
    let rad = sqrt_f64((1.0 - w * w).max(0.0));
    if ring == 0 {
        return Ok(normalize_quat_f64([sx * 0.0, sy * 0.0, sz * rad, w]));
    }
    let rem = idx - ring * ring;
    let theta = (f64::from(ring) / 16383.0) * POLAR_HALF_PI;
    let st = sin_f64(theta);
    let ct = cos_f64(theta);
    let (cp, sp) = if rem == 0 {
        (1.0, 0.0)
    } else {
        let phi = (f64::from(rem) / f64::from(2 * ring)) * POLAR_HALF_PI;
        (cos_f64(phi), sin_f64(phi))
    };
    let rad_st = rad * st;
    Ok(normalize_quat_f64([
        sx * rad_st * cp,
        sy * rad_st * sp,
        sz * rad * ct,
        w,
    ]))
}

#[inline]
fn isqrt_u32(n: u32) -> u32 {
    n.isqrt()
}

#[cfg(test)]
fn all_finite_3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn normalize_quat_f32(q: [f32; 4]) -> Option<[f32; 4]> {
    if !(q[0].is_finite() && q[1].is_finite() && q[2].is_finite() && q[3].is_finite()) {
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
    (out[0].is_finite() && out[1].is_finite() && out[2].is_finite() && out[3].is_finite())
        .then_some(out)
}

#[inline]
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
    if out[0].is_finite() && out[1].is_finite() && out[2].is_finite() && out[3].is_finite() {
        out
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

enum SlerpMode {
    Linear,
    Spherical { theta: f64, sin_theta: f64 },
    Degenerate,
}

/// Precomputed quaternion SLERP span for a pair `(a, b)`, hoisting `dot`, sign-alignment,
/// `acos_f64(dot)`, and `sin_f64(theta)` once per keyframe interval instead of once per frame.
struct SlerpSpan {
    a: [f32; 4],
    qa: [f64; 4],
    qb: [f64; 4],
    mode: SlerpMode,
}

impl SlerpSpan {
    fn new(a: [f32; 4], b: [f32; 4]) -> Self {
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
            qb = [-qb[0], -qb[1], -qb[2], -qb[3]];
        }
        let mode = if dot > 0.9995 {
            SlerpMode::Linear
        } else {
            let theta = acos_f64(dot.clamp(-1.0, 1.0));
            let sin_theta = sin_f64(theta);
            if sin_theta.abs() <= 1e-12 {
                SlerpMode::Degenerate
            } else {
                SlerpMode::Spherical { theta, sin_theta }
            }
        };
        Self { a, qa, qb, mode }
    }

    #[inline]
    fn sample(&self, t: f64) -> [f32; 4] {
        match self.mode {
            SlerpMode::Linear => {
                let inv = 1.0 - t;
                normalize_quat_f64([
                    self.qa[0] * inv + self.qb[0] * t,
                    self.qa[1] * inv + self.qb[1] * t,
                    self.qa[2] * inv + self.qb[2] * t,
                    self.qa[3] * inv + self.qb[3] * t,
                ])
            }
            SlerpMode::Spherical { theta, sin_theta } => {
                let s0 = sin_f64((1.0 - t) * theta) / sin_theta;
                let s1 = sin_f64(t * theta) / sin_theta;
                normalize_quat_f64([
                    self.qa[0] * s0 + self.qb[0] * s1,
                    self.qa[1] * s0 + self.qb[1] * s1,
                    self.qa[2] * s0 + self.qb[2] * s1,
                    self.qa[3] * s0 + self.qb[3] * s1,
                ])
            }
            SlerpMode::Degenerate => self.a,
        }
    }
}

#[inline]
fn store_track_rot(is_root: bool, q: [f32; 4]) -> [f32; 4] {
    // AnimSet::bind keeps track 0 (root) as-is and conjugates every non-root bone (track > 0).
    if is_root { q } else { conjugate(q) }
}

/// Resamples decoded translation keys for `track` directly into `out_keys` (zero intermediate allocations).
fn write_resampled_translations(
    out_keys: &mut [RawKey],
    track: usize,
    track_count: usize,
    frame_count: usize,
    keys: &[[f32; 3]],
    times: Option<&[u16]>,
) -> Result<(), AnimSeqError> {
    if keys.is_empty() || frame_count == 0 {
        // `out_keys` is pre-initialized with `[0.0; 3]` translations.
        return Ok(());
    }
    let required = frame_count
        .checked_mul(track_count)
        .ok_or_else(|| AnimSeqError::InvalidMetadata("resample buffer size overflow".into()))?;
    if track >= track_count || out_keys.len() < required {
        return Err(AnimSeqError::MalformedTrackData {
            track,
            reason: "translation output buffer smaller than frame_count * track_count".into(),
        });
    }
    if keys.len() == 1 {
        let v = keys[0];
        if v[0].to_bits() == 0 && v[1].to_bits() == 0 && v[2].to_bits() == 0 {
            return Ok(());
        }
        let mut dst = track;
        for _ in 0..frame_count {
            out_keys[dst].translation = v;
            dst += track_count;
        }
        return Ok(());
    }
    if let Some(ts) = times {
        if ts.len() != keys.len() {
            return Err(AnimSeqError::MalformedTrackData {
                track,
                reason: "translation time table length mismatch".into(),
            });
        }
        let last = ts.len() - 1;
        let t_first = usize::from(ts[0]);
        let t_last = usize::from(ts[last]);
        let mut idx = 0usize;
        let mut dst = track;
        for frame in 0..frame_count {
            let val = if frame <= t_first {
                keys[0]
            } else if frame >= t_last {
                keys[last]
            } else {
                while idx < ts.len() && usize::from(ts[idx]) < frame {
                    idx += 1;
                }
                let t_hi = usize::from(ts[idx]);
                if t_hi == frame {
                    keys[idx]
                } else {
                    let i0 = idx - 1;
                    let t_lo = usize::from(ts[i0]);
                    let span = (t_hi - t_lo) as f64;
                    let alpha = if span > 0.0 {
                        (((frame - t_lo) as f64) / span).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    lerp_vec3(keys[i0], keys[idx], alpha)
                }
            };
            out_keys[dst].translation = val;
            dst += track_count;
        }
        return Ok(());
    }
    if keys.len() == frame_count {
        let mut dst = track;
        for &v in keys {
            out_keys[dst].translation = v;
            dst += track_count;
        }
        return Ok(());
    }
    let last_frame = (frame_count - 1).max(1) as f64;
    let last_key = (keys.len() - 1) as f64;
    let max_k = keys.len() - 1;
    let mut dst = track;
    for frame in 0..frame_count {
        let pos = (frame as f64) * last_key / last_frame;
        let i0 = (pos as usize).min(max_k);
        let i1 = (i0 + 1).min(max_k);
        let alpha = (pos - i0 as f64).clamp(0.0, 1.0);
        out_keys[dst].translation = lerp_vec3(keys[i0], keys[i1], alpha);
        dst += track_count;
    }
    Ok(())
}

/// Resamples decoded rotation keys for `track` directly into `out_keys` (zero intermediate allocations,
/// monotonic time-table scan, and per-interval SLERP precomputation).
fn write_resampled_rotations(
    out_keys: &mut [RawKey],
    track: usize,
    track_count: usize,
    frame_count: usize,
    keys: &[[f32; 4]],
    times: Option<&[u16]>,
) -> Result<(), AnimSeqError> {
    if frame_count == 0 {
        return Ok(());
    }
    let required = frame_count
        .checked_mul(track_count)
        .ok_or_else(|| AnimSeqError::InvalidMetadata("resample buffer size overflow".into()))?;
    if track >= track_count || out_keys.len() < required {
        return Err(AnimSeqError::MalformedTrackData {
            track,
            reason: "rotation output buffer smaller than frame_count * track_count".into(),
        });
    }
    let is_root = track == 0;
    if keys.is_empty() {
        if is_root {
            // `out_keys` is pre-initialized with `[0.0, 0.0, 0.0, 1.0]` rotations.
            return Ok(());
        }
        let ident = conjugate([0.0, 0.0, 0.0, 1.0]);
        let mut dst = track;
        for _ in 0..frame_count {
            out_keys[dst].rotation = ident;
            dst += track_count;
        }
        return Ok(());
    }
    if keys.len() == 1 {
        let rot = store_track_rot(is_root, keys[0]);
        let mut dst = track;
        for _ in 0..frame_count {
            out_keys[dst].rotation = rot;
            dst += track_count;
        }
        return Ok(());
    }
    if let Some(ts) = times {
        if ts.len() != keys.len() {
            return Err(AnimSeqError::MalformedTrackData {
                track,
                reason: "rotation time table length mismatch".into(),
            });
        }
        let last = ts.len() - 1;
        let t_first = usize::from(ts[0]);
        let t_last = usize::from(ts[last]);
        let first_rot = store_track_rot(is_root, keys[0]);
        let last_rot = store_track_rot(is_root, keys[last]);
        let mut idx = 0usize;
        let mut cached_span: Option<(usize, SlerpSpan)> = None;
        let mut dst = track;
        for frame in 0..frame_count {
            let rot = if frame <= t_first {
                first_rot
            } else if frame >= t_last {
                last_rot
            } else {
                while idx < ts.len() && usize::from(ts[idx]) < frame {
                    idx += 1;
                }
                let t_hi = usize::from(ts[idx]);
                if t_hi == frame {
                    store_track_rot(is_root, keys[idx])
                } else {
                    let i0 = idx - 1;
                    let t_lo = usize::from(ts[i0]);
                    let span_len = (t_hi - t_lo) as f64;
                    let alpha = if span_len > 0.0 {
                        (((frame - t_lo) as f64) / span_len).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    if alpha <= 0.0 {
                        store_track_rot(is_root, keys[i0])
                    } else if alpha >= 1.0 {
                        store_track_rot(is_root, keys[idx])
                    } else {
                        let slerp = match &mut cached_span {
                            Some((c_i0, s)) if *c_i0 == i0 => s,
                            slot => &slot.insert((i0, SlerpSpan::new(keys[i0], keys[idx]))).1,
                        };
                        store_track_rot(is_root, slerp.sample(alpha))
                    }
                }
            };
            out_keys[dst].rotation = rot;
            dst += track_count;
        }
        return Ok(());
    }
    if keys.len() == frame_count {
        let mut dst = track;
        if is_root {
            for &q in keys {
                out_keys[dst].rotation = q;
                dst += track_count;
            }
        } else {
            for &q in keys {
                out_keys[dst].rotation = conjugate(q);
                dst += track_count;
            }
        }
        return Ok(());
    }
    let last_frame = (frame_count - 1).max(1) as f64;
    let last_key = (keys.len() - 1) as f64;
    let max_k = keys.len() - 1;
    let mut cached_span: Option<(usize, usize, SlerpSpan)> = None;
    let mut dst = track;
    for frame in 0..frame_count {
        let pos = (frame as f64) * last_key / last_frame;
        let i0 = (pos as usize).min(max_k);
        let i1 = (i0 + 1).min(max_k);
        let alpha = (pos - i0 as f64).clamp(0.0, 1.0);
        let q = if alpha <= 0.0 {
            keys[i0]
        } else if alpha >= 1.0 {
            keys[i1]
        } else {
            let slerp = match &mut cached_span {
                Some((c_i0, c_i1, s)) if *c_i0 == i0 && *c_i1 == i1 => s,
                slot => &slot.insert((i0, i1, SlerpSpan::new(keys[i0], keys[i1]))).2,
            };
            slerp.sample(alpha)
        };
        out_keys[dst].rotation = store_track_rot(is_root, q);
        dst += track_count;
    }
    Ok(())
}

#[cfg(test)]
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

#[inline]
fn lerp_vec3(a: [f32; 3], b: [f32; 3], t: f64) -> [f32; 3] {
    let inv = 1.0 - t;
    [
        (f64::from(a[0]) * inv + f64::from(b[0]) * t) as f32,
        (f64::from(a[1]) * inv + f64::from(b[1]) * t) as f32,
        (f64::from(a[2]) * inv + f64::from(b[2]) * t) as f32,
    ]
}

#[cfg(test)]
fn slerp_quat(a: [f32; 4], b: [f32; 4], t: f64) -> [f32; 4] {
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    SlerpSpan::new(a, b).sample(t)
}

#[cfg(test)]
#[path = "anim_seq/tests.rs"]
mod tests;
