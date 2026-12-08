//! Clean-room Wwise `.pck` (`AKPK`) and `.bnk` (version 62) audio container reader.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `A1` (`lane/a1-wwise-audio-crates`).
//!
//! Pure Rust using only `std` and `ow-core` (zero third-party dependencies). Implements the fitted container
//! layouts and structural oracles documented in `docs/verification/SLICE_AUDIO_CHAIN.md` and
//! `tools/audio_census.py` for Borderlands 2's base-game Wwise archives (`Audio_Banks.pck`, `Audio_Streaming.pck`,
//! `English(US)/Audio_Banks.pck`, `English(US)/Audio_Streaming.pck`).
//!
//! ## Verification status
//! - `AKPK` header/table tiling, `BKHD`/`DIDX`/`DATA`/`HIRC`/`STID` chunk layouts, and 32-bit FNV-1 hashing of
//!   lower-cased event and bank names match the census oracles on the installed game (`SLICE_AUDIO_CHAIN.md`).
//! - Container child extraction scans for `[u32 count][u32 id; count]` runs matching known audio-node IDs in the
//!   same bank rather than decoding every variable-length Wwise bank-v62 node parameter block (**UNVERIFIED** as
//!   the engine's exact selection/routing rule; random/switch/layer selection rules remain **UNVERIFIED**).
//! - Action type `0x0403` is treated as Play (the action type seen on play actions in BL2's install; **UNVERIFIED**
//!   name).

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use ow_core::{DetMap, DetSet};

/// FNV-1 32-bit offset basis (`2166136261`).
const FNV1_32_OFFSET_BASIS: u32 = 0x811c_9dc5;
/// FNV-1 32-bit prime (`16777619`).
const FNV1_32_PRIME: u32 = 0x0100_0193;

/// Wwise HIRC object type tags observed in BL2 bank version 62.
pub const HIRC_SETTINGS: u8 = 0x01;
pub const HIRC_SOUND: u8 = 0x02;
pub const HIRC_ACTION: u8 = 0x03;
pub const HIRC_EVENT: u8 = 0x04;
pub const HIRC_RAN_SEQ_CNTR: u8 = 0x05;
pub const HIRC_SWITCH_CNTR: u8 = 0x06;
pub const HIRC_ACTOR_MIXER: u8 = 0x07;
pub const HIRC_BUS: u8 = 0x08;
pub const HIRC_LAYER_CNTR: u8 = 0x09;

/// Action type value observed on Play actions in BL2 bank version 62 (UNVERIFIED name).
pub const HIRC_ACTION_PLAY: u16 = 0x0403;

/// Wwise plugin ID observed on media-less generator sounds in BL2 (UNVERIFIED).
pub const WWISE_PLUGIN_GENERATOR: u32 = 0x0065_0002;

/// Maximum container recursion depth while walking HIRC graphs.
const MAX_HIRC_DEPTH: usize = 16;

/// Maximum child count accepted by the HIRC container child-list heuristic (UNVERIFIED bound).
const MAX_CONTAINER_CHILDREN: usize = 512;

/// Base-game `.pck` archive relative paths under `<cooked_dir>`, in deterministic load order.
pub const BASE_PCK_PATHS: [&str; 4] = [
    "Audio_Banks.pck",
    "Audio_Streaming.pck",
    "English(US)/Audio_Banks.pck",
    "English(US)/Audio_Streaming.pck",
];

/// Errors returned while reading or indexing Wwise `.pck` / `.bnk` archives.
#[derive(Debug)]
pub enum WwiseError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    PathCase(ow_core::install::PathCaseError),
    InvalidMagic {
        expected: &'static str,
        got: [u8; 4],
    },
    Truncated {
        context: &'static str,
        needed: u64,
        available: u64,
    },
    Malformed {
        context: &'static str,
        detail: String,
    },
    NotFound {
        kind: &'static str,
        id: u32,
    },
    NoArchivesFound(PathBuf),
}

impl fmt::Display for WwiseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WwiseError::Io { path, source } => write!(f, "{}: {source}", path.display()),
            WwiseError::PathCase(e) => write!(f, "{e}"),
            WwiseError::InvalidMagic { expected, got } => {
                write!(f, "invalid magic: expected {expected:?}, got {got:?}")
            }
            WwiseError::Truncated { context, needed, available } => {
                write!(f, "{context}: truncated (needed {needed} bytes, available {available})")
            }
            WwiseError::Malformed { context, detail } => write!(f, "{context}: {detail}"),
            WwiseError::NotFound { kind, id } => write!(f, "{kind} 0x{id:08x} ({id}) not found"),
            WwiseError::NoArchivesFound(dir) => {
                write!(f, "no base-game Wwise .pck archives found under {}", dir.display())
            }
        }
    }
}

impl std::error::Error for WwiseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WwiseError::Io { source, .. } => Some(source),
            WwiseError::PathCase(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ow_core::install::PathCaseError> for WwiseError {
    fn from(e: ow_core::install::PathCaseError) -> Self {
        WwiseError::PathCase(e)
    }
}

/// Computes Wwise's 32-bit FNV-1 hash of the ASCII-lowercased name:
/// multiply by `0x01000193`, then XOR each byte, starting from `0x811c9dc5`.
///
/// Confirmed against `AkEvent.ShortId` and `STID` bank IDs in `SLICE_AUDIO_CHAIN.md`.
pub fn fnv1_32(name: &str) -> u32 {
    let mut h = FNV1_32_OFFSET_BASIS;
    for &b in name.as_bytes() {
        h = h.wrapping_mul(FNV1_32_PRIME);
        h ^= u32::from(b.to_ascii_lowercase());
    }
    h
}

/// Entry inside a `.pck` bank or streaming-sound table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PckEntry {
    pub id: u32,
    pub block_size: u32,
    pub size: u32,
    pub offset: u64,
    pub lang_id: u32,
}

/// Entry inside a `.pck` externals table (empty in BL2 base-game `.pck` files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PckExternalEntry {
    pub id: u64,
    pub block_size: u32,
    pub size: u32,
    pub offset: u64,
    pub lang_id: u32,
}

