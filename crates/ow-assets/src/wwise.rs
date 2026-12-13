//! Clean-room Wwise `.pck` (`AKPK`) and `.bnk` (version 62) audio container reader.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lanes `A1` (`lane/a1-wwise-audio-crates`) and `WF3`
//! (`lane/wf3-wwise-zone-music-and-npc-voice`).
//!
//! Pure Rust using only `std` and `ow-core` (zero third-party dependencies). Implements the fitted container
//! layouts and structural oracles documented in `docs/verification/SLICE_AUDIO_CHAIN.md` and
//! `tools/audio_census.py` for Borderlands 2's base-game Wwise archives (`Audio_Banks.pck`, `Audio_Streaming.pck`,
//! `English(US)/Audio_Banks.pck`, `English(US)/Audio_Streaming.pck`).
//!
//! ## Verification status
//! - `AKPK` header/table tiling, `BKHD`/`DIDX`/`DATA`/`HIRC`/`STID` chunk layouts, and 32-bit FNV-1 hashing of
//!   lower-cased event and bank names match the census oracles on the installed game (`SLICE_AUDIO_CHAIN.md`).
//! - Wwise bank-v62 `SwitchCntr` (`0x06`) `NodeBaseParams` + `eGroupType`/`ulGroupID`/`ulDefaultSwitch`/
//!   `bIsContinuousValidation`/`Children`/`SwitchList`/`SwitchParams` layout matches 995/995 `SwitchCntr` objects
//!   across all 100 base-game BL2 banks with zero trailing bytes (`2026-12-08-19-accurate-wwise-switch-and-weapon-audio-attribution.md`).
//! - Other container types (`RanSeqCntr`, `ActorMixer`, `LayerCntr`) and unparsed/synthetic `SwitchCntr` objects
//!   still use the `[u32 count][u32 id; count]` child-list heuristic (**UNVERIFIED** as the engine's exact random/
//!   layer selection rule).
//! - Action type `0x0403` is treated as Play (the action type seen on play actions in BL2's install; **UNVERIFIED**
//!   name). Non-Play actions (e.g. `0x0103` Stop, `0x1204` SetState) are ignored during playback resolution.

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

/// Verified BL2 Wwise switch group ID: `fnv1_32("FirstOrThirdPerson")`.
pub const SWITCH_GROUP_FIRST_OR_THIRD_PERSON: u32 = 0x336a_82e2;
/// Verified BL2 Wwise switch ID: `fnv1_32("FirstPerson")`.
pub const SWITCH_FIRST_PERSON: u32 = 0x47c7_8432;
/// Verified BL2 Wwise switch ID: `fnv1_32("ThirdPerson")`.
pub const SWITCH_THIRD_PERSON: u32 = 0xa4b0_480f;

/// Verified BL2 Wwise surface switch group ID: `fnv1_32("Ground_Textures")`.
pub const SWITCH_GROUP_GROUND_TEXTURES: u32 = 0x2114_eb9f;
/// Verified BL2 surface switch IDs under `Ground_Textures` (all 14 non-empty footstep branches).
pub const SWITCH_PM_CONCRETE: u32 = 0x5ca8_4ed2;
pub const SWITCH_PM_METAL_SOLID: u32 = 0x77e1_9110;
pub const SWITCH_PM_ROCK: u32 = 0x3ae7_4c64;
pub const SWITCH_PM_CARAPACE: u32 = 0x78bb_4a2d;
pub const SWITCH_PM_GRAVEL: u32 = 0x3bca_d936;
pub const SWITCH_PM_DIRT: u32 = 0x69b2_bc78;
pub const SWITCH_PM_GRASS: u32 = 0x2d65_85a7;
pub const SWITCH_PM_MUD: u32 = 0x7465_1f7b;
pub const SWITCH_PM_WOOD: u32 = 0xfdc3_7ae0;
pub const SWITCH_PM_GLASS: u32 = 0x0d58_57f1;
pub const SWITCH_PM_WATER: u32 = 0x845e_88c8;
pub const SWITCH_PM_SNOW: u32 = 0xb20c_f04e;
pub const SWITCH_PM_ICE: u32 = 0x9a6e_5528;
pub const SWITCH_PM_SAND: u32 = 0xd31e_6d29;

/// Returns a human-readable label for known BL2 Wwise switch and switch-group IDs.
pub fn known_switch_name(id: u32) -> Option<&'static str> {
    match id {
        SWITCH_GROUP_FIRST_OR_THIRD_PERSON => Some("FirstOrThirdPerson"),
        SWITCH_FIRST_PERSON => Some("FirstPerson"),
        SWITCH_THIRD_PERSON => Some("ThirdPerson"),
        SWITCH_GROUP_GROUND_TEXTURES => Some("Ground_Textures"),
        SWITCH_PM_CONCRETE => Some("PM_Concrete"),
        SWITCH_PM_METAL_SOLID => Some("PM_Metal_Solid"),
        SWITCH_PM_ROCK => Some("PM_Rock"),
        SWITCH_PM_CARAPACE => Some("PM_Carapace"),
        SWITCH_PM_GRAVEL => Some("PM_Gravel"),
        SWITCH_PM_DIRT => Some("PM_Dirt"),
        SWITCH_PM_GRASS => Some("PM_Grass"),
        SWITCH_PM_MUD => Some("PM_Mud"),
        SWITCH_PM_WOOD => Some("PM_Wood"),
        SWITCH_PM_GLASS => Some("PM_Glass"),
        SWITCH_PM_WATER => Some("PM_Water"),
        SWITCH_PM_SNOW => Some("PM_Snow"),
        SWITCH_PM_ICE => Some("PM_Ice"),
        SWITCH_PM_SAND => Some("PM_Sand"),
        _ => None,
    }
}

