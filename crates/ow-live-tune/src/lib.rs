//! Wave 7 Lane W7-5: Real-Time Hot-Reload Co-Working Dev Engine (`--live-tune`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Provides a zero-dependency, crash-proof, deterministic live-tuning watcher for `ow-host --play
//! --live-tune`:
//! - Watches a JSON configuration file under ignored `local/` (default [`DEFAULT_LIVE_TUNE_PATH`])
//!   with a `>= 100 ms` `stat()` throttle so idle cost is negligible (~0.001 ms/frame).
//! - Supports `// ...` single-line comments outside JSON strings so the auto-generated starter
//!   template stays readable and self-documenting.
//! - On JSON syntax errors, type mismatches, or partial writes, preserves the last valid
//!   [`LiveTuneParams`] and records [`LiveTuneSession::last_error`] without crashing or losing
//!   state.
//! - Sanitizes every numeric parameter (finite-checked and clamped to safe bounds) before handing
//!   it to the renderer.
//! - Edge-triggers `teleport_camera` (only when the pose actually changes) and `capture_now` (only
//!   once per JSON revision where `capture_now` is `true`), so the player can still move freely
//!   after a teleport and screenshots never spam every frame.
//! - Optionally watches `scene_wgsl_path` and `postprocess_wgsl_path` WGSL override files
//!   (bounded to `<= 2 MiB` before reading) for live shader hot-reload.
//! - Writes atomic camera & environment telemetry JSON ([`write_camera_telemetry_json`]) for `F9`
//!   or `capture_now` snapshots.
//!
//! **Clean-room policy (`AGENTS.md` Rules 1 & 9):** Zero game payloads, zero hardcoded real-map
//! coordinates, and zero export indices. All live-tune files live under ignored `local/`.
//!
//! **Verification status (`AGENTS.md` Rule 7):** All host dev-tooling live-tune knobs, clamp
//! ranges, WGSL override reload hooks, and telemetry formats are host developer controls and
//! remain **`UNVERIFIED`** against the running `Borderlands2.exe`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};

/// Default path for the live-tune JSON file under ignored `local/` (**UNVERIFIED** host dev tool).
pub const DEFAULT_LIVE_TUNE_PATH: &str = "local/live_tune.json";

/// Default screenshot path used when `capture_now` is triggered without an explicit `capture_path`
/// (**UNVERIFIED** host dev tool).
pub const DEFAULT_LIVE_TUNE_SNAPSHOT_PATH: &str = "local/live_tune_snapshot.png";

/// Default camera telemetry JSON path written alongside `F9` / `capture_now` snapshots
/// (**UNVERIFIED** host dev tool).
pub const DEFAULT_LIVE_TUNE_CAMERA_PATH: &str = "local/live_tune_camera.json";

/// Maximum byte size accepted for `live_tune.json` (`256 KiB`), checked via `metadata().len()`
/// before reading so an oversized file can never stall or OOM the host.
pub const MAX_LIVE_TUNE_JSON_BYTES: u64 = 256 * 1024;

/// Maximum byte size accepted for live WGSL override files (`2 MiB`), checked via
/// `metadata().len()` before reading.
pub const MAX_LIVE_WGSL_BYTES: u64 = 2 * 1024 * 1024;

/// Default minimum interval between filesystem `stat()` checks in [`LiveTuneSession::poll`]
/// (`100 ms`).
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Exposure multiplier clamp bounds for live-tune overrides (**UNVERIFIED** host dev tooling).
pub const MIN_EXPOSURE_SCALE: f32 = 0.05;
pub const MAX_EXPOSURE_SCALE: f32 = 10.0;

/// Time-of-day clamp bounds for live-tune overrides (**UNVERIFIED** host dev tooling).
pub const MIN_TIME_OF_DAY: f32 = 0.0;
pub const MAX_TIME_OF_DAY: f32 = 256.0;

/// Frame-rate cap bounds for host numeric validation (`0.0` = uncapped; **UNVERIFIED** host cap).
pub const MIN_FPS_CAP: f64 = 1.0;
pub const MAX_FPS_CAP: f64 = 1000.0;

/// Physical viewport resolution bounds for host numeric validation (**UNVERIFIED** host cap).
pub const MIN_LIVE_TUNE_RESOLUTION_PX: u32 = 1;
pub const MAX_LIVE_TUNE_RESOLUTION_PX: u32 = 16_384;

/// Typed validation error returned by live-tune numeric guards (**UNVERIFIED** host dev tooling).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum LiveTuneValidationError {
    NonFinite { field: &'static str },
    Negative { field: &'static str, value: f64 },
    OutOfRange { field: &'static str, value: f64, min: f64, max: f64 },
    InvalidResolution { width: u32, height: u32, max: u32 },
}

impl std::fmt::Display for LiveTuneValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LiveTuneValidationError::NonFinite { field } => {
                write!(f, "{field} must be a finite number (no NaN or Inf)")
            }
            LiveTuneValidationError::Negative { field, value } => {
                write!(f, "{field} must not be negative (got {value})")
            }
            LiveTuneValidationError::OutOfRange { field, value, min, max } => {
                write!(f, "{field} value {value} out of allowed range [{min}, {max}]")
            }
            LiveTuneValidationError::InvalidResolution { width, height, max } => {
                write!(f, "resolution {width}x{height} must be within 1..={max} on both axes")
            }
        }
    }
}

impl std::error::Error for LiveTuneValidationError {}

/// Validates an exposure multiplier strictly against `[MIN_EXPOSURE_SCALE, MAX_EXPOSURE_SCALE]`
/// (**UNVERIFIED** host dev-tooling guard).
pub fn validate_exposure_scale(raw: f32) -> Result<f32, LiveTuneValidationError> {
    if !raw.is_finite() {
        return Err(LiveTuneValidationError::NonFinite { field: "exposure_scale" });
    }
    if raw < 0.0 {
        return Err(LiveTuneValidationError::Negative {
            field: "exposure_scale",
            value: f64::from(raw),
        });
    }
    if raw < MIN_EXPOSURE_SCALE || raw > MAX_EXPOSURE_SCALE {
        return Err(LiveTuneValidationError::OutOfRange {
            field: "exposure_scale",
            value: f64::from(raw),
            min: f64::from(MIN_EXPOSURE_SCALE),
            max: f64::from(MAX_EXPOSURE_SCALE),
        });
    }
    Ok(raw)
}

/// Validates a time-of-day override strictly against `[MIN_TIME_OF_DAY, MAX_TIME_OF_DAY]`
/// (**UNVERIFIED** host dev-tooling guard).
pub fn validate_time_of_day(raw: f32) -> Result<f32, LiveTuneValidationError> {
    if !raw.is_finite() {
        return Err(LiveTuneValidationError::NonFinite { field: "time_of_day" });
    }
    if raw < 0.0 {
        return Err(LiveTuneValidationError::Negative {
            field: "time_of_day",
            value: f64::from(raw),
        });
    }
    if raw < MIN_TIME_OF_DAY || raw > MAX_TIME_OF_DAY {
        return Err(LiveTuneValidationError::OutOfRange {
            field: "time_of_day",
            value: f64::from(raw),
            min: f64::from(MIN_TIME_OF_DAY),
            max: f64::from(MAX_TIME_OF_DAY),
        });
    }
    Ok(if raw == 0.0 { 0.0 } else { raw })
}

/// Validates an optional FPS cap override (`0.0` disables the cap and returns `Ok(None)`;
/// positive values must lie within `[MIN_FPS_CAP, MAX_FPS_CAP]`; **UNVERIFIED** host guard).
pub fn validate_fps_cap(raw: f64) -> Result<Option<f64>, LiveTuneValidationError> {
    if !raw.is_finite() {
        return Err(LiveTuneValidationError::NonFinite { field: "fps_cap" });
    }
    if raw < 0.0 {
        return Err(LiveTuneValidationError::Negative {
            field: "fps_cap",
            value: raw,
        });
    }
    if raw == 0.0 {
        return Ok(None);
    }
    if raw < MIN_FPS_CAP || raw > MAX_FPS_CAP {
        return Err(LiveTuneValidationError::OutOfRange {
            field: "fps_cap",
            value: raw,
            min: MIN_FPS_CAP,
            max: MAX_FPS_CAP,
        });
    }
    Ok(Some(raw))
}

/// Validates a physical viewport resolution override against
/// `[MIN_LIVE_TUNE_RESOLUTION_PX, MAX_LIVE_TUNE_RESOLUTION_PX]` (**UNVERIFIED** host guard).
pub fn validate_resolution_px(width: u32, height: u32) -> Result<(u32, u32), LiveTuneValidationError> {
    if width < MIN_LIVE_TUNE_RESOLUTION_PX
        || height < MIN_LIVE_TUNE_RESOLUTION_PX
        || width > MAX_LIVE_TUNE_RESOLUTION_PX
        || height > MAX_LIVE_TUNE_RESOLUTION_PX
    {
        return Err(LiveTuneValidationError::InvalidResolution {
            width,
            height,
            max: MAX_LIVE_TUNE_RESOLUTION_PX,
        });
    }
    Ok((width, height))
}