/// Parsed `AKPK` `.pck` container header and tables, reading payload slices on demand with zero full-file copies.
#[derive(Debug, Clone)]
pub struct PckArchive {
    path: PathBuf,
    file_size: u64,
    header_size: u32,
    version: u32,
    languages: BTreeMap<u32, String>,
    banks: Vec<PckEntry>,
    streams: Vec<PckEntry>,
    externals: Vec<PckExternalEntry>,
    bank_index: DetMap<u32, usize>,
    stream_index: DetMap<u32, usize>,
}

impl PckArchive {
    /// Opens and parses an `AKPK` `.pck` archive header and entry tables without copying its media payloads.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, WwiseError> {
        let path = path.as_ref().to_path_buf();
        let mut file = File::open(&path).map_err(|source| WwiseError::Io { path: path.clone(), source })?;
        let file_size = file
            .metadata()
            .map_err(|source| WwiseError::Io { path: path.clone(), source })?
            .len();
        Self::parse_from_reader(path, file_size, &mut file)
    }

    /// Parses the `AKPK` header and tables from any `Read` source with a known total byte length.
    fn parse_from_reader<R: Read>(path: PathBuf, file_size: u64, reader: &mut R) -> Result<Self, WwiseError> {
        if file_size < 28 {
            return Err(WwiseError::Truncated { context: "AKPK header", needed: 28, available: file_size });
        }
        let mut head = [0u8; 28];
        reader
            .read_exact(&mut head)
            .map_err(|source| WwiseError::Io { path: path.clone(), source })?;
        let magic: [u8; 4] = [head[0], head[1], head[2], head[3]];
        if &magic != b"AKPK" {
            return Err(WwiseError::InvalidMagic { expected: "AKPK", got: magic });
        }

        let header_size = read_u32_le(&head, 4);
        let version = read_u32_le(&head, 8);
        let lang_size = read_u32_le(&head, 12);
        let bank_size = read_u32_le(&head, 16);
        let sound_size = read_u32_le(&head, 20);
        let ext_size = read_u32_le(&head, 24);

        let tables_total = u64::from(lang_size)
            .checked_add(u64::from(bank_size))
            .and_then(|v| v.checked_add(u64::from(sound_size)))
            .and_then(|v| v.checked_add(u64::from(ext_size)))
            .ok_or_else(|| WwiseError::Malformed {
                context: "AKPK header",
                detail: "table size sum overflow".to_string(),
            })?;

        let header_end = 8u64.checked_add(u64::from(header_size)).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK header",
            detail: "header_size overflow".to_string(),
        })?;
        let expected_tables_end = 28u64.checked_add(tables_total).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK header",
            detail: "tables_end overflow".to_string(),
        })?;
        if expected_tables_end > header_end {
            return Err(WwiseError::Malformed {
                context: "AKPK header",
                detail: format!(
                    "table sizes ({tables_total} + 28) exceed declared header end ({header_end})"
                ),
            });
        }
        if header_end > file_size {
            return Err(WwiseError::Truncated {
                context: "AKPK tables",
                needed: header_end,
                available: file_size,
            });
        }

        let tables_len = usize::try_from(tables_total).map_err(|_| WwiseError::Malformed {
            context: "AKPK tables",
            detail: "table buffer too large for platform".to_string(),
        })?;
        let mut tables = vec![0u8; tables_len];
        reader
            .read_exact(&mut tables)
            .map_err(|source| WwiseError::Io { path: path.clone(), source })?;

        let lang_len = lang_size as usize;
        let bank_len = bank_size as usize;
        let sound_len = sound_size as usize;
        let ext_len = ext_size as usize;

        let lang_slice = &tables[0..lang_len];
        let bank_slice = &tables[lang_len..lang_len + bank_len];
        let sound_slice = &tables[lang_len + bank_len..lang_len + bank_len + sound_len];
        let ext_slice = &tables[lang_len + bank_len + sound_len..lang_len + bank_len + sound_len + ext_len];

        let languages = parse_language_map(lang_slice)?;
        let banks = parse_entry_table("AKPK bank table", bank_slice, header_end, file_size)?;
        let streams = parse_entry_table("AKPK streaming table", sound_slice, header_end, file_size)?;
        let externals = parse_externals_table(ext_slice, header_end, file_size)?;

        let mut bank_index = DetMap::default();
        for (idx, entry) in banks.iter().enumerate() {
            bank_index.entry(entry.id).or_insert(idx);
        }
        let mut stream_index = DetMap::default();
        for (idx, entry) in streams.iter().enumerate() {
            stream_index.entry(entry.id).or_insert(idx);
        }

        Ok(Self {
            path,
            file_size,
            header_size,
            version,
            languages,
            banks,
            streams,
            externals,
            bank_index,
            stream_index,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_size(&self) -> u64 {
        self.file_size
    }

    pub fn header_size(&self) -> u32 {
        self.header_size
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn languages(&self) -> &BTreeMap<u32, String> {
        &self.languages
    }

    pub fn banks(&self) -> &[PckEntry] {
        &self.banks
    }

    pub fn streams(&self) -> &[PckEntry] {
        &self.streams
    }

    pub fn externals(&self) -> &[PckExternalEntry] {
        &self.externals
    }

    pub fn find_bank(&self, bank_id: u32) -> Option<&PckEntry> {
        self.bank_index.get(&bank_id).map(|&idx| &self.banks[idx])
    }

    pub fn find_stream(&self, source_id: u32) -> Option<&PckEntry> {
        self.stream_index.get(&source_id).map(|&idx| &self.streams[idx])
    }

    /// Reads an exact byte slice from this `.pck` archive with strict bounds checking and no full-file copy.
    pub fn read_range(&self, offset: u64, size: u32) -> Result<Vec<u8>, WwiseError> {
        let end = offset.checked_add(u64::from(size)).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK read_range",
            detail: "offset + size overflow".to_string(),
        })?;
        if end > self.file_size {
            return Err(WwiseError::Truncated {
                context: "AKPK read_range",
                needed: end,
                available: self.file_size,
            });
        }
        let mut file = File::open(&self.path).map_err(|source| WwiseError::Io {
            path: self.path.clone(),
            source,
        })?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|source| WwiseError::Io { path: self.path.clone(), source })?;
        let mut buf = vec![0u8; size as usize];
        file.read_exact(&mut buf)
            .map_err(|source| WwiseError::Io { path: self.path.clone(), source })?;
        Ok(buf)
    }

    /// Reads the raw `.bnk` bytes for `bank_id` directly from its byte span in the `.pck` file.
    pub fn read_bank(&self, bank_id: u32) -> Result<Vec<u8>, WwiseError> {
        let entry = self
            .find_bank(bank_id)
            .ok_or(WwiseError::NotFound { kind: "bank", id: bank_id })?;
        self.read_range(entry.offset, entry.size)
    }

    /// Reads the raw streamed `.wem` bytes for `source_id` directly from its byte span in the `.pck` file.
    pub fn read_stream(&self, source_id: u32) -> Result<Vec<u8>, WwiseError> {
        let entry = self
            .find_stream(source_id)
            .ok_or(WwiseError::NotFound { kind: "stream", id: source_id })?;
        self.read_range(entry.offset, entry.size)
    }
}