/// Wwise plugin ID observed on media-less generator sounds in BL2 (UNVERIFIED).
pub const WWISE_PLUGIN_GENERATOR: u32 = 0x0065_0002;

/// Maximum container recursion depth while walking HIRC graphs.
const MAX_HIRC_DEPTH: usize = 16;

/// Maximum child count accepted by the HIRC container child-list heuristic (UNVERIFIED bound).
const MAX_CONTAINER_CHILDREN: usize = 512;

/// Upper bound on candidate event names inspected in a single [`WwiseAudioStore::resolve_first_matching_event`] call.
const MAX_CANDIDATE_EVENT_SCAN: usize = 256;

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

/// One switch branch (`ulSwitchID` -> child node IDs) inside a parsed Wwise bank v62 `SwitchCntr` (`0x06`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchBranch {
    pub switch_id: u32,
    pub node_ids: Vec<u32>,
}

/// Decoded Wwise bank v62 `SwitchCntr` (`0x06`) routing header and switch table.
///
/// Verified against 995/995 `SwitchCntr` objects across all 100 base-game Borderlands 2 sound banks
/// (`Audio_Banks.pck` and `English(US)/Audio_Banks.pck`) with exact end-of-body agreement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircSwitchContainer {
    pub id: u32,
    /// `0` = Switch group, `1` = State group (stored as `u32` in Wwise bank version 62).
    pub group_type: u32,
    /// FNV-1 32-bit hash of the switch/state group name (e.g. `FirstOrThirdPerson`, `Ground_Textures`).
    pub group_id: u32,
    /// Default switch ID selected when no caller-supplied preferred switch matches.
    pub default_switch: u32,
    pub is_continuous_validation: bool,
    pub children: Vec<u32>,
    pub switch_list: Vec<SwitchBranch>,
}

impl HircSwitchContainer {
    /// Selects the child node IDs for `preferred_switches` (in priority order):
    /// 1. First switch ID in `preferred_switches` that appears in `switch_list` with non-empty `node_ids`.
    /// 2. Otherwise `default_switch` if it appears in `switch_list` with non-empty `node_ids`.
    /// 3. Otherwise falls back to all `children` (only when `switch_list` had no matching non-empty branch).
    ///
    /// Returns `(selected_node_ids, matched_switch_id)`.
    pub fn select_children(&self, preferred_switches: &[u32]) -> (&[u32], Option<u32>) {
        for &pref in preferred_switches {
            if let Some(branch) = self
                .switch_list
                .iter()
                .find(|b| b.switch_id == pref && !b.node_ids.is_empty())
            {
                return (&branch.node_ids, Some(pref));
            }
        }
        if self.default_switch != 0
            && let Some(branch) = self
                .switch_list
                .iter()
                .find(|b| b.switch_id == self.default_switch && !b.node_ids.is_empty())
        {
            return (&branch.node_ids, Some(self.default_switch));
        }
        (&self.children, None)
    }
}

/// Record of one `SwitchCntr` branch choice made while resolving an event (for diagnostics and audit tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchedSwitchTrace {
    pub container_id: u32,
    pub group_id: u32,
    pub matched_switch: Option<u32>,
    pub branch_count: usize,
}

/// Diagnostic trace returned by [`WwiseAudioStore::resolve_event_trace_with_switches`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventResolutionTrace {
    pub bank_id: u32,
    pub bank_name: Option<String>,
    pub play_action_count: usize,
    pub ignored_action_count: usize,
    pub matched_switches: Vec<MatchedSwitchTrace>,
    pub action_layers: Vec<Vec<WwiseSourceRef>>,
    pub sources: Vec<WwiseSourceRef>,
}