const MAX_JSON_DEPTH: usize = 32;
const MAX_JSON_COLLECTION_LEN: usize = 256;
const MAX_CAMERA_COORD_UU: f32 = 1.0e7;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

// ============================================================================
// 1. Minimal Pure-Rust JSON Parser & Serializer (Zero External Crates)
// ============================================================================

/// Minimal deterministic JSON value representation (`BTreeMap` for stable key ordering).
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }
}

/// Strips `// ...` single-line comments outside JSON string literals while preserving line breaks.
pub fn strip_json_line_comments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut in_string = false;
    let mut escaped = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        } else if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

struct JsonParser<'a> {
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
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("trailing JSON token at byte {}", self.pos));
        }
        Ok(value)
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
            other => Err(format!(
                "unexpected byte 0x{other:02X} at byte {}",
                self.pos
            )),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], value: JsonValue) -> Result<JsonValue, String> {
        let Some(end) = self.pos.checked_add(expected.len()) else {
            return Err(format!("invalid JSON literal at byte {}", self.pos));
        };
        if self
            .bytes
            .get(self.pos..end)
            .is_some_and(|slice| slice == expected)
        {
            self.pos = end;
            Ok(value)
        } else {
            Err(format!("invalid JSON literal at byte {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        self.depth += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(format!("expected JSON object key at byte {}", self.pos));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' after key {key:?} at byte {}", self.pos));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            if map.len() >= MAX_JSON_COLLECTION_LEN {
                return Err(format!(
                    "JSON object field limit exceeded ({MAX_JSON_COLLECTION_LEN})"
                ));
            }
            map.insert(key, value);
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
                _ => {
                    return Err(format!(
                        "expected ',' or '}}' in JSON object at byte {}",
                        self.pos
                    ));
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        self.depth += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let value = self.parse_value()?;
            if items.len() >= MAX_JSON_COLLECTION_LEN {
                return Err(format!(
                    "JSON array length limit exceeded ({MAX_JSON_COLLECTION_LEN})"
                ));
            }
            items.push(value);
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
                _ => {
                    return Err(format!(
                        "expected ',' or ']' in JSON array at byte {}",
                        self.pos
                    ));
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let end = self
            .pos
            .checked_add(4)
            .ok_or_else(|| format!("truncated \\uXXXX escape at byte {}", self.pos))?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| format!("truncated \\uXXXX escape at byte {}", self.pos))?;
        let text =
            std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 in \\uXXXX escape".to_string())?;
        let code = u16::from_str_radix(text, 16)
            .map_err(|_| format!("invalid \\uXXXX hex {text:?} at byte {}", self.pos))?;
        self.pos = end;
        Ok(code)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        while let Some(b) = self.peek() {
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            } else if b == b'\\' {
                self.pos += 1;
                let esc = self
                    .peek()
                    .ok_or_else(|| format!("unterminated escape at byte {}", self.pos))?;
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
                                return Err(format!(
                                    "unpaired high surrogate at byte {}",
                                    self.pos
                                ));
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(format!(
                                    "invalid low surrogate 0x{low:04X} at byte {}",
                                    self.pos
                                ));
                            }
                            let cp = 0x10000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| "invalid unicode scalar value".to_string())?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(format!(
                                "unexpected low surrogate 0x{code:04X} at byte {}",
                                self.pos
                            ));
                        } else {
                            let ch = char::from_u32(u32::from(code))
                                .ok_or_else(|| "invalid unicode scalar value".to_string())?;
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(format!(
                            "unsupported JSON escape 0x{other:02X} at byte {}",
                            self.pos
                        ));
                    }
                }
            } else if b < 0x20 {
                return Err(format!(
                    "unescaped control character in JSON string at byte {}",
                    self.pos
                ));
            } else if b < 0x80 {
                out.push(b as char);
                self.pos += 1;
            } else {
                let char_len = if (b & 0xE0) == 0xC0 {
                    2
                } else if (b & 0xF0) == 0xE0 {
                    3
                } else if (b & 0xF8) == 0xF0 {
                    4
                } else {
                    return Err("invalid UTF-8 leading byte in JSON string".into());
                };
                let slice = self
                    .bytes
                    .get(self.pos..self.pos + char_len)
                    .ok_or_else(|| "truncated UTF-8 sequence in JSON string".to_string())?;
                let ch = std::str::from_utf8(slice)
                    .map_err(|_| "invalid UTF-8 in JSON string".to_string())?
                    .chars()
                    .next()
                    .ok_or_else(|| "unexpected EOF in JSON string".to_string())?;
                out.push(ch);
                self.pos += char_len;
            }
        }
        Err("unterminated JSON string".into())
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid JSON number at byte {start}")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(format!("missing fractional digits at byte {}", self.pos));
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
                return Err(format!("missing exponent digits at byte {}", self.pos));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let slice = self
            .bytes
            .get(start..self.pos)
            .ok_or_else(|| "JSON number slice out of bounds".to_string())?;
        let text = std::str::from_utf8(slice)
            .map_err(|_| "invalid UTF-8 in JSON number".to_string())?;
        let value = text
            .parse::<f64>()
            .map_err(|_| format!("unparseable JSON number {text:?}"))?;
        if !value.is_finite() {
            return Err(format!("non-finite JSON number {text:?}"));
        }
        Ok(value)
    }
}

/// Parses JSON (allowing `// ...` single-line comments outside strings) with strict byte-size and
/// nesting-depth bounds.
pub fn parse_json(text: &str) -> Result<JsonValue, String> {
    if text.len() as u64 > MAX_LIVE_TUNE_JSON_BYTES {
        return Err(format!(
            "JSON input ({} bytes) exceeds {} byte limit",
            text.len(),
            MAX_LIVE_TUNE_JSON_BYTES
        ));
    }
    let stripped = strip_json_line_comments(text);
    JsonParser::new(&stripped).parse_root()
}

/// Formats a JSON string literal with RFC 8259 escaping.
pub fn write_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_json_number(out: &mut String, n: f64) {
    use std::fmt::Write as _;
    if !n.is_finite() {
        out.push_str("null");
    } else if n == 0.0 {
        out.push('0');
    } else {
        let _ = write!(out, "{n}");
    }
}

fn write_json_value_pretty(out: &mut String, value: &JsonValue, indent: usize) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Number(n) => write_json_number(out, *n),
        JsonValue::String(s) => write_json_string(out, s),
        JsonValue::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            let all_scalars = items
                .iter()
                .all(|v| matches!(v, JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_)));
            if all_scalars && items.len() <= 8 {
                out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(", ");
                    }
                    write_json_value_pretty(out, item, indent);
                }
                out.push(']');
                return;
            }
            out.push_str("[\n");
            for (idx, item) in items.iter().enumerate() {
                for _ in 0..(indent + 2) {
                    out.push(' ');
                }
                write_json_value_pretty(out, item, indent + 2);
                if idx + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            for _ in 0..indent {
                out.push(' ');
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            let total = map.len();
            for (idx, (k, v)) in map.iter().enumerate() {
                for _ in 0..(indent + 2) {
                    out.push(' ');
                }
                write_json_string(out, k);
                out.push_str(": ");
                write_json_value_pretty(out, v, indent + 2);
                if idx + 1 < total {
                    out.push(',');
                }
                out.push('\n');
            }
            for _ in 0..indent {
                out.push(' ');
            }
            out.push('}');
        }
    }
}

/// Pretty-prints a [`JsonValue`] deterministically with 2-space indentation and trailing newline.
pub fn format_json_pretty(value: &JsonValue) -> String {
    let mut out = String::new();
    write_json_value_pretty(&mut out, value, 0);
    out.push('\n');
    out
}

// ============================================================================
// 2. LiveTuneParams & Sanitization (UNVERIFIED Host Dev Tooling)
// ============================================================================