/// Media index entry from a bank's `DIDX` chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DidxEntry {
    pub source_id: u32,
    /// Offset relative to the start of the bank's `DATA` chunk payload.
    pub offset: u32,
    pub size: u32,
}

/// Decoded HIRC Sound (`0x02`) object (BL2 bank version 62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HircSound {
    pub id: u32,
    pub plugin_id: u32,
    /// `0` = in-bank (`DIDX`/`DATA`), non-zero = streamed/prefetch (`Audio_Streaming.pck`).
    pub stream_type: u32,
    pub source_id: u32,
}

/// Decoded HIRC Action (`0x03`) object (BL2 bank version 62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HircAction {
    pub id: u32,
    pub action_type: u16,
    pub target_id: u32,
    /// Bank ID present on standard 17-byte Play (`0x0403`) actions.
    pub bank_id: Option<u32>,
}

/// Decoded HIRC Event (`0x04`) object (BL2 bank version 62).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircEvent {
    pub id: u32,
    pub action_ids: Vec<u32>,
}

/// HIRC container object (`RanSeqCntr` `0x05`, `SwitchCntr` `0x06`, `ActorMixer` `0x07`, `LayerCntr` `0x09`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircContainer {
    pub id: u32,
    pub kind: u8,
    /// Raw HIRC body (starting with `id: u32`) kept for child-list extraction without full v62 parameter parsing.
    body: Vec<u8>,
}

/// Parsed Wwise sound bank (`BKHD`, `DIDX`, `DATA`, `HIRC`, `STID`).
#[derive(Debug, Clone)]
pub struct WwiseBank {
    pub version: u32,
    pub bank_id: u32,
    /// Offset of the `DATA` chunk payload relative to the start of the bank, if a `DATA` chunk is present.
    pub data_offset: Option<u64>,
    pub data_size: u32,
    /// Embedded `DATA` payload when parsed from an in-memory byte slice; `None` when indexed lazily from `.pck`.
    data: Option<Vec<u8>>,
    pub didx: DetMap<u32, DidxEntry>,
    pub stid_names: BTreeMap<u32, String>,
    pub events: DetMap<u32, HircEvent>,
    pub actions: DetMap<u32, HircAction>,
    pub sounds: DetMap<u32, HircSound>,
    pub containers: DetMap<u32, HircContainer>,
    /// All HIRC audio-node IDs (`Sound` + container types) in this bank, used by container child extraction.
    audio_node_ids: DetSet<u32>,
    /// Total HIRC objects parsed (including Settings, Bus, etc.).
    pub hirc_object_count: usize,
}

impl WwiseBank {
    /// Parses a complete `.bnk` byte slice (including keeping the `DATA` payload for direct `.wem` extraction).
    pub fn parse(bytes: &[u8]) -> Result<Self, WwiseError> {
        let mut cursor = std::io::Cursor::new(bytes);
        Self::parse_from_reader(&mut cursor, 0, bytes.len() as u64, true, Path::new("<memory>"))
    }

    /// Parses bank metadata (`BKHD`, `DIDX`, `HIRC`, `STID`) from a seekable reader, skipping `DATA` bytes.
    pub fn parse_metadata_from_reader<R: Read + Seek>(
        reader: &mut R,
        base_offset: u64,
        bank_size: u64,
        path: &Path,
    ) -> Result<Self, WwiseError> {
        Self::parse_from_reader(reader, base_offset, bank_size, false, path)
    }