/// HIRC container object (`RanSeqCntr` `0x05`, `SwitchCntr` `0x06`, `ActorMixer` `0x07`, `LayerCntr` `0x09`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HircContainer {
    pub id: u32,
    pub kind: u8,
    /// Raw HIRC body (starting with `id: u32`) kept for child-list extraction on containers without full v62 decoding.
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
    /// Fully parsed Wwise bank v62 `SwitchCntr` (`0x06`) objects keyed by container ID.
    pub switch_containers: DetMap<u32, HircSwitchContainer>,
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
        let mut switch_containers = DetMap::default();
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
                        &mut switch_containers,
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
            switch_containers,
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
    /// For parsed Wwise bank v62 `SwitchCntr` objects, returns the parsed `Children` list directly; otherwise
    /// falls back to the `[u32 count][u32 id; count]` heuristic matching `tools/audio_census.py` (**UNVERIFIED**).
    pub fn container_children(&self, container_id: u32) -> Vec<u32> {
        if let Some(sw) = self.switch_containers.get(&container_id) {
            return sw.children.clone();
        }
        let Some(container) = self.containers.get(&container_id) else {
            return Vec::new();
        };
        extract_container_children(&container.body, container.id, &self.audio_node_ids)
    }

    /// Walks an Event ID inside this bank with default `[SWITCH_FIRST_PERSON]` switch priority:
    /// Event -> Play Actions (`0x0403` only) -> Sound / Containers -> leaf [`HircSound`]s.
    pub fn resolve_event_sounds(&self, event_id: u32) -> Vec<HircSound> {
        self.resolve_event_sounds_with_switches(event_id, &[SWITCH_FIRST_PERSON])
    }

    /// Walks an Event ID inside this bank, filtering `SwitchCntr` (`0x06`) branches using `preferred_switches`
    /// (in priority order, falling back to `ulDefaultSwitch`, then all children if unparsed/empty) and following
    /// ONLY `HIRC_ACTION_PLAY` (`0x0403`) actions.
    pub fn resolve_event_sounds_with_switches(&self, event_id: u32, preferred_switches: &[u32]) -> Vec<HircSound> {
        let mut out = Vec::new();
        for layer in self.resolve_event_action_sound_layers(event_id, preferred_switches, None) {
            out.extend(layer);
        }
        out
    }

    /// Walks an Event ID inside this bank and returns one leaf-sound `Vec<HircSound>` per `HIRC_ACTION_PLAY`
    /// (`0x0403`) action, optionally recording `SwitchCntr` decisions in `switch_trace`.
    pub fn resolve_event_action_sound_layers(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
        mut switch_trace: Option<&mut Vec<MatchedSwitchTrace>>,
    ) -> Vec<Vec<HircSound>> {
        let Some(event) = self.events.get(&event_id) else {
            return Vec::new();
        };
        let mut layers = Vec::new();
        for &action_id in &event.action_ids {
            let Some(action) = self.actions.get(&action_id) else {
                continue;
            };
            if action.action_type != HIRC_ACTION_PLAY {
                continue;
            }
            let mut visited = DetSet::default();
            let mut layer = Vec::new();
            self.collect_leaf_sounds(
                action.target_id,
                0,
                preferred_switches,
                &mut visited,
                &mut layer,
                switch_trace.as_deref_mut(),
            );
            if !layer.is_empty() {
                layers.push(layer);
            }
        }
        layers
    }

    fn collect_leaf_sounds(
        &self,
        node_id: u32,
        depth: usize,
        preferred_switches: &[u32],
        visited: &mut DetSet<u32>,
        out: &mut Vec<HircSound>,
        mut switch_trace: Option<&mut Vec<MatchedSwitchTrace>>,
    ) {
        if depth > MAX_HIRC_DEPTH || !visited.insert(node_id) {
            return;
        }
        if let Some(&sound) = self.sounds.get(&node_id) {
            out.push(sound);
            return;
        }
        if let Some(sw) = self.switch_containers.get(&node_id) {
            let (selected, matched) = sw.select_children(preferred_switches);
            if let Some(trace) = switch_trace.as_deref_mut() {
                trace.push(MatchedSwitchTrace {
                    container_id: sw.id,
                    group_id: sw.group_id,
                    matched_switch: matched,
                    branch_count: sw.switch_list.len(),
                });
            }
            for &child_id in selected {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
            }
            return;
        }
        if let Some(container) = self.containers.get(&node_id) {
            let children = extract_container_children(&container.body, container.id, &self.audio_node_ids);
            for child_id in children {
                self.collect_leaf_sounds(
                    child_id,
                    depth + 1,
                    preferred_switches,
                    visited,
                    out,
                    switch_trace.as_deref_mut(),
                );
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

    /// Total number of `HIRC` Event entries summed across all indexed banks.
    ///
    /// Counts shared event IDs once per bank that defines them; see [`Self::event_count`] for distinct event IDs.
    pub fn bank_event_count(&self) -> usize {
        self.banks.iter().map(|indexed| indexed.bank.events.len()).sum()
    }

    /// Returns `true` if any indexed bank contains an `HIRC` Event matching `name` (hashed via [`fnv1_32`],
    /// with the same case-insensitive `"Ak_"` prefix fallback as [`Self::resolve_event_sources_with_switches`]).
    pub fn has_event_name(&self, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        if self.event_to_banks.contains_key(&fnv1_32(name)) {
            return true;
        }
        if name.len() > 3 && name.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            return self.event_to_banks.contains_key(&fnv1_32(&name[3..]));
        }
        false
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

    /// Resolves a Wwise event name (hashed with [`fnv1_32`]) to all distinct playable `.wem` sources across banks,
    /// preferring [`SWITCH_FIRST_PERSON`] on `FirstOrThirdPerson` `SwitchCntr` containers.
    ///
    /// If the exact name is not found and begins with the UE3 `AkEvent` object-name prefix `"Ak_"`
    /// (case-insensitive; `SLICE_AUDIO_CHAIN.md` notes all 47 slice `AkEvent`s strip `Ak_` for their Wwise name),
    /// this falls back to resolving the suffix without `"Ak_"`.
    pub fn resolve_event_sources(&self, event_name: &str) -> Vec<WwiseSourceRef> {
        self.resolve_event_sources_with_switches(event_name, &[SWITCH_FIRST_PERSON])
    }

    /// Resolves a Wwise event name with explicit Wwise switch priorities (`preferred_switches`), following ONLY
    /// `HIRC_ACTION_PLAY` (`0x0403`) actions and selecting matching `SwitchCntr` (`0x06`) branches.
    pub fn resolve_event_sources_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Vec<WwiseSourceRef> {
        let direct = self.resolve_event_by_id_with_switches(fnv1_32(event_name), preferred_switches);
        if !direct.is_empty() {
            return direct;
        }
        if event_name.len() > 3 && event_name.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            return self.resolve_event_by_id_with_switches(fnv1_32(&event_name[3..]), preferred_switches);
        }
        Vec::new()
    }

    /// Resolves a Wwise event name into per-`HIRC_ACTION_PLAY` source layers using `preferred_switches`.
    ///
    /// Multi-action Wwise events (such as `Play_Fs_Walk`, whose Action 0 plays surface footsteps and Action 1 plays
    /// simultaneous armor/cloth foley) return one `Vec<WwiseSourceRef>` per Play action from the first matching bank
    /// with playable audio, allowing callers to trigger one variation per layer simultaneously.
    pub fn resolve_event_action_layers_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Vec<Vec<WwiseSourceRef>> {
        let direct = self.resolve_event_action_layers_by_id(fnv1_32(event_name), preferred_switches);
        if !direct.is_empty() {
            return direct;
        }
        if event_name.len() > 3 && event_name.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            return self.resolve_event_action_layers_by_id(fnv1_32(&event_name[3..]), preferred_switches);
        }
        Vec::new()
    }

    /// Resolves a Wwise event name and returns a detailed [`EventResolutionTrace`] (bank, action counts, matched
    /// `SwitchCntr` branches, per-action layers, and distinct sources) from the winning bank.
    pub fn resolve_event_trace_with_switches(
        &self,
        event_name: &str,
        preferred_switches: &[u32],
    ) -> Option<EventResolutionTrace> {
        if let Some(trace) = self.resolve_event_trace_by_id(fnv1_32(event_name), preferred_switches) {
            return Some(trace);
        }
        if event_name.len() > 3 && event_name.as_bytes()[..3].eq_ignore_ascii_case(b"ak_") {
            return self.resolve_event_trace_by_id(fnv1_32(&event_name[3..]), preferred_switches);
        }
        None
    }

    /// Scans `candidates` in deterministic slice order (bounded to [`MAX_CANDIDATE_EVENT_SCAN`] entries), hashing
    /// each name with [`fnv1_32`] (and `"Ak_"` prefix fallback) and returning the first candidate name and playable
    /// [`WwiseSourceRef`] that resolves under `switches`.
    pub fn resolve_first_matching_event<'a>(
        &self,
        candidates: &[&'a str],
        switches: &[u32],
    ) -> Option<(&'a str, WwiseSourceRef)> {
        for &candidate in candidates.iter().take(MAX_CANDIDATE_EVENT_SCAN) {
            if candidate.is_empty() {
                continue;
            }
            let sources = self.resolve_event_sources_with_switches(candidate, switches);
            if let Some(&first) = sources.first() {
                return Some((candidate, first));
            }
        }
        None
    }

    /// Resolves a numeric Wwise event ID across all indexed banks to distinct playable `.wem` sources
    /// (defaulting to `[SWITCH_FIRST_PERSON]` switch priority).
    pub fn resolve_event_by_id(&self, event_id: u32) -> Vec<WwiseSourceRef> {
        self.resolve_event_by_id_with_switches(event_id, &[SWITCH_FIRST_PERSON])
    }

    /// Resolves a numeric Wwise event ID across all indexed banks with explicit `preferred_switches`.
    pub fn resolve_event_by_id_with_switches(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<WwiseSourceRef> {
        let Some(bank_indices) = self.event_to_banks.get(&event_id) else {
            return Vec::new();
        };
        let mut seen = DetSet::default();
        let mut out = Vec::new();
        for &bank_idx in bank_indices {
            let indexed = &self.banks[bank_idx];
            let sounds = indexed.bank.resolve_event_sounds_with_switches(event_id, preferred_switches);
            for snd in sounds {
                if let Some(r) = self.sound_to_source_ref(indexed, snd)
                    && seen.insert((r.source_id, r.in_bank))
                {
                    out.push(r);
                }
            }
        }
        out
    }

    fn resolve_event_action_layers_by_id(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Vec<Vec<WwiseSourceRef>> {
        self.resolve_event_trace_by_id(event_id, preferred_switches)
            .map(|t| t.action_layers)
            .unwrap_or_default()
    }

    fn resolve_event_trace_by_id(
        &self,
        event_id: u32,
        preferred_switches: &[u32],
    ) -> Option<EventResolutionTrace> {
        let bank_indices = self.event_to_banks.get(&event_id)?;
        for &bank_idx in bank_indices {
            let indexed = &self.banks[bank_idx];
            let Some(event) = indexed.bank.events.get(&event_id) else {
                continue;
            };
            let mut play_action_count = 0usize;
            let mut ignored_action_count = 0usize;
            for &aid in &event.action_ids {
                if let Some(act) = indexed.bank.actions.get(&aid) {
                    if act.action_type == HIRC_ACTION_PLAY {
                        play_action_count += 1;
                    } else {
                        ignored_action_count += 1;
                    }
                }
            }
            let mut matched_switches = Vec::new();
            let sound_layers = indexed.bank.resolve_event_action_sound_layers(
                event_id,
                preferred_switches,
                Some(&mut matched_switches),
            );
            let mut action_layers = Vec::new();
            let mut seen_all = DetSet::default();
            let mut sources = Vec::new();
            for layer_sounds in sound_layers {
                let mut seen_layer = DetSet::default();
                let mut layer_refs = Vec::new();
                for snd in layer_sounds {
                    if let Some(r) = self.sound_to_source_ref(indexed, snd) {
                        if seen_layer.insert((r.source_id, r.in_bank)) {
                            layer_refs.push(r);
                        }
                        if seen_all.insert((r.source_id, r.in_bank)) {
                            sources.push(r);
                        }
                    }
                }
                if !layer_refs.is_empty() {
                    action_layers.push(layer_refs);
                }
            }
            if !sources.is_empty() {
                return Some(EventResolutionTrace {
                    bank_id: indexed.bank.bank_id,
                    bank_name: indexed.bank.name().map(str::to_string),
                    play_action_count,
                    ignored_action_count,
                    matched_switches,
                    action_layers,
                    sources,
                });
            }
        }
        None
    }

    fn sound_to_source_ref(&self, indexed: &IndexedBank, snd: HircSound) -> Option<WwiseSourceRef> {
        if snd.plugin_id == WWISE_PLUGIN_GENERATOR {
            return None;
        }
        if snd.stream_type == 0 {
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
        }
    }

    /// Returns an iterator over all indexed [`WwiseBank`]s (for verification and audit tests).
    pub fn banks(&self) -> impl Iterator<Item = &WwiseBank> {
        self.banks.iter().map(|b| &b.bank)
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
    switch_containers: &mut DetMap<u32, HircSwitchContainer>,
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
                if kind == HIRC_SWITCH_CNTR
                    && let Some(parsed_sw) = parse_switch_container_v62(body)
                {
                    switch_containers.insert(id, parsed_sw);
                }
                containers.insert(id, HircContainer { id, kind, body: body.to_vec() });
                audio_node_ids.insert(id);
            }
            _ => {}
        }
    }
    Ok(count)
}