/// Live-tunable renderer, atmosphere, post-process, viewmodel, camera, and WGSL override knobs
/// (`W7-5`; **UNVERIFIED** host dev-tooling controls).
///
/// Every optional knob defaults to `None` so editing a single key in `local/live_tune.json`
/// overrides only that knob and leaves all other settings at engine/map defaults.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LiveTuneParams {
    // --- Lighting & Shadows ---
    pub sun_elevation_deg: Option<f32>,
    pub sun_azimuth_deg: Option<f32>,
    pub sun_intensity_scale: Option<f32>,
    pub sun_color_rgb: Option<[f32; 3]>,
    pub shadow_strength: Option<f32>,
    pub shadow_bias: Option<f32>,
    pub time_of_day: Option<f32>,

    // --- Sky & Fog ---
    pub sky_tint_rgb: Option<[f32; 3]>,
    pub aurora_intensity: Option<f32>,
    pub star_visibility: Option<f32>,
    pub cloud_brightness: Option<f32>,
    pub fog_density_scale: Option<f32>,
    pub fog_color_rgb: Option<[f32; 3]>,

    // --- Ink & PostProcess ---
    pub ink_strength: Option<f32>,
    pub ink_depth_threshold_scale: Option<f32>,
    pub ink_normal_threshold_scale: Option<f32>,
    pub ink_far_fade_start_uu: Option<f32>,
    pub ink_far_fade_end_uu: Option<f32>,
    pub exposure_scale: Option<f32>,
    pub bloom_intensity: Option<f32>,
    pub bloom_threshold: Option<f32>,
    pub ssao_strength: Option<f32>,
    pub contrast: Option<f32>,
    pub saturation: Option<f32>,

    // --- Angel VoG & Viewmodel ---
    pub angel_brightness: Option<f32>,
    pub angel_dot_grid_cols: Option<f32>,
    pub angel_square_cell_fill: Option<f32>,
    pub angel_core_white_boost: Option<f32>,
    pub viewmodel_hfov_deg: Option<f32>,
    pub viewmodel_offset_xyz: Option<[f32; 3]>,

    // --- Live Camera Teleport & Capture ---
    /// `[x, y, z, pitch_deg, yaw_deg, roll_deg]` — edge-triggered once per pose change.
    pub teleport_camera: Option<[f32; 6]>,
    /// Edge-triggered screenshot + camera telemetry dump once per JSON revision where `true`.
    pub capture_now: bool,
    pub capture_path: Option<String>,

    // --- Live WGSL Shader Hot-Reload Paths ---
    pub scene_wgsl_path: Option<String>,
    pub postprocess_wgsl_path: Option<String>,
}

fn sanitize_opt_f32(value: Option<f32>, min: f32, max: f32) -> Option<f32> {
    value.filter(|v| v.is_finite()).map(|v| v.clamp(min, max))
}

fn sanitize_opt_vec3(value: Option<[f32; 3]>, min: f32, max: f32) -> Option<[f32; 3]> {
    let arr = value?;
    if arr.iter().all(|v| v.is_finite()) {
        Some([
            arr[0].clamp(min, max),
            arr[1].clamp(min, max),
            arr[2].clamp(min, max),
        ])
    } else {
        None
    }
}

fn sanitize_opt_camera6(value: Option<[f32; 6]>) -> Option<[f32; 6]> {
    let arr = value?;
    if arr.iter().all(|v| v.is_finite()) {
        Some([
            arr[0].clamp(-MAX_CAMERA_COORD_UU, MAX_CAMERA_COORD_UU),
            arr[1].clamp(-MAX_CAMERA_COORD_UU, MAX_CAMERA_COORD_UU),
            arr[2].clamp(-MAX_CAMERA_COORD_UU, MAX_CAMERA_COORD_UU),
            arr[3].clamp(-89.9, 89.9),
            arr[4].clamp(-360.0, 360.0),
            arr[5].clamp(-180.0, 180.0),
        ])
    } else {
        None
    }
}