    fn parse_from_reader<R: Read + Seek>(
        reader: &mut R,
        base_offset: u64,
        bank_size: u64,
        load_data: bool,
        path: &Path,
    ) -> Result<Self, WwiseError> {
        let mut version = 0u32;
        let mut bank_id = 0u32;
        let mut saw_bkhd = false;
        let mut data_offset = None;
        let mut data_size = 0u32;
        let mut data = None;
        let mut didx = DetMap::default();
        let mut stid_names = BTreeMap::new();
        let mut events = DetMap::default();
        let mut actions = DetMap::default();
        let mut sounds = DetMap::default();
        let mut containers = DetMap::default();
        let mut audio_node_ids = DetSet::default();
        let mut hirc_object_count = 0usize;

        let mut pos = 0u64;
        while pos < bank_size {
            if pos + 8 > bank_size {
                return Err(WwiseError::Truncated {
                    context: "BNK chunk header",
                    needed: pos + 8,
                    available: bank_size,
                });
            }
            reader
                .seek(SeekFrom::Start(base_offset + pos))
                .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
            let mut ch = [0u8; 8];
            reader
                .read_exact(&mut ch)
                .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
            let tag = [ch[0], ch[1], ch[2], ch[3]];
            let chunk_len = read_u32_le(&ch, 4);
            let payload_start = pos + 8;
            let payload_end = payload_start.checked_add(u64::from(chunk_len)).ok_or_else(|| {
                WwiseError::Malformed {
                    context: "BNK chunk",
                    detail: "chunk length overflow".to_string(),
                }
            })?;
            if payload_end > bank_size {
                return Err(WwiseError::Truncated {
                    context: "BNK chunk payload",
                    needed: payload_end,
                    available: bank_size,
                });
            }

            match &tag {
                b"BKHD" => {
                    if chunk_len < 8 {
                        return Err(WwiseError::Truncated {
                            context: "BKHD chunk",
                            needed: 8,
                            available: u64::from(chunk_len),
                        });
                    }
                    let mut buf = [0u8; 8];
                    reader
                        .read_exact(&mut buf)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    version = read_u32_le(&buf, 0);
                    bank_id = read_u32_le(&buf, 4);
                    saw_bkhd = true;
                }
                b"DIDX" => {
                    let mut buf = vec![0u8; chunk_len as usize];
                    reader
                        .read_exact(&mut buf)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    parse_didx(&buf, &mut didx)?;
                }
                b"DATA" => {
                    data_offset = Some(payload_start);
                    data_size = chunk_len;
                    if load_data {
                        let mut buf = vec![0u8; chunk_len as usize];
                        reader
                            .read_exact(&mut buf)
                            .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                        data = Some(buf);
                    }
                }
                b"HIRC" => {
                    let mut buf = vec![0u8; chunk_len as usize];
                    reader
                        .read_exact(&mut buf)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    hirc_object_count = parse_hirc(
                        &buf,
                        &mut events,
                        &mut actions,
                        &mut sounds,
                        &mut containers,
                        &mut audio_node_ids,
                    )?;
                }
                b"STID" => {
                    let mut buf = vec![0u8; chunk_len as usize];
                    reader
                        .read_exact(&mut buf)
                        .map_err(|source| WwiseError::Io { path: path.to_path_buf(), source })?;
                    parse_stid(&buf, &mut stid_names)?;
                }
                _ => {
                    // Skip unknown or unused chunks (e.g. ENVS, FXPR, INIT).
                }
            }

            pos = payload_end;
        }

        if !saw_bkhd {
            return Err(WwiseError::Malformed {
                context: "WwiseBank",
                detail: "missing required BKHD chunk".to_string(),
            });
        }

        // Validate every DIDX entry stays within DATA if DATA is present.
        if !didx.is_empty() {
            if data_offset.is_none() {
                return Err(WwiseError::Malformed {
                    context: "WwiseBank",
                    detail: "DIDX entries present without a DATA chunk".to_string(),
                });
            }
            for entry in didx.values() {
                let end = u64::from(entry.offset)
                    .checked_add(u64::from(entry.size))
                    .ok_or_else(|| WwiseError::Malformed {
                        context: "DIDX",
                        detail: "entry offset + size overflow".to_string(),
                    })?;
                if end > u64::from(data_size) {
                    return Err(WwiseError::Truncated {
                        context: "DIDX entry in DATA",
                        needed: end,
                        available: u64::from(data_size),
                    });
                }
            }
        }

        Ok(Self {
            version,
            bank_id,
            data_offset,
            data_size,
            data,
            didx,
            stid_names,
            events,
            actions,
            sounds,
            containers,
            audio_node_ids,
            hirc_object_count,
        })
    }

    /// Returns the primary bank name from `STID` matching `self.bank_id`, if present.
    pub fn name(&self) -> Option<&str> {
        self.stid_names.get(&self.bank_id).map(String::as_str)
    }

    /// Reads an embedded `.wem` from this bank's in-memory `DATA` buffer (only available when parsed via [`Self::parse`]).
    pub fn read_in_bank_wem(&self, source_id: u32) -> Result<&[u8], WwiseError> {
        let entry = self
            .didx
            .get(&source_id)
            .ok_or(WwiseError::NotFound { kind: "DIDX source", id: source_id })?;
        let data = self.data.as_deref().ok_or_else(|| WwiseError::Malformed {
            context: "WwiseBank::read_in_bank_wem",
            detail: "bank metadata was parsed without loading DATA; read through WwiseAudioStore::read_wem".to_string(),
        })?;
        let start = entry.offset as usize;
        let end = start + entry.size as usize;
        data.get(start..end).ok_or(WwiseError::Truncated {
            context: "DATA slice",
            needed: end as u64,
            available: data.len() as u64,
        })
    }

    /// Extracts child audio-node IDs for a HIRC container (`RanSeqCntr`, `SwitchCntr`, `ActorMixer`, `LayerCntr`).
    ///
    /// UNVERIFIED heuristic matching `tools/audio_census.py`: locates the longest `[u32 count][u32 id; count]`
    /// run inside the container body whose IDs all exist in this bank's audio-node set (excluding self).
    pub fn container_children(&self, container_id: u32) -> Vec<u32> {
        let Some(container) = self.containers.get(&container_id) else {
            return Vec::new();
        };
        extract_container_children(&container.body, container.id, &self.audio_node_ids)
    }

    /// Walks an Event ID inside this bank: Event -> Play Actions -> Sound / Containers -> leaf [`HircSound`]s.
    pub fn resolve_event_sounds(&self, event_id: u32) -> Vec<HircSound> {
        let Some(event) = self.events.get(&event_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &action_id in &event.action_ids {
            let Some(action) = self.actions.get(&action_id) else {
                continue;
            };
            if action.action_type != HIRC_ACTION_PLAY {
                continue;
            }
            let mut visited = DetSet::default();
            self.collect_leaf_sounds(action.target_id, 0, &mut visited, &mut out);
        }
        out
    }

    fn collect_leaf_sounds(
        &self,
        node_id: u32,
        depth: usize,
        visited: &mut DetSet<u32>,
        out: &mut Vec<HircSound>,
    ) {
        if depth > MAX_HIRC_DEPTH || !visited.insert(node_id) {
            return;
        }
        if let Some(&sound) = self.sounds.get(&node_id) {
            out.push(sound);
            return;
        }
        if let Some(container) = self.containers.get(&node_id) {
            let children = extract_container_children(&container.body, container.id, &self.audio_node_ids);
            for child_id in children {
                self.collect_leaf_sounds(child_id, depth + 1, visited, out);
            }
        }
    }
}

/// Reference to a single `.wem` media source resolved from a Wwise event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WwiseSourceRef {
    /// Owning bank ID (from `BKHD`).
    pub bank_id: u32,
    /// Wwise media source ID (`DIDX` source ID if `in_bank`, else streaming table ID).
    pub source_id: u32,
    /// `true` if stored inside the bank's `DIDX`/`DATA` chunk; `false` if streamed from `Audio_Streaming.pck`.
    pub in_bank: bool,
}