/// Strictly parses a Wwise bank version 62 `SwitchCntr` (`0x06`) HIRC body (starting at `ulID`).
///
/// Layout verified empirically against 995/995 `SwitchCntr` objects across all 100 base-game BL2 banks
/// (`Audio_Banks.pck` + `English(US)/Audio_Banks.pck`, 0 parse failures, exact end-of-body agreement):
/// - `ulID: u32`
/// - `NodeBaseParams`:
///   - `NodeInitialFxParams`: `bIsOverrideParentFX: u8`, `uNumFx: u8`, if `uNumFx > 0`: `bitsFXBypass: u8` + `uNumFx * 7`
///   - `OverrideBusId: u32`, `DirectParentID: u32`, priority flags (`2` bytes)
///   - `NodeInitialParams`: `cProps: u8` + `cProps * 5`, `cRanged: u8` + `cRanged * 9`
///   - `PositioningParams`: `bOverride: u8`, if non-zero: `bIs3D: u8`; if `0`: `bPanner: u8`; else `e3DPosType: u32`,
///     `uAttenuationID: u32`, `bIsSpatialized: u8`, if `e3DPosType == 3` (GameDefined): `bIsDynamic: u8`, else
///     (UserDefined): 10-byte path header + `nVerts * 16` + `nPlayList * 20`
///   - `AdvSettingsParams`: `9` bytes
///   - `StateChunk`: `ulNumStates: u32` (must be `0`; non-zero StateChunk layout is unobserved in BL2 SwitchCntrs)
///   - `InitialRTPC`: `uNumRTPC: u16`, per RTPC: `13` bytes + `uSize: u16` + `uSize * 12`
/// - `SwitchCntr` fields:
///   - `eGroupType: u32` (`0` = Switch, `1` = State), `ulGroupID: u32`, `ulDefaultSwitch: u32`,
///     `bIsContinuousValidation: u8` (`0` or `1`)
///   - `Children`: `ulNumChilds: u32` + `[u32; ulNumChilds]`
///   - `SwitchList`: `ulNumSwitchGroups: u32` + per group: `ulSwitchID: u32`, `ulNumItems: u32`, `[u32; ulNumItems]`
///   - `SwitchParams`: `ulNumSwitchParams: u32` + `ulNumSwitchParams * 18`
///
/// Returns `None` if any bounds check fails or if the parsed byte cursor does not land on `body.len()`.
pub fn parse_switch_container_v62(body: &[u8]) -> Option<HircSwitchContainer> {
    let take_u8 = |p: &mut usize| -> Option<u8> {
        let b = *body.get(*p)?;
        *p = p.checked_add(1)?;
        Some(b)
    };
    let take_u16 = |p: &mut usize| -> Option<u16> {
        let end = p.checked_add(2)?;
        if end > body.len() {
            return None;
        }
        let v = read_u16_le(body, *p);
        *p = end;
        Some(v)
    };
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let end = p.checked_add(4)?;
        if end > body.len() {
            return None;
        }
        let v = read_u32_le(body, *p);
        *p = end;
        Some(v)
    };
    let skip = |p: &mut usize, n: usize| -> Option<()> {
        let end = p.checked_add(n)?;
        if end > body.len() {
            return None;
        }
        *p = end;
        Some(())
    };

    let mut pos = 0usize;
    let id = take_u32(&mut pos)?;

    // 1. NodeInitialFxParams
    let _b_override_fx = take_u8(&mut pos)?;
    let u_num_fx = usize::from(take_u8(&mut pos)?);
    if u_num_fx > 0 {
        skip(&mut pos, 1usize.checked_add(u_num_fx.checked_mul(7)?)?)?;
    }

    // 2. OverrideBusId (4) + DirectParentID (4) + Priority flags (2)
    skip(&mut pos, 10)?;

    // 3. NodeInitialParams: AkPropBundle + RangedModifiers
    let c_props = usize::from(take_u8(&mut pos)?);
    skip(&mut pos, c_props.checked_mul(5)?)?;
    let c_ranged = usize::from(take_u8(&mut pos)?);
    skip(&mut pos, c_ranged.checked_mul(9)?)?;

    // 4. PositioningParams
    let b_pos_override = take_u8(&mut pos)?;
    if b_pos_override != 0 {
        let b_is_3d = take_u8(&mut pos)?;
        if b_is_3d == 0 {
            skip(&mut pos, 1)?; // bPannerEnabled
        } else {
            let e_3d_pos_type = take_u32(&mut pos)?;
            skip(&mut pos, 5)?; // uAttenuationID (4) + bIsSpatialized (1)
            if e_3d_pos_type == 3 {
                skip(&mut pos, 1)?; // GameDefined: bIsDynamic
            } else {
                skip(&mut pos, 10)?; // ePathMode (4) + bIsLooping (1) + TransitionTime (4) + bFollowOrientation (1)
                let n_verts = usize::try_from(take_u32(&mut pos)?).ok()?;
                skip(&mut pos, n_verts.checked_mul(16)?)?;
                let n_pl = usize::try_from(take_u32(&mut pos)?).ok()?;
                skip(&mut pos, n_pl.checked_mul(20)?)?;
            }
        }
    }

    // 5. AdvSettingsParams (9 bytes)
    skip(&mut pos, 9)?;

    // 6. StateChunk (0 on 995/995 BL2 SwitchCntr objects; bail out cleanly rather than guessing if non-zero)
    let state_chunk_head = take_u32(&mut pos)?;
    if state_chunk_head != 0 {
        return None;
    }

    // 7. InitialRTPC
    let num_rtpc = usize::from(take_u16(&mut pos)?);
    for _ in 0..num_rtpc {
        skip(&mut pos, 13)?; // RTPCID(4) + ParamID(4) + RTPCCurveID(4) + eScaling(1)
        let ul_size = usize::from(take_u16(&mut pos)?);
        skip(&mut pos, ul_size.checked_mul(12)?)?;
    }

    // 8. SwitchCntr payload
    let group_type = take_u32(&mut pos)?;
    if group_type > 1 {
        return None;
    }
    let group_id = take_u32(&mut pos)?;
    let default_switch = take_u32(&mut pos)?;
    let b_cont = take_u8(&mut pos)?;
    if b_cont > 1 {
        return None;
    }

    // Children
    let num_childs = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_childs > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut children = Vec::with_capacity(num_childs);
    for _ in 0..num_childs {
        children.push(take_u32(&mut pos)?);
    }

    // SwitchList
    let num_groups = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_groups > MAX_CONTAINER_CHILDREN {
        return None;
    }
    let mut switch_list = Vec::with_capacity(num_groups);
    for _ in 0..num_groups {
        let switch_id = take_u32(&mut pos)?;
        let num_items = usize::try_from(take_u32(&mut pos)?).ok()?;
        if num_items > MAX_CONTAINER_CHILDREN {
            return None;
        }
        let mut node_ids = Vec::with_capacity(num_items);
        for _ in 0..num_items {
            node_ids.push(take_u32(&mut pos)?);
        }
        switch_list.push(SwitchBranch { switch_id, node_ids });
    }

    // SwitchParams (18 bytes per entry: ulNodeID u32, bIsFirstOnly u8, bContinuePlayback u8,
    // eOnSwitchMode u32, FadeOutTime u32, FadeInTime u32)
    let num_params = usize::try_from(take_u32(&mut pos)?).ok()?;
    if num_params > MAX_CONTAINER_CHILDREN {
        return None;
    }
    skip(&mut pos, num_params.checked_mul(18)?)?;

    if pos != body.len() {
        return None;
    }

    Some(HircSwitchContainer {
        id,
        group_type,
        group_id,
        default_switch,
        is_continuous_validation: b_cont != 0,
        children,
        switch_list,
    })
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