fn sanitize_opt_path_string(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl LiveTuneParams {
    /// Returns a finite-checked, safely clamped copy of these parameters. Non-finite numbers are
    /// dropped to `None`, out-of-range values are clamped, and `ink_far_fade_end_uu` is kept
    /// `>= ink_far_fade_start_uu` when both are set.
    pub fn sanitized(&self) -> Self {
        let ink_far_fade_start_uu = sanitize_opt_f32(self.ink_far_fade_start_uu, 0.0, 1_000_000.0);
        let mut ink_far_fade_end_uu = sanitize_opt_f32(self.ink_far_fade_end_uu, 0.0, 1_000_000.0);
        if let (Some(start), Some(end)) = (ink_far_fade_start_uu, ink_far_fade_end_uu)
            && end < start
        {
            ink_far_fade_end_uu = Some(start);
        }

        Self {
            sun_elevation_deg: sanitize_opt_f32(self.sun_elevation_deg, -90.0, 90.0),
            sun_azimuth_deg: sanitize_opt_f32(self.sun_azimuth_deg, -360.0, 360.0),
            sun_intensity_scale: sanitize_opt_f32(self.sun_intensity_scale, 0.0, 10.0),
            sun_color_rgb: sanitize_opt_vec3(self.sun_color_rgb, 0.0, 4.0),
            shadow_strength: sanitize_opt_f32(self.shadow_strength, 0.0, 1.0),
            shadow_bias: sanitize_opt_f32(self.shadow_bias, 0.0, 0.05),
            time_of_day: sanitize_opt_f32(self.time_of_day, MIN_TIME_OF_DAY, MAX_TIME_OF_DAY),

            sky_tint_rgb: sanitize_opt_vec3(self.sky_tint_rgb, 0.0, 4.0),
            aurora_intensity: sanitize_opt_f32(self.aurora_intensity, 0.0, 5.0),
            star_visibility: sanitize_opt_f32(self.star_visibility, 0.0, 5.0),
            cloud_brightness: sanitize_opt_f32(self.cloud_brightness, 0.0, 5.0),
            fog_density_scale: sanitize_opt_f32(self.fog_density_scale, 0.0, 10.0),
            fog_color_rgb: sanitize_opt_vec3(self.fog_color_rgb, 0.0, 4.0),

            ink_strength: sanitize_opt_f32(self.ink_strength, 0.0, 2.0),
            ink_depth_threshold_scale: sanitize_opt_f32(self.ink_depth_threshold_scale, 0.05, 20.0),
            ink_normal_threshold_scale: sanitize_opt_f32(
                self.ink_normal_threshold_scale,
                0.05,
                20.0,
            ),
            ink_far_fade_start_uu,
            ink_far_fade_end_uu,
            exposure_scale: sanitize_opt_f32(
                self.exposure_scale,
                MIN_EXPOSURE_SCALE,
                MAX_EXPOSURE_SCALE,
            ),
            bloom_intensity: sanitize_opt_f32(self.bloom_intensity, 0.0, 5.0),
            bloom_threshold: sanitize_opt_f32(self.bloom_threshold, 0.0, 10.0),
            ssao_strength: sanitize_opt_f32(self.ssao_strength, 0.0, 4.0),
            contrast: sanitize_opt_f32(self.contrast, 0.1, 4.0),
            saturation: sanitize_opt_f32(self.saturation, 0.0, 4.0),

            angel_brightness: sanitize_opt_f32(self.angel_brightness, 0.0, 5.0),
            angel_dot_grid_cols: sanitize_opt_f32(self.angel_dot_grid_cols, 8.0, 1024.0),
            angel_square_cell_fill: sanitize_opt_f32(self.angel_square_cell_fill, 0.05, 1.0),
            angel_core_white_boost: sanitize_opt_f32(self.angel_core_white_boost, 0.0, 4.0),
            viewmodel_hfov_deg: sanitize_opt_f32(self.viewmodel_hfov_deg, 30.0, 130.0),
            viewmodel_offset_xyz: sanitize_opt_vec3(self.viewmodel_offset_xyz, -200.0, 200.0),

            teleport_camera: sanitize_opt_camera6(self.teleport_camera),
            capture_now: self.capture_now,
            capture_path: sanitize_opt_path_string(&self.capture_path),

            scene_wgsl_path: sanitize_opt_path_string(&self.scene_wgsl_path),
            postprocess_wgsl_path: sanitize_opt_path_string(&self.postprocess_wgsl_path),
        }
    }

    /// Parses [`LiveTuneParams`] from JSON text (with `//` comment support) and sanitizes every
    /// field. Type mismatches on known fields return `Err` so typos are reported via `last_error`.
    pub fn from_json_str(text: &str) -> Result<Self, String> {
        let root = parse_json(text)?;
        let obj = root
            .as_object()
            .ok_or_else(|| "live_tune root JSON value must be an object".to_string())?;

        let raw = Self {
            sun_elevation_deg: read_opt_f32(obj, "sun_elevation_deg")?,
            sun_azimuth_deg: read_opt_f32(obj, "sun_azimuth_deg")?,
            sun_intensity_scale: read_opt_f32(obj, "sun_intensity_scale")?,
            sun_color_rgb: read_opt_f32_array::<3>(obj, "sun_color_rgb")?,
            shadow_strength: read_opt_f32(obj, "shadow_strength")?,
            shadow_bias: read_opt_f32(obj, "shadow_bias")?,
            time_of_day: read_opt_f32(obj, "time_of_day")?,

            sky_tint_rgb: read_opt_f32_array::<3>(obj, "sky_tint_rgb")?,
            aurora_intensity: read_opt_f32(obj, "aurora_intensity")?,
            star_visibility: read_opt_f32(obj, "star_visibility")?,
            cloud_brightness: read_opt_f32(obj, "cloud_brightness")?,
            fog_density_scale: read_opt_f32(obj, "fog_density_scale")?,
            fog_color_rgb: read_opt_f32_array::<3>(obj, "fog_color_rgb")?,

            ink_strength: read_opt_f32(obj, "ink_strength")?,
            ink_depth_threshold_scale: read_opt_f32(obj, "ink_depth_threshold_scale")?,
            ink_normal_threshold_scale: read_opt_f32(obj, "ink_normal_threshold_scale")?,
            ink_far_fade_start_uu: read_opt_f32(obj, "ink_far_fade_start_uu")?,
            ink_far_fade_end_uu: read_opt_f32(obj, "ink_far_fade_end_uu")?,
            exposure_scale: read_opt_f32(obj, "exposure_scale")?,
            bloom_intensity: read_opt_f32(obj, "bloom_intensity")?,
            bloom_threshold: read_opt_f32(obj, "bloom_threshold")?,
            ssao_strength: read_opt_f32(obj, "ssao_strength")?,
            contrast: read_opt_f32(obj, "contrast")?,
            saturation: read_opt_f32(obj, "saturation")?,

            angel_brightness: read_opt_f32(obj, "angel_brightness")?,
            angel_dot_grid_cols: read_opt_f32(obj, "angel_dot_grid_cols")?,
            angel_square_cell_fill: read_opt_f32(obj, "angel_square_cell_fill")?,
            angel_core_white_boost: read_opt_f32(obj, "angel_core_white_boost")?,
            viewmodel_hfov_deg: read_opt_f32(obj, "viewmodel_hfov_deg")?,
            viewmodel_offset_xyz: read_opt_f32_array::<3>(obj, "viewmodel_offset_xyz")?,

            teleport_camera: read_opt_f32_array::<6>(obj, "teleport_camera")?,
            capture_now: read_opt_bool(obj, "capture_now")?.unwrap_or(false),
            capture_path: read_opt_string(obj, "capture_path")?,

            scene_wgsl_path: read_opt_string(obj, "scene_wgsl_path")?,
            postprocess_wgsl_path: read_opt_string(obj, "postprocess_wgsl_path")?,
        };
        Ok(raw.sanitized())
    }

    /// Converts these parameters into a deterministic [`JsonValue::Object`].
    pub fn to_json_value(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        insert_opt_f32(&mut map, "sun_elevation_deg", self.sun_elevation_deg);
        insert_opt_f32(&mut map, "sun_azimuth_deg", self.sun_azimuth_deg);
        insert_opt_f32(&mut map, "sun_intensity_scale", self.sun_intensity_scale);
        insert_opt_f32_array(&mut map, "sun_color_rgb", self.sun_color_rgb);
        insert_opt_f32(&mut map, "shadow_strength", self.shadow_strength);
        insert_opt_f32(&mut map, "shadow_bias", self.shadow_bias);
        insert_opt_f32(&mut map, "time_of_day", self.time_of_day);

        insert_opt_f32_array(&mut map, "sky_tint_rgb", self.sky_tint_rgb);
        insert_opt_f32(&mut map, "aurora_intensity", self.aurora_intensity);
        insert_opt_f32(&mut map, "star_visibility", self.star_visibility);
        insert_opt_f32(&mut map, "cloud_brightness", self.cloud_brightness);
        insert_opt_f32(&mut map, "fog_density_scale", self.fog_density_scale);
        insert_opt_f32_array(&mut map, "fog_color_rgb", self.fog_color_rgb);

        insert_opt_f32(&mut map, "ink_strength", self.ink_strength);
        insert_opt_f32(
            &mut map,
            "ink_depth_threshold_scale",
            self.ink_depth_threshold_scale,
        );
        insert_opt_f32(
            &mut map,
            "ink_normal_threshold_scale",
            self.ink_normal_threshold_scale,
        );
        insert_opt_f32(&mut map, "ink_far_fade_start_uu", self.ink_far_fade_start_uu);
        insert_opt_f32(&mut map, "ink_far_fade_end_uu", self.ink_far_fade_end_uu);
        insert_opt_f32(&mut map, "exposure_scale", self.exposure_scale);
        insert_opt_f32(&mut map, "bloom_intensity", self.bloom_intensity);
        insert_opt_f32(&mut map, "bloom_threshold", self.bloom_threshold);
        insert_opt_f32(&mut map, "ssao_strength", self.ssao_strength);
        insert_opt_f32(&mut map, "contrast", self.contrast);
        insert_opt_f32(&mut map, "saturation", self.saturation);

        insert_opt_f32(&mut map, "angel_brightness", self.angel_brightness);
        insert_opt_f32(&mut map, "angel_dot_grid_cols", self.angel_dot_grid_cols);
        insert_opt_f32(
            &mut map,
            "angel_square_cell_fill",
            self.angel_square_cell_fill,
        );
        insert_opt_f32(
            &mut map,
            "angel_core_white_boost",
            self.angel_core_white_boost,
        );
        insert_opt_f32(&mut map, "viewmodel_hfov_deg", self.viewmodel_hfov_deg);
        insert_opt_f32_array(&mut map, "viewmodel_offset_xyz", self.viewmodel_offset_xyz);

        insert_opt_f32_array(&mut map, "teleport_camera", self.teleport_camera);
        map.insert("capture_now".to_string(), JsonValue::Bool(self.capture_now));
        insert_opt_string(&mut map, "capture_path", self.capture_path.as_deref());

        insert_opt_string(&mut map, "scene_wgsl_path", self.scene_wgsl_path.as_deref());
        insert_opt_string(
            &mut map,
            "postprocess_wgsl_path",
            self.postprocess_wgsl_path.as_deref(),
        );
        JsonValue::Object(map)
    }

    /// Formats these parameters as pretty JSON (strict RFC 8259, deterministic key order).
    pub fn to_json_pretty(&self) -> String {
        format_json_pretty(&self.to_json_value())
    }

    /// Returns a clean, documented starter JSON template written automatically by
    /// [`LiveTuneSession::open`] when the target file does not yet exist.
    ///
    /// Uses `//` comments (stripped outside strings by [`parse_json`]) and sets every optional
    /// knob to `null` so nothing is overridden until edited.
    pub fn starter_template_json() -> String {
        [
            "// OpenWillow real-time live-tune configuration (UNVERIFIED host dev tooling).",
            "// Edit and save while `ow-host --play --live-tune` is running to apply on the next frame.",
            "// Leave any knob as `null` to keep the engine/map default.",
            "{",
            "  // Lighting & Shadows",
            "  \"sun_elevation_deg\": null,",
            "  \"sun_azimuth_deg\": null,",
            "  \"sun_intensity_scale\": null,",
            "  \"sun_color_rgb\": null,",
            "  \"shadow_strength\": null,",
            "  \"shadow_bias\": null,",
            "  \"time_of_day\": null,",
            "",
            "  // Sky & Fog",
            "  \"sky_tint_rgb\": null,",
            "  \"aurora_intensity\": null,",
            "  \"star_visibility\": null,",
            "  \"cloud_brightness\": null,",
            "  \"fog_density_scale\": null,",
            "  \"fog_color_rgb\": null,",
            "",
            "  // Ink & PostProcess",
            "  \"ink_strength\": null,",
            "  \"ink_depth_threshold_scale\": null,",
            "  \"ink_normal_threshold_scale\": null,",
            "  \"ink_far_fade_start_uu\": null,",
            "  \"ink_far_fade_end_uu\": null,",
            "  \"exposure_scale\": null,",
            "  \"bloom_intensity\": null,",
            "  \"bloom_threshold\": null,",
            "  \"ssao_strength\": null,",
            "  \"contrast\": null,",
            "  \"saturation\": null,",
            "",
            "  // Angel VoG & Viewmodel",
            "  \"angel_brightness\": null,",
            "  \"angel_dot_grid_cols\": null,",
            "  \"angel_square_cell_fill\": null,",
            "  \"angel_core_white_boost\": null,",
            "  \"viewmodel_hfov_deg\": null,",
            "  \"viewmodel_offset_xyz\": null,",
            "",
            "  // Live Camera Teleport [x, y, z, pitch_deg, yaw_deg, roll_deg] & One-Shot Capture",
            "  \"teleport_camera\": null,",
            "  \"capture_now\": false,",
            "  \"capture_path\": null,",
            "",
            "  // Live WGSL Shader Hot-Reload Paths (e.g. \"local/live_shaders/scene.wgsl\")",
            "  \"scene_wgsl_path\": null,",
            "  \"postprocess_wgsl_path\": null",
            "}",
            "",
        ]
        .join("\n")
    }
}

fn read_opt_f32(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<f32>, String> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(n)) if n.is_finite() => {
            let v = *n as f32;
            if v.is_finite() {
                Ok(Some(v))
            } else {
                Err(format!("{key:?} overflows f32"))
            }
        }
        Some(_) => Err(format!("{key:?} must be a finite number or null")),
    }
}

fn read_opt_f32_array<const N: usize>(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<[f32; N]>, String> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Array(items)) => {
            if items.len() != N {
                return Err(format!(
                    "{key:?} must be an array of {N} numbers, got {}",
                    items.len()
                ));
            }
            let mut out = [0.0f32; N];
            for (idx, item) in items.iter().enumerate() {
                let n = item
                    .as_f64()
                    .ok_or_else(|| format!("{key:?}[{idx}] must be a finite number"))?;
                let v = n as f32;
                if !v.is_finite() {
                    return Err(format!("{key:?}[{idx}] overflows f32"));
                }
                out[idx] = v;
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("{key:?} must be an array of {N} numbers or null")),
    }
}