/// Indexed bank entry inside [`WwiseAudioStore`].
#[derive(Debug, Clone)]
struct IndexedBank {
    pck_index: usize,
    pck_entry: PckEntry,
    bank: WwiseBank,
}

/// High-level Wwise audio store across a Borderlands 2 install's base `.pck` archives.
///
/// Opens `Audio_Banks.pck`, `Audio_Streaming.pck`, `English(US)/Audio_Banks.pck`, and
/// `English(US)/Audio_Streaming.pck` (case-insensitively via `ow_core::install::resolve`), indexes all banks
/// and streaming tables without reading `DATA` payloads, and resolves events to `.wem` bytes on demand.
#[derive(Debug, Clone)]
pub struct WwiseAudioStore {
    pcks: Vec<PckArchive>,
    banks: Vec<IndexedBank>,
    bank_by_id: DetMap<u32, usize>,
    event_to_banks: DetMap<u32, Vec<usize>>,
    streams_by_lang_id: DetMap<(u32, u32), (usize, PckEntry)>,
    streams_by_id: DetMap<u32, (usize, PckEntry)>,
}

impl WwiseAudioStore {
    /// Opens and indexes the base-game `.pck` archives under `cooked_dir` (`WillowGame/CookedPCConsole`).
    pub fn open(cooked_dir: impl AsRef<Path>) -> Result<Self, WwiseError> {
        let cooked_dir = cooked_dir.as_ref();
        let mut pcks = Vec::new();
        for rel in BASE_PCK_PATHS {
            if let Some(found) = ow_core::install::resolve(cooked_dir, rel)?
                && found.is_file()
            {
                pcks.push(PckArchive::open(found)?);
            }
        }
        if pcks.is_empty() {
            return Err(WwiseError::NoArchivesFound(cooked_dir.to_path_buf()));
        }

        let mut banks = Vec::new();
        let mut bank_by_id = DetMap::default();
        let mut event_to_banks: DetMap<u32, Vec<usize>> = DetMap::default();
        let mut streams_by_lang_id = DetMap::default();
        let mut streams_by_id = DetMap::default();

        for (pck_index, pck) in pcks.iter().enumerate() {
            for &stream in pck.streams() {
                streams_by_lang_id
                    .entry((stream.lang_id, stream.id))
                    .or_insert((pck_index, stream));
                streams_by_id.entry(stream.id).or_insert((pck_index, stream));
            }
            if pck.banks().is_empty() {
                continue;
            }
            let mut file = File::open(pck.path()).map_err(|source| WwiseError::Io {
                path: pck.path().to_path_buf(),
                source,
            })?;
            for &entry in pck.banks() {
                let bank = WwiseBank::parse_metadata_from_reader(
                    &mut file,
                    entry.offset,
                    u64::from(entry.size),
                    pck.path(),
                )?;
                let idx = banks.len();
                bank_by_id.entry(bank.bank_id).or_insert(idx);
                // Keep event-to-bank lists deterministic by iterating sorted event IDs.
                let mut event_ids: Vec<u32> = bank.events.keys().copied().collect();
                event_ids.sort_unstable();
                for eid in event_ids {
                    event_to_banks.entry(eid).or_default().push(idx);
                }
                banks.push(IndexedBank { pck_index, pck_entry: entry, bank });
            }
        }

        Ok(Self {
            pcks,
            banks,
            bank_by_id,
            event_to_banks,
            streams_by_lang_id,
            streams_by_id,
        })
    }

    /// Number of opened `.pck` archives.
    pub fn pck_count(&self) -> usize {
        self.pcks.len()
    }

    /// Number of indexed Wwise banks.
    pub fn bank_count(&self) -> usize {
        self.banks.len()
    }

    /// Number of indexed streaming sound entries.
    pub fn stream_count(&self) -> usize {
        self.streams_by_id.len()
    }

    /// Number of distinct Wwise Event IDs across all indexed banks.
    pub fn event_count(&self) -> usize {
        self.event_to_banks.len()
    }

    /// Lists all named banks (`(bank_id, name)`) from `STID` chunks, sorted deterministically by name then ID.
    pub fn list_bank_names(&self) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        for indexed in &self.banks {
            if let Some(name) = indexed.bank.name() {
                out.push((indexed.bank.bank_id, name.to_string()));
            }
        }
        out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// Looks up a bank by its numeric ID (`BKHD` bank ID).
    pub fn bank(&self, bank_id: u32) -> Option<&WwiseBank> {
        self.bank_by_id.get(&bank_id).map(|&idx| &self.banks[idx].bank)
    }

    /// Looks up a bank by its name (hashed via [`fnv1_32`]).
    pub fn find_bank_by_name(&self, bank_name: &str) -> Option<&WwiseBank> {
        self.bank(fnv1_32(bank_name))
    }