#[cfg(test)]
mod discovery_tests {
    use super::*;
    use std::fs;

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-assets-wwise-wf3-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn synth_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend_from_slice(tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn synth_pcm_wem(sample_rate: u32, payload: &[u8]) -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&sample_rate.to_le_bytes());
        fmt.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        fmt.extend_from_slice(&2u16.to_le_bytes());
        fmt.extend_from_slice(&16u16.to_le_bytes());
        let mut wave = Vec::new();
        wave.extend_from_slice(b"WAVE");
        wave.extend_from_slice(&synth_chunk(b"fmt ", &fmt));
        wave.extend_from_slice(&synth_chunk(b"data", payload));
        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
        riff.extend_from_slice(&wave);
        riff
    }

    fn synth_bank(bank_name: &str, events: &[(&str, u32)]) -> (u32, Vec<u8>) {
        let bank_id = fnv1_32(bank_name);
        let mut bkhd = Vec::new();
        bkhd.extend_from_slice(&62u32.to_le_bytes());
        bkhd.extend_from_slice(&bank_id.to_le_bytes());

        let mut didx = Vec::new();
        let mut data = Vec::new();
        let mut hirc_body = Vec::new();
        let mut hirc_count = 0u32;

        for (idx, &(ev_name, source_id)) in events.iter().enumerate() {
            let sound_id = 100u32 + idx as u32;
            let action_id = 200u32 + idx as u32;
            let wem = synth_pcm_wem(48_000, &[(idx as u8) + 1, 2, 3, 4]);
            let offset = data.len() as u32;
            data.extend_from_slice(&wem);

            didx.extend_from_slice(&source_id.to_le_bytes());
            didx.extend_from_slice(&offset.to_le_bytes());
            didx.extend_from_slice(&(wem.len() as u32).to_le_bytes());

            // Sound -> in-bank source_id
            hirc_body.push(HIRC_SOUND);
            hirc_body.extend_from_slice(&16u32.to_le_bytes());
            hirc_body.extend_from_slice(&sound_id.to_le_bytes());
            hirc_body.extend_from_slice(&0x0004_0001u32.to_le_bytes());
            hirc_body.extend_from_slice(&0u32.to_le_bytes());
            hirc_body.extend_from_slice(&source_id.to_le_bytes());

            // Action (Play) -> sound_id
            hirc_body.push(HIRC_ACTION);
            hirc_body.extend_from_slice(&17u32.to_le_bytes());
            hirc_body.extend_from_slice(&action_id.to_le_bytes());
            hirc_body.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
            hirc_body.extend_from_slice(&sound_id.to_le_bytes());
            hirc_body.extend_from_slice(&[0, 0, 4]);
            hirc_body.extend_from_slice(&bank_id.to_le_bytes());

            // Event -> [action_id]
            hirc_body.push(HIRC_EVENT);
            hirc_body.extend_from_slice(&12u32.to_le_bytes());
            hirc_body.extend_from_slice(&fnv1_32(ev_name).to_le_bytes());
            hirc_body.extend_from_slice(&1u32.to_le_bytes());
            hirc_body.extend_from_slice(&action_id.to_le_bytes());

            hirc_count += 3;
        }

        let mut hirc = Vec::with_capacity(4 + hirc_body.len());
        hirc.extend_from_slice(&hirc_count.to_le_bytes());
        hirc.extend_from_slice(&hirc_body);

        let mut bnk = Vec::new();
        bnk.extend_from_slice(&synth_chunk(b"BKHD", &bkhd));
        bnk.extend_from_slice(&synth_chunk(b"DIDX", &didx));
        bnk.extend_from_slice(&synth_chunk(b"DATA", &data));
        bnk.extend_from_slice(&synth_chunk(b"HIRC", &hirc));
        (bank_id, bnk)
    }

    fn synth_pck(banks: &[(u32, &[u8])]) -> Vec<u8> {
        let lang_size = 4u32;
        let bank_size = 4u32 + (banks.len() as u32) * 20;
        let stream_size = 4u32;
        let ext_size = 4u32;
        let header_size = 20 + lang_size + bank_size + stream_size + ext_size;
        let mut cursor = (8 + header_size) as usize;

        let mut pck = Vec::new();
        pck.extend_from_slice(b"AKPK");
        pck.extend_from_slice(&header_size.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&lang_size.to_le_bytes());
        pck.extend_from_slice(&bank_size.to_le_bytes());
        pck.extend_from_slice(&stream_size.to_le_bytes());
        pck.extend_from_slice(&ext_size.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes()); // lang count
        pck.extend_from_slice(&(banks.len() as u32).to_le_bytes());
        for &(bank_id, bytes) in banks {
            pck.extend_from_slice(&bank_id.to_le_bytes());
            pck.extend_from_slice(&1u32.to_le_bytes());
            pck.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            pck.extend_from_slice(&(cursor as u32).to_le_bytes());
            pck.extend_from_slice(&0u32.to_le_bytes());
            cursor += bytes.len();
        }
        pck.extend_from_slice(&0u32.to_le_bytes()); // stream count
        pck.extend_from_slice(&0u32.to_le_bytes()); // ext count
        for &(_, bytes) in banks {
            pck.extend_from_slice(bytes);
        }
        pck
    }

    #[test]
    fn resolve_first_matching_event_preserves_deterministic_order_and_missing_fallback() {
        let dir = ScopedTempDir::new("resolve-first");
        let (bank_a_id, bank_a) = synth_bank(
            "Synth_Music_Bank",
            &[
                ("Play_Music_Zone_A", 7101),
                ("Play_Shared_Event", 7102),
            ],
        );
        let (bank_b_id, bank_b) = synth_bank(
            "Synth_Voice_Bank",
            &[
                ("Play_Voice_Npc_B", 7201),
                ("Play_Shared_Event", 7202),
            ],
        );
        let pck = synth_pck(&[(bank_a_id, &bank_a), (bank_b_id, &bank_b)]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let store = WwiseAudioStore::open(&dir.0).unwrap();

        // bank_event_count counts per-bank event entries (2 + 2 = 4), while event_count counts distinct IDs (3).
        assert_eq!(store.bank_event_count(), 4);
        assert_eq!(store.event_count(), 3);

        // has_event_name supports exact, case-insensitive, and "Ak_"-prefixed names, rejecting missing/empty.
        assert!(store.has_event_name("Play_Music_Zone_A"));
        assert!(store.has_event_name("play_music_zone_a"));
        assert!(store.has_event_name("Ak_Play_Music_Zone_A"));
        assert!(store.has_event_name("ak_play_voice_npc_b"));
        assert!(!store.has_event_name("Play_Does_Not_Exist"));
        assert!(!store.has_event_name(""));

        // Deterministic candidate order: skips missing/empty entries and returns the FIRST matching candidate.
        let found = store
            .resolve_first_matching_event(
                &[
                    "",
                    "Ak_Play_Missing_First",
                    "Ak_Play_Voice_Npc_B",
                    "Ak_Play_Music_Zone_A",
                ],
                &[SWITCH_FIRST_PERSON],
            )
            .expect("should match Play_Voice_Npc_B first");
        assert_eq!(found.0, "Ak_Play_Voice_Npc_B");
        assert_eq!(
            found.1,
            WwiseSourceRef { bank_id: bank_b_id, source_id: 7201, in_bank: true }
        );

        // Reversing candidate order picks Play_Music_Zone_A first.
        let reversed = store
            .resolve_first_matching_event(
                &["Ak_Play_Music_Zone_A", "Ak_Play_Voice_Npc_B"],
                &[],
            )
            .expect("should match Play_Music_Zone_A first");
        assert_eq!(reversed.0, "Ak_Play_Music_Zone_A");
        assert_eq!(
            reversed.1,
            WwiseSourceRef { bank_id: bank_a_id, source_id: 7101, in_bank: true }
        );

        // Missing-event fallback returns None cleanly.
        assert_eq!(
            store.resolve_first_matching_event(&["Play_Missing_1", "Ak_Play_Missing_2"], &[]),
            None
        );
        assert_eq!(store.resolve_first_matching_event(&[], &[]), None);
    }

    #[test]
    fn resolve_first_matching_event_enforces_candidate_scan_bound() {
        let dir = ScopedTempDir::new("scan-bound");
        let (bank_id, bank) = synth_bank("Synth_Bound_Bank", &[("Play_Late_Candidate", 8101)]);
        let pck = synth_pck(&[(bank_id, &bank)]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let store = WwiseAudioStore::open(&dir.0).unwrap();

        // Candidate placed beyond MAX_CANDIDATE_EVENT_SCAN is not scanned.
        let mut over_bound = vec!["Play_Missing"; MAX_CANDIDATE_EVENT_SCAN + 1];
        over_bound[MAX_CANDIDATE_EVENT_SCAN] = "Play_Late_Candidate";
        assert_eq!(store.resolve_first_matching_event(&over_bound, &[]), None);

        // Candidate at the last in-bound slot (MAX_CANDIDATE_EVENT_SCAN - 1) resolves cleanly.
        let mut at_bound = vec!["Play_Missing"; MAX_CANDIDATE_EVENT_SCAN];
        at_bound[MAX_CANDIDATE_EVENT_SCAN - 1] = "Play_Late_Candidate";
        let hit = store
            .resolve_first_matching_event(&at_bound, &[])
            .expect("candidate within scan bound should resolve");
        assert_eq!(hit.0, "Play_Late_Candidate");
        assert_eq!(hit.1.source_id, 8101);
    }
}