fn read_opt_bool(map: &BTreeMap<String, JsonValue>, key: &str) -> Result<Option<bool>, String> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{key:?} must be a boolean or null")),
    }
}

fn read_opt_string(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
) -> Result<Option<String>, String> {
    match map.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{key:?} must be a string or null")),
    }
}

fn insert_opt_f32(map: &mut BTreeMap<String, JsonValue>, key: &str, val: Option<f32>) {
    let jv = match val {
        Some(v) if v.is_finite() => JsonValue::Number(f64::from(v)),
        _ => JsonValue::Null,
    };
    map.insert(key.to_string(), jv);
}

fn insert_opt_f32_array<const N: usize>(
    map: &mut BTreeMap<String, JsonValue>,
    key: &str,
    val: Option<[f32; N]>,
) {
    let jv = match val {
        Some(arr) if arr.iter().all(|v| v.is_finite()) => JsonValue::Array(
            arr.into_iter()
                .map(|v| JsonValue::Number(f64::from(v)))
                .collect(),
        ),
        _ => JsonValue::Null,
    };
    map.insert(key.to_string(), jv);
}

fn insert_opt_string(map: &mut BTreeMap<String, JsonValue>, key: &str, val: Option<&str>) {
    let jv = match val {
        Some(s) => JsonValue::String(s.to_string()),
        None => JsonValue::Null,
    };
    map.insert(key.to_string(), jv);
}

// ============================================================================
// 3. LiveTuneUpdate & LiveTuneSession Watcher
// ============================================================================

/// A single hot-reload delta emitted by [`LiveTuneSession::poll`].
#[derive(Debug, Clone, PartialEq)]
pub struct LiveTuneUpdate {
    pub revision: u64,
    pub params: LiveTuneParams,
    /// `Some` only on the revision where `teleport_camera` actually changed to a new pose.
    pub teleport_triggered: Option<[f32; 6]>,
    /// `Some` only once per JSON revision where `capture_now` is `true` (never repeats on idle
    /// frames or WGSL-only reloads).
    pub capture_triggered: Option<PathBuf>,
    /// New WGSL source when `scene_wgsl_path` changed on disk (`<= 2 MiB`).
    pub scene_wgsl_changed: Option<String>,
    /// New WGSL source when `postprocess_wgsl_path` changed on disk (`<= 2 MiB`).
    pub postprocess_wgsl_changed: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

#[derive(Debug, Clone)]
struct WatchedWgsl {
    path: Option<PathBuf>,
    stamp: Option<FileStamp>,
}

impl WatchedWgsl {
    fn new() -> Self {
        Self {
            path: None,
            stamp: None,
        }
    }

    fn set_path(&mut self, next: Option<&str>) {
        let next_path = next.map(PathBuf::from);
        if self.path != next_path {
            self.path = next_path;
            self.stamp = None;
        }
    }