    /// Resolves a Wwise event name (hashed with [`fnv1_32`]) to all distinct playable `.wem` sources across banks.
    ///
    /// If the exact name is not found and begins with the UE3 `AkEvent` object-name prefix `"Ak_"`
    /// (case-insensitive; `SLICE_AUDIO_CHAIN.md` notes all 47 slice `AkEvent`s strip `Ak_` for their Wwise name),
    /// this falls back to resolving the suffix without `"Ak_"`.
    pub fn resolve_event_sources(&self, event_name: &str) -> Vec<WwiseSourceRef> {
        let direct = self.resolve_event_by_id(fnv1_32(event_name));
        if !direct.is_empty() {
            return direct;
        }
        if event_name.len() > 3 && event_name.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            return self.resolve_event_by_id(fnv1_32(&event_name[3..]));
        }
        Vec::new()
    }

    /// Resolves a numeric Wwise event ID across all indexed banks to distinct playable `.wem` sources.
    pub fn resolve_event_by_id(&self, event_id: u32) -> Vec<WwiseSourceRef> {
        let Some(bank_indices) = self.event_to_banks.get(&event_id) else {
            return Vec::new();
        };
        let mut seen = DetSet::default();
        let mut out = Vec::new();
        for &bank_idx in bank_indices {
            let indexed = &self.banks[bank_idx];
            let sounds = indexed.bank.resolve_event_sounds(event_id);
            for snd in sounds {
                if snd.plugin_id == WWISE_PLUGIN_GENERATOR {
                    continue;
                }
                let src_ref = if snd.stream_type == 0 {
                    if indexed.bank.didx.contains_key(&snd.source_id) {
                        Some(WwiseSourceRef {
                            bank_id: indexed.bank.bank_id,
                            source_id: snd.source_id,
                            in_bank: true,
                        })
                    } else {
                        None
                    }
                } else if self.has_stream(indexed.pck_entry.lang_id, snd.source_id) {
                    Some(WwiseSourceRef {
                        bank_id: indexed.bank.bank_id,
                        source_id: snd.source_id,
                        in_bank: false,
                    })
                } else if indexed.bank.didx.contains_key(&snd.source_id) {
                    Some(WwiseSourceRef {
                        bank_id: indexed.bank.bank_id,
                        source_id: snd.source_id,
                        in_bank: true,
                    })
                } else {
                    None
                };

                if let Some(r) = src_ref
                    && seen.insert((r.source_id, r.in_bank))
                {
                    out.push(r);
                }
            }
        }
        out
    }

    /// Reads the raw `.wem` bytes for a [`WwiseSourceRef`] (from `DIDX`+`DATA` if `in_bank`, else from streaming `.pck`).
    pub fn read_wem(&self, src: &WwiseSourceRef) -> Result<Vec<u8>, WwiseError> {
        if src.in_bank {
            let &bank_idx = self
                .bank_by_id
                .get(&src.bank_id)
                .ok_or(WwiseError::NotFound { kind: "bank", id: src.bank_id })?;
            let indexed = &self.banks[bank_idx];
            let didx_entry = indexed
                .bank
                .didx
                .get(&src.source_id)
                .ok_or(WwiseError::NotFound { kind: "DIDX source", id: src.source_id })?;
            let data_rel = indexed.bank.data_offset.ok_or_else(|| WwiseError::Malformed {
                context: "read_wem",
                detail: format!("bank 0x{:08x} has no DATA chunk", src.bank_id),
            })?;
            let abs_offset = indexed
                .pck_entry
                .offset
                .checked_add(data_rel)
                .and_then(|v| v.checked_add(u64::from(didx_entry.offset)))
                .ok_or_else(|| WwiseError::Malformed {
                    context: "read_wem",
                    detail: "in-bank wem offset overflow".to_string(),
                })?;
            self.pcks[indexed.pck_index].read_range(abs_offset, didx_entry.size)
        } else {
            let lang_id = self
                .bank_by_id
                .get(&src.bank_id)
                .map(|&idx| self.banks[idx].pck_entry.lang_id)
                .unwrap_or(0);
            let &(pck_idx, entry) = self
                .streams_by_lang_id
                .get(&(lang_id, src.source_id))
                .or_else(|| self.streams_by_lang_id.get(&(0, src.source_id)))
                .or_else(|| self.streams_by_id.get(&src.source_id))
                .ok_or(WwiseError::NotFound { kind: "stream source", id: src.source_id })?;
            self.pcks[pck_idx].read_range(entry.offset, entry.size)
        }
    }

    fn has_stream(&self, lang_id: u32, source_id: u32) -> bool {
        self.streams_by_lang_id.contains_key(&(lang_id, source_id))
            || self.streams_by_lang_id.contains_key(&(0, source_id))
            || self.streams_by_id.contains_key(&source_id)
    }
}

/// Summary parsed from a `.wem` RIFF/WAVE header (for diagnostics and tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WemHeaderInfo {
    pub format_tag: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub fmt_size: u32,
    pub data_size: u32,
    /// Total sample count read at `fmt + 0x18` for Wwise Vorbis (`0xFFFF`) headers.
    pub vorbis_samples: Option<u32>,
}

/// Parses basic RIFF/WAVE header metadata from a `.wem` blob without decoding audio.
pub fn parse_wem_header(bytes: &[u8]) -> Result<WemHeaderInfo, WwiseError> {
    if bytes.len() < 12 {
        return Err(WwiseError::Truncated {
            context: "RIFF header",
            needed: 12,
            available: bytes.len() as u64,
        });
    }
    let riff_magic = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if &riff_magic != b"RIFF" {
        return Err(WwiseError::InvalidMagic { expected: "RIFF", got: riff_magic });
    }
    let wave_magic = [bytes[8], bytes[9], bytes[10], bytes[11]];
    if &wave_magic != b"WAVE" {
        return Err(WwiseError::InvalidMagic { expected: "WAVE", got: wave_magic });
    }

    let mut pos = 12usize;
    let mut format_tag = None;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut fmt_size = 0u32;
    let mut vorbis_samples = None;
    let mut data_size = 0u32;

    while pos + 8 <= bytes.len() {
        let tag = &bytes[pos..pos + 4];
        let len = read_u32_le(bytes, pos + 4) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(len);
        if body_end > bytes.len() {
            return Err(WwiseError::Truncated {
                context: "RIFF chunk",
                needed: body_end as u64,
                available: bytes.len() as u64,
            });
        }
        if tag == b"fmt " {
            if len < 16 {
                return Err(WwiseError::Truncated {
                    context: "RIFF fmt chunk",
                    needed: 16,
                    available: len as u64,
                });
            }
            let ftag = read_u16_le(bytes, body_start);
            channels = read_u16_le(bytes, body_start + 2);
            sample_rate = read_u32_le(bytes, body_start + 4);
            bits_per_sample = read_u16_le(bytes, body_start + 14);
            fmt_size = len as u32;
            format_tag = Some(ftag);
            if ftag == 0xFFFF && len >= 0x1c {
                vorbis_samples = Some(read_u32_le(bytes, body_start + 0x18));
            }
        } else if tag == b"data" {
            data_size = len as u32;
            if format_tag.is_some() {
                break;
            }
        }
        pos = body_end.saturating_add(len & 1);
    }

    let format_tag = format_tag.ok_or_else(|| WwiseError::Malformed {
        context: "RIFF WAVE",
        detail: "missing fmt chunk".to_string(),
    })?;
    Ok(WemHeaderInfo {
        format_tag,
        channels,
        sample_rate,
        bits_per_sample,
        fmt_size,
        data_size,
        vorbis_samples,
    })
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

fn parse_language_map(data: &[u8]) -> Result<BTreeMap<u32, String>, WwiseError> {
    if data.is_empty() {
        return Ok(BTreeMap::new());
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context: "AKPK language map",
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    let table_end = 4usize
        .checked_add(count.checked_mul(8).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK language map",
            detail: "language count overflow".to_string(),
        })?)
        .ok_or_else(|| WwiseError::Malformed {
            context: "AKPK language map",
            detail: "language table size overflow".to_string(),
        })?;
    if table_end > data.len() {
        return Err(WwiseError::Truncated {
            context: "AKPK language entries",
            needed: table_end as u64,
            available: data.len() as u64,
        });
    }

    let mut out = BTreeMap::new();
    for i in 0..count {
        let off = read_u32_le(data, 4 + i * 8) as usize;
        let lang_id = read_u32_le(data, 8 + i * 8);
        if off >= data.len() {
            return Err(WwiseError::Malformed {
                context: "AKPK language string",
                detail: format!("string offset {off} out of bounds ({})", data.len()),
            });
        }
        let mut units = Vec::new();
        let mut cursor = off;
        let mut terminated = false;
        while cursor + 2 <= data.len() {
            let unit = read_u16_le(data, cursor);
            cursor += 2;
            if unit == 0 {
                terminated = true;
                break;
            }
            units.push(unit);
        }
        if !terminated {
            return Err(WwiseError::Malformed {
                context: "AKPK language string",
                detail: "unterminated UTF-16LE string".to_string(),
            });
        }
        out.insert(lang_id, String::from_utf16_lossy(&units));
    }
    Ok(out)
}

fn parse_entry_table(
    context: &'static str,
    data: &[u8],
    header_end: u64,
    file_size: u64,
) -> Result<Vec<PckEntry>, WwiseError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context,
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    let needed = 4usize
        .checked_add(count.checked_mul(20).ok_or_else(|| WwiseError::Malformed {
            context,
            detail: "entry count overflow".to_string(),
        })?)
        .ok_or_else(|| WwiseError::Malformed {
            context,
            detail: "table byte size overflow".to_string(),
        })?;
    if needed > data.len() {
        return Err(WwiseError::Truncated {
            context,
            needed: needed as u64,
            available: data.len() as u64,
        });
    }

    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = 4 + i * 20;
        let id = read_u32_le(data, base);
        let block_size = read_u32_le(data, base + 4);
        let size = read_u32_le(data, base + 8);
        let start_block = read_u32_le(data, base + 12);
        let lang_id = read_u32_le(data, base + 16);
        if block_size == 0 {
            return Err(WwiseError::Malformed {
                context,
                detail: format!("entry 0x{id:08x} has block_size 0"),
            });
        }
        let offset = u64::from(start_block).checked_mul(u64::from(block_size)).ok_or_else(|| {
            WwiseError::Malformed {
                context,
                detail: format!("entry 0x{id:08x} offset overflow"),
            }
        })?;
        let end = offset.checked_add(u64::from(size)).ok_or_else(|| WwiseError::Malformed {
            context,
            detail: format!("entry 0x{id:08x} end overflow"),
        })?;
        if offset < header_end || end > file_size {
            return Err(WwiseError::Malformed {
                context,
                detail: format!(
                    "entry 0x{id:08x} span [{offset}..{end}) outside payload [{header_end}..{file_size})"
                ),
            });
        }
        entries.push(PckEntry { id, block_size, size, offset, lang_id });
    }
    Ok(entries)
}

fn parse_externals_table(
    data: &[u8],
    header_end: u64,
    file_size: u64,
) -> Result<Vec<PckExternalEntry>, WwiseError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context: "AKPK externals table",
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    // Wwise external entries use 64-bit IDs (24 bytes per entry).
    let needed = 4usize
        .checked_add(count.checked_mul(24).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK externals table",
            detail: "count overflow".to_string(),
        })?)
        .ok_or_else(|| WwiseError::Malformed {
            context: "AKPK externals table",
            detail: "size overflow".to_string(),
        })?;
    if needed > data.len() {
        return Err(WwiseError::Truncated {
            context: "AKPK externals table",
            needed: needed as u64,
            available: data.len() as u64,
        });
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let base = 4 + i * 24;
        let id = read_u64_le(data, base);
        let block_size = read_u32_le(data, base + 8);
        let size = read_u32_le(data, base + 12);
        let start_block = read_u32_le(data, base + 16);
        let lang_id = read_u32_le(data, base + 20);
        if block_size == 0 {
            return Err(WwiseError::Malformed {
                context: "AKPK externals table",
                detail: format!("external 0x{id:016x} has block_size 0"),
            });
        }
        let offset = u64::from(start_block).checked_mul(u64::from(block_size)).ok_or_else(|| {
            WwiseError::Malformed {
                context: "AKPK externals table",
                detail: "offset overflow".to_string(),
            }
        })?;
        let end = offset.checked_add(u64::from(size)).ok_or_else(|| WwiseError::Malformed {
            context: "AKPK externals table",
            detail: "end overflow".to_string(),
        })?;
        if offset < header_end || end > file_size {
            return Err(WwiseError::Malformed {
                context: "AKPK externals table",
                detail: format!("external span [{offset}..{end}) outside payload [{header_end}..{file_size})"),
            });
        }
        out.push(PckExternalEntry { id, block_size, size, offset, lang_id });
    }
    Ok(out)
}