    fn poll(&mut self, label: &str) -> Result<Option<String>, String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(None);
        };
        let meta = fs::metadata(path).map_err(|e| format!("{label} ({}): {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!("{label} ({}) is not a regular file", path.display()));
        }
        let stamp = FileStamp {
            modified: meta.modified().ok(),
            len: meta.len(),
        };
        if self.stamp == Some(stamp) {
            return Ok(None);
        }
        self.stamp = Some(stamp);
        if meta.len() > MAX_LIVE_WGSL_BYTES {
            return Err(format!(
                "{label} ({}) is {} bytes, exceeding {} byte (2 MiB) limit",
                path.display(),
                meta.len(),
                MAX_LIVE_WGSL_BYTES
            ));
        }
        let bytes = fs::read(path).map_err(|e| format!("{label} ({}): {e}", path.display()))?;
        if bytes.len() as u64 > MAX_LIVE_WGSL_BYTES {
            return Err(format!(
                "{label} ({}) grew to {} bytes, exceeding {} byte (2 MiB) limit",
                path.display(),
                bytes.len(),
                MAX_LIVE_WGSL_BYTES
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|e| format!("{label} ({}): invalid UTF-8: {e}", path.display()))?;
        Ok(Some(text))
    }
}

/// Real-time file watcher for `local/live_tune.json` and optional WGSL override files
/// (`W7-5`; **UNVERIFIED** host dev tooling).
#[derive(Debug)]
pub struct LiveTuneSession {
    path: PathBuf,
    poll_interval: Duration,
    last_poll: Option<Instant>,
    last_json_stamp: Option<FileStamp>,
    revision: u64,
    params: LiveTuneParams,
    last_teleport_camera: Option<[f32; 6]>,
    scene_wgsl: WatchedWgsl,
    postprocess_wgsl: WatchedWgsl,
    last_error: Option<String>,
}

impl LiveTuneSession {
    /// Opens a live-tune session on `path`.
    ///
    /// If `path` does not yet exist, creates parent directories and writes the documented starter
    /// JSON template ([`LiveTuneParams::starter_template_json`]) atomically. Never panics on I/O
    /// errors; any failure is recorded in [`Self::last_error`].
    pub fn open(path: PathBuf) -> Self {
        let mut last_error = None;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = fs::create_dir_all(parent)
        {
            last_error = Some(format!(
                "failed to create live-tune directory {}: {e}",
                parent.display()
            ));
        }
        if last_error.is_none() && !path.exists() {
            let template = LiveTuneParams::starter_template_json();
            if let Err(e) = write_file_atomic(&path, template.as_bytes()) {
                last_error = Some(format!(
                    "failed to write starter live-tune template {}: {e}",
                    path.display()
                ));
            }
        }
        Self {
            path,
            poll_interval: DEFAULT_POLL_INTERVAL,
            last_poll: None,
            last_json_stamp: None,
            revision: 0,
            params: LiveTuneParams::default(),
            last_teleport_camera: None,
            scene_wgsl: WatchedWgsl::new(),
            postprocess_wgsl: WatchedWgsl::new(),
            last_error,
        }
    }

    /// Overrides the minimum `stat()` poll throttle (defaults to [`DEFAULT_POLL_INTERVAL`] = 100 ms).
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// Path to the watched `live_tune.json`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Monotonically increasing revision counter (incremented on every applied JSON or WGSL update).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Last successfully applied sanitized [`LiveTuneParams`].
    pub fn params(&self) -> &LiveTuneParams {
        &self.params
    }

    /// Most recent parse, bounds, or I/O error (cleared on the next clean reload).
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Polls `live_tune.json` and any configured WGSL override files, throttled to at most once
    /// per `poll_interval` (default `100 ms`) so idle frame cost is a single timestamp check.
    ///
    /// On JSON syntax error or oversized file, preserves the last valid [`LiveTuneParams`],
    /// populates [`Self::last_error`], and returns `None` (unless a WGSL override cleanly reloaded).
    pub fn poll(&mut self) -> Option<LiveTuneUpdate> {
        let now = Instant::now();
        if let Some(prev) = self.last_poll
            && now.saturating_duration_since(prev) < self.poll_interval
        {
            return None;
        }
        self.last_poll = Some(now);
        self.poll_inner()
    }

    /// Immediately polls without waiting for the `100 ms` throttle.
    pub fn poll_now(&mut self) -> Option<LiveTuneUpdate> {
        self.last_poll = Some(Instant::now());
        self.poll_inner()
    }

    fn poll_inner(&mut self) -> Option<LiveTuneUpdate> {
        let mut json_reloaded = false;
        let mut teleport_triggered = None;
        let mut capture_triggered = None;

        match fs::metadata(&self.path) {
            Ok(meta) => {
                if !meta.is_file() {
                    self.record_error(format!("{} is not a regular file", self.path.display()));
                } else {
                    let stamp = FileStamp {
                        modified: meta.modified().ok(),
                        len: meta.len(),
                    };
                    if self.last_json_stamp != Some(stamp) {
                        self.last_json_stamp = Some(stamp);
                        if meta.len() > MAX_LIVE_TUNE_JSON_BYTES {
                            self.record_error(format!(
                                "{} is {} bytes, exceeding {} byte (256 KiB) limit",
                                self.path.display(),
                                meta.len(),
                                MAX_LIVE_TUNE_JSON_BYTES
                            ));
                        } else {
                            match fs::read(&self.path) {
                                Ok(bytes) => {
                                    if bytes.len() as u64 > MAX_LIVE_TUNE_JSON_BYTES {
                                        self.record_error(format!(
                                            "{} grew to {} bytes, exceeding {} byte (256 KiB) limit",
                                            self.path.display(),
                                            bytes.len(),
                                            MAX_LIVE_TUNE_JSON_BYTES
                                        ));
                                    } else {
                                        match std::str::from_utf8(&bytes) {
                                            Ok(text) => match LiveTuneParams::from_json_str(text) {
                                                Ok(parsed) => {
                                                    if parsed.teleport_camera
                                                        != self.last_teleport_camera
                                                    {
                                                        self.last_teleport_camera =
                                                            parsed.teleport_camera;
                                                        teleport_triggered = parsed.teleport_camera;
                                                    }
                                                    if parsed.capture_now {
                                                        let path = parsed
                                                            .capture_path
                                                            .as_deref()
                                                            .map(PathBuf::from)
                                                            .unwrap_or_else(|| {
                                                                PathBuf::from(
                                                                    DEFAULT_LIVE_TUNE_SNAPSHOT_PATH,
                                                                )
                                                            });
                                                        capture_triggered = Some(path);
                                                    }
                                                    self.scene_wgsl.set_path(
                                                        parsed.scene_wgsl_path.as_deref(),
                                                    );
                                                    self.postprocess_wgsl.set_path(
                                                        parsed.postprocess_wgsl_path.as_deref(),
                                                    );
                                                    self.params = parsed;
                                                    self.last_error = None;
                                                    json_reloaded = true;
                                                }
                                                Err(err) => {
                                                    self.record_error(format!(
                                                        "JSON parse error in {}: {err}",
                                                        self.path.display()
                                                    ));
                                                }
                                            },
                                            Err(err) => {
                                                self.record_error(format!(
                                                    "invalid UTF-8 in {}: {err}",
                                                    self.path.display()
                                                ));
                                            }
                                        }
                                    }
                                }
                                Err(err) => {
                                    self.record_error(format!(
                                        "failed reading {}: {err}",
                                        self.path.display()
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            Err(err) => {
                self.record_error(format!("failed stating {}: {err}", self.path.display()));
            }
        }

        let scene_wgsl_changed = match self.scene_wgsl.poll("scene_wgsl_path") {
            Ok(Some(src)) => {
                if !json_reloaded {
                    self.last_error = None;
                }
                Some(src)
            }
            Ok(None) => None,
            Err(err) => {
                self.record_error(err);
                None
            }
        };

        let postprocess_wgsl_changed = match self.postprocess_wgsl.poll("postprocess_wgsl_path") {
            Ok(Some(src)) => {
                if !json_reloaded && scene_wgsl_changed.is_none() {
                    self.last_error = None;
                }
                Some(src)
            }
            Ok(None) => None,
            Err(err) => {
                self.record_error(err);
                None
            }
        };

        if !json_reloaded && scene_wgsl_changed.is_none() && postprocess_wgsl_changed.is_none() {
            return None;
        }

        self.revision = self.revision.saturating_add(1);
        eprintln!("[live-tune] applied rev {}", self.revision);

        Some(LiveTuneUpdate {
            revision: self.revision,
            params: self.params.clone(),
            teleport_triggered,
            capture_triggered,
            scene_wgsl_changed,
            postprocess_wgsl_changed,
        })
    }

    fn record_error(&mut self, err: String) {
        if self.last_error.as_deref() != Some(err.as_str()) {
            eprintln!("[live-tune] error: {err}");
            self.last_error = Some(err);
        }
    }
}

// ============================================================================
// 4. Camera Telemetry JSON Writer & UE3 Angle Helpers
// ============================================================================

/// Converts a UE3 unsigned 16-bit rotator axis (`0..=65535`) to signed degrees in `[-180.0, 180.0)`.
pub fn u16_rotator_to_signed_deg(raw: u16) -> f64 {
    f64::from(raw as i16) * (360.0 / 65536.0)
}

/// Computes a unit direction vector pointing toward the sun in UE3 coordinates (`+X` forward,
/// `+Y` right, `+Z` up) from `(elevation_deg, azimuth_deg)` (`elevation_deg = 0` on horizon,
/// `+90` straight overhead `+Z`; `azimuth_deg = 0` along `+X`, `+90` along `+Y`; **UNVERIFIED**
/// host lighting helper).
///
/// Non-finite inputs safely fall back to `[0.0, 0.0, 1.0]`.
pub fn sun_direction_from_angles_deg(elevation_deg: f32, azimuth_deg: f32) -> [f32; 3] {
    if !elevation_deg.is_finite() || !azimuth_deg.is_finite() {
        return [0.0, 0.0, 1.0];
    }
    let elev_rad = f64::from(elevation_deg.clamp(-90.0, 90.0)) * (std::f64::consts::PI / 180.0);
    let azim_rad = f64::from(azimuth_deg) * (std::f64::consts::PI / 180.0);
    let cos_e = cos_f64(elev_rad);
    let x = cos_e * cos_f64(azim_rad);
    let y = cos_e * sin_f64(azim_rad);
    let z = sin_f64(elev_rad);
    let len = sqrt_f64(x * x + y * y + z * z);
    if !len.is_finite() || len <= 1.0e-12 {
        return [0.0, 0.0, 1.0];
    }
    let out = [(x / len) as f32, (y / len) as f32, (z / len) as f32];
    if out.iter().all(|v| v.is_finite()) {
        out
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// Atomically writes a camera and environment telemetry JSON snapshot (`F9` / `capture_now`) with
/// `map`, `eye_xyz`, `rot_u16`, `rot_deg`, `fov_deg`, and `time_of_day` (**UNVERIFIED** host dev
/// tooling).
pub fn write_camera_telemetry_json(
    path: &Path,
    map: &str,
    eye_xyz: [f32; 3],
    rot_u16: [u16; 3],
    fov_deg: f32,
    time_of_day: Option<f32>,
) -> Result<(), String> {
    if !eye_xyz.iter().all(|v| v.is_finite()) {
        return Err("camera telemetry eye_xyz contains non-finite coordinate".into());
    }
    if !fov_deg.is_finite() || fov_deg <= 0.0 || fov_deg >= 180.0 {
        return Err("camera telemetry fov_deg must be finite and in (0, 180)".into());
    }
    if let Some(tod) = time_of_day
        && (!tod.is_finite() || tod < MIN_TIME_OF_DAY || tod > MAX_TIME_OF_DAY)
    {
        return Err(format!(
            "camera telemetry time_of_day must be finite and in [{MIN_TIME_OF_DAY}, {MAX_TIME_OF_DAY}]"
        ));
    }

    let rot_deg = [
        u16_rotator_to_signed_deg(rot_u16[0]),
        u16_rotator_to_signed_deg(rot_u16[1]),
        u16_rotator_to_signed_deg(rot_u16[2]),
    ];

    let mut obj = BTreeMap::new();
    obj.insert("map".to_string(), JsonValue::String(map.to_string()));
    obj.insert(
        "eye_xyz".to_string(),
        JsonValue::Array(
            eye_xyz
                .into_iter()
                .map(|v| JsonValue::Number(f64::from(v)))
                .collect(),
        ),
    );
    obj.insert(
        "rot_u16".to_string(),
        JsonValue::Array(
            rot_u16
                .into_iter()
                .map(|v| JsonValue::Number(f64::from(v)))
                .collect(),
        ),
    );
    obj.insert(
        "rot_deg".to_string(),
        JsonValue::Array(rot_deg.into_iter().map(JsonValue::Number).collect()),
    );
    obj.insert(
        "fov_deg".to_string(),
        JsonValue::Number(f64::from(fov_deg)),
    );
    obj.insert(
        "time_of_day".to_string(),
        match time_of_day {
            Some(tod) => JsonValue::Number(f64::from(tod)),
            None => JsonValue::Null,
        },
    );

    let json = format_json_pretty(&JsonValue::Object(obj));
    write_file_atomic(path, json.as_bytes())
}

fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create parent dir {}: {e}", parent.display()))?;
    }
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("live_tune");
    let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
    let tmp_path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };
    fs::write(&tmp_path, bytes)
        .map_err(|e| format!("failed to write temp file {}: {e}", tmp_path.display()))?;
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to atomically rename {} -> {}: {e}",
            tmp_path.display(),
            path.display()
        ));
    }
    Ok(())
}

// ============================================================================
// 5. Synthetic Unit Tests (AGENTS.md Rule 9: Synthetic Fixtures Only)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-host-live-tune-test-{}-{seq}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn starter_template_auto_creates_and_round_trips() {
        let dir = scratch_dir("starter");
        let path = dir.join("nested").join("live_tune.json");
        assert!(!path.exists());

        let mut session = LiveTuneSession::open(path.clone()).with_poll_interval(Duration::ZERO);
        assert!(path.is_file(), "open() must auto-create starter template");
        assert_eq!(session.last_error(), None);

        let text = fs::read_to_string(&path).expect("read starter template");
        assert!(text.contains("// OpenWillow"));
        let parsed = LiveTuneParams::from_json_str(&text).expect("starter template must parse");
        assert_eq!(parsed, LiveTuneParams::default());

        // Round-trip populated params through pretty JSON and back.
        let populated = LiveTuneParams {
            sun_elevation_deg: Some(32.5),
            sun_azimuth_deg: Some(-115.0),
            sun_intensity_scale: Some(1.35),
            sun_color_rgb: Some([1.0, 0.92, 0.85]),
            shadow_strength: Some(0.75),
            shadow_bias: Some(0.002),
            time_of_day: Some(42.0),
            sky_tint_rgb: Some([0.7, 0.85, 1.0]),
            aurora_intensity: Some(1.5),
            star_visibility: Some(0.8),
            cloud_brightness: Some(1.2),
            fog_density_scale: Some(0.6),
            fog_color_rgb: Some([0.4, 0.5, 0.6]),
            ink_strength: Some(0.9),
            ink_depth_threshold_scale: Some(1.1),
            ink_normal_threshold_scale: Some(1.25),
            ink_far_fade_start_uu: Some(4000.0),
            ink_far_fade_end_uu: Some(12000.0),
            exposure_scale: Some(1.15),
            bloom_intensity: Some(0.45),
            bloom_threshold: Some(1.2),
            ssao_strength: Some(0.65),
            contrast: Some(1.08),
            saturation: Some(1.12),
            angel_brightness: Some(1.4),
            angel_dot_grid_cols: Some(96.0),
            angel_square_cell_fill: Some(0.72),
            angel_core_white_boost: Some(0.5),
            viewmodel_hfov_deg: Some(72.0),
            viewmodel_offset_xyz: Some([2.5, -1.5, 0.75]),
            teleport_camera: Some([100.0, -200.0, 300.0, -10.0, 45.0, 0.0]),
            capture_now: true,
            capture_path: Some("local/synth_shot.png".into()),
            scene_wgsl_path: Some("local/live_shaders/scene.wgsl".into()),
            postprocess_wgsl_path: Some("local/live_shaders/postprocess.wgsl".into()),
        };
        let serialized = populated.to_json_pretty();
        let reparsed = LiveTuneParams::from_json_str(&serialized).expect("round-trip parse");
        assert_eq!(reparsed, populated);

        // First poll loads the auto-created template cleanly at rev 1.
        let update = session.poll().expect("initial poll emits rev 1");
        assert_eq!(update.revision, 1);
        assert_eq!(update.params, LiveTuneParams::default());
        assert_eq!(update.teleport_triggered, None);
        assert_eq!(update.capture_triggered, None);
        assert!(session.poll().is_none(), "second poll with unchanged file is idle");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn comment_stripping_preserves_double_slashes_inside_strings() {
        let input = r#"
        // leading comment
        {
          "capture_path": "local//shots//frame_01.png", // inline comment
          "exposure_scale": 1.25
        }
        "#;
        let parsed = LiveTuneParams::from_json_str(input).expect("parse with comments");
        assert_eq!(
            parsed.capture_path.as_deref(),
            Some("local//shots//frame_01.png")
        );
        assert_eq!(parsed.exposure_scale, Some(1.25));
    }

    #[test]
    fn live_reload_and_malformed_json_recovery_preserves_last_good_params() {
        let dir = scratch_dir("recovery");
        let path = dir.join("live_tune.json");
        fs::write(&path, r#"{"exposure_scale": 1.4, "ink_strength": 0.8}"#).unwrap();

        let mut session = LiveTuneSession::open(path.clone()).with_poll_interval(Duration::ZERO);
        let u1 = session.poll().expect("rev 1");
        assert_eq!(u1.revision, 1);
        assert_eq!(u1.params.exposure_scale, Some(1.4));
        assert_eq!(u1.params.ink_strength, Some(0.8));
        assert_eq!(session.last_error(), None);

        // Simulate a partial write / syntax error (different length so FileStamp changes).
        fs::write(&path, r#"{"exposure_scale": 2.0, "ink_strength":"#).unwrap();
        assert!(
            session.poll().is_none(),
            "malformed JSON must return None and not panic"
        );
        assert!(
            session.last_error().is_some(),
            "malformed JSON must populate last_error"
        );
        assert_eq!(session.revision(), 1, "revision must not increment on error");
        assert_eq!(
            session.params().exposure_scale,
            Some(1.4),
            "last valid params must be preserved"
        );
        assert_eq!(session.params().ink_strength, Some(0.8));

        // Simulate wrong value type error.
        fs::write(&path, r#"{"exposure_scale": "too_bright", "ink_strength": 0.5}"#).unwrap();
        assert!(session.poll().is_none());
        assert!(
            session
                .last_error()
                .is_some_and(|e| e.contains("exposure_scale"))
        );
        assert_eq!(session.params().exposure_scale, Some(1.4));

        // Recover with valid JSON.
        fs::write(
            &path,
            r#"{"exposure_scale": 1.85, "ink_strength": 0.65, "contrast": 1.1}"#,
        )
        .unwrap();
        let u2 = session.poll().expect("recovery must emit rev 2");
        assert_eq!(u2.revision, 2);
        assert_eq!(u2.params.exposure_scale, Some(1.85));
        assert_eq!(u2.params.ink_strength, Some(0.65));
        assert_eq!(u2.params.contrast, Some(1.1));
        assert_eq!(
            session.last_error(),
            None,
            "last_error clears after valid reload"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitization_drops_non_finite_and_clamps_out_of_range() {
        let dirty = LiveTuneParams {
            sun_elevation_deg: Some(150.0),
            sun_azimuth_deg: Some(-999.0),
            sun_intensity_scale: Some(-3.0),
            sun_color_rgb: Some([f32::NAN, 1.0, 1.0]),
            shadow_strength: Some(2.5),
            shadow_bias: Some(9.0),
            time_of_day: Some(f32::INFINITY),
            sky_tint_rgb: Some([-1.0, 0.5, 99.0]),
            ink_strength: Some(f32::NEG_INFINITY),
            ink_far_fade_start_uu: Some(8000.0),
            ink_far_fade_end_uu: Some(2000.0),
            exposure_scale: Some(0.0),
            viewmodel_hfov_deg: Some(5.0),
            viewmodel_offset_xyz: Some([500.0, -500.0, 12.0]),
            teleport_camera: Some([2.0e8, -2.0e8, 50.0, 120.0, -720.0, 300.0]),
            capture_path: Some("   ".into()),
            scene_wgsl_path: Some("  local/live_shaders/scene.wgsl  ".into()),
            ..LiveTuneParams::default()
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.sun_elevation_deg, Some(90.0));
        assert_eq!(clean.sun_azimuth_deg, Some(-360.0));
        assert_eq!(clean.sun_intensity_scale, Some(0.0));
        assert_eq!(clean.sun_color_rgb, None);
        assert_eq!(clean.shadow_strength, Some(1.0));
        assert_eq!(clean.shadow_bias, Some(0.05));
        assert_eq!(clean.time_of_day, None);
        assert_eq!(clean.sky_tint_rgb, Some([0.0, 0.5, 4.0]));
        assert_eq!(clean.ink_strength, None);
        assert_eq!(clean.ink_far_fade_start_uu, Some(8000.0));
        assert_eq!(clean.ink_far_fade_end_uu, Some(8000.0));
        assert_eq!(clean.exposure_scale, Some(0.05));
        assert_eq!(clean.viewmodel_hfov_deg, Some(30.0));
        assert_eq!(clean.viewmodel_offset_xyz, Some([200.0, -200.0, 12.0]));
        assert_eq!(
            clean.teleport_camera,
            Some([1.0e7, -1.0e7, 50.0, 89.9, -360.0, 180.0])
        );
        assert_eq!(clean.capture_path, None);
        assert_eq!(
            clean.scene_wgsl_path.as_deref(),
            Some("local/live_shaders/scene.wgsl")
        );

        // Non-finite camera entry drops teleport_camera completely.
        let bad_cam = LiveTuneParams {
            teleport_camera: Some([0.0, f32::NAN, 0.0, 0.0, 0.0, 0.0]),
            ..LiveTuneParams::default()
        };
        assert_eq!(bad_cam.sanitized().teleport_camera, None);
    }

    #[test]
    fn teleport_and_capture_edge_trigger_once_per_change() {
        let dir = scratch_dir("edge");
        let path = dir.join("live_tune.json");
        fs::write(
            &path,
            r#"{"teleport_camera": [10, 20, 30, -5, 90, 0], "capture_now": true}"#,
        )
        .unwrap();

        let mut session = LiveTuneSession::open(path.clone()).with_poll_interval(Duration::ZERO);
        let u1 = session.poll().expect("rev 1");
        assert_eq!(u1.teleport_triggered, Some([10.0, 20.0, 30.0, -5.0, 90.0, 0.0]));
        assert_eq!(
            u1.capture_triggered,
            Some(PathBuf::from(DEFAULT_LIVE_TUNE_SNAPSHOT_PATH))
        );

        // Idle polls must NEVER re-fire teleport or capture.
        assert!(session.poll().is_none());
        assert!(session.poll().is_none());

        // Changing another field while leaving teleport_camera identical must NOT re-trigger teleport,
        // and with capture_now false must NOT trigger capture.
        fs::write(
            &path,
            r#"{"teleport_camera": [10, 20, 30, -5, 90, 0], "capture_now": false, "exposure_scale": 1.3}"#,
        )
        .unwrap();
        let u2 = session.poll().expect("rev 2");
        assert_eq!(u2.revision, 2);
        assert_eq!(u2.teleport_triggered, None);
        assert_eq!(u2.capture_triggered, None);
        assert_eq!(u2.params.exposure_scale, Some(1.3));

        // Changing teleport_camera to a new pose AND flipping capture_now with a custom path fires both once.
        fs::write(
            &path,
            r#"{"teleport_camera": [50, 60, 70, 0, 180, 0], "capture_now": true, "capture_path": "local/custom_snap.png"}"#,
        )
        .unwrap();
        let u3 = session.poll().expect("rev 3");
        assert_eq!(u3.revision, 3);
        assert_eq!(u3.teleport_triggered, Some([50.0, 60.0, 70.0, 0.0, 180.0, 0.0]));
        assert_eq!(
            u3.capture_triggered,
            Some(PathBuf::from("local/custom_snap.png"))
        );
        assert!(session.poll().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wgsl_hot_reload_and_two_mib_cap_rejection() {
        let dir = scratch_dir("wgsl");
        let tune_path = dir.join("live_tune.json");
        let scene_wgsl = dir.join("scene.wgsl");
        let post_wgsl = dir.join("postprocess.wgsl");

        fs::write(&scene_wgsl, "// synth scene shader v1\n").unwrap();
        fs::write(&post_wgsl, "// synth post shader v1\n").unwrap();

        let tune_params = LiveTuneParams {
            scene_wgsl_path: Some(scene_wgsl.to_string_lossy().into_owned()),
            postprocess_wgsl_path: Some(post_wgsl.to_string_lossy().into_owned()),
            ..LiveTuneParams::default()
        };
        fs::write(&tune_path, tune_params.to_json_pretty()).unwrap();

        let mut session = LiveTuneSession::open(tune_path).with_poll_interval(Duration::ZERO);
        let u1 = session.poll().expect("rev 1 loads json + both wgsl files");
        assert_eq!(u1.revision, 1);
        assert_eq!(
            u1.scene_wgsl_changed.as_deref(),
            Some("// synth scene shader v1\n")
        );
        assert_eq!(
            u1.postprocess_wgsl_changed.as_deref(),
            Some("// synth post shader v1\n")
        );
        assert!(session.poll().is_none());

        // Edit only scene.wgsl (live_tune.json untouched): reloads only scene_wgsl_changed!
        fs::write(&scene_wgsl, "// synth scene shader v2 with extra line\n").unwrap();
        let u2 = session.poll().expect("rev 2 reloads scene wgsl");
        assert_eq!(u2.revision, 2);
        assert_eq!(
            u2.scene_wgsl_changed.as_deref(),
            Some("// synth scene shader v2 with extra line\n")
        );
        assert_eq!(u2.postprocess_wgsl_changed, None);
        assert_eq!(u2.capture_triggered, None);
        assert_eq!(u2.teleport_triggered, None);

        // Oversized WGSL (> 2 MiB) must be rejected without crashing.
        let oversized = vec![b'a'; (MAX_LIVE_WGSL_BYTES as usize) + 1];
        fs::write(&post_wgsl, &oversized).unwrap();
        assert!(
            session.poll().is_none(),
            "oversized WGSL must be rejected and not emit an update"
        );
        assert!(
            session.last_error().is_some_and(|e| e.contains("2 MiB")),
            "expected 2 MiB cap error, got {:?}",
            session.last_error()
        );
        assert_eq!(session.revision(), 2);

        // Restoring a valid postprocess.wgsl recovers cleanly.
        fs::write(&post_wgsl, "// synth post shader v2 recovered\n").unwrap();
        let u3 = session.poll().expect("rev 3 recovers postprocess wgsl");
        assert_eq!(u3.revision, 3);
        assert_eq!(
            u3.postprocess_wgsl_changed.as_deref(),
            Some("// synth post shader v2 recovered\n")
        );
        assert_eq!(session.last_error(), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn poll_throttle_skips_redundant_checks_within_interval() {
        let dir = scratch_dir("throttle");
        let path = dir.join("live_tune.json");
        fs::write(&path, r#"{"exposure_scale": 1.0}"#).unwrap();

        let mut session =
            LiveTuneSession::open(path.clone()).with_poll_interval(Duration::from_secs(60));
        assert!(session.poll().is_some(), "first poll executes immediately");

        // Mutate file within the 60s throttle window: regular poll() must skip it.
        fs::write(&path, r#"{"exposure_scale": 2.0, "contrast": 1.2}"#).unwrap();
        assert!(
            session.poll().is_none(),
            "poll() within throttle window must not stat"
        );

        // poll_now() bypasses throttle and picks up the change immediately.
        let u2 = session.poll_now().expect("poll_now detects change");
        assert_eq!(u2.revision, 2);
        assert_eq!(u2.params.exposure_scale, Some(2.0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_camera_telemetry_json_atomic_and_round_trips() {
        let dir = scratch_dir("telemetry");
        let path = dir.join("nested").join("live_tune_camera.json");

        write_camera_telemetry_json(
            &path,
            "SynthArena_P",
            [125.5, -340.25, 88.0],
            [63714, 16384, 0],
            90.0,
            Some(41.9),
        )
        .expect("write camera telemetry");

        let text = fs::read_to_string(&path).expect("read telemetry");
        let parsed = parse_json(&text).expect("telemetry must be valid JSON");
        let obj = parsed.as_object().expect("root object");
        assert_eq!(obj.get("map").and_then(JsonValue::as_str), Some("SynthArena_P"));
        let eye = obj.get("eye_xyz").and_then(JsonValue::as_array).expect("eye_xyz");
        assert_eq!(eye.len(), 3);
        assert!((eye[0].as_f64().unwrap() - 125.5).abs() < 1e-4);
        assert!((eye[1].as_f64().unwrap() + 340.25).abs() < 1e-4);
        assert!((eye[2].as_f64().unwrap() - 88.0).abs() < 1e-4);

        let rot_u16 = obj.get("rot_u16").and_then(JsonValue::as_array).expect("rot_u16");
        assert_eq!(rot_u16[0].as_f64(), Some(63714.0));
        assert_eq!(rot_u16[1].as_f64(), Some(16384.0));
        assert_eq!(rot_u16[2].as_f64(), Some(0.0));

        let rot_deg = obj.get("rot_deg").and_then(JsonValue::as_array).expect("rot_deg");
        assert!((rot_deg[1].as_f64().unwrap() - 90.0).abs() < 1e-6);
        assert!(rot_deg[0].as_f64().unwrap() < 0.0, "63714 wraps to negative signed pitch");
        assert_eq!(obj.get("fov_deg").and_then(JsonValue::as_f64), Some(90.0));
        assert!((obj.get("time_of_day").and_then(JsonValue::as_f64).unwrap() - 41.9).abs() < 1e-4);

        // Overwrite existing file atomically with time_of_day = None and ensure no temp files linger.
        write_camera_telemetry_json(&path, "SynthArena_P", [0.0; 3], [0; 3], 75.0, None)
            .expect("atomic overwrite");
        let text2 = fs::read_to_string(&path).unwrap();
        let parsed2 = parse_json(&text2).unwrap();
        assert_eq!(
            parsed2.as_object().unwrap().get("time_of_day"),
            Some(&JsonValue::Null)
        );
        let entries: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1, "no temporary files may linger after atomic rename");

        // Rejects non-finite telemetry inputs cleanly.
        assert!(
            write_camera_telemetry_json(
                &path,
                "SynthArena_P",
                [f32::NAN, 0.0, 0.0],
                [0; 3],
                90.0,
                None
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sun_direction_from_angles_deg_matches_ue3_axes() {
        let overhead = sun_direction_from_angles_deg(90.0, 0.0);
        assert!(overhead[0].abs() < 1e-5 && overhead[1].abs() < 1e-5 && (overhead[2] - 1.0).abs() < 1e-5);

        let plus_x = sun_direction_from_angles_deg(0.0, 0.0);
        assert!((plus_x[0] - 1.0).abs() < 1e-5 && plus_x[1].abs() < 1e-5 && plus_x[2].abs() < 1e-5);

        let plus_y = sun_direction_from_angles_deg(0.0, 90.0);
        assert!(plus_y[0].abs() < 1e-5 && (plus_y[1] - 1.0).abs() < 1e-5 && plus_y[2].abs() < 1e-5);

        let diag = sun_direction_from_angles_deg(45.0, 35.0);
        let len_sq = f64::from(diag[0]) * f64::from(diag[0])
            + f64::from(diag[1]) * f64::from(diag[1])
            + f64::from(diag[2]) * f64::from(diag[2]);
        let len = sqrt_f64(len_sq);
        assert!((len - 1.0).abs() < 1e-5);

        // Non-finite fallback stays unit length.
        assert_eq!(sun_direction_from_angles_deg(f32::NAN, 0.0), [0.0, 0.0, 1.0]);
        assert_eq!(sun_direction_from_angles_deg(30.0, f32::INFINITY), [0.0, 0.0, 1.0]);
    }
}