fn parse_didx(data: &[u8], out: &mut DetMap<u32, DidxEntry>) -> Result<(), WwiseError> {
    if !data.len().is_multiple_of(12) {
        return Err(WwiseError::Malformed {
            context: "DIDX",
            detail: format!("chunk length {} is not a multiple of 12", data.len()),
        });
    }
    let count = data.len() / 12;
    for i in 0..count {
        let base = i * 12;
        let source_id = read_u32_le(data, base);
        let offset = read_u32_le(data, base + 4);
        let size = read_u32_le(data, base + 8);
        out.insert(source_id, DidxEntry { source_id, offset, size });
    }
    Ok(())
}

fn parse_stid(data: &[u8], out: &mut BTreeMap<u32, String>) -> Result<(), WwiseError> {
    if data.is_empty() {
        return Ok(());
    }
    if data.len() < 8 {
        return Err(WwiseError::Truncated {
            context: "STID",
            needed: 8,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 4) as usize;
    let mut pos = 8usize;
    for _ in 0..count {
        if pos + 5 > data.len() {
            return Err(WwiseError::Truncated {
                context: "STID entry",
                needed: (pos + 5) as u64,
                available: data.len() as u64,
            });
        }
        let id = read_u32_le(data, pos);
        let name_len = data[pos + 4] as usize;
        pos += 5;
        if pos + name_len > data.len() {
            return Err(WwiseError::Truncated {
                context: "STID string",
                needed: (pos + name_len) as u64,
                available: data.len() as u64,
            });
        }
        let name = String::from_utf8_lossy(&data[pos..pos + name_len]).into_owned();
        pos += name_len;
        out.insert(id, name);
    }
    Ok(())
}

fn parse_hirc(
    data: &[u8],
    events: &mut DetMap<u32, HircEvent>,
    actions: &mut DetMap<u32, HircAction>,
    sounds: &mut DetMap<u32, HircSound>,
    containers: &mut DetMap<u32, HircContainer>,
    audio_node_ids: &mut DetSet<u32>,
) -> Result<usize, WwiseError> {
    if data.is_empty() {
        return Ok(0);
    }
    if data.len() < 4 {
        return Err(WwiseError::Truncated {
            context: "HIRC",
            needed: 4,
            available: data.len() as u64,
        });
    }
    let count = read_u32_le(data, 0) as usize;
    let mut pos = 4usize;
    for _ in 0..count {
        if pos + 5 > data.len() {
            return Err(WwiseError::Truncated {
                context: "HIRC object header",
                needed: (pos + 5) as u64,
                available: data.len() as u64,
            });
        }
        let kind = data[pos];
        let length = read_u32_le(data, pos + 1) as usize;
        pos += 5;
        if length < 4 || pos + length > data.len() {
            return Err(WwiseError::Truncated {
                context: "HIRC object body",
                needed: (pos + length.max(4)) as u64,
                available: data.len() as u64,
            });
        }
        let body = &data[pos..pos + length];
        pos += length;
        let id = read_u32_le(body, 0);

        match kind {
            HIRC_SOUND => {
                if body.len() >= 16 {
                    let plugin_id = read_u32_le(body, 4);
                    let stream_type = read_u32_le(body, 8);
                    let source_id = read_u32_le(body, 12);
                    sounds.insert(id, HircSound { id, plugin_id, stream_type, source_id });
                    audio_node_ids.insert(id);
                }
            }
            HIRC_ACTION => {
                if body.len() >= 10 {
                    let action_type = read_u16_le(body, 4);
                    let target_id = read_u32_le(body, 6);
                    let bank_id = if action_type == HIRC_ACTION_PLAY && body.len() == 17 {
                        Some(read_u32_le(body, 13))
                    } else {
                        None
                    };
                    actions.insert(id, HircAction { id, action_type, target_id, bank_id });
                }
            }
            HIRC_EVENT => {
                if body.len() >= 8 {
                    let action_count = read_u32_le(body, 4) as usize;
                    let needed = 8usize.saturating_add(action_count.saturating_mul(4));
                    if needed <= body.len() {
                        let mut action_ids = Vec::with_capacity(action_count);
                        for i in 0..action_count {
                            action_ids.push(read_u32_le(body, 8 + i * 4));
                        }
                        events.insert(id, HircEvent { id, action_ids });
                    }
                }
            }
            HIRC_RAN_SEQ_CNTR | HIRC_SWITCH_CNTR | HIRC_ACTOR_MIXER | HIRC_LAYER_CNTR => {
                containers.insert(id, HircContainer { id, kind, body: body.to_vec() });
                audio_node_ids.insert(id);
            }
            _ => {}
        }
    }
    Ok(count)
}

fn extract_container_children(body: &[u8], self_id: u32, audio_node_ids: &DetSet<u32>) -> Vec<u32> {
    if body.len() < 12 {
        return Vec::new();
    }
    let mut best: Vec<u32> = Vec::new();
    let max_pos = body.len().saturating_sub(8);
    for pos in 4..=max_pos {
        let n = read_u32_le(body, pos) as usize;
        if n == 0 || n > MAX_CONTAINER_CHILDREN || n <= best.len() {
            continue;
        }
        let end = match pos.checked_add(4).and_then(|p| p.checked_add(n.checked_mul(4)?)) {
            Some(e) if e <= body.len() => e,
            _ => continue,
        };
        let mut all_valid = true;
        let mut candidate = Vec::with_capacity(n);
        let mut cursor = pos + 4;
        while cursor < end {
            let cid = read_u32_le(body, cursor);
            if cid == self_id || !audio_node_ids.contains(&cid) {
                all_valid = false;
                break;
            }
            candidate.push(cid);
            cursor += 4;
        }
        if all_valid && candidate.len() > best.len() {
            best = candidate;
        }
    }
    best
}

#[cfg(test)]
mod tests;
