//! Wave 5B Lane P5-20: Automated Twin-Camera `Real BL2 vs OpenWillow` Parity Harness.
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Strict Clean-Room Policy (`AGENTS.md` Rules 1 & 9):
//! - Contains ZERO hardcoded real Borderlands 2 map coordinates, rotators, export indices,
//!   or verbatim dialogue.
//! - Always-run synthetic tests exercise invented fixtures only.
//! - The `#[ignore]` real-install parity test dynamically reads `twin_cameras.json` from
//!   `OPENWILLOW_TWIN_CAMERAS_JSON` or `<repo>/local/realgame/oracle_v1/twin_cameras.json`,
//!   validates every bookmark against the user's installed packages, optionally captures
//!   exact-camera offscreen frames via `SceneRenderer::capture` when
//!   `OPENWILLOW_TWIN_CAMERA_RENDER=1`, and compares rendered `ow_XX.png` frames against
//!   captured `ref_XX.png` reference frames.
//! - Note: Host-side image diff metrics, collision floor probes, and offscreen `SceneRenderer`
//!   captures are host parity diagnostics (**UNVERIFIED** against internal engine render state
//!   beyond the captured `ref_XX.png` pixels and live camera metadata).
//!
//! Run synthetic suite:
//! `cargo test -p ow-host --test twin_camera_parity_e2e -- --test-threads=1`
//!
//! Run real-install validation + pixel comparison (if `ow_XX.png` exist):
//! `cargo test -p ow-host --test twin_camera_parity_e2e twin_camera_parity_real_install -- --ignored --nocapture`
//!
//! Run real-install validation + exact-camera headless capture + pixel comparison:
//! `OPENWILLOW_TWIN_CAMERA_RENDER=1 cargo test --release -p ow-host --test twin_camera_parity_e2e twin_camera_parity_real_install -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ow_assets::movement::collide::{Shape, WORLD_BOUND};
use ow_assets::movement::level::{self, CollisionOptions};
use ow_assets::scene::{Scene, SceneAssets};
use ow_core::fmt::fmt_f;
use ow_core::num::{atan_f64, cos_f64, pow_f64, sin_f64, sqrt_f64, tan_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;

use ow_host::args::{self, Command};
use ow_host::bsp_draw::BspRenderer;
use ow_host::draw::DrawPlan;
use ow_host::frame::{self, Mat4};
use ow_host::lighting::{PostProcessSettings, SceneLights, decode_color_grading_lut};
use ow_host::lightmap::{self, SceneLighting};
use ow_host::material::{MaterialLibrary, decode_texture};
use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
use ow_host::play::{self, NEAR, vertical_fov_deg_for};
use ow_host::render::{
    Lighting, LiveRenderOverrides, SceneRenderer, resolve_bsp_material_input,
};
use ow_host::terrain_draw::TerrainRenderer;

// ============================================================================
// 1. Minimal Pure-Rust RFC 8259 JSON Parser (No External Crates, No HashMap)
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
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
    allow_nonfinite_as_null: bool,
}

const MAX_JSON_DEPTH: usize = 64;

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self::with_options(input, false)
    }

    fn with_options(input: &'a str, allow_nonfinite_as_null: bool) -> Self {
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
            allow_nonfinite_as_null,
        }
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

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_root(mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let val = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("trailing JSON tokens at byte {}", self.pos));
        }
        Ok(val)
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        if self.depth >= MAX_JSON_DEPTH {
            return Err("JSON nesting depth exceeded".into());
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
            b'N' if self.allow_nonfinite_as_null => self.parse_literal(b"NaN", JsonValue::Null),
            b'I' if self.allow_nonfinite_as_null => {
                self.parse_literal(b"Infinity", JsonValue::Null)
            }
            b'-' if self.allow_nonfinite_as_null
                && self.bytes.get(self.pos..self.pos + 9) == Some(b"-Infinity") =>
            {
                self.pos += 9;
                Ok(JsonValue::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            other => Err(format!(
                "unexpected JSON byte {other:?} at offset {}",
                self.pos
            )),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        if self.bytes.get(self.pos..self.pos + expected.len()) == Some(expected) {
            self.pos += expected.len();
            Ok(val)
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
                _ => {
                    return Err(format!("expected ',' or '}}' at byte {}", self.pos));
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
                _ => {
                    return Err(format!("expected ',' or ']' at byte {}", self.pos));
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| format!("truncated \\u escape at byte {}", self.pos))?;
        let text = std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 in \\u escape")?;
        let val = u16::from_str_radix(text, 16)
            .map_err(|_| format!("invalid hex escape {text:?} at byte {}", self.pos))?;
        self.pos += 4;
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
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
                                    "missing low surrogate after high surrogate at byte {}",
                                    self.pos
                                ));
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(format!("invalid low surrogate at byte {}", self.pos));
                            }
                            let cp = 0x10000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| "invalid unicode scalar value".to_string())?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(u32::from(code))
                                .ok_or_else(|| "invalid unicode scalar value".to_string())?;
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(format!("unsupported escape {other:?} at byte {}", self.pos));
                    }
                }
            } else if b < 0x20 {
                return Err(format!(
                    "unescaped control character in JSON string at byte {}",
                    self.pos
                ));
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| "invalid UTF-8 in JSON string")?;
                let ch = rest
                    .chars()
                    .next()
                    .ok_or_else(|| "unexpected EOF in JSON string".to_string())?;
                out.push(ch);
                self.pos += ch.len_utf8();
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
                return Err(format!("missing fraction digits at byte {}", self.pos));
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
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid UTF-8 in number")?;
        let val = text
            .parse::<f64>()
            .map_err(|_| format!("unparseable JSON number {text:?}"))?;
        if !val.is_finite() {
            return Err(format!("non-finite JSON number {text:?}"));
        }
        Ok(val)
    }
}

fn parse_json(text: &str) -> Result<JsonValue, String> {
    JsonParser::new(text).parse_root()
}

/// Parses JSON telemetry files produced by Python `json.dump` where non-finite literals
/// (`NaN`, `Infinity`, `-Infinity`) may appear in auxiliary fields, mapping them cleanly to `Null`
/// while keeping [`parse_json`] strictly RFC 8259 compliant.
fn parse_json_with_nonfinite_as_null(text: &str) -> Result<JsonValue, String> {
    JsonParser::with_options(text, true).parse_root()
}

// ============================================================================
// 2. Twin-Camera Manifest & Bookmark Schema + Exact UE3 Camera Math
// ============================================================================

const DEFAULT_RESOLUTION: [u32; 2] = [1280, 720];

#[derive(Debug, Clone, PartialEq)]
struct TwinCameraManifest {
    resolution: [u32; 2],
    cameras: Vec<TwinCameraBookmark>,
}

#[derive(Debug, Clone, PartialEq)]
struct TwinCameraBookmark {
    id: String,
    ref_png: String,
    label: String,
    map: String,
    eye: [f64; 3],
    pawn_xyz: Option<[f64; 3]>,
    base_eye_height: Option<f64>,
    pitch_u16: u16,
    yaw_u16: u16,
    roll_u16: u16,
    fov_deg: f64,
    recorded_pitch_deg: Option<f64>,
    recorded_yaw_deg: Option<f64>,
    recorded_roll_deg: Option<f64>,
    recorded_vfov_deg: Option<f64>,
    clip: Option<[u32; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
struct OpenWillowCameraSpec {
    eye_f32: [f32; 3],
    rotator: Rotator,
    pitch_deg: f64,
    yaw_deg: f64,
    roll_deg: f64,
    pitch_rad: f64,
    yaw_rad: f64,
    roll_rad: f64,
    forward: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    hfov_deg: f64,
    vfov_deg: f64,
    resolution: [u32; 2],
}

/// Converts a UE3 unsigned 16-bit rotator axis (`0..=65535`) to its signed 16-bit form (`-32768..=32767`).
fn u16_rotator_to_signed_i16(raw: u16) -> i16 {
    raw as i16
}

/// Converts a UE3 unsigned 16-bit rotator axis to signed degrees in `[-180.0, +180.0)`.
fn u16_rotator_to_signed_deg(raw: u16) -> f64 {
    f64::from(u16_rotator_to_signed_i16(raw)) * (360.0 / 65536.0)
}

/// Converts a UE3 unsigned 16-bit rotator axis to signed radians in `[-pi, +pi)`.
fn u16_rotator_to_radians(raw: u16) -> f64 {
    f64::from(u16_rotator_to_signed_i16(raw)) * (std::f64::consts::PI / 32768.0)
}

/// Converts UE3 `(pitch_u16, yaw_u16, roll_u16)` into a normalized OpenWillow [`Rotator`].
fn u16_rotator_to_ow_rotator(pitch_u16: u16, yaw_u16: u16, roll_u16: u16) -> Rotator {
    Rotator::new(
        i32::from(u16_rotator_to_signed_i16(pitch_u16)),
        i32::from(u16_rotator_to_signed_i16(yaw_u16)),
        i32::from(u16_rotator_to_signed_i16(roll_u16)),
    )
}

/// Computes the unit forward direction vector in UE3's Z-up left-handed frame (`+X` forward,
/// `+Y` right, `+Z` up) directly from unsigned 16-bit pitch and yaw using `ow_core::num::*`.
fn ue3_rotator_forward_unit(pitch_u16: u16, yaw_u16: u16) -> [f64; 3] {
    let p = u16_rotator_to_radians(pitch_u16);
    let y = u16_rotator_to_radians(yaw_u16);
    let cp = cos_f64(p);
    [cp * cos_f64(y), cp * sin_f64(y), sin_f64(p)]
}

/// Converts horizontal FOV (degrees) to vertical FOV (degrees) for a `width x height` viewport:
/// `vfov = 2 * atan(tan(hfov / 2) * (height / width))`.
/// Matches `ORACLE-LIVE-1` (`90.0° H @ 16:9 -> 58.7155° V`) and `ow_host::play::vertical_fov_deg_for`.
fn horizontal_to_vertical_fov_deg(hfov_deg: f64, width: u32, height: u32) -> Option<f64> {
    if !hfov_deg.is_finite() || hfov_deg <= 0.0 || hfov_deg >= 180.0 || width == 0 || height == 0 {
        return None;
    }
    let half_h_rad = hfov_deg.to_radians() * 0.5;
    let inv_aspect = f64::from(height) / f64::from(width);
    let vfov = (2.0 * atan_f64(tan_f64(half_h_rad) * inv_aspect)).to_degrees();
    vfov.is_finite().then_some(vfov)
}

/// Inverse of [`horizontal_to_vertical_fov_deg`]: vertical FOV -> horizontal FOV in degrees.
fn vertical_to_horizontal_fov_deg(vfov_deg: f64, width: u32, height: u32) -> Option<f64> {
    if !vfov_deg.is_finite() || vfov_deg <= 0.0 || vfov_deg >= 180.0 || width == 0 || height == 0 {
        return None;
    }
    let half_v_rad = vfov_deg.to_radians() * 0.5;
    let aspect = f64::from(width) / f64::from(height);
    let hfov = (2.0 * atan_f64(tan_f64(half_v_rad) * aspect)).to_degrees();
    hfov.is_finite().then_some(hfov)
}

fn json_get_any<'a>(
    obj: &'a BTreeMap<String, JsonValue>,
    keys: &[&str],
) -> Option<&'a JsonValue> {
    for &k in keys {
        if let Some(v) = obj.get(k) {
            return Some(v);
        }
    }
    None
}

fn parse_u32_positive(val: &JsonValue, label: &str) -> Result<u32, String> {
    let n = val
        .as_f64()
        .ok_or_else(|| format!("{label} must be a finite number"))?;
    if n < 1.0 || n > f64::from(u32::MAX) || (n.round() - n).abs() > 1e-6 {
        return Err(format!("{label} must be a positive integer, got {n:?}"));
    }
    Ok(n.round() as u32)
}

fn parse_u16_rotator_field(val: &JsonValue, label: &str) -> Result<u16, String> {
    let n = val
        .as_f64()
        .ok_or_else(|| format!("{label} must be a finite number"))?;
    if n < 0.0 || n > 65535.0 || (n.round() - n).abs() > 1e-6 {
        return Err(format!("{label} must be an integer in 0..=65535, got {n:?}"));
    }
    Ok(n.round() as u16)
}

fn parse_vec3(val: &JsonValue, label: &str) -> Result<[f64; 3], String> {
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{label} must be a 3-element JSON array"))?;
    if arr.len() != 3 {
        return Err(format!("{label} must have 3 elements, got {}", arr.len()));
    }
    let mut out = [0.0; 3];
    for (idx, slot) in out.iter_mut().enumerate() {
        let v = arr[idx]
            .as_f64()
            .ok_or_else(|| format!("{label}[{idx}] must be a finite number"))?;
        if v.abs() > WORLD_BOUND {
            return Err(format!("{label}[{idx}] exceeds WORLD_BOUND: {v:?}"));
        }
        *slot = v;
    }
    Ok(out)
}

fn parse_resolution_pair(val: &JsonValue, label: &str) -> Result<[u32; 2], String> {
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{label} must be a [width, height] JSON array"))?;
    if arr.len() != 2 {
        return Err(format!("{label} must have 2 elements, got {}", arr.len()));
    }
    let w = parse_u32_positive(&arr[0], &format!("{label}[0]"))?;
    let h = parse_u32_positive(&arr[1], &format!("{label}[1]"))?;
    Ok([w, h])
}

fn parse_twin_camera_manifest(json_text: &str) -> Result<TwinCameraManifest, String> {
    let root = parse_json(json_text)?;
    let obj = root
        .as_object()
        .ok_or_else(|| "twin_cameras.json root must be a JSON object".to_string())?;

    let resolution = match obj.get("resolution") {
        Some(v) => parse_resolution_pair(v, "resolution")?,
        None => DEFAULT_RESOLUTION,
    };

    let cam_arr = obj
        .get("cameras")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "twin_cameras.json missing 'cameras' array".to_string())?;
    if cam_arr.is_empty() {
        return Err("twin_cameras.json 'cameras' array must not be empty".into());
    }

    let mut cameras = Vec::with_capacity(cam_arr.len());
    for (idx, entry) in cam_arr.iter().enumerate() {
        let c = entry
            .as_object()
            .ok_or_else(|| format!("cameras[{idx}] must be a JSON object"))?;

        let map = json_get_any(c, &["map"])
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("cameras[{idx}] missing non-empty 'map'"))?
            .to_string();

        let ref_png = json_get_any(c, &["file", "ref_png"])
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("cameras[{idx}] missing non-empty 'file' / 'ref_png'"))?
            .to_string();

        let id = json_get_any(c, &["id"])
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                Path::new(&ref_png)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("shot")
                    .to_string()
            });

        let label = json_get_any(c, &["label"])
            .and_then(JsonValue::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| id.clone());

        let eye = if let Some(eye_arr) = json_get_any(c, &["eye", "eye_xyz"]) {
            parse_vec3(eye_arr, &format!("cameras[{idx}].eye"))?
        } else {
            let x = json_get_any(c, &["X", "x"])
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| format!("cameras[{idx}] missing finite 'X' / 'eye'"))?;
            let y = json_get_any(c, &["Y", "y"])
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| format!("cameras[{idx}] missing finite 'Y' / 'eye'"))?;
            let z = json_get_any(c, &["Z", "z"])
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| format!("cameras[{idx}] missing finite 'Z' / 'eye'"))?;
            if x.abs() > WORLD_BOUND || y.abs() > WORLD_BOUND || z.abs() > WORLD_BOUND {
                return Err(format!("cameras[{idx}] eye exceeds WORLD_BOUND"));
            }
            [x, y, z]
        };

        let pawn_xyz = match json_get_any(c, &["pawn_xyz"]) {
            Some(v) => Some(parse_vec3(v, &format!("cameras[{idx}].pawn_xyz"))?),
            None => None,
        };

        let base_eye_height = json_get_any(c, &["base_eye_height"]).and_then(JsonValue::as_f64);

        let pitch_u16 = parse_u16_rotator_field(
            json_get_any(c, &["Pitch_u16", "pitch_u16"])
                .ok_or_else(|| format!("cameras[{idx}] missing 'Pitch_u16' / 'pitch_u16'"))?,
            &format!("cameras[{idx}].pitch_u16"),
        )?;
        let yaw_u16 = parse_u16_rotator_field(
            json_get_any(c, &["Yaw_u16", "yaw_u16"])
                .ok_or_else(|| format!("cameras[{idx}] missing 'Yaw_u16' / 'yaw_u16'"))?,
            &format!("cameras[{idx}].yaw_u16"),
        )?;
        let roll_u16 = match json_get_any(c, &["Roll_u16", "roll_u16"]) {
            Some(v) => parse_u16_rotator_field(v, &format!("cameras[{idx}].roll_u16"))?,
            None => 0,
        };

        let fov_deg = json_get_any(c, &["FOV_deg", "fov_deg"])
            .and_then(JsonValue::as_f64)
            .ok_or_else(|| format!("cameras[{idx}] missing finite 'FOV_deg' / 'fov_deg'"))?;
        if !(fov_deg > 0.0 && fov_deg < 180.0) {
            return Err(format!(
                "cameras[{idx}].fov_deg must be in (0, 180), got {fov_deg:?}"
            ));
        }

        let recorded_pitch_deg =
            json_get_any(c, &["Pitch_deg", "pitch_deg"]).and_then(JsonValue::as_f64);
        let recorded_yaw_deg = json_get_any(c, &["Yaw_deg", "yaw_deg"]).and_then(JsonValue::as_f64);
        let recorded_roll_deg =
            json_get_any(c, &["Roll_deg", "roll_deg"]).and_then(JsonValue::as_f64);
        let recorded_vfov_deg =
            json_get_any(c, &["VFOV_deg", "vfov_deg", "FOVAngle_raw"]).and_then(JsonValue::as_f64);
        let clip = match json_get_any(c, &["clip"]) {
            Some(v) => Some(parse_resolution_pair(v, &format!("cameras[{idx}].clip"))?),
            None => None,
        };

        cameras.push(TwinCameraBookmark {
            id,
            ref_png,
            label,
            map,
            eye,
            pawn_xyz,
            base_eye_height,
            pitch_u16,
            yaw_u16,
            roll_u16,
            fov_deg,
            recorded_pitch_deg,
            recorded_yaw_deg,
            recorded_roll_deg,
            recorded_vfov_deg,
            clip,
        });
    }

    Ok(TwinCameraManifest {
        resolution,
        cameras,
    })
}

impl TwinCameraBookmark {
    /// Converts this UE3 bookmark into an [`OpenWillowCameraSpec`] at `default_resolution`
    /// (overridden by `self.clip` if present).
    fn to_openwillow_camera(&self, default_resolution: [u32; 2]) -> Result<OpenWillowCameraSpec, String> {
        let resolution = self.clip.unwrap_or(default_resolution);
        let vfov_deg = horizontal_to_vertical_fov_deg(self.fov_deg, resolution[0], resolution[1])
            .ok_or_else(|| format!("invalid FOV/resolution for bookmark {}", self.id))?;
        let rotator = u16_rotator_to_ow_rotator(self.pitch_u16, self.yaw_u16, self.roll_u16);
        let axes = frame::rotator_axes(rotator);
        let eye_f32 = [self.eye[0] as f32, self.eye[1] as f32, self.eye[2] as f32];
        if !eye_f32.iter().all(|v| v.is_finite()) {
            return Err(format!("non-finite f32 eye for bookmark {}", self.id));
        }
        Ok(OpenWillowCameraSpec {
            eye_f32,
            rotator,
            pitch_deg: u16_rotator_to_signed_deg(self.pitch_u16),
            yaw_deg: u16_rotator_to_signed_deg(self.yaw_u16),
            roll_deg: u16_rotator_to_signed_deg(self.roll_u16),
            pitch_rad: u16_rotator_to_radians(self.pitch_u16),
            yaw_rad: u16_rotator_to_radians(self.yaw_u16),
            roll_rad: u16_rotator_to_radians(self.roll_u16),
            forward: axes[0],
            right: axes[1],
            up: axes[2],
            hfov_deg: self.fov_deg,
            vfov_deg,
            resolution,
        })
    }

    /// Maps a reference capture filename (`ref_01.png`) to its companion OpenWillow output filename (`ow_01.png`).
    fn companion_ow_png_name(&self) -> String {
        let leaf = Path::new(&self.ref_png)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(self.ref_png.as_str());
        if let Some(rest) = leaf.strip_prefix("ref_") {
            format!("ow_{rest}")
        } else {
            format!("ow_{leaf}")
        }
    }
}

impl OpenWillowCameraSpec {
    /// Builds the reverse-Z infinite view-projection matrix through `ow_host::frame`.
    fn view_projection(&self) -> Option<Mat4> {
        let [w, h] = self.resolution;
        if w == 0 || h == 0 {
            return None;
        }
        let aspect = w as f32 / h as f32;
        let proj = frame::perspective_reverse_z_infinite(self.vfov_deg as f32, aspect, NEAR)?;
        let view = frame::view_matrix(self.eye_f32, self.rotator)?;
        let vp = proj.mul(&view);
        vp.is_finite().then_some(vp)
    }

    /// Builds deterministic `ow-host` CLI arguments supported by `ow_host::args::parse`
    /// (`--game`, `--map`, `--play`, optional `--play-script`, `--size`, `--fov`, `--no-ui`,
    /// `--screenshot`). Note: `ow-host` CLI does not yet expose `--camera`/`--look` flags;
    /// exact-pose offscreen rendering uses [`Self::view_projection`] via `SceneRenderer::capture`.
    fn to_ow_host_cli_args(
        &self,
        game_dir: &Path,
        map: &str,
        screenshot_out: &Path,
        play_script: Option<&Path>,
    ) -> Vec<OsString> {
        let clamped_fov = self
            .hfov_deg
            .clamp(play::MIN_FOV_DEG, play::MAX_FOV_DEG);
        let mut out = vec![
            OsString::from("--game"),
            game_dir.as_os_str().to_os_string(),
            OsString::from("--map"),
            OsString::from(map),
            OsString::from("--play"),
        ];
        if let Some(script) = play_script {
            out.push(OsString::from("--play-script"));
            out.push(script.as_os_str().to_os_string());
        }
        out.push(OsString::from("--size"));
        out.push(OsString::from(format!(
            "{}x{}",
            self.resolution[0], self.resolution[1]
        )));
        out.push(OsString::from("--fov"));
        out.push(OsString::from(fmt_f(clamped_fov, 2)));
        out.push(OsString::from("--no-ui"));
        out.push(OsString::from("--screenshot"));
        out.push(screenshot_out.as_os_str().to_os_string());
        out
    }
}

// ============================================================================
// 3. Pure-Rust PNG Decoder (RFC 1950 zlib + RFC 1951 DEFLATE + PNG Filters)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
struct RgbaImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const MAX_PNG_DIM: u32 = 8192;
const FAST_HUFF_BITS: usize = 9;
const FAST_HUFF_SIZE: usize = 1 << FAST_HUFF_BITS;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.bit_count <= 56 && self.byte_pos < self.data.len() {
            self.bit_buf |= u64::from(self.data[self.byte_pos]) << self.bit_count;
            self.byte_pos += 1;
            self.bit_count += 8;
        }
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        if self.bit_count < n {
            self.refill();
            if self.bit_count < n {
                return Err("truncated DEFLATE bitstream".into());
            }
        }
        let mask = (1u64 << n) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let drop = self.bit_count & 7;
        self.bit_buf >>= drop;
        self.bit_count -= drop;
    }

    fn read_aligned_u16_le(&mut self) -> Result<u16, String> {
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }

    fn read_aligned_bytes(&mut self, len: usize, out: &mut Vec<u8>) -> Result<(), String> {
        // Drain any whole bytes already sitting in bit_buf first.
        let mut remaining = len;
        while remaining > 0 && self.bit_count >= 8 {
            out.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
            remaining -= 1;
        }
        if remaining == 0 {
            return Ok(());
        }
        let end = self
            .byte_pos
            .checked_add(remaining)
            .ok_or_else(|| "DEFLATE stored block overflow".to_string())?;
        if end > self.data.len() {
            return Err("truncated DEFLATE stored block".into());
        }
        out.extend_from_slice(&self.data[self.byte_pos..end]);
        self.byte_pos = end;
        Ok(())
    }

    fn remaining_bytes_aligned(&mut self) -> &'a [u8] {
        self.align_to_byte();
        let buffered_bytes = (self.bit_count / 8) as usize;
        let effective_pos = self.byte_pos.saturating_sub(buffered_bytes);
        &self.data[effective_pos..]
    }
}

struct HuffTable {
    bl_count: [u32; 16],
    first_code: [u32; 16],
    first_sym: [usize; 16],
    syms: Vec<u16>,
    fast_lut: [(u16, u8); FAST_HUFF_SIZE],
}

fn reverse_bits(mut val: u32, len: usize) -> u32 {
    let mut out = 0u32;
    for _ in 0..len {
        out = (out << 1) | (val & 1);
        val >>= 1;
    }
    out
}

impl HuffTable {
    fn build(lengths: &[u8]) -> Result<Self, String> {
        let mut bl_count = [0u32; 16];
        for &len in lengths {
            let l = len as usize;
            if l > 15 {
                return Err(format!("Huffman code length {l} exceeds 15"));
            }
            if l > 0 {
                bl_count[l] += 1;
            }
        }
        let mut code = 0u32;
        let mut first_code = [0u32; 16];
        let mut next_code = [0u32; 16];
        for bits in 1..=15 {
            code = (code + bl_count[bits - 1]) << 1;
            if code + bl_count[bits] > (1u32 << bits) {
                return Err("oversubscribed Huffman tree".into());
            }
            first_code[bits] = code;
            next_code[bits] = code;
        }
        let mut first_sym = [0usize; 16];
        let mut total = 0usize;
        for bits in 1..=15 {
            first_sym[bits] = total;
            total += bl_count[bits] as usize;
        }
        let mut offsets = first_sym;
        let mut syms = vec![0u16; total];
        let mut fast_lut = [(0u16, 0u8); FAST_HUFF_SIZE];
        for (sym, &len) in lengths.iter().enumerate() {
            let l = len as usize;
            if l == 0 {
                continue;
            }
            let pos = offsets[l];
            offsets[l] += 1;
            syms[pos] = sym as u16;
            let c = next_code[l];
            next_code[l] += 1;
            if l <= FAST_HUFF_BITS {
                let rev = reverse_bits(c, l) as usize;
                let step = 1usize << l;
                let mut idx = rev;
                while idx < FAST_HUFF_SIZE {
                    fast_lut[idx] = (sym as u16, len);
                    idx += step;
                }
            }
        }
        Ok(Self {
            bl_count,
            first_code,
            first_sym,
            syms,
            fast_lut,
        })
    }

    #[inline]
    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        if br.bit_count < 15 {
            br.refill();
        }
        let (sym, len) = self.fast_lut[(br.bit_buf & ((FAST_HUFF_SIZE - 1) as u64)) as usize];
        if len > 0 && u32::from(len) <= br.bit_count {
            br.bit_buf >>= u32::from(len);
            br.bit_count -= u32::from(len);
            return Ok(sym);
        }
        let mut code = 0u32;
        for bits in 1..=15 {
            let bit = br.read_bits(1)?;
            code = (code << 1) | bit;
            let count = self.bl_count[bits];
            let first = self.first_code[bits];
            if code >= first && (code - first) < count {
                let idx = self.first_sym[bits] + (code - first) as usize;
                return Ok(self.syms[idx]);
            }
        }
        Err("invalid Huffman code in DEFLATE stream".into())
    }
}

fn fixed_huffman_tables() -> (HuffTable, HuffTable) {
    let mut lit_lens = [0u8; 288];
    for slot in &mut lit_lens[0..=143] {
        *slot = 8;
    }
    for slot in &mut lit_lens[144..=255] {
        *slot = 9;
    }
    for slot in &mut lit_lens[256..=279] {
        *slot = 7;
    }
    for slot in &mut lit_lens[280..=287] {
        *slot = 8;
    }
    let dist_lens = [5u8; 32];
    (
        HuffTable::build(&lit_lens).expect("fixed lit/len tree valid"),
        HuffTable::build(&dist_lens).expect("fixed dist tree valid"),
    )
}

fn decode_dynamic_huffman_tables(br: &mut BitReader<'_>) -> Result<(HuffTable, HuffTable), String> {
    let hlit = br.read_bits(5)? as usize + 257;
    let hdist = br.read_bits(5)? as usize + 1;
    let hclen = br.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 32 {
        return Err(format!("invalid dynamic Huffman counts: hlit={hlit}, hdist={hdist}"));
    }
    let mut cl_lens = [0u8; 19];
    for &idx in CODE_LEN_ORDER.iter().take(hclen) {
        cl_lens[idx] = br.read_bits(3)? as u8;
    }
    let cl_tree = HuffTable::build(&cl_lens)?;
    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_tree.decode(br)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths
                    .last()
                    .ok_or_else(|| "DEFLATE repeat code 16 without previous length".to_string())?;
                let count = br.read_bits(2)? as usize + 3;
                if lengths.len() + count > total {
                    return Err("DEFLATE code length overflow on symbol 16".into());
                }
                for _ in 0..count {
                    lengths.push(prev);
                }
            }
            17 => {
                let count = br.read_bits(3)? as usize + 3;
                if lengths.len() + count > total {
                    return Err("DEFLATE code length overflow on symbol 17".into());
                }
                for _ in 0..count {
                    lengths.push(0);
                }
            }
            18 => {
                let count = br.read_bits(7)? as usize + 11;
                if lengths.len() + count > total {
                    return Err("DEFLATE code length overflow on symbol 18".into());
                }
                for _ in 0..count {
                    lengths.push(0);
                }
            }
            other => return Err(format!("invalid code length symbol {other}")),
        }
    }
    let lit_tree = HuffTable::build(&lengths[..hlit])?;
    let dist_tree = HuffTable::build(&lengths[hlit..])?;
    Ok((lit_tree, dist_tree))
}

fn inflate_zlib(zlib: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    if zlib.len() < 6 {
        return Err("zlib stream too short".into());
    }
    let cmf = zlib[0];
    let flg = zlib[1];
    if (cmf & 0x0F) != 8 {
        return Err(format!("unsupported zlib compression method {}", cmf & 0x0F));
    }
    if (cmf >> 4) > 7 {
        return Err("unsupported zlib window size > 32 KiB".into());
    }
    if ((u16::from(cmf) << 8) | u16::from(flg)) % 31 != 0 {
        return Err("invalid zlib header checksum".into());
    }
    if (flg & 0x20) != 0 {
        return Err("preset zlib dictionary not supported in PNG".into());
    }

    let mut br = BitReader::new(&zlib[2..]);
    let mut out = Vec::with_capacity(expected_len);

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                br.align_to_byte();
                let len = br.read_aligned_u16_le()?;
                let nlen = br.read_aligned_u16_le()?;
                if len != !nlen {
                    return Err("DEFLATE stored block len/nlen mismatch".into());
                }
                if out.len() + usize::from(len) > expected_len {
                    return Err("DEFLATE output exceeds expected PNG scanline bytes".into());
                }
                br.read_aligned_bytes(usize::from(len), &mut out)?;
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    fixed_huffman_tables()
                } else {
                    decode_dynamic_huffman_tables(&mut br)?
                };
                loop {
                    let sym = lit_tree.decode(&mut br)?;
                    if sym < 256 {
                        if out.len() >= expected_len {
                            return Err("DEFLATE literal exceeds expected output length".into());
                        }
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else if sym <= 285 {
                        let li = (sym - 257) as usize;
                        let length = usize::from(LEN_BASE[li])
                            + br.read_bits(u32::from(LEN_EXTRA[li]))? as usize;
                        let dist_sym = dist_tree.decode(&mut br)? as usize;
                        if dist_sym >= 30 {
                            return Err(format!("invalid DEFLATE distance symbol {dist_sym}"));
                        }
                        let dist = usize::from(DIST_BASE[dist_sym])
                            + br.read_bits(u32::from(DIST_EXTRA[dist_sym]))? as usize;
                        if dist == 0 || dist > out.len() {
                            return Err(format!(
                                "invalid DEFLATE back-reference dist={dist} at len={}",
                                out.len()
                            ));
                        }
                        if out.len() + length > expected_len {
                            return Err("DEFLATE match exceeds expected output length".into());
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    } else {
                        return Err(format!("invalid DEFLATE literal/length symbol {sym}"));
                    }
                }
            }
            _ => return Err("reserved DEFLATE block type 3".into()),
        }
        if bfinal == 1 {
            break;
        }
    }

    let tail = br.remaining_bytes_aligned();
    if tail.len() < 4 {
        return Err("missing trailing zlib Adler-32 checksum".into());
    }
    let want_adler = u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]);
    let got_adler = ow_assets::png::adler32(&out);
    if want_adler != got_adler {
        return Err(format!(
            "zlib Adler-32 mismatch: want {want_adler:#010x}, got {got_adler:#010x}"
        ));
    }
    Ok(out)
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let ai = i32::from(a);
    let bi = i32::from(b);
    let ci = i32::from(c);
    let p = ai + bi - ci;
    let pa = (p - ai).abs();
    let pb = (p - bi).abs();
    let pc = (p - ci).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIG {
        return Err("invalid PNG signature".into());
    }
    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut color_type = 0u8;
    let mut saw_ihdr = false;
    let mut saw_iend = false;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat = Vec::new();

    while pos < bytes.len() {
        if pos + 12 > bytes.len() {
            return Err("truncated PNG chunk header".into());
        }
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .ok_or_else(|| "PNG chunk length overflow".to_string())?;
        let crc_end = data_end
            .checked_add(4)
            .ok_or_else(|| "PNG chunk CRC overflow".to_string())?;
        if crc_end > bytes.len() {
            return Err("truncated PNG chunk payload".into());
        }
        let want_crc = u32::from_be_bytes([
            bytes[data_end],
            bytes[data_end + 1],
            bytes[data_end + 2],
            bytes[data_end + 3],
        ]);
        let got_crc = ow_assets::png::crc32(&bytes[pos + 4..data_end]);
        if want_crc != got_crc {
            return Err(format!(
                "PNG chunk CRC mismatch: want {want_crc:#010x}, got {got_crc:#010x}"
            ));
        }
        let chunk_data = &bytes[data_start..data_end];
        match kind {
            b"IHDR" => {
                if saw_ihdr || chunk_data.len() != 13 {
                    return Err("invalid or duplicate IHDR chunk".into());
                }
                width = u32::from_be_bytes([
                    chunk_data[0],
                    chunk_data[1],
                    chunk_data[2],
                    chunk_data[3],
                ]);
                height = u32::from_be_bytes([
                    chunk_data[4],
                    chunk_data[5],
                    chunk_data[6],
                    chunk_data[7],
                ]);
                let bit_depth = chunk_data[8];
                color_type = chunk_data[9];
                let compression = chunk_data[10];
                let filter = chunk_data[11];
                let interlace = chunk_data[12];
                if width == 0 || height == 0 || width > MAX_PNG_DIM || height > MAX_PNG_DIM {
                    return Err(format!("unsupported PNG dimensions {width}x{height}"));
                }
                if bit_depth != 8 {
                    return Err(format!("unsupported PNG bit depth {bit_depth} (expected 8)"));
                }
                if compression != 0 || filter != 0 || interlace != 0 {
                    return Err(format!(
                        "unsupported PNG compression/filter/interlace ({compression}/{filter}/{interlace})"
                    ));
                }
                saw_ihdr = true;
            }
            b"PLTE" => {
                if chunk_data.len() % 3 != 0 {
                    return Err("invalid PNG PLTE chunk length".into());
                }
                palette.clear();
                for rgb in chunk_data.chunks_exact(3) {
                    palette.push([rgb[0], rgb[1], rgb[2]]);
                }
            }
            b"tRNS" => {
                trns = chunk_data.to_vec();
            }
            b"IDAT" => {
                if !saw_ihdr {
                    return Err("IDAT appeared before IHDR".into());
                }
                idat.extend_from_slice(chunk_data);
            }
            b"IEND" => {
                saw_iend = true;
                break;
            }
            _ => {}
        }
        pos = crc_end;
    }

    if !saw_ihdr || !saw_iend || idat.is_empty() {
        return Err("incomplete PNG stream (missing IHDR, IDAT, or IEND)".into());
    }

    let bpp: usize = match color_type {
        0 => 1, // Grayscale
        2 => 3, // RGB
        3 => 1, // Indexed
        4 => 2, // Grayscale + Alpha
        6 => 4, // RGBA
        other => return Err(format!("unsupported PNG color type {other}")),
    };
    let row_bytes = (width as usize)
        .checked_mul(bpp)
        .ok_or_else(|| "PNG row byte overflow".to_string())?;
    let expected_raw = (height as usize)
        .checked_mul(row_bytes + 1)
        .ok_or_else(|| "PNG raw image size overflow".to_string())?;
    let raw = inflate_zlib(&idat, expected_raw)?;
    if raw.len() != expected_raw {
        return Err(format!(
            "inflated PNG length mismatch: got {}, expected {expected_raw}",
            raw.len()
        ));
    }

    let mut prev_row = vec![0u8; row_bytes];
    let mut cur_row = vec![0u8; row_bytes];
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);

    for y in 0..height as usize {
        let row_start = y * (row_bytes + 1);
        let filter_type = raw[row_start];
        let src = &raw[row_start + 1..row_start + 1 + row_bytes];
        match filter_type {
            0 => cur_row.copy_from_slice(src),
            1 => {
                for i in 0..row_bytes {
                    let left = if i >= bpp { cur_row[i - bpp] } else { 0 };
                    cur_row[i] = src[i].wrapping_add(left);
                }
            }
            2 => {
                for i in 0..row_bytes {
                    cur_row[i] = src[i].wrapping_add(prev_row[i]);
                }
            }
            3 => {
                for i in 0..row_bytes {
                    let left = if i >= bpp { cur_row[i - bpp] } else { 0 };
                    let up = prev_row[i];
                    let avg = ((u16::from(left) + u16::from(up)) >> 1) as u8;
                    cur_row[i] = src[i].wrapping_add(avg);
                }
            }
            4 => {
                for i in 0..row_bytes {
                    let left = if i >= bpp { cur_row[i - bpp] } else { 0 };
                    let up = prev_row[i];
                    let up_left = if i >= bpp { prev_row[i - bpp] } else { 0 };
                    cur_row[i] = src[i].wrapping_add(paeth_predictor(left, up, up_left));
                }
            }
            other => return Err(format!("invalid PNG filter byte {other} at row {y}")),
        }

        match color_type {
            0 => {
                for &g in &cur_row {
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
            2 => {
                for px in cur_row.chunks_exact(3) {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
            3 => {
                for &idx in &cur_row {
                    let rgb = palette
                        .get(usize::from(idx))
                        .ok_or_else(|| format!("palette index {idx} out of range"))?;
                    let a = trns.get(usize::from(idx)).copied().unwrap_or(255);
                    rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
                }
            }
            4 => {
                for px in cur_row.chunks_exact(2) {
                    rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            6 => {
                rgba.extend_from_slice(&cur_row);
            }
            _ => unreachable!(),
        }
        std::mem::swap(&mut prev_row, &mut cur_row);
    }

    Ok(RgbaImage {
        width,
        height,
        rgba,
    })
}

fn decode_png_file(path: &Path) -> Result<RgbaImage, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("reading PNG {}: {e}", path.display()))?;
    decode_png(&bytes).map_err(|e| format!("decoding PNG {}: {e}", path.display()))
}

// ============================================================================
// 4. Pixel-Level Image Comparison Metrics (Luminance, Sky Chroma, MAE, SSIM)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq)]
struct ImageDiffMetrics {
    width: u32,
    height: u32,
    mean_luma_ref: f64,
    mean_luma_cand: f64,
    /// Signed mean luminance delta (`cand - ref`), in `[-1.0, 1.0]`.
    mean_luma_delta: f64,
    /// Per-pixel luminance Mean Absolute Error, in `[0.0, 1.0]`.
    luma_mae: f64,
    /// Per-pixel RGB Mean Absolute Error across R, G, B, in `[0.0, 1.0]`.
    rgb_mae: f64,
    /// Euclidean delta between mean upper-45% sky/horizon `(Cb, Cr)` opponent chroma vectors.
    sky_horizon_chroma_delta: f64,
    /// Per-pixel RGB Mean Absolute Error across the upper-45% sky/horizon band, in `[0.0, 1.0]`.
    sky_horizon_rgb_mae: f64,
    /// Mean block-level luminance SSIM over non-overlapping `16x16` blocks (clamped `[-1.0, 1.0]`).
    ssim_block_score: f64,
    /// Structural dissimilarity `1.0 - ssim_block_score` (`0.0` for identical frames).
    ssim_error: f64,
    /// Pearson correlation across block mean luminances (`+1.0` identical, `-1.0` inverted).
    block_luma_corr: f64,
    block_count: usize,
}

#[inline]
fn rgb_luma(r: f64, g: f64, b: f64) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn compare_rgba_images(ref_img: &RgbaImage, cand_img: &RgbaImage) -> Result<ImageDiffMetrics, String> {
    if ref_img.width == 0 || ref_img.height == 0 {
        return Err("image dimensions must be positive".into());
    }
    if ref_img.width != cand_img.width || ref_img.height != cand_img.height {
        return Err(format!(
            "image dimension mismatch: ref={}x{}, cand={}x{}",
            ref_img.width, ref_img.height, cand_img.width, cand_img.height
        ));
    }
    let pixel_count = (ref_img.width as usize) * (ref_img.height as usize);
    if ref_img.rgba.len() != pixel_count * 4 || cand_img.rgba.len() != pixel_count * 4 {
        return Err("image RGBA buffer length mismatch".into());
    }

    let w = ref_img.width as usize;
    let h = ref_img.height as usize;
    let sky_rows = (h * 45 / 100).max(1);
    let sky_pixels = w * sky_rows;

    let mut luma_ref = Vec::with_capacity(pixel_count);
    let mut luma_cand = Vec::with_capacity(pixel_count);
    let mut sum_luma_ref = 0.0_f64;
    let mut sum_luma_cand = 0.0_f64;
    let mut sum_luma_abs_err = 0.0_f64;
    let mut sum_rgb_abs_err = 0.0_f64;

    let mut sky_cb_ref = 0.0_f64;
    let mut sky_cr_ref = 0.0_f64;
    let mut sky_cb_cand = 0.0_f64;
    let mut sky_cr_cand = 0.0_f64;
    let mut sky_rgb_abs_err = 0.0_f64;

    const INV_255: f64 = 1.0 / 255.0;
    for y in 0..h {
        let in_sky = y < sky_rows;
        let row_off = y * w * 4;
        for x in 0..w {
            let i = row_off + x * 4;
            let rr = f64::from(ref_img.rgba[i]) * INV_255;
            let rg = f64::from(ref_img.rgba[i + 1]) * INV_255;
            let rb = f64::from(ref_img.rgba[i + 2]) * INV_255;

            let cr = f64::from(cand_img.rgba[i]) * INV_255;
            let cg = f64::from(cand_img.rgba[i + 1]) * INV_255;
            let cb = f64::from(cand_img.rgba[i + 2]) * INV_255;

            let yr = rgb_luma(rr, rg, rb);
            let yc = rgb_luma(cr, cg, cb);
            luma_ref.push(yr);
            luma_cand.push(yc);

            sum_luma_ref += yr;
            sum_luma_cand += yc;
            sum_luma_abs_err += (yc - yr).abs();
            let px_rgb_err = ((cr - rr).abs() + (cg - rg).abs() + (cb - rb).abs()) / 3.0;
            sum_rgb_abs_err += px_rgb_err;

            if in_sky {
                sky_cb_ref += rb - yr;
                sky_cr_ref += rr - yr;
                sky_cb_cand += cb - yc;
                sky_cr_cand += cr - yc;
                sky_rgb_abs_err += px_rgb_err;
            }
        }
    }

    let inv_n = 1.0 / (pixel_count as f64);
    let mean_luma_ref = sum_luma_ref * inv_n;
    let mean_luma_cand = sum_luma_cand * inv_n;
    let mean_luma_delta = mean_luma_cand - mean_luma_ref;
    let luma_mae = sum_luma_abs_err * inv_n;
    let rgb_mae = sum_rgb_abs_err * inv_n;

    let inv_sky = 1.0 / (sky_pixels as f64);
    let dcb = (sky_cb_cand - sky_cb_ref) * inv_sky;
    let dcr = (sky_cr_cand - sky_cr_ref) * inv_sky;
    let sky_horizon_chroma_delta = sqrt_f64(dcb * dcb + dcr * dcr);
    let sky_horizon_rgb_mae = sky_rgb_abs_err * inv_sky;

    // Non-overlapping 16x16 block SSIM & macro block-luminance Pearson correlation
    // (1280x720 -> 80x45 = 3,600 blocks; adapts cleanly to smaller synthetic images).
    let block = 16usize.min(w).min(h).max(1);
    let bx_count = w / block;
    let by_count = h / block;
    let block_count = bx_count * by_count;
    let c1 = 0.01 * 0.01;
    let c2 = 0.03 * 0.03;

    let mut ssim_sum = 0.0_f64;
    let mut block_means_ref = Vec::with_capacity(block_count);
    let mut block_means_cand = Vec::with_capacity(block_count);
    let inv_block_px = 1.0 / ((block * block) as f64);

    for by in 0..by_count {
        let y0 = by * block;
        for bx in 0..bx_count {
            let x0 = bx * block;
            let mut sx = 0.0_f64;
            let mut sy = 0.0_f64;
            for dy in 0..block {
                let row = (y0 + dy) * w + x0;
                for dx in 0..block {
                    sx += luma_ref[row + dx];
                    sy += luma_cand[row + dx];
                }
            }
            let mu_x = sx * inv_block_px;
            let mu_y = sy * inv_block_px;
            block_means_ref.push(mu_x);
            block_means_cand.push(mu_y);

            let mut vx = 0.0_f64;
            let mut vy = 0.0_f64;
            let mut cov = 0.0_f64;
            for dy in 0..block {
                let row = (y0 + dy) * w + x0;
                for dx in 0..block {
                    let dxv = luma_ref[row + dx] - mu_x;
                    let dyv = luma_cand[row + dx] - mu_y;
                    vx += dxv * dxv;
                    vy += dyv * dyv;
                    cov += dxv * dyv;
                }
            }
            vx *= inv_block_px;
            vy *= inv_block_px;
            cov *= inv_block_px;
            let num = (2.0 * mu_x * mu_y + c1) * (2.0 * cov + c2);
            let den = (mu_x * mu_x + mu_y * mu_y + c1) * (vx + vy + c2);
            let block_ssim = if den > 0.0 {
                (num / den).clamp(-1.0, 1.0)
            } else {
                1.0
            };
            ssim_sum += block_ssim;
        }
    }

    let ssim_block_score = if block_count > 0 {
        (ssim_sum / (block_count as f64)).clamp(-1.0, 1.0)
    } else {
        1.0
    };
    let ssim_error = (1.0 - ssim_block_score).clamp(0.0, 2.0);

    // Pearson correlation across block mean luminances.
    let block_luma_corr = if block_count >= 2 {
        let inv_b = 1.0 / (block_count as f64);
        let mx: f64 = block_means_ref.iter().sum::<f64>() * inv_b;
        let my: f64 = block_means_cand.iter().sum::<f64>() * inv_b;
        let mut num = 0.0_f64;
        let mut sx2 = 0.0_f64;
        let mut sy2 = 0.0_f64;
        for (&x, &y) in block_means_ref.iter().zip(&block_means_cand) {
            let dx = x - mx;
            let dy = y - my;
            num += dx * dy;
            sx2 += dx * dx;
            sy2 += dy * dy;
        }
        let denom = sqrt_f64(sx2 * sy2);
        if denom > 1e-12 {
            (num / denom).clamp(-1.0, 1.0)
        } else if (mx - my).abs() < 1e-9 {
            1.0
        } else {
            0.0
        }
    } else if (mean_luma_ref - mean_luma_cand).abs() < 1e-9 {
        1.0
    } else {
        0.0
    };

    Ok(ImageDiffMetrics {
        width: ref_img.width,
        height: ref_img.height,
        mean_luma_ref,
        mean_luma_cand,
        mean_luma_delta,
        luma_mae,
        rgb_mae,
        sky_horizon_chroma_delta,
        sky_horizon_rgb_mae,
        ssim_block_score,
        ssim_error,
        block_luma_corr,
        block_count,
    })
}

// ============================================================================
// 5. Runtime Path Discovery & Optional Exact-Camera Headless GPU Capture
// ============================================================================

fn repo_root_from_manifest() -> PathBuf {
    // crates/ow-host -> crates -> repo root
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// If running inside a linked git worktree whose `.git` file points into
/// `<main_repo>/.git/worktrees/<name>`, resolves `<main_repo>` dynamically with zero hardcoded paths.
fn main_repo_root_if_worktree(repo_root: &Path) -> Option<PathBuf> {
    let dot_git = repo_root.join(".git");
    if !dot_git.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let gitdir_raw = text.trim().strip_prefix("gitdir:")?.trim();
    let gitdir = if Path::new(gitdir_raw).is_absolute() {
        PathBuf::from(gitdir_raw)
    } else {
        repo_root.join(gitdir_raw)
    };
    // <main_repo>/.git/worktrees/<name> -> climb 3 levels to <main_repo>
    let worktrees_dir = gitdir.parent()?;
    if worktrees_dir.file_name().and_then(|n| n.to_str()) != Some("worktrees") {
        return None;
    }
    let common_git = worktrees_dir.parent()?;
    common_git.parent().map(Path::to_path_buf)
}

fn discover_twin_cameras_json() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("OPENWILLOW_TWIN_CAMERAS_JSON") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    let repo_root = repo_root_from_manifest();
    let local_rel = Path::new("local")
        .join("realgame")
        .join("oracle_v1")
        .join("twin_cameras.json");
    let direct = repo_root.join(&local_rel);
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(main_root) = main_repo_root_if_worktree(&repo_root) {
        let main_candidate = main_root.join(&local_rel);
        if main_candidate.is_file() {
            return Some(main_candidate);
        }
    }
    None
}

fn discover_twin_camera_out_dir() -> PathBuf {
    if let Some(explicit) = std::env::var_os("OPENWILLOW_TWIN_CAMERA_OUT_DIR") {
        return PathBuf::from(explicit);
    }
    let repo_root = repo_root_from_manifest();
    let rel = Path::new("local")
        .join("scratch")
        .join("twin_camera_parity");
    let direct = repo_root.join(&rel);
    if direct.is_dir() {
        return direct;
    }
    if let Some(main_root) = main_repo_root_if_worktree(&repo_root) {
        let main_candidate = main_root.join(&rel);
        if main_candidate.is_dir() || main_root.join("local").is_dir() {
            return main_candidate;
        }
    }
    direct
}

fn discover_bl2_install_root() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for candidate in candidates.into_iter().flatten() {
        let root = if candidate
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            candidate
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
                .unwrap_or(candidate)
        } else {
            candidate
        };
        if ow_host::find_install(&root).is_ok() {
            return Some(root);
        }
    }
    None
}

fn headless_render_requested() -> bool {
    std::env::var("OPENWILLOW_TWIN_CAMERA_RENDER")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

struct HeadlessGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    device_type: wgpu::DeviceType,
    format: wgpu::TextureFormat,
    errors: Arc<Mutex<Vec<String>>>,
}

impl HeadlessGpu {
    fn init() -> Result<Self, String> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = ow_host::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            },
        ))
        .map_err(|e| format!("headless wgpu adapter: {e}"))?;
        let info = adapter.get_info();
        let mut required_features = wgpu::Features::empty();
        if adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        {
            required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
        }
        let (device, queue) = ow_host::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("twin-camera-parity-headless"),
                required_features,
                required_limits: adapter.limits(),
                ..Default::default()
            },
        ))
        .map_err(|e| format!("headless wgpu device: {e}"))?;
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let err_sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |err: wgpu::Error| {
            if let Ok(mut guard) = err_sink.lock() {
                guard.push(err.to_string());
            }
        }));
        Ok(Self {
            device,
            queue,
            device_type: info.device_type,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            errors,
        })
    }

    fn take_errors(&self) -> Vec<String> {
        self.errors
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}

fn is_supported_gpu_texture_class(class: &str) -> bool {
    ow_assets::scene::TEXTURE_CLASSES
        .iter()
        .any(|expected| expected.eq_ignore_ascii_case(class))
}

/// Renders one or more exact-camera bookmarks for an already-loaded `scene` through `SceneRenderer::capture`
/// and writes `<out_dir>/<ow_XX.png>` PNGs.
fn render_map_bookmarks_headless(
    gpu: &HeadlessGpu,
    map_name: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    out_dir: &Path,
    shots: &[(&TwinCameraBookmark, &OpenWillowCameraSpec)],
) -> Result<Vec<(String, PathBuf)>, String> {
    let excluded_levels = landed_excluded_levels(map_name);
    let mut library = MaterialLibrary::read(defs, space, scene);
    let lights = SceneLights::read(defs, space, scene);
    let baked = SceneLighting::read(defs, scene, lights.sun.as_ref().and_then(|s| s.light_guid));
    let mut terrains = scene.decode_terrains_excluding(defs, &excluded_levels);
    library.prepare_terrain_textures(defs, space, scene, &mut terrains.meshes);
    let bsp = scene.decode_bsp_batches_excluding(
        defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded_levels,
    );
    let bsp_materials = library.prepare_bsp_materials(defs, space, scene, &bsp.batches);
    let mut plan = DrawPlan::build_lit_excluding(scene, Some(&library), Some(&baked), &excluded_levels);

    let mut pillar_textures: DetMap<String, ow_assets::texture::TextureAsset> = DetMap::new();
    if let Ok(Some(pillar)) = ow_host::sanctuary_pillar::load_if_sanctuary(scene, defs, space) {
        pillar.append_to_draw_plan(&mut plan);
        pillar_textures = pillar.textures;
    }
    if map_name.eq_ignore_ascii_case("Sanctuary_P") || map_name.eq_ignore_ascii_case("Sanctuary") {
        let skeletal_props =
            ow_host::sanctuary_pillar::SanctuarySkeletalProps::load_from_scene(scene, defs);
        if !skeletal_props.is_empty() {
            ow_host::sanctuary_pillar::append_sanctuary_skeletal_props_to_draw_plan(
                &skeletal_props,
                &mut plan,
            );
            for (k, v) in skeletal_props.textures {
                pillar_textures.insert(k, v);
            }
        }
    }

    let lighting = Lighting::from_scene(&lights);
    let post_process_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(defs, scene, pp).ok().flatten());

    let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
        if let Some(tex) = pillar_textures.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        if path.starts_with(lightmap::KEY_PREFIX) {
            let (_, holder) = baked
                .textures
                .get(path)
                .ok_or_else(|| format!("{path} is not a lighting texture of the scene"))?;
            return ow_assets::texture::read_lighting_texture_for_gpu(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string());
        }
        let texture = scene
            .textures
            .get(path)
            .or_else(|| library.textures.get(path))
            .ok_or_else(|| format!("texture {path} not in scene or library"))?;
        if !is_supported_gpu_texture_class(&texture.class) {
            return Err(format!("{path} has unsupported class {}", texture.class));
        }
        let holder = texture
            .holder
            .as_ref()
            .ok_or_else(|| format!("no installed package holds {path}"))?;
        ow_assets::texture::read_texture_for_gpu(
            defs.packages().get(holder.package),
            holder.export,
            ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
            &ow_package::props::NoArrayTypes,
            &scene.assets.tfc_root,
        )
        .map_err(|e| e.to_string())
    };

    let mut rgba_source = |path: &str| -> Result<ow_assets::texture::TextureAsset, String> {
        if let Some(tex) = pillar_textures.get(path) {
            return Ok(tex.clone());
        }
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked.decode(defs, scene, path)
        } else {
            decode_texture(defs, scene, &library, path)
        }
    };

    let mut renderer = SceneRenderer::new_with_gpu_textures(
        &gpu.device,
        &gpu.queue,
        gpu.format,
        &plan,
        lighting,
        &mut gpu_source,
    )?;
    renderer.configure_for_device_type(gpu.device_type);
    if let Some(shafts) = lights.light_shafts.clone() {
        renderer.post_process_mut().set_light_shafts(shafts);
    }
    if !lights.dynamic_lights.is_empty() {
        renderer.set_dynamic_lights(&gpu.queue, &lights.dynamic_lights);
    }
    let scene_fmt = renderer.scene_color_format();
    if !terrains.meshes.is_empty() {
        let terrain = TerrainRenderer::from_meshes(
            &gpu.device,
            &gpu.queue,
            scene_fmt,
            &terrains.meshes,
            &mut rgba_source,
        )
        .map_err(|e| format!("uploading terrain: {e}"))?;
        renderer.set_terrain(Some(terrain));
        renderer.sync_terrain_dynamic_lights_and_twilight(&gpu.queue);
    }
    if !bsp.batches.is_empty() {
        let bsp_renderer = BspRenderer::from_batches(
            &gpu.device,
            &gpu.queue,
            scene_fmt,
            &bsp.batches,
            |mat_path| {
                let paths = mat_path.and_then(|p| bsp_materials.get(p));
                resolve_bsp_material_input(paths, &mut rgba_source)
            },
        )
        .map_err(|e| format!("uploading BSP: {e}"))?;
        renderer.set_bsp(Some(bsp_renderer));
    }

    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("creating output dir {}: {e}", out_dir.display()))?;

    let mut written = Vec::with_capacity(shots.len());
    for &(bookmark, cam) in shots {
        let pp = lights.post_process_for_camera(cam.eye_f32);
        renderer.set_post_process(&gpu.device, &gpu.queue, pp, post_process_lut.as_ref());
        let vp = cam
            .view_projection()
            .ok_or_else(|| format!("non-finite view-projection for {}", bookmark.id))?;
        let [w, h] = cam.resolution;
        let rgba = renderer.capture(&gpu.device, &gpu.queue, (w, h), &vp, cam.eye_f32)?;
        let png = ow_assets::png::encode(w, h, &rgba).map_err(|e| e.to_string())?;
        let out_path = out_dir.join(bookmark.companion_ow_png_name());
        std::fs::write(&out_path, png)
            .map_err(|e| format!("writing {}: {e}", out_path.display()))?;
        written.push((bookmark.id.clone(), out_path));
    }
    let gpu_errs = gpu.take_errors();
    if !gpu_errs.is_empty() {
        return Err(format!(
            "wgpu validation errors while rendering {map_name}: {gpu_errs:?}"
        ));
    }
    Ok(written)
}

// ============================================================================
// 6. Always-Run Synthetic Unit & Integration Tests (Zero Game Files Needed)
// ============================================================================

#[test]
fn synthetic_twin_cameras_json_schema_parsing_and_validation() {
    // Matches the exact real twin_cameras.json key schema using invented synthetic coordinates
    // and synthetic map names only (AGENTS.md Rule 1 & Rule 9).
    let synthetic_real_schema = r#"{
      "resolution": [1280, 720],
      "cameras": [
        {
          "id": "synth_01",
          "file": "ref_01.png",
          "label": "Synth Canyon Overlook",
          "map": "SynthCanyon_P",
          "X": 1250.5,
          "Y": -480.25,
          "Z": 310.0,
          "pawn_xyz": [1250.5, -480.25, 240.0],
          "base_eye_height": 70.0,
          "Pitch_u16": 0,
          "Yaw_u16": 16384,
          "Roll_u16": 0,
          "Pitch_deg": 0.0,
          "Yaw_deg": 90.0,
          "Roll_deg": 0.0,
          "FOV_deg": 90.0,
          "FOV_source": "derived_16x9_from_FOVAngle",
          "VFOV_deg": 58.7155,
          "FOVAngle_raw": 58.71550750732422,
          "DefaultFOV_raw": 58.71550750732422,
          "clip": [1280.0, 720.0]
        },
        {
          "id": "synth_02",
          "ref_png": "ref_02.png",
          "map": "SynthPlaza_P",
          "eye": [-900.0, 2200.0, 640.0],
          "pitch_u16": 59799,
          "yaw_u16": 49152,
          "roll_u16": 0,
          "fov_deg": 70.0
        }
      ],
      "env_SynthCanyon_P": {
        "map": "SynthCanyon_P",
        "dir_lights": [{"brightness": 4.2, "owner_rot_u16": null}]
      }
    }"#;

    let manifest =
        parse_twin_camera_manifest(synthetic_real_schema).expect("synthetic manifest must parse");
    assert_eq!(manifest.resolution, [1280, 720]);
    assert_eq!(manifest.cameras.len(), 2);

    let c0 = &manifest.cameras[0];
    assert_eq!(c0.id, "synth_01");
    assert_eq!(c0.ref_png, "ref_01.png");
    assert_eq!(c0.label, "Synth Canyon Overlook");
    assert_eq!(c0.companion_ow_png_name(), "ow_01.png");
    assert_eq!(c0.map, "SynthCanyon_P");
    assert_eq!(c0.eye, [1250.5, -480.25, 310.0]);
    assert_eq!(c0.pawn_xyz, Some([1250.5, -480.25, 240.0]));
    assert_eq!(c0.base_eye_height, Some(70.0));
    assert_eq!(c0.pitch_u16, 0);
    assert_eq!(c0.yaw_u16, 16384);
    assert_eq!(c0.roll_u16, 0);
    assert_eq!(c0.fov_deg, 90.0);
    assert_eq!(c0.clip, Some([1280, 720]));

    let cam0 = c0
        .to_openwillow_camera(manifest.resolution)
        .expect("camera 0 conversion");
    assert!((cam0.pitch_deg - 0.0).abs() < 1e-9);
    assert!((cam0.yaw_deg - 90.0).abs() < 1e-9);
    assert!((cam0.roll_deg - 0.0).abs() < 1e-9);
    assert!((cam0.pitch_rad - 0.0).abs() < 1e-12);
    assert!((cam0.yaw_rad - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!((cam0.roll_rad - 0.0).abs() < 1e-12);
    // Verify orthonormal UE3 camera basis (forward, right, up).
    let dot3 = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    assert!((dot3(cam0.forward, cam0.forward) - 1.0).abs() < 1e-12);
    assert!((dot3(cam0.right, cam0.right) - 1.0).abs() < 1e-12);
    assert!((dot3(cam0.up, cam0.up) - 1.0).abs() < 1e-12);
    assert!(dot3(cam0.forward, cam0.right).abs() < 1e-12);
    assert!(dot3(cam0.forward, cam0.up).abs() < 1e-12);
    assert!(dot3(cam0.right, cam0.up).abs() < 1e-12);
    assert!((cam0.vfov_deg - 58.71550709172786).abs() < 1e-6);
    assert!(cam0.view_projection().is_some());

    let c1 = &manifest.cameras[1];
    assert_eq!(c1.id, "synth_02");
    assert_eq!(c1.ref_png, "ref_02.png");
    assert_eq!(c1.companion_ow_png_name(), "ow_02.png");
    assert_eq!(c1.eye, [-900.0, 2200.0, 640.0]);
    assert_eq!(c1.pitch_u16, 59799);
    assert_eq!(c1.yaw_u16, 49152);
    assert_eq!(c1.fov_deg, 70.0);

    // Invalid inputs must be strictly refused (never loosened).
    let bad_cases = [
        r#"{"cameras": []}"#,
        r#"{"resolution": [0, 720], "cameras": [{"map":"M","file":"a.png","eye":[0,0,0],"pitch_u16":0,"yaw_u16":0,"fov_deg":90}]}"#,
        r#"{"cameras": [{"map":"M","file":"a.png","eye":[0,0,0],"pitch_u16":65536,"yaw_u16":0,"fov_deg":90}]}"#,
        r#"{"cameras": [{"map":"M","file":"a.png","eye":[0,0,0],"pitch_u16":-1,"yaw_u16":0,"fov_deg":90}]}"#,
        r#"{"cameras": [{"map":"M","file":"a.png","eye":[0,0,0],"pitch_u16":0,"yaw_u16":0,"fov_deg":180}]}"#,
        r#"{"cameras": [{"map":"","file":"a.png","eye":[0,0,0],"pitch_u16":0,"yaw_u16":0,"fov_deg":90}]}"#,
    ];
    for bad in bad_cases {
        assert!(
            parse_twin_camera_manifest(bad).is_err(),
            "expected refusal for malformed manifest: {bad}"
        );
    }
}

#[test]
fn synthetic_ue3_u16_rotator_wraparound_and_forward_vectors() {
    // Explicit wraparound verification covering 0, 16384, 32768, 49152, 59799, 64788, 65535.
    let cases: [(u16, i16, f64); 7] = [
        (0, 0, 0.0),
        (16384, 16384, 90.0),
        (32768, -32768, -180.0),
        (49152, -16384, -90.0),
        (59799, -5737, -5737.0 * 360.0 / 65536.0),
        (64788, -748, -748.0 * 360.0 / 65536.0),
        (65535, -1, -360.0 / 65536.0),
    ];

    for (raw, want_i16, want_deg) in cases {
        let got_i16 = u16_rotator_to_signed_i16(raw);
        let got_deg = u16_rotator_to_signed_deg(raw);
        let got_rad = u16_rotator_to_radians(raw);
        assert_eq!(got_i16, want_i16, "u16={raw}");
        assert_eq!(
            i32::from(got_i16),
            frame::normalize_axis(i32::from(raw)),
            "must match frame::normalize_axis for u16={raw}"
        );
        assert!(
            (got_deg - want_deg).abs() < 1e-12,
            "deg mismatch for u16={raw}: got={got_deg:?}, want={want_deg:?}"
        );
        assert!(
            (got_rad - want_deg.to_radians()).abs() < 1e-12,
            "rad mismatch for u16={raw}: got={got_rad:?}"
        );
    }

    // Verify specific wraparound angles requested: 59799 ~= -31.5143 deg, 64788 ~= -4.1089 deg.
    assert!((u16_rotator_to_signed_deg(59799) - (-31.5142822265625)).abs() < 1e-9);
    assert!((u16_rotator_to_signed_deg(64788) - (-4.10888671875)).abs() < 1e-9);

    // Check cardinal forward unit vectors and exact parity with frame::rotator_axes.
    let forward_cases: [(u16, u16, [f64; 3]); 6] = [
        (0, 0, [1.0, 0.0, 0.0]),
        (0, 16384, [0.0, 1.0, 0.0]),
        (0, 32768, [-1.0, 0.0, 0.0]),
        (0, 49152, [0.0, -1.0, 0.0]),
        (16384, 0, [0.0, 0.0, 1.0]),
        (49152, 0, [0.0, 0.0, -1.0]),
    ];
    for (p, y, want_fwd) in forward_cases {
        let got = ue3_rotator_forward_unit(p, y);
        let rot = u16_rotator_to_ow_rotator(p, y, 0);
        let axes = frame::rotator_axes(rot);
        let norm = sqrt_f64(got[0] * got[0] + got[1] * got[1] + got[2] * got[2]);
        assert!((norm - 1.0).abs() < 1e-12, "non-unit forward {got:?}");
        for k in 0..3 {
            assert!(
                (got[k] - want_fwd[k]).abs() < 1e-12,
                "p={p}, y={y}, axis={k}: got={:?}, want={:?}",
                got[k],
                want_fwd[k]
            );
            assert!(
                (got[k] - axes[0][k]).abs() < 1e-12,
                "p={p}, y={y}, axis={k} diverged from frame::rotator_axes"
            );
        }
    }

    // Check combined pitched + yawed unit vectors for every test u16 pair and view_matrix finiteness.
    let sample_angles = [0u16, 16384, 32768, 49152, 59799, 64788, 65535];
    for &p in &sample_angles {
        for &y in &sample_angles {
            let fwd = ue3_rotator_forward_unit(p, y);
            let len = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1] + fwd[2] * fwd[2]);
            assert!((len - 1.0).abs() < 1e-12, "p={p}, y={y}, len={len:?}");
            let rot = u16_rotator_to_ow_rotator(p, y, 0);
            let axes = frame::rotator_axes(rot);
            for k in 0..3 {
                assert!((fwd[k] - axes[0][k]).abs() < 1e-12);
            }
            let view = frame::view_matrix([100.0, -200.0, 300.0], rot)
                .expect("view_matrix must succeed for finite synthetic pose");
            assert!(view.is_finite());
            // In wgpu view space, view row 2 is the camera forward axis.
            for k in 0..3 {
                assert!(
                    (f64::from(view.cols[k][2]) - fwd[k]).abs() < 1e-5,
                    "view forward row mismatch at k={k}"
                );
            }
        }
    }
}

#[test]
fn synthetic_horizontal_to_vertical_fov_16x9_matches_oracle_live_1() {
    // ORACLE-LIVE-1: 90.0° horizontal FOV at 16:9 (1280x720) -> 58.7155° vertical FOV.
    let vfov_90 = horizontal_to_vertical_fov_deg(90.0, 1280, 720).expect("90 deg 16:9 VFOV");
    assert!(
        (vfov_90 - 58.7155).abs() < 1e-4,
        "expected ~58.7155 deg, got {vfov_90:?}"
    );
    assert!(
        (vfov_90 - vertical_fov_deg_for(90.0)).abs() < 1e-12,
        "must match ow_host::play::vertical_fov_deg_for(90.0)"
    );

    // 70.0° horizontal FOV at 16:9 -> 42.996° vertical FOV (`play::vertical_fov_deg`).
    let vfov_70 = horizontal_to_vertical_fov_deg(70.0, 1280, 720).expect("70 deg 16:9 VFOV");
    assert!(
        (vfov_70 - play::vertical_fov_deg()).abs() < 1e-12,
        "must match play::vertical_fov_deg()"
    );

    // Round-trip horizontal -> vertical -> horizontal across 60..=120 deg.
    for hfov in [60.0_f64, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0] {
        let vfov = horizontal_to_vertical_fov_deg(hfov, 1280, 720).expect("valid hfov");
        let back = vertical_to_horizontal_fov_deg(vfov, 1280, 720).expect("valid vfov");
        assert!(
            (back - hfov).abs() < 1e-11,
            "FOV roundtrip drift for {hfov:?}: got {back:?}"
        );
    }

    // Projection matrix from OpenWillowCameraSpec must match frame::perspective_reverse_z_infinite
    // with vertical_fov_deg_for(90.0) and FlyCamera::view_projection_with_fov.
    let synth_bm = TwinCameraBookmark {
        id: "synth_fov".into(),
        ref_png: "ref_01.png".into(),
        label: "Synth FOV".into(),
        map: "SynthMap_P".into(),
        eye: [512.0, -256.0, 128.0],
        pawn_xyz: None,
        base_eye_height: None,
        pitch_u16: 64788,
        yaw_u16: 16384,
        roll_u16: 0,
        fov_deg: 90.0,
        recorded_pitch_deg: None,
        recorded_yaw_deg: None,
        recorded_roll_deg: None,
        recorded_vfov_deg: Some(58.7155),
        clip: Some([1280, 720]),
    };
    let spec = synth_bm
        .to_openwillow_camera([1280, 720])
        .expect("camera spec");
    let vp_spec = spec.view_projection().expect("spec view_projection");
    let expected_proj = frame::perspective_reverse_z_infinite(
        vertical_fov_deg_for(90.0) as f32,
        1280.0 / 720.0,
        NEAR,
    )
    .expect("perspective_reverse_z_infinite");
    let expected_view =
        frame::view_matrix(spec.eye_f32, spec.rotator).expect("frame::view_matrix");
    assert_eq!(vp_spec, expected_proj.mul(&expected_view));
    let fly = ow_host::camera::FlyCamera::at(spec.eye_f32, spec.rotator);
    let vp_fly = fly
        .view_projection_with_fov(1280, 720, spec.vfov_deg as f32)
        .expect("FlyCamera::view_projection_with_fov");
    assert_eq!(vp_spec, vp_fly);

    // Invalid FOV / zero dimensions must return None.
    assert!(horizontal_to_vertical_fov_deg(0.0, 1280, 720).is_none());
    assert!(horizontal_to_vertical_fov_deg(180.0, 1280, 720).is_none());
    assert!(horizontal_to_vertical_fov_deg(f64::NAN, 1280, 720).is_none());
    assert!(horizontal_to_vertical_fov_deg(90.0, 0, 720).is_none());
    assert!(horizontal_to_vertical_fov_deg(90.0, 1280, 0).is_none());
}

#[test]
fn synthetic_ow_host_cli_camera_args_parse_cleanly() {
    let bm = TwinCameraBookmark {
        id: "synth_cli".into(),
        ref_png: "ref_03.png".into(),
        label: "Synth CLI".into(),
        map: "SynthArena_P".into(),
        eye: [100.0, 200.0, 300.0],
        pawn_xyz: None,
        base_eye_height: None,
        pitch_u16: 59799,
        yaw_u16: 32768,
        roll_u16: 0,
        fov_deg: 90.0,
        recorded_pitch_deg: None,
        recorded_yaw_deg: None,
        recorded_roll_deg: None,
        recorded_vfov_deg: None,
        clip: Some([1280, 720]),
    };
    let spec = bm.to_openwillow_camera([1280, 720]).expect("spec");
    let cli_args = spec.to_ow_host_cli_args(
        Path::new("SynthGame"),
        &bm.map,
        Path::new("ow_03.png"),
        Some(Path::new("settle.txt")),
    );
    let parsed = args::parse(&cli_args).expect("ow_host::args::parse must accept generated args");
    match parsed {
        Command::Play {
            game,
            map,
            script,
            size,
            screenshot,
            no_ui,
            fov_deg,
            ..
        } => {
            assert_eq!(game, PathBuf::from("SynthGame"));
            assert_eq!(map, "SynthArena_P");
            assert_eq!(script, Some(PathBuf::from("settle.txt")));
            assert_eq!(size, Some((1280, 720)));
            assert_eq!(screenshot, Some(PathBuf::from("ow_03.png")));
            assert!(no_ui);
            assert!((fov_deg - 90.0).abs() < 1e-6);
        }
        other => panic!("expected Command::Play, got {other:?}"),
    }
}

/// Builds a synthetic PNG with a caller-specified scanline filter (`0..=4`) and zlib payload for
/// decoder unit testing.
fn build_synthetic_png_with_filter(
    width: u32,
    height: u32,
    rgba: &[u8],
    filter_type: u8,
) -> Vec<u8> {
    let row_bytes = width as usize * 4;
    let mut raw = Vec::with_capacity(height as usize * (row_bytes + 1));
    let mut prev = vec![0u8; row_bytes];
    for y in 0..height as usize {
        let cur = &rgba[y * row_bytes..(y + 1) * row_bytes];
        raw.push(filter_type);
        for i in 0..row_bytes {
            let left = if i >= 4 { cur[i - 4] } else { 0 };
            let up = prev[i];
            let up_left = if i >= 4 { prev[i - 4] } else { 0 };
            let pred = match filter_type {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) >> 1) as u8,
                4 => paeth_predictor(left, up, up_left),
                _ => 0,
            };
            raw.push(cur[i].wrapping_sub(pred));
        }
        prev.copy_from_slice(cur);
    }

    let mut zlib = vec![0x78, 0x01];
    let mut at = 0;
    while at < raw.len() {
        let sz = (raw.len() - at).min(65535);
        zlib.push(u8::from(at + sz == raw.len()));
        let sz16 = sz as u16;
        zlib.extend_from_slice(&sz16.to_le_bytes());
        zlib.extend_from_slice(&(!sz16).to_le_bytes());
        zlib.extend_from_slice(&raw[at..at + sz]);
        at += sz;
    }
    zlib.extend_from_slice(&ow_assets::png::adler32(&raw).to_be_bytes());

    let push_chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = ow_assets::png::crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let mut png = PNG_SIG.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

/// Bit writer for generating minimal fixed-Huffman DEFLATE streams in synthetic tests.
struct BitWriter {
    bytes: Vec<u8>,
    bit_buf: u64,
    bit_count: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn write_bits_lsb(&mut self, val: u32, n: u32) {
        self.bit_buf |= u64::from(val) << self.bit_count;
        self.bit_count += n;
        while self.bit_count >= 8 {
            self.bytes.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
        }
    }

    fn write_huff_msb(&mut self, code: u32, len: usize) {
        let rev = reverse_bits(code, len);
        self.write_bits_lsb(rev, len as u32);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bit_count > 0 {
            self.bytes.push((self.bit_buf & 0xFF) as u8);
        }
        self.bytes
    }
}

#[test]
fn synthetic_pure_rust_png_decoder_roundtrips_stored_filtered_and_deflate_streams() {
    let (w, h) = (32u32, 24u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 7 + y * 3) & 0xFF) as u8;
            let g = ((x * 5 + y * 11) & 0xFF) as u8;
            let b = ((x * 13 + y * 2) & 0xFF) as u8;
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }

    // 1. Exact roundtrip with ow_assets::png::encode (stored deflate).
    let encoded = ow_assets::png::encode(w, h, &rgba).expect("encode");
    let decoded = decode_png(&encoded).expect("decode stored PNG");
    assert_eq!(decoded.width, w);
    assert_eq!(decoded.height, h);
    assert_eq!(decoded.rgba, rgba);

    // 2. Roundtrip all 5 PNG scanline filters (None, Sub, Up, Average, Paeth).
    for filter_type in 0u8..=4 {
        let filtered_png = build_synthetic_png_with_filter(w, h, &rgba, filter_type);
        let got = decode_png(&filtered_png).expect("decode filtered PNG");
        assert_eq!(got.rgba, rgba, "filter_type={filter_type} mismatch");
    }

    // 3. Fixed-Huffman DEFLATE block with literals + overlapping RLE back-reference (dist=1, len=5).
    // Decodes to b"ABBBBBB" (7 bytes): 'A', 'B', then copy(len=5, dist=1).
    let mut bw = BitWriter::new();
    bw.write_bits_lsb(1, 1); // bfinal = 1
    bw.write_bits_lsb(1, 2); // btype = 1 (fixed Huffman)
    // Fixed literal codes 0..=143 are 8-bit: code = 0x30 + sym.
    bw.write_huff_msb(0x30 + u32::from(b'A'), 8);
    bw.write_huff_msb(0x30 + u32::from(b'B'), 8);
    // Length 5 -> symbol 259 (7-bit code = 259 - 256 = 3), 0 extra bits.
    bw.write_huff_msb(3, 7);
    // Distance 1 -> dist sym 0 (5-bit code = 0), 0 extra bits.
    bw.write_huff_msb(0, 5);
    // End of block -> symbol 256 (7-bit code = 0).
    bw.write_huff_msb(0, 7);
    let mut zlib = vec![0x78, 0x9C];
    zlib.extend_from_slice(&bw.finish());
    let expected = b"ABBBBBB";
    zlib.extend_from_slice(&ow_assets::png::adler32(expected).to_be_bytes());
    let inflated = inflate_zlib(&zlib, expected.len()).expect("inflate fixed Huffman");
    assert_eq!(inflated.as_slice(), expected);

    // 4. Dynamic-Huffman DEFLATE block (btype=2) with code-length RLE symbol 18.
    // Encodes b"ABABAB": EOB(256)=len 1 ('0'), 'A'(65)=len 2 ('10'), 'B'(66)=len 2 ('11').
    let mut dw = BitWriter::new();
    dw.write_bits_lsb(1, 1); // bfinal = 1
    dw.write_bits_lsb(2, 2); // btype = 2 (dynamic Huffman)
    dw.write_bits_lsb(0, 5); // hlit = 257
    dw.write_bits_lsb(0, 5); // hdist = 1
    dw.write_bits_lsb(14, 4); // hclen = 18 (covers indices 0..18 of CODE_LEN_ORDER)
    // Assign 2-bit code lengths to cl symbols 0, 1, 2, 18 -> canonical codes: 0=00, 1=01, 2=10, 18=11.
    for &sym in CODE_LEN_ORDER.iter().take(18) {
        let cl_len = if matches!(sym, 0 | 1 | 2 | 18) { 2 } else { 0 };
        dw.write_bits_lsb(cl_len, 3);
    }
    // Emit 258 lengths: 65 zeros, len 2 ('A'), len 2 ('B'), 100 zeros, 89 zeros, len 1 (EOB), len 0 (dist 0).
    dw.write_huff_msb(0b11, 2);
    dw.write_bits_lsb(65 - 11, 7);
    dw.write_huff_msb(0b10, 2);
    dw.write_huff_msb(0b10, 2);
    dw.write_huff_msb(0b11, 2);
    dw.write_bits_lsb(100 - 11, 7);
    dw.write_huff_msb(0b11, 2);
    dw.write_bits_lsb(89 - 11, 7);
    dw.write_huff_msb(0b01, 2);
    dw.write_huff_msb(0b00, 2);
    // Emit b"ABABAB" + EOB using dynamic literal tree.
    for &ch in b"ABABAB" {
        let code = if ch == b'A' { 0b10 } else { 0b11 };
        dw.write_huff_msb(code, 2);
    }
    dw.write_huff_msb(0b0, 1); // EOB
    let mut dyn_zlib = vec![0x78, 0x9C];
    dyn_zlib.extend_from_slice(&dw.finish());
    let dyn_expected = b"ABABAB";
    dyn_zlib.extend_from_slice(&ow_assets::png::adler32(dyn_expected).to_be_bytes());
    let dyn_inflated = inflate_zlib(&dyn_zlib, dyn_expected.len()).expect("inflate dynamic Huffman");
    assert_eq!(dyn_inflated.as_slice(), dyn_expected);

    // 5. Malformed PNG / corrupted CRC must be rejected.
    let mut bad_crc = encoded.clone();
    let last_idat = bad_crc.len() - 16;
    bad_crc[last_idat] ^= 0xFF;
    assert!(decode_png(&bad_crc).is_err());
    assert!(decode_png(b"not a png").is_err());
}

fn make_synthetic_scene_image(width: u32, height: u32, shift_x: u32) -> RgbaImage {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let horizon = height * 45 / 100;
    for y in 0..height {
        for x in 0..width {
            let sx = (x + shift_x) % width;
            let (r, g, b) = if y < horizon {
                // Cool arctic sky top with moving vertical cloud pillar band.
                let cloud = if (sx / 16) % 4 == 1 { 40u8 } else { 0u8 };
                (45u8.saturating_add(cloud), 125u8.saturating_add(cloud), 230u8)
            } else {
                // Warm patterned ground/buildings with crisp 16px structural columns.
                let stripe = ((sx / 8) % 2) as u8;
                let band = ((y / 12) % 2) as u8;
                if stripe ^ band == 0 {
                    (195u8, 130u8, 70u8)
                } else {
                    (65u8, 50u8, 45u8)
                }
            };
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    RgbaImage {
        width,
        height,
        rgba,
    }
}

fn invert_image(src: &RgbaImage) -> RgbaImage {
    let mut rgba = Vec::with_capacity(src.rgba.len());
    for px in src.rgba.chunks_exact(4) {
        rgba.extend_from_slice(&[255 - px[0], 255 - px[1], 255 - px[2], px[3]]);
    }
    RgbaImage {
        width: src.width,
        height: src.height,
        rgba,
    }
}

#[test]
fn synthetic_image_diff_metrics_identical_inverted_and_shifted() {
    let base = make_synthetic_scene_image(128, 80, 0);
    // Round-trip through PNG encoder + decoder so the full PNG -> metric pipeline is covered.
    let base_png = ow_assets::png::encode(base.width, base.height, &base.rgba).expect("encode");
    let base_decoded = decode_png(&base_png).expect("decode");

    // 1. Identical images -> exact 0.0 error, SSIM == 1.0, correlation == 1.0.
    let same = compare_rgba_images(&base, &base_decoded).expect("identical diff");
    assert_eq!(same.width, 128);
    assert_eq!(same.height, 80);
    assert_eq!(same.block_count, (128 / 16) * (80 / 16));
    assert!((same.mean_luma_ref - same.mean_luma_cand).abs() < 1e-12);
    assert_eq!(same.mean_luma_delta, 0.0);
    assert_eq!(same.luma_mae, 0.0);
    assert_eq!(same.rgb_mae, 0.0);
    assert_eq!(same.sky_horizon_chroma_delta, 0.0);
    assert_eq!(same.sky_horizon_rgb_mae, 0.0);
    assert!((same.ssim_block_score - 1.0).abs() < 1e-12);
    assert_eq!(same.ssim_error, 0.0);
    assert!((same.block_luma_corr - 1.0).abs() < 1e-12);

    // 2a. Binary black vs white inversion -> exact max error 1.0 on luma_mae, rgb_mae, |mean_luma_delta|.
    let black = RgbaImage {
        width: 32,
        height: 32,
        rgba: vec![0u8; 32 * 32 * 4]
            .chunks_exact(4)
            .flat_map(|_| [0u8, 0, 0, 255])
            .collect(),
    };
    let white = invert_image(&black);
    let bw_inv = compare_rgba_images(&black, &white).expect("black/white diff");
    assert!((bw_inv.luma_mae - 1.0).abs() < 1e-12);
    assert!((bw_inv.rgb_mae - 1.0).abs() < 1e-12);
    assert!((bw_inv.mean_luma_delta - 1.0).abs() < 1e-12);
    assert!(bw_inv.ssim_error > 0.999);

    // 2b. Inverted synthetic scene -> high RGB MAE, strong sky chroma flip, negative block correlation.
    let inverted = invert_image(&base);
    let inv = compare_rgba_images(&base, &inverted).expect("inverted scene diff");
    assert!(inv.rgb_mae > 0.45, "expected large rgb_mae, got {:?}", inv.rgb_mae);
    assert!(
        inv.sky_horizon_chroma_delta > 0.5,
        "expected strong sky chroma flip, got {:?}",
        inv.sky_horizon_chroma_delta
    );
    assert!(
        inv.block_luma_corr < -0.95,
        "expected inverted macro block correlation near -1.0, got {:?}",
        inv.block_luma_corr
    );
    assert!(
        inv.ssim_error > 0.85,
        "expected large ssim_error on inverted frame, got {:?}",
        inv.ssim_error
    );

    // 3. Shifted image (translated by 3 px horizontally) -> strictly finite, non-zero, bounded below inverted.
    let shifted = make_synthetic_scene_image(128, 80, 3);
    let sh = compare_rgba_images(&base, &shifted).expect("shifted scene diff");
    assert!(
        sh.rgb_mae.is_finite() && sh.rgb_mae > 0.0 && sh.rgb_mae < inv.rgb_mae,
        "sh.rgb_mae={:?}, inv.rgb_mae={:?}",
        sh.rgb_mae,
        inv.rgb_mae
    );
    assert!(
        sh.luma_mae.is_finite() && sh.luma_mae > 0.0 && sh.luma_mae < 1.0,
        "sh.luma_mae={:?}",
        sh.luma_mae
    );
    assert!(
        sh.sky_horizon_chroma_delta.is_finite()
            && sh.sky_horizon_chroma_delta < inv.sky_horizon_chroma_delta,
        "sh.sky_chroma={:?}, inv.sky_chroma={:?}",
        sh.sky_horizon_chroma_delta,
        inv.sky_horizon_chroma_delta
    );
    assert!(
        sh.ssim_block_score.is_finite()
            && sh.ssim_block_score < 1.0
            && sh.ssim_block_score > inv.ssim_block_score,
        "sh.ssim={:?}, inv.ssim={:?}",
        sh.ssim_block_score,
        inv.ssim_block_score
    );
    assert!(
        sh.ssim_error.is_finite() && sh.ssim_error > 0.0 && sh.ssim_error < inv.ssim_error,
        "sh.ssim_error={:?}, inv.ssim_error={:?}",
        sh.ssim_error,
        inv.ssim_error
    );

    // 4. Dimension mismatch must be rejected cleanly.
    let small = make_synthetic_scene_image(64, 40, 0);
    assert!(compare_rgba_images(&base, &small).is_err());
}

// ============================================================================
// 7. Real-Install Twin-Camera Parity Gate (`#[ignore]`, Zero Hardcoded Data)
// ============================================================================

#[derive(Debug, Clone, Copy)]
struct FloorProbeHit {
    clearance_uu: f64,
    lateral_offset_uu: f64,
}

/// Probes downward for a reachable collision floor at or near `anchor`, returning eye clearance
/// above the detected floor surface and the lateral offset (`0.0` for directly underneath).
fn probe_nearby_floor(
    world: &ow_assets::movement::collide::CollisionWorld,
    anchor: [f64; 3],
    eye_z: f64,
) -> Option<FloorProbeHit> {
    let probe_shape = Shape::Cylinder {
        radius: 8.0,
        half_height: 8.0,
    };
    // 1. Directly at (anchor.x, anchor.y) with escalating start lifts in case a teleported
    //    camera sits flush with or slightly inside a ground/prop hull.
    for lift_z in [16.0_f64, 64.0, 128.0, 256.0, 512.0] {
        let start = [anchor[0], anchor[1], anchor[2] + lift_z];
        let end = [anchor[0], anchor[1], anchor[2] - 3000.0];
        let hit = world.trace(&probe_shape, start, end);
        if hit.blocked() && !hit.start_solid {
            let hit_z =
                start[2] + (end[2] - start[2]) * hit.fraction - probe_shape.half_height();
            return Some(FloorProbeHit {
                clearance_uu: eye_z - hit_z,
                lateral_offset_uu: 0.0,
            });
        }
    }
    // 2. Nearby lateral ring (64 uu, 192 uu, 384 uu) for cameras perched near ledges or narrow seams.
    let dirs: [(f64, f64); 8] = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (0.70710678, 0.70710678),
        (-0.70710678, 0.70710678),
        (0.70710678, -0.70710678),
        (-0.70710678, -0.70710678),
    ];
    for radius in [64.0_f64, 192.0, 384.0] {
        for &(dx, dy) in &dirs {
            let px = anchor[0] + dx * radius;
            let py = anchor[1] + dy * radius;
            for lift_z in [64.0_f64, 256.0, 512.0] {
                let start = [px, py, anchor[2] + lift_z];
                let end = [px, py, anchor[2] - 3000.0];
                let hit = world.trace(&probe_shape, start, end);
                if hit.blocked() && !hit.start_solid {
                    let hit_z = start[2] + (end[2] - start[2]) * hit.fraction
                        - probe_shape.half_height();
                    return Some(FloorProbeHit {
                        clearance_uu: eye_z - hit_z,
                        lateral_offset_uu: radius,
                    });
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
struct RealInstallShotReport {
    id: String,
    map: String,
    eye_valid: bool,
    within_map_bounds: bool,
    floor_hit: Option<FloorProbeHit>,
    diff: Option<ImageDiffMetrics>,
    ow_png_status: String,
}

#[test]
#[ignore = "requires local installed Borderlands 2 packages and local/realgame/oracle_v1/twin_cameras.json"]
fn twin_camera_parity_real_install() {
    let Some(json_path) = discover_twin_cameras_json() else {
        eprintln!(
            "Skipping twin_camera_parity_real_install: twin_cameras.json not found \
             (set OPENWILLOW_TWIN_CAMERAS_JSON or generate local/realgame/oracle_v1/twin_cameras.json)."
        );
        return;
    };
    let Some(install_root) = discover_bl2_install_root() else {
        eprintln!(
            "Skipping twin_camera_parity_real_install: Borderlands 2 install not found \
             (set OW_GAME_DIR / OPENWILLOW_BL2 / OW_BL2_ROOT)."
        );
        return;
    };
    let install = ow_host::find_install(&install_root).expect("valid BL2 install");
    let json_dir = json_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let out_dir = discover_twin_camera_out_dir();
    let render_now = headless_render_requested();

    let raw_json = std::fs::read_to_string(&json_path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", json_path.display()));
    let manifest = parse_twin_camera_manifest(&raw_json)
        .unwrap_or_else(|e| panic!("failed parsing {}: {e}", json_path.display()));
    assert!(
        !manifest.cameras.is_empty(),
        "twin_cameras.json must declare at least one camera bookmark"
    );

    eprintln!(
        "Twin-camera manifest: {} ({} bookmarks, default resolution {}x{}, out_dir={}, render={})",
        json_path.display(),
        manifest.cameras.len(),
        manifest.resolution[0],
        manifest.resolution[1],
        out_dir.display(),
        render_now
    );

    let specs: Vec<OpenWillowCameraSpec> = manifest
        .cameras
        .iter()
        .map(|bm| {
            let spec = bm
                .to_openwillow_camera(manifest.resolution)
                .unwrap_or_else(|e| panic!("camera conversion failed for {}: {e}", bm.id));
            // Cross-check u16 rotator and 16:9 VFOV against recorded bookmark angles when present.
            if let Some(rec_p) = bm.recorded_pitch_deg {
                assert!(
                    (spec.pitch_deg - rec_p).abs() < 0.02,
                    "{} pitch_u16 -> deg mismatch: computed={:?}, recorded={:?}",
                    bm.id,
                    spec.pitch_deg,
                    rec_p
                );
            }
            if let Some(rec_y) = bm.recorded_yaw_deg {
                let mut diff = (spec.yaw_deg - rec_y).abs();
                if diff > 180.0 {
                    diff = 360.0 - diff;
                }
                assert!(
                    diff < 0.02,
                    "{} yaw_u16 -> deg mismatch: computed={:?}, recorded={:?}",
                    bm.id,
                    spec.yaw_deg,
                    rec_y
                );
            }
            if let Some(rec_r) = bm.recorded_roll_deg {
                assert!(
                    (spec.roll_deg - rec_r).abs() < 0.02,
                    "{} roll_u16 -> deg mismatch: computed={:?}, recorded={:?}",
                    bm.id,
                    spec.roll_deg,
                    rec_r
                );
            }
            if let Some(rec_vfov) = bm.recorded_vfov_deg {
                assert!(
                    (spec.vfov_deg - rec_vfov).abs() < 0.02,
                    "{} HFOV -> VFOV mismatch: computed={:?}, recorded={:?}",
                    bm.id,
                    spec.vfov_deg,
                    rec_vfov
                );
            }
            let vp = spec
                .view_projection()
                .unwrap_or_else(|| panic!("{} view_projection returned None", bm.id));
            assert!(vp.is_finite(), "{} view_projection is non-finite", bm.id);
            spec
        })
        .collect();

    // Group bookmark indices by map name so each installed map loads once.
    let mut by_map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, bm) in manifest.cameras.iter().enumerate() {
        by_map.entry(bm.map.clone()).or_default().push(idx);
    }

    let headless_gpu = if render_now {
        Some(HeadlessGpu::init().expect("headless wgpu device init"))
    } else {
        None
    };

    let mut reports: Vec<Option<RealInstallShotReport>> = vec![None; manifest.cameras.len()];

    for (map_name, indices) in &by_map {
        let (resolved_map, map_file) = resolve_map(&install.cooked, map_name)
            .unwrap_or_else(|e| panic!("resolve_map({map_name}): {e}"));
        let pkg_name = PackageName::parse(&resolved_map)
            .unwrap_or_else(|e| panic!("invalid map package name {resolved_map}: {e:?}"));
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap_or_else(|e| panic!("DefStore::open: {e}"));
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let mut scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_file.as_deref())
            .unwrap_or_else(|e| panic!("Scene::load_at({resolved_map}): {e}"));
        let _ = scene.synthesize_interactive_object_definition_placements(&mut defs, &mut space);

        let excluded = landed_excluded_levels(&resolved_map);
        let collision = level::build_with_options(
            &scene,
            &mut defs,
            &mut space,
            &CollisionOptions::full_play(excluded),
        );
        assert!(
            !collision.world.brushes().is_empty(),
            "map {resolved_map} built 0 collision brushes"
        );

        let mut world_lo = [f64::INFINITY; 3];
        let mut world_hi = [f64::NEG_INFINITY; 3];
        for brush in collision.world.brushes().iter() {
            for k in 0..3 {
                world_lo[k] = world_lo[k].min(brush.lo[k]);
                world_hi[k] = world_hi[k].max(brush.hi[k]);
            }
        }
        assert!(
            world_lo.iter().all(|v| v.is_finite()) && world_hi.iter().all(|v| v.is_finite()),
            "map {resolved_map} collision AABB is not finite"
        );

        // Optional exact-camera headless capture through SceneRenderer::capture.
        if let Some(gpu) = headless_gpu.as_ref() {
            let map_shots: Vec<(&TwinCameraBookmark, &OpenWillowCameraSpec)> = indices
                .iter()
                .map(|&i| (&manifest.cameras[i], &specs[i]))
                .collect();
            let written = render_map_bookmarks_headless(
                gpu,
                &resolved_map,
                &mut defs,
                &mut space,
                &scene,
                &out_dir,
                &map_shots,
            )
            .unwrap_or_else(|e| panic!("headless capture failed on {resolved_map}: {e}"));
            for (shot_id, path) in &written {
                let meta = std::fs::metadata(path)
                    .unwrap_or_else(|e| panic!("missing rendered PNG for {shot_id}: {e}"));
                assert!(
                    meta.len() > 64,
                    "rendered PNG for {shot_id} is unexpectedly small ({} bytes)",
                    meta.len()
                );
            }
        }

        const BOUNDS_MARGIN_UU: f64 = 512.0;
        for &idx in indices {
            let bm = &manifest.cameras[idx];
            let eye = bm.eye;
            let eye_valid = eye.iter().all(|v| v.is_finite() && v.abs() <= WORLD_BOUND);
            assert!(eye_valid, "{} eye is invalid: {eye:?}", bm.id);

            let within_map_bounds = (0..3).all(|k| {
                eye[k] >= world_lo[k] - BOUNDS_MARGIN_UU && eye[k] <= world_hi[k] + BOUNDS_MARGIN_UU
            });
            assert!(
                within_map_bounds,
                "{} eye outside loaded {resolved_map} collision AABB",
                bm.id
            );

            // Probe for a reachable collision floor directly below or nearby the eye / pawn position.
            let probe_anchor = bm.pawn_xyz.unwrap_or(eye);
            let floor_hit = probe_nearby_floor(&collision.world, probe_anchor, eye[2]);
            assert!(
                floor_hit.is_some(),
                "{} ({resolved_map}) had no reachable collision floor within 3000 uu below / 384 uu nearby camera",
                bm.id
            );

            // Compare ref_XX.png vs ow_XX.png when both files exist on disk.
            let ref_path = json_dir.join(&bm.ref_png);
            let ow_name = bm.companion_ow_png_name();
            let ow_path = out_dir.join(&ow_name);
            let (diff, ow_png_status) = if ref_path.is_file() && ow_path.is_file() {
                let ref_img = decode_png_file(&ref_path)
                    .unwrap_or_else(|e| panic!("failed decoding ref PNG for {}: {e}", bm.id));
                let ow_img = decode_png_file(&ow_path)
                    .unwrap_or_else(|e| panic!("failed decoding OW PNG for {}: {e}", bm.id));
                let m = compare_rgba_images(&ref_img, &ow_img)
                    .unwrap_or_else(|e| panic!("failed comparing PNGs for {}: {e}", bm.id));
                assert!(m.mean_luma_delta.is_finite());
                assert!(m.luma_mae.is_finite() && (0.0..=1.0).contains(&m.luma_mae));
                assert!(m.rgb_mae.is_finite() && (0.0..=1.0).contains(&m.rgb_mae));
                assert!(m.sky_horizon_chroma_delta.is_finite() && m.sky_horizon_chroma_delta >= 0.0);
                assert!(m.ssim_block_score.is_finite() && (-1.0..=1.0).contains(&m.ssim_block_score));
                assert!(m.block_luma_corr.is_finite() && (-1.0..=1.0).contains(&m.block_luma_corr));
                (Some(m), format!("compared ({ow_name})"))
            } else if !ow_path.is_file() {
                (None, format!("pending ({ow_name} absent)"))
            } else {
                (None, format!("ref missing ({})", bm.ref_png))
            };

            reports[idx] = Some(RealInstallShotReport {
                id: bm.id.clone(),
                map: resolved_map.clone(),
                eye_valid,
                within_map_bounds,
                floor_hit,
                diff,
                ow_png_status,
            });
        }
    }

    eprintln!("\n=== Twin-Camera Real BL2 vs OpenWillow Parity Table ===");
    eprintln!(
        "{:<8} | {:<16} | {:<9} | {:<8} | {:<8} | {:<8} | {:<9} | {:<7} | {:<7} | {}",
        "Shot",
        "Map",
        "Floor(uu)",
        "dLuma",
        "LumaMAE",
        "RgbMAE",
        "SkyChroma",
        "SSIM",
        "BlkCorr",
        "Status"
    );
    let mut compared_count = 0usize;
    for slot in &reports {
        let r = slot.as_ref().expect("every bookmark must produce a report");
        assert!(r.eye_valid && r.within_map_bounds);
        let floor_txt = r
            .floor_hit
            .map(|h| {
                if h.lateral_offset_uu > 0.0 {
                    format!(
                        "{}@{}",
                        fmt_f(h.clearance_uu, 1),
                        fmt_f(h.lateral_offset_uu, 0)
                    )
                } else {
                    fmt_f(h.clearance_uu, 1)
                }
            })
            .unwrap_or_else(|| "none".into());
        if let Some(m) = r.diff {
            compared_count += 1;
            eprintln!(
                "{:<8} | {:<16} | {:>9} | {:>8} | {:>8} | {:>8} | {:>9} | {:>7} | {:>7} | {}",
                r.id,
                r.map,
                floor_txt,
                fmt_f(m.mean_luma_delta, 4),
                fmt_f(m.luma_mae, 4),
                fmt_f(m.rgb_mae, 4),
                fmt_f(m.sky_horizon_chroma_delta, 4),
                fmt_f(m.ssim_block_score, 4),
                fmt_f(m.block_luma_corr, 4),
                r.ow_png_status
            );
        } else {
            eprintln!(
                "{:<8} | {:<16} | {:>9} | {:>8} | {:>8} | {:>8} | {:>9} | {:>7} | {:>7} | {}",
                r.id, r.map, floor_txt, "-", "-", "-", "-", "-", "-", r.ow_png_status
            );
        }
    }
    eprintln!(
        "Summary: {}/{} bookmarks loaded & floor-verified, {}/{} pixel-compared against ref PNGs.",
        reports.len(),
        manifest.cameras.len(),
        compared_count,
        manifest.cameras.len()
    );
}

// ============================================================================
// 8. Wave 8 Lane W8-5: ORACLE-LIVE-3 Pass-by-Pass Diff Metrics Engine & Loader
// ============================================================================
//
// All pixel-metric thresholds below are host parity diagnostics (**UNVERIFIED**
// against internal Borderlands 2 shader constants; calibrated solely against
// ignored local reference captures at runtime).

/// Maximum Rec. 709 luminance (`[0, 255]`) treated as a dark comic-ink pixel (**UNVERIFIED**).
const DARK_INK_LUMA_THRESHOLD_255_UNVERIFIED: f64 = 25.0;
/// Minimum `nooutline - final` luminance drop (`[0, 255]`) to isolate a comic-ink pixel (**UNVERIFIED**).
const INK_ISOLATION_DELTA_255_UNVERIFIED: f64 = 10.0;
/// Minimum 4-neighbor luminance contrast (`[0, 255]`) for single-frame dark edge detection when no
/// companion `nooutline` frame is supplied (**UNVERIFIED**).
const SINGLE_FRAME_EDGE_CONTRAST_255_UNVERIFIED: f64 = 15.0;
/// Maximum 5th-percentile dark HUD border luminance (`[0, 255]`) on bright-sky crops before flagging
/// sRGB-vs-linear washout (`hud_over_bright.png` target `~13.8/255`; **UNVERIFIED** host diagnostic).
const HUD_BORDER_P5_CRISP_MAX_LUMA_255_UNVERIFIED: f64 = 25.0;

/// Normalized 16:9 bottom HUD bar crop rectangles `(y0, y1, x0, x1)` covering the bottom-left
/// health/shield bars, bottom-center XP bar, and bottom-right ammo/grenade bars (**UNVERIFIED**).
const HUD_BOTTOM_BAR_CROPS_NORM_UNVERIFIED: [(f64, f64, f64, f64); 3] = [
    (0.86, 0.97, 0.03, 0.21), // bottom-left health & shield frame
    (0.90, 0.97, 0.33, 0.67), // bottom-center XP bar & border
    (0.87, 0.97, 0.79, 0.98), // bottom-right ammo & grenade frame
];

/// Pass-by-pass pixel parity metrics comparing a candidate OpenWillow image against a reference
/// image (`(ow_rgb, ref_rgb)`). All thresholds and derived ratios are **UNVERIFIED** host diagnostics.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PassDecompMetrics {
    width: u32,
    height: u32,
    /// Signed mean luminance delta (`ow - ref`), in `[-1.0, 1.0]`.
    d_luma: f64,
    /// Per-pixel luminance Mean Absolute Error, in `[0.0, 1.0]`.
    luma_mae: f64,
    /// Per-pixel RGB Mean Absolute Error across R, G, B, in `[0.0, 1.0]`.
    rgb_mae: f64,
    /// Euclidean delta between mean upper-45% sky/horizon `(Cb, Cr)` opponent chroma vectors.
    sky_chroma: f64,
    /// Mean block-level luminance SSIM over non-overlapping `16x16` blocks (clamped `[-1.0, 1.0]`).
    ssim: f64,
    /// Pearson correlation across block mean luminances (`+1.0` identical, `-1.0` inverted).
    blk_corr: f64,
    /// Intersection-over-Union of dark comic-ink pixels (`luma < 25` on ink-isolated `final - nooutline`
    /// mask when companion `nooutline` frames are supplied, or symmetric dark-edge masks otherwise).
    outline_edge_iou: f64,
    /// Recall of reference dark comic-ink pixels (`intersection / ref_ink_pixels`).
    outline_edge_recall: f64,
    /// Precision of candidate dark comic-ink pixels (`intersection / cand_ink_pixels`).
    outline_edge_precision: f64,
    /// 5th-percentile candidate luminance (`0..=255`) over the reference ink-isolated pixel mask.
    dark_edge_p5: f64,
    /// Reference ink-mask pixel count.
    ref_ink_pixels: usize,
    /// Candidate sunlit `p90` vs shadowed `p10` luminance ratio (`p90 / max(p10, 1.0)` on `[0, 255]`).
    shadow_contrast_ratio: f64,
    /// Reference sunlit `p90` vs shadowed `p10` luminance ratio (`p90 / max(p10, 1.0)` on `[0, 255]`).
    ref_shadow_contrast_ratio: f64,
    /// Candidate 10th-percentile luminance (`0..=255`).
    cand_luma_p10: f64,
    /// Candidate 90th-percentile luminance (`0..=255`).
    cand_luma_p90: f64,
    /// Reference 10th-percentile luminance (`0..=255`).
    ref_luma_p10: f64,
    /// Reference 90th-percentile luminance (`0..=255`).
    ref_luma_p90: f64,
    /// 5th-percentile darkness (`0..=255`) of dark HUD border pixels on bright-sky crops of the candidate frame.
    hud_border_p5_luma: f64,
    /// 5th-percentile darkness (`0..=255`) of dark HUD border pixels on bright-sky crops of the reference frame.
    ref_hud_border_p5_luma: f64,
}

fn image_luma_255(img: &RgbaImage) -> Vec<f64> {
    let pixel_count = (img.width as usize) * (img.height as usize);
    let mut out = Vec::with_capacity(pixel_count);
    for px in img.rgba.chunks_exact(4) {
        let y = rgb_luma(f64::from(px[0]), f64::from(px[1]), f64::from(px[2]));
        out.push(y);
    }
    out
}

/// Linearly-interpolated percentile over an already-sorted non-decreasing slice (`pct` in `0.0..=100.0`).
fn percentile_sorted_f64(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let clamped = pct.clamp(0.0, 100.0);
    let idx_f = (clamped / 100.0) * ((sorted.len() - 1) as f64);
    let lo = idx_f.floor() as usize;
    let hi = idx_f.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let t = idx_f - (lo as f64);
        sorted[lo] * (1.0 - t) + sorted[hi] * t
    }
}

fn percentile_unsorted_f64(values: &[f64], pct: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    percentile_sorted_f64(&sorted, pct)
}

/// Returns `(p10_255, p90_255, p90_255 / max(p10_255, 1.0))` measuring sunlit-vs-shadowed contrast.
fn compute_shadow_contrast_stats(luma_255: &[f64]) -> (f64, f64, f64) {
    if luma_255.is_empty() {
        return (0.0, 0.0, 1.0);
    }
    let mut sorted = luma_255.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let p10 = percentile_sorted_f64(&sorted, 10.0);
    let p90 = percentile_sorted_f64(&sorted, 90.0);
    let ratio = p90 / p10.max(1.0);
    (p10, p90, ratio)
}

/// Isolates comic-ink pixels using a `final` vs `nooutline` frame pair: selects pixels darkened by
/// at least `INK_ISOLATION_DELTA_255_UNVERIFIED` whose final luma falls below
/// `DARK_INK_LUMA_THRESHOLD_255_UNVERIFIED` (falling back to all `diff >= 10` ink pixels if heavy
/// fog lifts every ink stroke above `25`).
fn compute_ink_isolated_mask(final_luma: &[f64], nooutline_luma: &[f64]) -> Vec<bool> {
    debug_assert_eq!(final_luma.len(), nooutline_luma.len());
    let mut dark_ink_count = 0usize;
    let mut mask = vec![false; final_luma.len()];
    for i in 0..final_luma.len() {
        let drop = nooutline_luma[i] - final_luma[i];
        if drop >= INK_ISOLATION_DELTA_255_UNVERIFIED
            && final_luma[i] < DARK_INK_LUMA_THRESHOLD_255_UNVERIFIED
        {
            mask[i] = true;
            dark_ink_count += 1;
        }
    }
    if dark_ink_count > 0 {
        return mask;
    }
    for i in 0..final_luma.len() {
        if (nooutline_luma[i] - final_luma[i]) >= INK_ISOLATION_DELTA_255_UNVERIFIED {
            mask[i] = true;
        }
    }
    mask
}

/// Single-frame symmetric dark-edge detector used when no companion `nooutline` frame is provided:
/// marks pixels with `luma < 25` bordering at least one 4-neighbor brighter by `>= 15`.
fn compute_dark_edge_mask(luma: &[f64], width: usize, height: usize) -> Vec<bool> {
    let mut mask = vec![false; width * height];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let idx = row + x;
            let c = luma[idx];
            if c >= DARK_INK_LUMA_THRESHOLD_255_UNVERIFIED {
                continue;
            }
            let mut max_nbr = c;
            if x > 0 {
                max_nbr = max_nbr.max(luma[idx - 1]);
            }
            if x + 1 < width {
                max_nbr = max_nbr.max(luma[idx + 1]);
            }
            if y > 0 {
                max_nbr = max_nbr.max(luma[idx - width]);
            }
            if y + 1 < height {
                max_nbr = max_nbr.max(luma[idx + width]);
            }
            if max_nbr - c >= SINGLE_FRAME_EDGE_CONTRAST_255_UNVERIFIED {
                mask[idx] = true;
            }
        }
    }
    mask
}

/// Samples Rec. 709 `[0, 255]` luminance inside normalized crop `[fy0..fy1) x [fx0..fx1)` and
/// returns its 5th percentile.
fn measure_hud_crop_p5_luma(img: &RgbaImage, fy0: f64, fy1: f64, fx0: f64, fx1: f64) -> f64 {
    let w = img.width as usize;
    let h = img.height as usize;
    if w == 0 || h == 0 {
        return 0.0;
    }
    let y0 = ((h as f64) * fy0).floor().clamp(0.0, h as f64) as usize;
    let y1 = ((h as f64) * fy1).ceil().clamp(0.0, h as f64) as usize;
    let x0 = ((w as f64) * fx0).floor().clamp(0.0, w as f64) as usize;
    let x1 = ((w as f64) * fx1).ceil().clamp(0.0, w as f64) as usize;
    if y1 <= y0 || x1 <= x0 {
        return 0.0;
    }
    let mut vals = Vec::with_capacity((y1 - y0) * (x1 - x0));
    for y in y0..y1 {
        let row_off = y * w * 4;
        for x in x0..x1 {
            let i = row_off + x * 4;
            vals.push(rgb_luma(
                f64::from(img.rgba[i]),
                f64::from(img.rgba[i + 1]),
                f64::from(img.rgba[i + 2]),
            ));
        }
    }
    percentile_unsorted_f64(&vals, 5.0)
}

/// Measures the 5th-percentile darkness (`0..=255`) of dark HUD border pixels across the 3 standard
/// normalized 16:9 bottom HUD bar crops (health/shield, XP bar, ammo/grenade) on bright-sky frames
/// (`hud_over_bright.png` target `~13.8/255`; catches sRGB-vs-linear washout immediately; **UNVERIFIED**).
fn measure_hud_border_p5_luma(img: &RgbaImage) -> f64 {
    let w = img.width as usize;
    let h = img.height as usize;
    if w == 0 || h == 0 {
        return 0.0;
    }
    let mut vals = Vec::new();
    if w >= 32 && h >= 32 {
        for &(fy0, fy1, fx0, fx1) in &HUD_BOTTOM_BAR_CROPS_NORM_UNVERIFIED {
            let y0 = ((h as f64) * fy0).floor().clamp(0.0, h as f64) as usize;
            let y1 = ((h as f64) * fy1).ceil().clamp(0.0, h as f64) as usize;
            let x0 = ((w as f64) * fx0).floor().clamp(0.0, w as f64) as usize;
            let x1 = ((w as f64) * fx1).ceil().clamp(0.0, w as f64) as usize;
            for y in y0..y1 {
                let row_off = y * w * 4;
                for x in x0..x1 {
                    let i = row_off + x * 4;
                    vals.push(rgb_luma(
                        f64::from(img.rgba[i]),
                        f64::from(img.rgba[i + 1]),
                        f64::from(img.rgba[i + 2]),
                    ));
                }
            }
        }
    }
    if vals.is_empty() {
        vals = image_luma_255(img);
    }
    percentile_unsorted_f64(&vals, 5.0)
}

impl PassDecompMetrics {
    /// Computes full pass decomposition metrics on any `(ow_rgb, ref_rgb)` image pair.
    fn compare(ow_img: &RgbaImage, ref_img: &RgbaImage) -> Result<Self, String> {
        Self::compare_with_ink_isolation(ow_img, ref_img, None, None)
    }

    /// Computes full pass decomposition metrics on `(ow_rgb, ref_rgb)` with optional companion
    /// `nooutline` frames so `outline_edge_iou` / `dark_edge_p5` evaluate directly on the
    /// ink-isolated `final - nooutline` mask.
    fn compare_with_ink_isolation(
        ow_img: &RgbaImage,
        ref_img: &RgbaImage,
        ref_nooutline: Option<&RgbaImage>,
        ow_nooutline: Option<&RgbaImage>,
    ) -> Result<Self, String> {
        let base = compare_rgba_images(ref_img, ow_img)?;
        if let Some(rn) = ref_nooutline
            && (rn.width != ref_img.width || rn.height != ref_img.height)
        {
            return Err(format!(
                "ref_nooutline dimension mismatch: {}x{} vs {}x{}",
                rn.width, rn.height, ref_img.width, ref_img.height
            ));
        }
        if let Some(on) = ow_nooutline
            && (on.width != ow_img.width || on.height != ow_img.height)
        {
            return Err(format!(
                "ow_nooutline dimension mismatch: {}x{} vs {}x{}",
                on.width, on.height, ow_img.width, ow_img.height
            ));
        }

        let w = ref_img.width as usize;
        let h = ref_img.height as usize;
        let ref_luma = image_luma_255(ref_img);
        let ow_luma = image_luma_255(ow_img);

        let (ref_luma_p10, ref_luma_p90, ref_shadow_contrast_ratio) =
            compute_shadow_contrast_stats(&ref_luma);
        let (cand_luma_p10, cand_luma_p90, shadow_contrast_ratio) =
            compute_shadow_contrast_stats(&ow_luma);

        let ref_mask = match ref_nooutline {
            Some(rn) => {
                let rn_luma = image_luma_255(rn);
                compute_ink_isolated_mask(&ref_luma, &rn_luma)
            }
            None => compute_dark_edge_mask(&ref_luma, w, h),
        };
        let ow_mask = match ow_nooutline {
            Some(on) => {
                let on_luma = image_luma_255(on);
                compute_ink_isolated_mask(&ow_luma, &on_luma)
            }
            None => compute_dark_edge_mask(&ow_luma, w, h),
        };

        let mut ref_ink_pixels = 0usize;
        let mut ow_ink_pixels = 0usize;
        let mut inter_pixels = 0usize;
        let mut union_pixels = 0usize;
        let mut ow_luma_on_ref_ink = Vec::new();

        for i in 0..ref_mask.len() {
            let r = ref_mask[i];
            let c = ow_mask[i];
            if r {
                ref_ink_pixels += 1;
                ow_luma_on_ref_ink.push(ow_luma[i]);
            }
            if c {
                ow_ink_pixels += 1;
            }
            if r && c {
                inter_pixels += 1;
            }
            if r || c {
                union_pixels += 1;
            }
        }

        let outline_edge_iou = if union_pixels == 0 {
            1.0
        } else {
            (inter_pixels as f64) / (union_pixels as f64)
        };
        let outline_edge_recall = if ref_ink_pixels == 0 {
            if ow_ink_pixels == 0 { 1.0 } else { 0.0 }
        } else {
            (inter_pixels as f64) / (ref_ink_pixels as f64)
        };
        let outline_edge_precision = if ow_ink_pixels == 0 {
            if ref_ink_pixels == 0 { 1.0 } else { 0.0 }
        } else {
            (inter_pixels as f64) / (ow_ink_pixels as f64)
        };
        let dark_edge_p5 = if ow_luma_on_ref_ink.is_empty() {
            0.0
        } else {
            percentile_unsorted_f64(&ow_luma_on_ref_ink, 5.0)
        };

        let hud_border_p5_luma = measure_hud_border_p5_luma(ow_img);
        let ref_hud_border_p5_luma = measure_hud_border_p5_luma(ref_img);

        Ok(Self {
            width: base.width,
            height: base.height,
            d_luma: base.mean_luma_delta,
            luma_mae: base.luma_mae,
            rgb_mae: base.rgb_mae,
            sky_chroma: base.sky_horizon_chroma_delta,
            ssim: base.ssim_block_score,
            blk_corr: base.block_luma_corr,
            outline_edge_iou,
            outline_edge_recall,
            outline_edge_precision,
            dark_edge_p5,
            ref_ink_pixels,
            shadow_contrast_ratio,
            ref_shadow_contrast_ratio,
            cand_luma_p10,
            cand_luma_p90,
            ref_luma_p10,
            ref_luma_p90,
            hud_border_p5_luma,
            ref_hud_border_p5_luma,
        })
    }

    /// Host diagnostic check (**UNVERIFIED**): returns `true` when dark HUD border pixels over
    /// bright sky remain crisp sRGB dark (`<= HUD_BORDER_P5_CRISP_MAX_LUMA_255_UNVERIFIED`) rather
    /// than linear-blended gray washout.
    fn is_hud_border_crisp_srgb(&self) -> bool {
        self.hud_border_p5_luma <= HUD_BORDER_P5_CRISP_MAX_LUMA_255_UNVERIFIED
    }
}

/// Ground-truth HUD alpha & dark-border reference statistics derived from a paired
/// `(hud_over_bright.png, hud_over_dark.png)` capture (`UNVERIFIED` host diagnostic).
#[derive(Debug, Clone, Copy, PartialEq)]
struct HudBrightDarkReferenceStats {
    width: u32,
    height: u32,
    bright_mean_luma: f64,
    dark_mean_luma: f64,
    sky_median_luma: f64,
    hud_border_p5_luma: f64,
    xp_bar_p5_luma: f64,
    health_shield_p5_luma: f64,
    ammo_p5_luma: f64,
    minimap_p5_luma: f64,
    isolated_border_pixels: usize,
    isolated_border_p5_luma: f64,
    isolated_border_p50_luma: f64,
    isolated_border_mean_luma: f64,
    eff_alpha_p50: f64,
    eff_alpha_p95: f64,
    passes_crisp_srgb_check: bool,
}

impl HudBrightDarkReferenceStats {
    fn compute(bright: &RgbaImage, dark: &RgbaImage) -> Result<Self, String> {
        if bright.width == 0 || bright.height == 0 {
            return Err("HUD image dimensions must be positive".into());
        }
        if bright.width != dark.width || bright.height != dark.height {
            return Err(format!(
                "HUD bright/dark dimension mismatch: {}x{} vs {}x{}",
                bright.width, bright.height, dark.width, dark.height
            ));
        }
        let w = bright.width as usize;
        let h = bright.height as usize;
        let lb = image_luma_255(bright);
        let ld = image_luma_255(dark);
        let inv_n = 1.0 / (lb.len() as f64);
        let bright_mean_luma = lb.iter().sum::<f64>() * inv_n;
        let dark_mean_luma = ld.iter().sum::<f64>() * inv_n;

        // Median sky luminance from the unobstructed center sky patch (`y in [0.35, 0.60], x in [0.25, 0.65]`).
        let sy0 = (h * 35 / 100).min(h.saturating_sub(1));
        let sy1 = (h * 60 / 100).max(sy0 + 1).min(h);
        let sx0 = (w * 25 / 100).min(w.saturating_sub(1));
        let sx1 = (w * 65 / 100).max(sx0 + 1).min(w);
        let mut sky_samples = Vec::with_capacity((sy1 - sy0) * (sx1 - sx0));
        for y in sy0..sy1 {
            let row = y * w;
            for x in sx0..sx1 {
                sky_samples.push(lb[row + x]);
            }
        }
        let sky_median_luma = percentile_unsorted_f64(&sky_samples, 50.0);

        let hud_border_p5_luma = measure_hud_border_p5_luma(bright);
        let health_shield_p5_luma = measure_hud_crop_p5_luma(bright, 0.86, 0.97, 0.03, 0.21);
        let xp_bar_p5_luma = measure_hud_crop_p5_luma(bright, 0.90, 0.97, 0.33, 0.67);
        let ammo_p5_luma = measure_hud_crop_p5_luma(bright, 0.87, 0.97, 0.79, 0.98);
        let minimap_p5_luma = measure_hud_crop_p5_luma(bright, 0.02, 0.32, 0.80, 0.99);

        // Isolate dark HUD border pixels inside the 3 bottom HUD bar crops:
        // dark on dark-void backdrop (`ld < 15`) AND noticeably darker than bright sky (`lb < sky_median - 20`).
        // Alpha recovery: `bright = A*C + (1-A)*Sky`, `dark = A*C` => `A = 1 - (bright - dark) / Sky`.
        let mut border_luma = Vec::new();
        let mut border_alphas = Vec::new();
        let sky_denom = sky_median_luma.max(1.0);
        for &(fy0, fy1, fx0, fx1) in &HUD_BOTTOM_BAR_CROPS_NORM_UNVERIFIED {
            let y0 = ((h as f64) * fy0).floor().clamp(0.0, h as f64) as usize;
            let y1 = ((h as f64) * fy1).ceil().clamp(0.0, h as f64) as usize;
            let x0 = ((w as f64) * fx0).floor().clamp(0.0, w as f64) as usize;
            let x1 = ((w as f64) * fx1).ceil().clamp(0.0, w as f64) as usize;
            for y in y0..y1 {
                let row = y * w;
                for x in x0..x1 {
                    let idx = row + x;
                    if ld[idx] < 15.0 && lb[idx] < (sky_median_luma - 20.0) {
                        border_luma.push(lb[idx]);
                        let alpha = (1.0 - (lb[idx] - ld[idx]) / sky_denom).clamp(0.0, 1.0);
                        border_alphas.push(alpha);
                    }
                }
            }
        }
        let isolated_border_pixels = border_luma.len();
        let (
            isolated_border_p5_luma,
            isolated_border_p50_luma,
            isolated_border_mean_luma,
            eff_alpha_p50,
            eff_alpha_p95,
        ) = if isolated_border_pixels > 0 {
            let mean = border_luma.iter().sum::<f64>() / (isolated_border_pixels as f64);
            (
                percentile_unsorted_f64(&border_luma, 5.0),
                percentile_unsorted_f64(&border_luma, 50.0),
                mean,
                percentile_unsorted_f64(&border_alphas, 50.0),
                percentile_unsorted_f64(&border_alphas, 95.0),
            )
        } else {
            (0.0, 0.0, 0.0, 0.0, 0.0)
        };

        Ok(Self {
            width: bright.width,
            height: bright.height,
            bright_mean_luma,
            dark_mean_luma,
            sky_median_luma,
            hud_border_p5_luma,
            xp_bar_p5_luma,
            health_shield_p5_luma,
            ammo_p5_luma,
            minimap_p5_luma,
            isolated_border_pixels,
            isolated_border_p5_luma,
            isolated_border_p50_luma,
            isolated_border_mean_luma,
            eff_alpha_p50,
            eff_alpha_p95,
            passes_crisp_srgb_check: hud_border_p5_luma
                <= HUD_BORDER_P5_CRISP_MAX_LUMA_255_UNVERIFIED,
        })
    }
}

/// Pass decomposition modes captured in `ORACLE-LIVE-3` (`passes_telemetry.json`).
/// Ready for `W8-6` to plug directly into `W8-3`'s `DebugPassMode::{Final, NoOutline, NoPost,
/// NoFogNoPost, NoDShadowNoFogNoPost}` on `SceneRenderer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OraclePassKind {
    Final,
    NoOutline,
    NoPost,
    NoFogNoPost,
    NoDShadowNoFogNoPost,
    NoDecals,
}

impl OraclePassKind {
    const DECOMP_PASSES: [Self; 5] = [
        Self::Final,
        Self::NoOutline,
        Self::NoPost,
        Self::NoFogNoPost,
        Self::NoDShadowNoFogNoPost,
    ];

    const ALL_KNOWN: [Self; 6] = [
        Self::Final,
        Self::NoOutline,
        Self::NoPost,
        Self::NoFogNoPost,
        Self::NoDShadowNoFogNoPost,
        Self::NoDecals,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Final => "final",
            Self::NoOutline => "nooutline",
            Self::NoPost => "nopost",
            Self::NoFogNoPost => "nofog_nopost",
            Self::NoDShadowNoFogNoPost => "nodshadow_nofog_nopost",
            Self::NoDecals => "nodecals",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "final" => Some(Self::Final),
            "nooutline" => Some(Self::NoOutline),
            "nopost" => Some(Self::NoPost),
            "nofog_nopost" => Some(Self::NoFogNoPost),
            "nodshadow_nofog_nopost" => Some(Self::NoDShadowNoFogNoPost),
            "nodecals" => Some(Self::NoDecals),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OracleV3PassEntry {
    pass_key: String,
    kind: Option<OraclePassKind>,
    captured: bool,
    file: Option<String>,
    method: Option<String>,
    note: Option<String>,
    recorded_mean_luma: Option<f64>,
    recorded_mad_vs_base: Option<f64>,
    recorded_pct_px_gt5: Option<f64>,
}

/// Live Time-of-Day clock telemetry recorded alongside an `ORACLE-LIVE-3` bookmark so the
/// harness can synchronize the map's own cooked `DayNightCycle` to the exact same Matinee phase
/// as the live BL2 capture (zero hardcoded map constants).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct OracleV3LiveTodTelemetry {
    sun_brightness: Option<f32>,
    sky_brightness: Option<f32>,
    sky_color_linear: Option<[f32; 3]>,
    fog_start: Option<f32>,
    fog_brightness: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
struct OracleV3Bookmark {
    id: String,
    label: String,
    map: String,
    hud_visible: bool,
    weapon_visible: bool,
    eye: [f64; 3],
    pawn_xyz: Option<[f64; 3]>,
    base_eye_height: Option<f64>,
    pitch_u16: u16,
    yaw_u16: u16,
    roll_u16: u16,
    recorded_vfov_deg: Option<f64>,
    live_tod: OracleV3LiveTodTelemetry,
    passes: BTreeMap<String, OracleV3PassEntry>,
}

#[derive(Debug, Clone, PartialEq)]
struct OracleV3PassManifest {
    captured_at: Option<String>,
    resolution: [u32; 2],
    fov_hfov_deg: f64,
    bookmarks: Vec<OracleV3Bookmark>,
}

#[derive(Debug, Clone, PartialEq)]
struct OracleV3HudManifest {
    captured_at: Option<String>,
    bright_file: String,
    dark_file: String,
    bright_recorded_mean_luma: Option<f64>,
    dark_recorded_mean_luma: Option<f64>,
    b_enable_gamma_correction: Option<bool>,
    movie_info: Option<String>,
}

fn parse_rot_u16_triple(val: &JsonValue, label: &str) -> Result<[u16; 3], String> {
    let arr = val
        .as_array()
        .ok_or_else(|| format!("{label} must be a 3-element JSON array"))?;
    if arr.len() != 3 {
        return Err(format!("{label} must have 3 elements, got {}", arr.len()));
    }
    Ok([
        parse_u16_rotator_field(&arr[0], &format!("{label}[0]"))?,
        parse_u16_rotator_field(&arr[1], &format!("{label}[1]"))?,
        parse_u16_rotator_field(&arr[2], &format!("{label}[2]"))?,
    ])
}

impl OracleV3Bookmark {
    fn pass_file(&self, kind: OraclePassKind) -> Option<&str> {
        self.passes
            .get(kind.key())
            .filter(|p| p.captured)
            .and_then(|p| p.file.as_deref())
    }

    fn to_twin_camera_bookmark(
        &self,
        fov_hfov_deg: f64,
        resolution: [u32; 2],
    ) -> Option<TwinCameraBookmark> {
        let ref_png = self.pass_file(OraclePassKind::Final)?.to_string();
        Some(TwinCameraBookmark {
            id: self.id.clone(),
            ref_png,
            label: self.label.clone(),
            map: self.map.clone(),
            eye: self.eye,
            pawn_xyz: self.pawn_xyz,
            base_eye_height: self.base_eye_height,
            pitch_u16: self.pitch_u16,
            yaw_u16: self.yaw_u16,
            roll_u16: self.roll_u16,
            fov_deg: fov_hfov_deg,
            recorded_pitch_deg: None,
            recorded_yaw_deg: None,
            recorded_roll_deg: None,
            recorded_vfov_deg: self.recorded_vfov_deg,
            clip: Some(resolution),
        })
    }
}

impl OracleV3PassManifest {
    fn parse(json_text: &str) -> Result<Self, String> {
        let root = parse_json(json_text)?;
        let obj = root
            .as_object()
            .ok_or_else(|| "passes_telemetry.json root must be a JSON object".to_string())?;

        let captured_at = obj
            .get("captured_at")
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        let resolution = match obj.get("resolution") {
            Some(v) => parse_resolution_pair(v, "resolution")?,
            None => DEFAULT_RESOLUTION,
        };
        let fov_hfov_deg = match obj.get("fov_hfov_deg") {
            Some(v) => {
                let f = v
                    .as_f64()
                    .ok_or_else(|| "fov_hfov_deg must be a finite number".to_string())?;
                if !(f > 0.0 && f < 180.0) {
                    return Err(format!("fov_hfov_deg must be in (0, 180), got {f:?}"));
                }
                f
            }
            None => 90.0,
        };

        let bm_obj = obj
            .get("bookmarks")
            .and_then(JsonValue::as_object)
            .ok_or_else(|| "passes_telemetry.json missing 'bookmarks' object".to_string())?;
        if bm_obj.is_empty() {
            return Err("passes_telemetry.json 'bookmarks' object must not be empty".into());
        }

        let mut bookmarks = Vec::with_capacity(bm_obj.len());
        for (bm_key, bm_val) in bm_obj {
            let b = bm_val
                .as_object()
                .ok_or_else(|| format!("bookmarks.{bm_key} must be a JSON object"))?;

            let id = b
                .get("id")
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(bm_key.as_str())
                .to_string();
            let label = b
                .get("label")
                .and_then(JsonValue::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| id.clone());
            let hud_visible = b
                .get("hud_visible")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);
            let weapon_visible = b
                .get("weapon_visible")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);

            let cam_setup = b.get("camera_setup").and_then(JsonValue::as_object);
            let telem_cam = b
                .get("telemetry")
                .and_then(JsonValue::as_object)
                .and_then(|t| t.get("camera"))
                .and_then(JsonValue::as_object);

            let map = b
                .get("map")
                .and_then(JsonValue::as_str)
                .or_else(|| telem_cam.and_then(|tc| tc.get("map")).and_then(JsonValue::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("bookmarks.{id} missing non-empty 'map' / 'telemetry.camera.map'"))?
                .to_string();

            let eye_val = cam_setup
                .and_then(|cs| cs.get("actual_eye").or_else(|| cs.get("target_eye")))
                .or_else(|| telem_cam.and_then(|tc| tc.get("eye_xyz")))
                .or_else(|| b.get("eye"))
                .ok_or_else(|| format!("bookmarks.{id} missing eye coordinates"))?;
            let eye = parse_vec3(eye_val, &format!("bookmarks.{id}.eye"))?;

            let pawn_xyz = match cam_setup
                .and_then(|cs| cs.get("pawn_xyz"))
                .or_else(|| telem_cam.and_then(|tc| tc.get("pawn_xyz")))
            {
                Some(v) => Some(parse_vec3(v, &format!("bookmarks.{id}.pawn_xyz"))?),
                None => None,
            };

            let base_eye_height = cam_setup
                .and_then(|cs| cs.get("base_eye_height"))
                .or_else(|| telem_cam.and_then(|tc| tc.get("base_eye_height")))
                .and_then(JsonValue::as_f64);

            let rot_val = cam_setup
                .and_then(|cs| cs.get("actual_rot_u16").or_else(|| cs.get("target_rot_u16")))
                .or_else(|| telem_cam.and_then(|tc| tc.get("rot_u16")))
                .or_else(|| b.get("rot_u16"))
                .ok_or_else(|| format!("bookmarks.{id} missing rot_u16"))?;
            let [pitch_u16, yaw_u16, roll_u16] =
                parse_rot_u16_triple(rot_val, &format!("bookmarks.{id}.rot_u16"))?;

            let recorded_vfov_deg = cam_setup
                .and_then(|cs| cs.get("FOVAngle").or_else(|| cs.get("GetFOVAngle")))
                .or_else(|| telem_cam.and_then(|tc| tc.get("FOVAngle")))
                .and_then(JsonValue::as_f64);

            let passes_obj = b
                .get("passes")
                .and_then(JsonValue::as_object)
                .ok_or_else(|| format!("bookmarks.{id} missing 'passes' object"))?;
            if passes_obj.is_empty() {
                return Err(format!("bookmarks.{id} 'passes' object must not be empty"));
            }

            let mut passes = BTreeMap::new();
            for (pass_key, pass_val) in passes_obj {
                let p = pass_val.as_object().ok_or_else(|| {
                    format!("bookmarks.{id}.passes.{pass_key} must be a JSON object")
                })?;
                let file = p
                    .get("file")
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let captured = p
                    .get("captured")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or_else(|| file.is_some());
                let method = p
                    .get("method")
                    .and_then(JsonValue::as_str)
                    .map(str::to_string);
                let note = p.get("note").and_then(JsonValue::as_str).map(str::to_string);
                let stats = p.get("stats").and_then(JsonValue::as_object);
                let recorded_mean_luma =
                    stats.and_then(|s| s.get("mean_luma")).and_then(JsonValue::as_f64);
                let recorded_mad_vs_base = stats
                    .and_then(|s| s.get("mad_vs_base"))
                    .and_then(JsonValue::as_f64);
                let recorded_pct_px_gt5 = stats
                    .and_then(|s| s.get("pct_px_gt5"))
                    .and_then(JsonValue::as_f64);
                passes.insert(
                    pass_key.clone(),
                    OracleV3PassEntry {
                        pass_key: pass_key.clone(),
                        kind: OraclePassKind::from_key(pass_key),
                        captured,
                        file,
                        method,
                        note,
                        recorded_mean_luma,
                        recorded_mad_vs_base,
                        recorded_pct_px_gt5,
                    },
                );
            }

            let telem_obj = b.get("telemetry").and_then(JsonValue::as_object);
            let mut live_tod = OracleV3LiveTodTelemetry::default();
            if let Some(tel) = telem_obj {
                if let Some(lights_obj) = tel.get("lights").and_then(JsonValue::as_object) {
                    if let Some(dls) = lights_obj.get("directional_lights").and_then(JsonValue::as_array)
                        && let Some(dl) = dls.iter().filter_map(JsonValue::as_object).find(|d| {
                            d.get("owner").and_then(JsonValue::as_str).is_some()
                                && d.get("bEnabled").and_then(JsonValue::as_bool).unwrap_or(true)
                        })
                    {
                        live_tod.sun_brightness =
                            dl.get("Brightness").and_then(JsonValue::as_f64).map(|v| v as f32);
                    }
                    if let Some(sls) = lights_obj.get("sky_lights").and_then(JsonValue::as_array)
                        && let Some(sl) = sls.iter().filter_map(JsonValue::as_object).find(|s| {
                            s.get("owner").and_then(JsonValue::as_str).is_some()
                                && s.get("bEnabled").and_then(JsonValue::as_bool).unwrap_or(true)
                        })
                    {
                        live_tod.sky_brightness =
                            sl.get("Brightness").and_then(JsonValue::as_f64).map(|v| v as f32);
                        if let Some(col) = sl.get("LightColor").and_then(JsonValue::as_array)
                            && col.len() >= 3
                        {
                            let r = col[0].as_f64().unwrap_or(255.0).clamp(0.0, 255.0) as u8;
                            let g = col[1].as_f64().unwrap_or(255.0).clamp(0.0, 255.0) as u8;
                            let bl = col[2].as_f64().unwrap_or(255.0).clamp(0.0, 255.0) as u8;
                            live_tod.sky_color_linear =
                                Some(ow_host::lighting::linear_color([r, g, bl]));
                        }
                    }
                }
                if let Some(fog_obj) = tel.get("fog").and_then(JsonValue::as_object)
                    && let Some(hfs) = fog_obj.get("height_fogs").and_then(JsonValue::as_array)
                    && let Some(hf) = hfs.iter().filter_map(JsonValue::as_object).find(|h| {
                        h.get("bEnabled").and_then(JsonValue::as_bool).unwrap_or(false)
                    })
                {
                    live_tod.fog_start =
                        hf.get("StartDistance").and_then(JsonValue::as_f64).map(|v| v as f32);
                    live_tod.fog_brightness =
                        hf.get("LightBrightness").and_then(JsonValue::as_f64).map(|v| v as f32);
                }
            }

            bookmarks.push(OracleV3Bookmark {
                id,
                label,
                map,
                hud_visible,
                weapon_visible,
                eye,
                pawn_xyz,
                base_eye_height,
                pitch_u16,
                yaw_u16,
                roll_u16,
                recorded_vfov_deg,
                live_tod,
                passes,
            });
        }

        Ok(Self {
            captured_at,
            resolution,
            fov_hfov_deg,
            bookmarks,
        })
    }

    /// Loads `passes_telemetry.json` from `dir`, returning `Ok(None)` cleanly if the file is absent
    /// (for graceful skipping on fresh machines without local captures).
    fn load_from_dir(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join("passes_telemetry.json");
        if !path.is_file() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("reading {}: {e}", path.display()))?;
        Self::parse(&raw)
            .map(Some)
            .map_err(|e| format!("parsing {}: {e}", path.display()))
    }

    fn captured_png_count(&self) -> usize {
        self.bookmarks
            .iter()
            .map(|bm| {
                bm.passes
                    .values()
                    .filter(|p| p.captured && p.file.is_some())
                    .count()
            })
            .sum()
    }
}

impl OracleV3HudManifest {
    fn parse(json_text: &str) -> Result<Self, String> {
        let root = parse_json_with_nonfinite_as_null(json_text)?;
        let obj = root
            .as_object()
            .ok_or_else(|| "hud_telemetry.json root must be a JSON object".to_string())?;
        let captured_at = obj
            .get("captured_at")
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        let bright = obj
            .get("hud_over_bright")
            .and_then(JsonValue::as_object)
            .ok_or_else(|| "hud_telemetry.json missing 'hud_over_bright' object".to_string())?;
        let dark = obj
            .get("hud_over_dark")
            .and_then(JsonValue::as_object)
            .ok_or_else(|| "hud_telemetry.json missing 'hud_over_dark' object".to_string())?;
        let bright_file = bright
            .get("file")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "hud_over_bright missing non-empty 'file'".to_string())?
            .to_string();
        let dark_file = dark
            .get("file")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "hud_over_dark missing non-empty 'file'".to_string())?
            .to_string();
        let bright_recorded_mean_luma = bright
            .get("stats")
            .and_then(JsonValue::as_object)
            .and_then(|s| s.get("mean_luma"))
            .and_then(JsonValue::as_f64);
        let dark_recorded_mean_luma = dark
            .get("stats")
            .and_then(JsonValue::as_object)
            .and_then(|s| s.get("mean_luma"))
            .and_then(JsonValue::as_f64);
        let movie_explicit = obj
            .get("telemetry")
            .and_then(JsonValue::as_object)
            .and_then(|t| t.get("movie_explicit"))
            .and_then(JsonValue::as_object);
        let b_enable_gamma_correction = movie_explicit
            .and_then(|m| m.get("bEnableGammaCorrection"))
            .and_then(JsonValue::as_bool);
        let movie_info = movie_explicit
            .and_then(|m| m.get("MovieInfo"))
            .and_then(JsonValue::as_str)
            .map(str::to_string);
        Ok(Self {
            captured_at,
            bright_file,
            dark_file,
            bright_recorded_mean_luma,
            dark_recorded_mean_luma,
            b_enable_gamma_correction,
            movie_info,
        })
    }

    fn load_from_dir(dir: &Path) -> Result<Option<Self>, String> {
        let path = dir.join("hud_telemetry.json");
        if !path.is_file() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("reading {}: {e}", path.display()))?;
        Self::parse(&raw)
            .map(Some)
            .map_err(|e| format!("parsing {}: {e}", path.display()))
    }
}

fn discover_oracle_v3_passes_dir() -> Option<PathBuf> {
    for var in ["OPENWILLOW_ORACLE_V3_PASSES_DIR", "OPENWILLOW_ORACLE_V3_DIR"] {
        if let Some(explicit) = std::env::var_os(var) {
            let dir = PathBuf::from(explicit);
            if dir.join("passes_telemetry.json").is_file() {
                return Some(dir);
            }
        }
    }
    let repo_root = repo_root_from_manifest();
    let rel = Path::new("local").join("realgame").join("oracle_v3_passes");
    let direct = repo_root.join(&rel);
    if direct.join("passes_telemetry.json").is_file() {
        return Some(direct);
    }
    if let Some(main_root) = main_repo_root_if_worktree(&repo_root) {
        let main_candidate = main_root.join(&rel);
        if main_candidate.join("passes_telemetry.json").is_file() {
            return Some(main_candidate);
        }
    }
    None
}

fn discover_oracle_v3_out_dir() -> PathBuf {
    if let Some(explicit) = std::env::var_os("OPENWILLOW_ORACLE_V3_OUT_DIR") {
        return PathBuf::from(explicit);
    }
    let repo_root = repo_root_from_manifest();
    let rel = Path::new("local").join("scratch").join("oracle_v3_parity");
    let direct = repo_root.join(&rel);
    if direct.is_dir() {
        return direct;
    }
    if let Some(main_root) = main_repo_root_if_worktree(&repo_root) {
        let main_candidate = main_root.join(&rel);
        if main_candidate.is_dir() || main_root.join("local").is_dir() {
            return main_candidate;
        }
    }
    direct
}

fn oracle_v3_skip_render_requested() -> bool {
    std::env::var("OPENWILLOW_ORACLE_V3_SKIP_RENDER")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

/// Applies one `ORACLE-LIVE-3` pass decomposition mode to `SceneRenderer` using `W8-3`'s
/// [`ow_host::render::DebugPassMode`] and `W8-6`'s [`SceneRenderer::set_decals_enabled`].
fn apply_oracle_pass_mode(
    renderer: &mut SceneRenderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    base_lighting: &Lighting,
    pp: PostProcessSettings,
    lut: Option<&ow_assets::texture::TextureAsset>,
    pass: OraclePassKind,
) {
    let mut lighting = base_lighting.clone();
    if let Some(rim) = pp.sanitized().rim_shader_color {
        lighting = lighting.with_rim_color(Some(rim));
    }
    renderer.set_post_process(device, queue, pp, lut);
    renderer.set_lighting(lighting);
    renderer.set_hdr_post_process(true);
    renderer.set_live_render_overrides(LiveRenderOverrides::default());
    match pass {
        OraclePassKind::Final => {
            renderer.set_debug_pass_mode(ow_host::render::DebugPassMode::Final);
            renderer.set_decals_enabled(true);
            renderer.set_ink_outlines(true);
            renderer.post_process_mut().set_light_shafts_enabled(true);
            renderer
                .post_process_mut()
                .set_light_shaft_sun_direction(Some(base_lighting.sun_direction));
        }
        OraclePassKind::NoDecals => {
            renderer.set_debug_pass_mode(ow_host::render::DebugPassMode::Final);
            renderer.set_decals_enabled(false);
            renderer.set_ink_outlines(true);
            renderer.post_process_mut().set_light_shafts_enabled(true);
            renderer
                .post_process_mut()
                .set_light_shaft_sun_direction(Some(base_lighting.sun_direction));
        }
        OraclePassKind::NoOutline => {
            renderer.set_debug_pass_mode(ow_host::render::DebugPassMode::NoOutline);
            renderer.set_decals_enabled(true);
            renderer.set_ink_outlines(false);
            renderer.post_process_mut().set_light_shafts_enabled(true);
            renderer
                .post_process_mut()
                .set_light_shaft_sun_direction(Some(base_lighting.sun_direction));
        }
        OraclePassKind::NoPost => {
            renderer.set_debug_pass_mode(ow_host::render::DebugPassMode::NoPost);
            renderer.set_decals_enabled(true);
            renderer.set_ink_outlines(false);
            renderer.post_process_mut().set_light_shafts_enabled(false);
        }
        OraclePassKind::NoFogNoPost => {
            renderer.set_debug_pass_mode(ow_host::render::DebugPassMode::NoFogNoPost);
            renderer.set_decals_enabled(true);
            renderer.set_ink_outlines(false);
            renderer.post_process_mut().set_light_shafts_enabled(false);
        }
        OraclePassKind::NoDShadowNoFogNoPost => {
            renderer.set_debug_pass_mode(ow_host::render::DebugPassMode::NoDShadowNoFogNoPost);
            renderer.set_decals_enabled(true);
            renderer.set_ink_outlines(false);
            renderer.post_process_mut().set_light_shafts_enabled(false);
        }
    }
}

/// Synchronizes `base_lights` along the map's own cooked `DayNightCycle` to the cycle timestamp `t`
/// whose cooked curves best match the live `ORACLE-LIVE-3` bookmark's recorded `SkyLight` / `Sun` /
/// `HeightFog` telemetry. Returns `(synced_lighting, matched_cycle_t)`.
fn sync_lighting_to_live_tod(
    base_lights: &SceneLights,
    baked: &SceneLighting,
    live: OracleV3LiveTodTelemetry,
) -> (Lighting, Option<f32>) {
    let has_target = live.sun_brightness.is_some()
        || live.sky_brightness.is_some()
        || live.fog_start.is_some();
    let Some(cycle) = base_lights.day_night.as_ref().filter(|_| has_target) else {
        return (
            Lighting::from_scene(base_lights).with_sdf_shadow_params(baked.sun_sdf_params()),
            None,
        );
    };
    let dur = cycle.duration.max(1.0);
    let steps = 400usize;
    let mut best_t = 0.0f32;
    let mut best_err = f64::INFINITY;
    for i in 0..steps {
        let t = (i as f32 / steps as f32) * dur;
        let s = cycle.sample_at(t);
        let mut err = 0.0f64;
        if let (Some(target), Some(val)) = (live.sun_brightness, s.sun_brightness) {
            let d = f64::from(val - target) / f64::from(target.abs().max(0.5));
            err += d * d * 4.0;
        }
        if let (Some(target), Some(val)) = (live.sky_brightness, s.sky_upper_brightness) {
            let d = f64::from(val - target) / f64::from(target.abs().max(0.25));
            err += d * d * 3.0;
        }
        if let (Some(target), Some(val)) = (live.sky_color_linear, s.sky_upper_color) {
            for k in 0..3 {
                let d = f64::from(val[k] - target[k]);
                err += d * d * 4.0;
            }
        }
        if let (Some(target), Some(val)) = (live.fog_start, s.fog_start) {
            let d = f64::from(val - target) / 2000.0;
            err += d * d * 2.0;
        }
        if let (Some(target), Some(val)) = (live.fog_brightness, s.fog_brightness) {
            let d = f64::from(val - target);
            err += d * d * 1.0;
        }
        if err < best_err {
            best_err = err;
            best_t = t;
        }
    }
    let mut synced = base_lights.clone();
    let ext_sample = match base_lights.day_night_extended.as_ref() {
        Some(ext) => cycle.sample_extended_at(ext, best_t),
        None => cycle.sample_extended_at(&ow_host::daynight::DayNightExtendedCurves::default(), best_t),
    };
    ow_host::daynight::apply_daynight_extended_sample(&mut synced, &ext_sample);
    // Keep sky celestial state consistent with the matched cooked Matinee phase.
    synced.celestial_sky = None;
    let lit = Lighting::from_scene(&synced).with_sdf_shadow_params(baked.sun_sdf_params());
    (lit, Some(best_t))
}

/// Renders every requested `(bookmark, pass)` for an already-loaded map through
/// `SceneRenderer::capture`, returning decoded `RgbaImage`s and writing `ow_<id>_<pass>.png`
/// into `out_dir`.
fn render_oracle_v3_map_passes_headless(
    gpu: &HeadlessGpu,
    map_name: &str,
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    scene: &Scene,
    out_dir: &Path,
    shots: &[(&OracleV3Bookmark, &OpenWillowCameraSpec)],
) -> Result<BTreeMap<(String, OraclePassKind), RgbaImage>, String> {
    let excluded_levels = landed_excluded_levels(map_name);
    let mut library = MaterialLibrary::read(defs, space, scene);
    let lights = SceneLights::read(defs, space, scene);
    let baked = SceneLighting::read(defs, scene, lights.sun.as_ref().and_then(|s| s.light_guid));
    let mut terrains = scene.decode_terrains_excluding(defs, &excluded_levels);
    library.prepare_terrain_textures(defs, space, scene, &mut terrains.meshes);
    let bsp = scene.decode_bsp_batches_excluding(
        defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded_levels,
    );
    let bsp_materials = library.prepare_bsp_materials(defs, space, scene, &bsp.batches);
    let mut plan =
        DrawPlan::build_lit_excluding(scene, Some(&library), Some(&baked), &excluded_levels);

    let mut pillar_textures: DetMap<String, ow_assets::texture::TextureAsset> = DetMap::new();
    if let Ok(Some(pillar)) = ow_host::sanctuary_pillar::load_if_sanctuary(scene, defs, space) {
        pillar.append_to_draw_plan(&mut plan);
        pillar_textures = pillar.textures;
    }
    if map_name.eq_ignore_ascii_case("Sanctuary_P") || map_name.eq_ignore_ascii_case("Sanctuary") {
        let skeletal_props =
            ow_host::sanctuary_pillar::SanctuarySkeletalProps::load_from_scene(scene, defs);
        if !skeletal_props.is_empty() {
            ow_host::sanctuary_pillar::append_sanctuary_skeletal_props_to_draw_plan(
                &skeletal_props,
                &mut plan,
            );
            for (k, v) in skeletal_props.textures {
                pillar_textures.insert(k, v);
            }
        }
    }

    let base_lighting = Lighting::from_scene(&lights).with_sdf_shadow_params(baked.sun_sdf_params());
    let post_process_lut = lights
        .post_process
        .as_ref()
        .and_then(|pp| decode_color_grading_lut(defs, scene, pp).ok().flatten());

    let mut gpu_source = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
        if let Some(tex) = pillar_textures.get(path) {
            return Ok(ow_assets::texture::GpuTexture::Rgba(tex.clone()));
        }
        if path.starts_with(lightmap::KEY_PREFIX) {
            let (_, holder) = baked
                .textures
                .get(path)
                .ok_or_else(|| format!("{path} is not a lighting texture of the scene"))?;
            return ow_assets::texture::read_lighting_texture_for_gpu(
                defs.packages().get(holder.package),
                holder.export,
                ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
                &ow_package::props::NoArrayTypes,
                &scene.assets.tfc_root,
            )
            .map_err(|e| e.to_string());
        }
        let texture = scene
            .textures
            .get(path)
            .or_else(|| library.textures.get(path))
            .ok_or_else(|| format!("texture {path} not in scene or library"))?;
        if !is_supported_gpu_texture_class(&texture.class) {
            return Err(format!("{path} has unsupported class {}", texture.class));
        }
        let holder = texture
            .holder
            .as_ref()
            .ok_or_else(|| format!("no installed package holds {path}"))?;
        ow_assets::texture::read_texture_for_gpu(
            defs.packages().get(holder.package),
            holder.export,
            ow_object::prefix::PropertyPrefix::Ordinary.bytes(),
            &ow_package::props::NoArrayTypes,
            &scene.assets.tfc_root,
        )
        .map_err(|e| e.to_string())
    };

    let mut rgba_source = |path: &str| -> Result<ow_assets::texture::TextureAsset, String> {
        if let Some(tex) = pillar_textures.get(path) {
            return Ok(tex.clone());
        }
        if path.starts_with(lightmap::KEY_PREFIX) {
            baked.decode(defs, scene, path)
        } else {
            decode_texture(defs, scene, &library, path)
        }
    };

    let mut renderer = SceneRenderer::new_with_gpu_textures(
        &gpu.device,
        &gpu.queue,
        gpu.format,
        &plan,
        base_lighting.clone(),
        &mut gpu_source,
    )?;
    renderer.configure_for_device_type(gpu.device_type);
    if let Some(shafts) = lights.light_shafts.clone() {
        renderer.post_process_mut().set_light_shafts(shafts);
    }
    if !lights.dynamic_lights.is_empty() {
        renderer.set_dynamic_lights(&gpu.queue, &lights.dynamic_lights);
    }
    let scene_fmt = renderer.scene_color_format();
    if !terrains.meshes.is_empty() {
        let terrain = TerrainRenderer::from_meshes(
            &gpu.device,
            &gpu.queue,
            scene_fmt,
            &terrains.meshes,
            &mut rgba_source,
        )
        .map_err(|e| format!("uploading terrain: {e}"))?;
        renderer.set_terrain(Some(terrain));
        renderer.sync_terrain_dynamic_lights_and_twilight(&gpu.queue);
    }
    if !bsp.batches.is_empty() {
        let bsp_renderer = BspRenderer::from_batches(
            &gpu.device,
            &gpu.queue,
            scene_fmt,
            &bsp.batches,
            |mat_path| {
                let paths = mat_path.and_then(|p| bsp_materials.get(p));
                resolve_bsp_material_input(paths, &mut rgba_source)
            },
        )
        .map_err(|e| format!("uploading BSP: {e}"))?;
        renderer.set_bsp(Some(bsp_renderer));
    }

    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("creating output dir {}: {e}", out_dir.display()))?;

    let mut captures = BTreeMap::new();
    for &(bm, cam) in shots {
        let (shot_lighting, _matched_t) = sync_lighting_to_live_tod(&lights, &baked, bm.live_tod);
        let vp = cam
            .view_projection()
            .ok_or_else(|| format!("non-finite view-projection for {}", bm.id))?;
        let [w, h] = cam.resolution;
        for pass in OraclePassKind::ALL_KNOWN {
            if bm.pass_file(pass).is_none() {
                continue;
            }
            let pp = lights.post_process_for_camera(cam.eye_f32);
            apply_oracle_pass_mode(
                &mut renderer,
                &gpu.device,
                &gpu.queue,
                &shot_lighting,
                pp,
                post_process_lut.as_ref(),
                pass,
            );
            let rgba = renderer.capture(&gpu.device, &gpu.queue, (w, h), &vp, cam.eye_f32)?;
            let png = ow_assets::png::encode(w, h, &rgba).map_err(|e| e.to_string())?;
            let out_name = format!("ow_{}_{}.png", bm.id, pass.key());
            let out_path = out_dir.join(&out_name);
            std::fs::write(&out_path, png)
                .map_err(|e| format!("writing {}: {e}", out_path.display()))?;
            captures.insert(
                (bm.id.clone(), pass),
                RgbaImage {
                    width: w,
                    height: h,
                    rgba,
                },
            );
        }
    }

    let gpu_errs = gpu.take_errors();
    if !gpu_errs.is_empty() {
        return Err(format!(
            "wgpu validation errors while rendering {map_name}: {gpu_errs:?}"
        ));
    }
    Ok(captures)
}

// ============================================================================
// 9. Always-Run Synthetic Unit Tests for Wave 8 Pass-by-Pass Scoreboard
// ============================================================================

/// Builds a synthetic bright-sky image with dark HUD borders drawn inside the 3 standard bottom
/// HUD bar regions using either crisp sRGB blending (`linear_blend = false`) or washed-out linear
/// blending (`linear_blend = true`).
fn make_synthetic_hud_over_sky(
    width: u32,
    height: u32,
    sky_rgb: [u8; 3],
    border_alpha: f64,
    linear_blend: bool,
) -> RgbaImage {
    let w = width as usize;
    let h = height as usize;
    let mut rgba = vec![0u8; w * h * 4];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = sky_rgb[0];
        px[1] = sky_rgb[1];
        px[2] = sky_rgb[2];
        px[3] = 255;
    }

    let blend_dark_border = |ch: u8| -> u8 {
        let s = f64::from(ch) / 255.0;
        let out = if linear_blend {
            let s_lin = pow_f64(s, 2.2);
            let blended_lin = (1.0 - border_alpha) * s_lin;
            pow_f64(blended_lin, 1.0 / 2.2)
        } else {
            (1.0 - border_alpha) * s
        };
        (out.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    let border_rgb = [
        blend_dark_border(sky_rgb[0]),
        blend_dark_border(sky_rgb[1]),
        blend_dark_border(sky_rgb[2]),
    ];

    // Paint a dark HUD bar outline frame occupying ~15% of each standard bottom HUD bar crop.
    for &(fy0, fy1, fx0, fx1) in &HUD_BOTTOM_BAR_CROPS_NORM_UNVERIFIED {
        let y0 = ((h as f64) * fy0).floor() as usize;
        let y1 = ((h as f64) * fy1).ceil().min(h as f64) as usize;
        let x0 = ((w as f64) * fx0).floor() as usize;
        let x1 = ((w as f64) * fx1).ceil().min(w as f64) as usize;
        if y1 <= y0 + 2 || x1 <= x0 + 2 {
            continue;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let is_border = y == y0 || y + 1 == y1 || x == x0 || x + 1 == x1;
                if is_border {
                    let i = (y * w + x) * 4;
                    rgba[i] = border_rgb[0];
                    rgba[i + 1] = border_rgb[1];
                    rgba[i + 2] = border_rgb[2];
                    rgba[i + 3] = 255;
                }
            }
        }
    }

    RgbaImage {
        width,
        height,
        rgba,
    }
}

#[test]
fn synthetic_pass_decomp_metrics_identical_ink_shadow_and_hud_washout() {
    // 1. Identical images -> exact 1.0 SSIM, 0.0 MAE, 0.0 d_luma, 0.0 sky_chroma, 1.0 blk_corr, 1.0 IoU.
    let base = make_synthetic_scene_image(128, 80, 0);
    let same = PassDecompMetrics::compare(&base, &base).expect("identical PassDecompMetrics");
    assert!((same.ssim - 1.0).abs() < 1e-12);
    assert_eq!(same.luma_mae, 0.0);
    assert_eq!(same.rgb_mae, 0.0);
    assert_eq!(same.d_luma, 0.0);
    assert_eq!(same.sky_chroma, 0.0);
    assert!((same.blk_corr - 1.0).abs() < 1e-12);
    assert!((same.outline_edge_iou - 1.0).abs() < 1e-12);
    assert!((same.outline_edge_recall - 1.0).abs() < 1e-12);
    assert!((same.outline_edge_precision - 1.0).abs() < 1e-12);
    assert!((same.shadow_contrast_ratio - same.ref_shadow_contrast_ratio).abs() < 1e-12);

    // 2. Ink-isolated `final - nooutline` mask: exact match vs missing ink vs partial ink.
    let (w, h) = (96u32, 64u32);
    let mut nooutline = RgbaImage {
        width: w,
        height: h,
        rgba: vec![0u8; (w * h * 4) as usize],
    };
    for px in nooutline.rgba.chunks_exact_mut(4) {
        px.copy_from_slice(&[180, 175, 165, 255]);
    }
    let paint_ink_line = |img: &mut RgbaImage, x_col: u32, luma_rgb: [u8; 3]| {
        for y in 8..(h - 8) {
            for dx in 0..2 {
                let x = x_col + dx;
                let i = ((y * w + x) * 4) as usize;
                img.rgba[i] = luma_rgb[0];
                img.rgba[i + 1] = luma_rgb[1];
                img.rgba[i + 2] = luma_rgb[2];
            }
        }
    };
    let mut ref_final = nooutline.clone();
    paint_ink_line(&mut ref_final, 24, [8, 8, 8]);
    paint_ink_line(&mut ref_final, 60, [10, 10, 10]);

    // 2a. Matching dark comic-ink lines -> IoU == 1.0, dark_edge_p5 < 12.
    let m_match = PassDecompMetrics::compare_with_ink_isolation(
        &ref_final,
        &ref_final,
        Some(&nooutline),
        Some(&nooutline),
    )
    .expect("ink match");
    assert!(m_match.ref_ink_pixels > 100);
    assert!((m_match.outline_edge_iou - 1.0).abs() < 1e-12);
    assert!((m_match.outline_edge_recall - 1.0).abs() < 1e-12);
    assert!((m_match.outline_edge_precision - 1.0).abs() < 1e-12);
    assert!(
        m_match.dark_edge_p5 < 12.0,
        "expected jet-dark ink p5 < 12, got {:?}",
        m_match.dark_edge_p5
    );

    // 2b. Missing ink in candidate (ow == nooutline) -> IoU == 0.0, dark_edge_p5 >> 100.
    let m_missing = PassDecompMetrics::compare_with_ink_isolation(
        &nooutline,
        &ref_final,
        Some(&nooutline),
        Some(&nooutline),
    )
    .expect("missing ink");
    assert_eq!(m_missing.outline_edge_iou, 0.0);
    assert_eq!(m_missing.outline_edge_recall, 0.0);
    assert!(
        m_missing.dark_edge_p5 > 150.0,
        "missing ink should show bright background on ref ink mask, got {:?}",
        m_missing.dark_edge_p5
    );

    // 2c. Half-present ink (1 of 2 comic-ink lines) -> IoU == 0.5, recall == 0.5, precision == 1.0.
    let mut half_ink = nooutline.clone();
    paint_ink_line(&mut half_ink, 24, [8, 8, 8]);
    let m_half = PassDecompMetrics::compare_with_ink_isolation(
        &half_ink,
        &ref_final,
        Some(&nooutline),
        Some(&nooutline),
    )
    .expect("half ink");
    assert!((m_half.outline_edge_iou - 0.5).abs() < 1e-9);
    assert!((m_half.outline_edge_recall - 0.5).abs() < 1e-9);
    assert!((m_half.outline_edge_precision - 1.0).abs() < 1e-9);

    // 3. Shadow contrast ratio: flat lighting (~1.0) vs strong sunlit/shadowed contrast (~10.0).
    let flat = RgbaImage {
        width: 64,
        height: 64,
        rgba: vec![0u8; 64 * 64 * 4]
            .chunks_exact(4)
            .flat_map(|_| [120u8, 120, 120, 255])
            .collect(),
    };
    let mut shadowed = RgbaImage {
        width: 64,
        height: 64,
        rgba: Vec::with_capacity(64 * 64 * 4),
    };
    for y in 0..64u32 {
        for _ in 0..64u32 {
            let v = if y < 32 { 220u8 } else { 22u8 };
            shadowed.rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let m_shd = PassDecompMetrics::compare(&shadowed, &flat).expect("shadow contrast");
    assert!(
        (m_shd.ref_shadow_contrast_ratio - 1.0).abs() < 1e-6,
        "flat ratio={:?}",
        m_shd.ref_shadow_contrast_ratio
    );
    assert!(
        (m_shd.shadow_contrast_ratio - 10.0).abs() < 1e-6,
        "sunlit/shadow ratio={:?}",
        m_shd.shadow_contrast_ratio
    );

    // 4. HUD border p5 luma: crisp sRGB jet-black border over bright sky PASSES (~13.8/255),
    //    whereas linear-space alpha washout FAILS (> 25/255).
    let sky_rgb = [58u8, 98, 160]; // bright sky luma ~= 94/255
    let hud_srgb = make_synthetic_hud_over_sky(320, 180, sky_rgb, 0.85, false);
    let hud_linear = make_synthetic_hud_over_sky(320, 180, sky_rgb, 0.85, true);
    let m_srgb = PassDecompMetrics::compare(&hud_srgb, &hud_srgb).expect("crisp sRGB HUD");
    let m_linear = PassDecompMetrics::compare(&hud_linear, &hud_srgb).expect("linear HUD");
    assert!(
        (m_srgb.hud_border_p5_luma - 14.0).abs() < 3.0,
        "expected crisp sRGB HUD border p5 near ~13.8/255, got {:?}",
        m_srgb.hud_border_p5_luma
    );
    assert!(
        m_srgb.is_hud_border_crisp_srgb(),
        "crisp sRGB HUD border must pass p5 check (got {:?})",
        m_srgb.hud_border_p5_luma
    );
    assert!(
        m_linear.hud_border_p5_luma > 35.0,
        "expected linear-washed HUD border p5 > 35/255, got {:?}",
        m_linear.hud_border_p5_luma
    );
    assert!(
        !m_linear.is_hud_border_crisp_srgb(),
        "linear-washed HUD border must FAIL crisp p5 check (got {:?})",
        m_linear.hud_border_p5_luma
    );

    // 5. Paired bright/dark HUD reference alpha recovery on synthetic bright + dark frames.
    let hud_dark = make_synthetic_hud_over_sky(320, 180, [0, 0, 0], 0.85, false);
    let hud_stats =
        HudBrightDarkReferenceStats::compute(&hud_srgb, &hud_dark).expect("synthetic HUD stats");
    assert!(hud_stats.passes_crisp_srgb_check);
    assert!(hud_stats.isolated_border_pixels > 0);
    assert!(
        (hud_stats.eff_alpha_p50 - 0.85).abs() < 0.03,
        "expected recovered alpha ~0.85, got {:?}",
        hud_stats.eff_alpha_p50
    );
}

#[test]
fn synthetic_oracle_v3_pass_manifest_json_parsing_and_missing_dir_skip() {
    let unique = format!(
        "ow_oracle_v3_manifest_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let tmp_dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

    // 1. Missing passes_telemetry.json & hud_telemetry.json must return Ok(None) cleanly.
    assert_eq!(
        OracleV3PassManifest::load_from_dir(&tmp_dir).expect("missing passes manifest"),
        None
    );
    assert_eq!(
        OracleV3HudManifest::load_from_dir(&tmp_dir).expect("missing hud manifest"),
        None
    );

    // 2. Write synthetic passes_telemetry.json and hud_telemetry.json matching the exact
    //    ORACLE-LIVE-3 schema using invented synthetic maps & coordinates only (AGENTS.md Rules 1 & 9).
    let synth_passes_json = r#"{
      "captured_at": "2026-12-20T00:00:00+00:00",
      "resolution": [1280, 720],
      "fov_hfov_deg": 90,
      "bookmarks": {
        "ref_02": {
          "id": "ref_02",
          "label": "Synth Hub Square",
          "hud_visible": false,
          "weapon_visible": false,
          "camera_setup": {
            "ok": true,
            "target_eye": [-400.0, 820.0, 210.0],
            "actual_eye": [-400.0, 820.0, 210.0],
            "pawn_xyz": [-400.0, 820.0, 140.0],
            "base_eye_height": 70.0,
            "target_rot_u16": [64788, 32768, 0],
            "actual_rot_u16": [64788, 32768, 0],
            "FOVAngle": 58.71550750732422
          },
          "passes": {
            "final": {"file": "ref_02_final.png", "stats": {"width": 1280, "height": 720, "mean_luma": 120.5}},
            "nooutline": {"file": "ref_02_nooutline.png", "method": "EdgeDetection.bShowInGame=False", "stats": {"mean_luma": 122.1, "mad_vs_base": 1.6, "pct_px_gt5": 2.9}},
            "nopost": {"file": "ref_02_nopost.png", "method": "disable_pp", "stats": {"mean_luma": 123.0}},
            "nofog_nopost": {"file": "ref_02_nofog_nopost.png", "method": "show_fog", "stats": {"mean_luma": 118.4}},
            "nodshadow_nofog_nopost": {"captured": true, "file": "ref_02_nodshadow_nofog_nopost.png", "method": "show_dynamicshadows", "stats": {"mean_luma": 129.2}},
            "nodecals": {"captured": true, "file": "ref_02_nodecals.png", "method": "show_decals", "stats": {"mean_luma": 120.7}},
            "unlit": {"captured": false, "file": null, "method": "STRIPPED_IN_SHIPPING", "note": "stripped"}
          },
          "telemetry": {
            "camera": {
              "id": "ref_02",
              "map": "SynthHub_P",
              "eye_xyz": [-400.0, 820.0, 210.0],
              "rot_u16": [64788, 32768, 0],
              "FOVAngle": 58.71550750732422
            }
          }
        },
        "ref_01": {
          "id": "ref_01",
          "label": "Synth Frost Ridge",
          "hud_visible": false,
          "weapon_visible": false,
          "camera_setup": {
            "ok": true,
            "actual_eye": [1250.5, -480.25, 310.0],
            "pawn_xyz": [1250.5, -480.25, 240.0],
            "base_eye_height": 70.0,
            "actual_rot_u16": [0, 16384, 0],
            "FOVAngle": 58.71550750732422
          },
          "passes": {
            "final": {"file": "ref_01_final.png", "stats": {"mean_luma": 155.0}},
            "nooutline": {"file": "ref_01_nooutline.png", "stats": {"mean_luma": 156.5}},
            "nopost": {"file": "ref_01_nopost.png", "stats": {"mean_luma": 157.0}},
            "nofog_nopost": {"file": "ref_01_nofog_nopost.png", "stats": {"mean_luma": 141.0}},
            "nodshadow_nofog_nopost": {"captured": true, "file": "ref_01_nodshadow_nofog_nopost.png", "stats": {"mean_luma": 145.0}},
            "nodecals": {"captured": false, "file": null, "stats": null}
          },
          "telemetry": {
            "camera": {
              "id": "ref_01",
              "map": "SynthFrost_P",
              "eye_xyz": [1250.5, -480.25, 310.0],
              "rot_u16": [0, 16384, 0],
              "FOVAngle": 58.71550750732422
            }
          }
        }
      }
    }"#;

    let synth_hud_json = r#"{
      "captured_at": "2026-12-20T00:00:01+00:00",
      "hud_over_bright": {
        "file": "hud_over_bright.png",
        "stats": {"width": 1280, "height": 720, "mean_luma": 93.5}
      },
      "hud_over_dark": {
        "file": "hud_over_dark.png",
        "stats": {"width": 1280, "height": 720, "mean_luma": 6.8}
      },
      "telemetry": {
        "movie_explicit": {
          "bEnableGammaCorrection": false,
          "MovieInfo": "Synth_HUD.HUD"
        },
        "stage": {
          "Stage.scaleMode": {"num": NaN, "str": "exactFit"}
        }
      }
    }"#;

    std::fs::write(tmp_dir.join("passes_telemetry.json"), synth_passes_json)
        .expect("write synth passes_telemetry.json");
    std::fs::write(tmp_dir.join("hud_telemetry.json"), synth_hud_json)
        .expect("write synth hud_telemetry.json");

    let manifest = OracleV3PassManifest::load_from_dir(&tmp_dir)
        .expect("parse synthetic passes_telemetry.json")
        .expect("manifest must be Some");
    assert_eq!(manifest.resolution, [1280, 720]);
    assert_eq!(manifest.fov_hfov_deg, 90.0);
    assert_eq!(manifest.bookmarks.len(), 2);
    // Deterministic BTreeMap key order: ref_01 before ref_02.
    assert_eq!(manifest.bookmarks[0].id, "ref_01");
    assert_eq!(manifest.bookmarks[0].map, "SynthFrost_P");
    assert!(!manifest.bookmarks[0].hud_visible);
    assert!(!manifest.bookmarks[0].weapon_visible);
    assert_eq!(
        manifest.bookmarks[0].pass_file(OraclePassKind::Final),
        Some("ref_01_final.png")
    );
    assert_eq!(
        manifest.bookmarks[0].pass_file(OraclePassKind::NoDecals),
        None
    );

    assert_eq!(manifest.bookmarks[1].id, "ref_02");
    assert_eq!(manifest.bookmarks[1].map, "SynthHub_P");
    assert_eq!(
        manifest.bookmarks[1].pass_file(OraclePassKind::NoDecals),
        Some("ref_02_nodecals.png")
    );
    assert_eq!(manifest.captured_png_count(), 11);

    let twin_bm = manifest.bookmarks[0]
        .to_twin_camera_bookmark(manifest.fov_hfov_deg, manifest.resolution)
        .expect("convert to TwinCameraBookmark");
    let cam = twin_bm
        .to_openwillow_camera(manifest.resolution)
        .expect("convert to OpenWillowCameraSpec");
    assert!(cam.view_projection().is_some());

    let hud_manifest = OracleV3HudManifest::load_from_dir(&tmp_dir)
        .expect("parse synthetic hud_telemetry.json")
        .expect("hud manifest must be Some");
    assert_eq!(hud_manifest.bright_file, "hud_over_bright.png");
    assert_eq!(hud_manifest.dark_file, "hud_over_dark.png");
    assert_eq!(hud_manifest.b_enable_gamma_correction, Some(false));
    assert_eq!(hud_manifest.movie_info.as_deref(), Some("Synth_HUD.HUD"));

    let _ = std::fs::remove_dir_all(&tmp_dir);

    // 3. Strict refusal of malformed manifests.
    let bad_manifests = [
        r#"{"bookmarks": {}}"#,
        r#"{"resolution": [0, 720], "bookmarks": {"ref_01": {"map":"M","eye":[0,0,0],"rot_u16":[0,0,0],"passes":{"final":{"file":"a.png"}}}}}"#,
        r#"{"fov_hfov_deg": 200, "bookmarks": {"ref_01": {"map":"M","eye":[0,0,0],"rot_u16":[0,0,0],"passes":{"final":{"file":"a.png"}}}}}"#,
        r#"{"bookmarks": {"ref_01": {"map":"M","eye":[0,0,0],"rot_u16":[70000,0,0],"passes":{"final":{"file":"a.png"}}}}}"#,
    ];
    for bad in bad_manifests {
        assert!(
            OracleV3PassManifest::parse(bad).is_err(),
            "expected refusal for malformed manifest: {bad}"
        );
    }
}

// ============================================================================
// 10. Real-Install ORACLE-LIVE-3 Pass-by-Pass Parity Scoreboard (`#[ignore]`)
// ============================================================================

#[test]
#[ignore = "requires local installed Borderlands 2 packages and local/realgame/oracle_v3_passes/"]
fn oracle_v3_pass_by_pass_parity_scoreboard() {
    let Some(passes_dir) = discover_oracle_v3_passes_dir() else {
        eprintln!(
            "Skipping oracle_v3_pass_by_pass_parity_scoreboard: local/realgame/oracle_v3_passes/passes_telemetry.json \
             not found (set OPENWILLOW_ORACLE_V3_PASSES_DIR on machines with ORACLE-LIVE-3 captures)."
        );
        return;
    };
    let Some(install_root) = discover_bl2_install_root() else {
        eprintln!(
            "Skipping oracle_v3_pass_by_pass_parity_scoreboard: Borderlands 2 install not found \
             (set OW_GAME_DIR / OPENWILLOW_BL2 / OW_BL2_ROOT)."
        );
        return;
    };
    let install = ow_host::find_install(&install_root).expect("valid BL2 install");
    let manifest = OracleV3PassManifest::load_from_dir(&passes_dir)
        .unwrap_or_else(|e| panic!("failed loading ORACLE-LIVE-3 manifest: {e}"))
        .expect("passes_telemetry.json verified present");
    let hud_manifest = OracleV3HudManifest::load_from_dir(&passes_dir)
        .unwrap_or_else(|e| panic!("failed loading hud_telemetry.json: {e}"));

    let out_dir = discover_oracle_v3_out_dir();
    let skip_render = oracle_v3_skip_render_requested();

    eprintln!(
        "\nORACLE-LIVE-3 manifest: {} ({} bookmarks, {} captured pass PNGs, {}x{}, HFOV={} deg, out_dir={}, render={})",
        passes_dir.display(),
        manifest.bookmarks.len(),
        manifest.captured_png_count(),
        manifest.resolution[0],
        manifest.resolution[1],
        fmt_f(manifest.fov_hfov_deg, 1),
        out_dir.display(),
        !skip_render
    );

    // 1. Decode and dimension-verify EVERY captured ORACLE-LIVE-3 pass PNG.
    let mut ref_images: BTreeMap<(String, OraclePassKind), RgbaImage> = BTreeMap::new();
    let mut decoded_ref_pngs = 0usize;
    for bm in &manifest.bookmarks {
        assert!(
            !bm.hud_visible && !bm.weapon_visible,
            "{} must be HUD-less and weapon-less in ORACLE-LIVE-3 (hud={}, weapon={})",
            bm.id,
            bm.hud_visible,
            bm.weapon_visible
        );
        for pass in OraclePassKind::ALL_KNOWN {
            if let Some(rel_file) = bm.pass_file(pass) {
                let full_path = passes_dir.join(rel_file);
                let img = decode_png_file(&full_path).unwrap_or_else(|e| {
                    panic!(
                        "failed decoding ORACLE-LIVE-3 ref PNG {} ({} {}): {e}",
                        full_path.display(),
                        bm.id,
                        pass.key()
                    )
                });
                assert_eq!(
                    [img.width, img.height],
                    manifest.resolution,
                    "unexpected dimensions for {rel_file}"
                );
                ref_images.insert((bm.id.clone(), pass), img);
                decoded_ref_pngs += 1;
            }
        }
    }

    // 2. Build camera specs for all bookmarks and group by map so each map loads once.
    let specs: Vec<OpenWillowCameraSpec> = manifest
        .bookmarks
        .iter()
        .map(|bm| {
            let twin = bm
                .to_twin_camera_bookmark(manifest.fov_hfov_deg, manifest.resolution)
                .unwrap_or_else(|| panic!("bookmark {} missing 'final' pass", bm.id));
            let spec = twin
                .to_openwillow_camera(manifest.resolution)
                .unwrap_or_else(|e| panic!("camera conversion failed for {}: {e}", bm.id));
            if let Some(rec_vfov) = bm.recorded_vfov_deg {
                assert!(
                    (spec.vfov_deg - rec_vfov).abs() < 0.05,
                    "{} HFOV->VFOV mismatch: computed={:?}, recorded={:?}",
                    bm.id,
                    spec.vfov_deg,
                    rec_vfov
                );
            }
            assert!(
                spec.view_projection().is_some(),
                "{} view_projection is non-finite",
                bm.id
            );
            spec
        })
        .collect();

    let mut by_map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, bm) in manifest.bookmarks.iter().enumerate() {
        by_map.entry(bm.map.clone()).or_default().push(idx);
    }

    // 3. Render OpenWillow passes offscreen (or load cached PNGs if SKIP_RENDER=1).
    let mut ow_images: BTreeMap<(String, OraclePassKind), RgbaImage> = BTreeMap::new();
    if !skip_render {
        let gpu = HeadlessGpu::init().expect("headless wgpu device init");
        for (map_name, indices) in &by_map {
            let (resolved_map, map_file) = resolve_map(&install.cooked, map_name)
                .unwrap_or_else(|e| panic!("resolve_map({map_name}): {e}"));
            let pkg_name = PackageName::parse(&resolved_map)
                .unwrap_or_else(|e| panic!("invalid map package name {resolved_map}: {e:?}"));
            let mut defs = DefStore::open(
                install.cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .unwrap_or_else(|e| panic!("DefStore::open: {e}"));
            let mut space = ObjectSpace::new();
            let assets = SceneAssets::new(install.cooked.clone());
            let mut scene =
                Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_file.as_deref())
                    .unwrap_or_else(|e| panic!("Scene::load_at({resolved_map}): {e}"));
            let _ = scene.synthesize_interactive_object_definition_placements(&mut defs, &mut space);

            let map_shots: Vec<(&OracleV3Bookmark, &OpenWillowCameraSpec)> = indices
                .iter()
                .map(|&i| (&manifest.bookmarks[i], &specs[i]))
                .collect();
            let rendered = render_oracle_v3_map_passes_headless(
                &gpu,
                &resolved_map,
                &mut defs,
                &mut space,
                &scene,
                &out_dir,
                &map_shots,
            )
            .unwrap_or_else(|e| panic!("headless pass render failed on {resolved_map}: {e}"));
            for (k, img) in rendered {
                ow_images.insert(k, img);
            }
        }
    } else {
        for bm in &manifest.bookmarks {
            for pass in OraclePassKind::DECOMP_PASSES {
                let path = out_dir.join(format!("ow_{}_{}.png", bm.id, pass.key()));
                if path.is_file() {
                    let img = decode_png_file(&path)
                        .unwrap_or_else(|e| panic!("decoding cached {}: {e}", path.display()));
                    ow_images.insert((bm.id.clone(), pass), img);
                }
            }
        }
    }

    // 4. Print Table 1: Clean HUD-less, Weapon-less `final` Pass Baseline Scoreboard.
    eprintln!(
        "\n=== ORACLE-LIVE-3 Clean HUD-less / Weapon-less `final` Baseline Scoreboard (UNVERIFIED host diagnostics) ==="
    );
    eprintln!(
        "{:<6} | {:<15} | {:>7} | {:>7} | {:>7} | {:>8} | {:>7} | {:>7} | {:>6} | {:>6} | {:>13}",
        "Shot",
        "Map",
        "dLuma",
        "LumaMAE",
        "RgbMAE",
        "SkyChr",
        "SSIM",
        "BlkCorr",
        "InkIoU",
        "InkP5",
        "ShdRat(OW/R)"
    );
    let mut final_metrics = Vec::new();
    for bm in &manifest.bookmarks {
        let ref_fin = ref_images
            .get(&(bm.id.clone(), OraclePassKind::Final))
            .expect("ref final decoded");
        let ref_noo = ref_images.get(&(bm.id.clone(), OraclePassKind::NoOutline));
        let ow_fin = ow_images.get(&(bm.id.clone(), OraclePassKind::Final));
        let ow_noo = ow_images.get(&(bm.id.clone(), OraclePassKind::NoOutline));
        if let Some(ow_f) = ow_fin {
            let m = PassDecompMetrics::compare_with_ink_isolation(ow_f, ref_fin, ref_noo, ow_noo)
                .unwrap_or_else(|e| panic!("final metrics failed for {}: {e}", bm.id));
            assert!(m.ssim.is_finite() && (-1.0..=1.0).contains(&m.ssim));
            assert!(m.luma_mae.is_finite() && (0.0..=1.0).contains(&m.luma_mae));
            assert!(m.rgb_mae.is_finite() && (0.0..=1.0).contains(&m.rgb_mae));
            assert!(m.outline_edge_iou.is_finite() && (0.0..=1.0).contains(&m.outline_edge_iou));
            assert!(m.shadow_contrast_ratio.is_finite() && m.shadow_contrast_ratio >= 0.0);
            eprintln!(
                "{:<6} | {:<15} | {:>7} | {:>7} | {:>7} | {:>8} | {:>7} | {:>7} | {:>6} | {:>6} | {:>6}/{:<6}",
                bm.id,
                bm.map,
                fmt_f(m.d_luma, 4),
                fmt_f(m.luma_mae, 4),
                fmt_f(m.rgb_mae, 4),
                fmt_f(m.sky_chroma, 4),
                fmt_f(m.ssim, 4),
                fmt_f(m.blk_corr, 4),
                fmt_f(m.outline_edge_iou, 4),
                fmt_f(m.dark_edge_p5, 1),
                fmt_f(m.shadow_contrast_ratio, 2),
                fmt_f(m.ref_shadow_contrast_ratio, 2),
            );
            final_metrics.push(m);
        } else {
            eprintln!(
                "{:<6} | {:<15} | {:>7} | {:>7} | {:>7} | {:>8} | {:>7} | {:>7} | {:>6} | {:>6} | {:>13}",
                bm.id, bm.map, "-", "-", "-", "-", "-", "-", "-", "-", "pending"
            );
        }
    }
    if !final_metrics.is_empty() {
        let inv = 1.0 / (final_metrics.len() as f64);
        let mean_dl = final_metrics.iter().map(|m| m.d_luma).sum::<f64>() * inv;
        let mean_lm = final_metrics.iter().map(|m| m.luma_mae).sum::<f64>() * inv;
        let mean_rm = final_metrics.iter().map(|m| m.rgb_mae).sum::<f64>() * inv;
        let mean_sc = final_metrics.iter().map(|m| m.sky_chroma).sum::<f64>() * inv;
        let mean_ss = final_metrics.iter().map(|m| m.ssim).sum::<f64>() * inv;
        let mean_bc = final_metrics.iter().map(|m| m.blk_corr).sum::<f64>() * inv;
        let mean_iou = final_metrics.iter().map(|m| m.outline_edge_iou).sum::<f64>() * inv;
        let mean_p5 = final_metrics.iter().map(|m| m.dark_edge_p5).sum::<f64>() * inv;
        let mean_sh_ow = final_metrics
            .iter()
            .map(|m| m.shadow_contrast_ratio)
            .sum::<f64>()
            * inv;
        let mean_sh_ref = final_metrics
            .iter()
            .map(|m| m.ref_shadow_contrast_ratio)
            .sum::<f64>()
            * inv;
        eprintln!(
            "{:<6} | {:<15} | {:>7} | {:>7} | {:>7} | {:>8} | {:>7} | {:>7} | {:>6} | {:>6} | {:>6}/{:<6}",
            "MEAN",
            format!("({} shots)", final_metrics.len()),
            fmt_f(mean_dl, 4),
            fmt_f(mean_lm, 4),
            fmt_f(mean_rm, 4),
            fmt_f(mean_sc, 4),
            fmt_f(mean_ss, 4),
            fmt_f(mean_bc, 4),
            fmt_f(mean_iou, 4),
            fmt_f(mean_p5, 1),
            fmt_f(mean_sh_ow, 2),
            fmt_f(mean_sh_ref, 2),
        );
    }

    // 5. Print Table 2: Full Pass-by-Pass Decomposition Scoreboard (all 26 bookmark pass PNGs).
    eprintln!(
        "\n=== ORACLE-LIVE-3 Pass-by-Pass Decomposition Matrix (OW vs BL2 per pass; UNVERIFIED host diagnostics) ==="
    );
    eprintln!(
        "{:<6} | {:<23} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>13} | {}",
        "Shot",
        "Pass",
        "dLuma",
        "LumaMAE",
        "RgbMAE",
        "SkyChr",
        "SSIM",
        "BlkCorr",
        "ShdRat(OW/R)",
        "BL2 Pass Delta vs final"
    );
    let mut pass_totals: BTreeMap<OraclePassKind, Vec<PassDecompMetrics>> = BTreeMap::new();
    for bm in &manifest.bookmarks {
        let ref_fin = ref_images
            .get(&(bm.id.clone(), OraclePassKind::Final))
            .expect("ref final present");
        let ref_noo = ref_images.get(&(bm.id.clone(), OraclePassKind::NoOutline));
        for pass in OraclePassKind::ALL_KNOWN {
            let Some(ref_pass) = ref_images.get(&(bm.id.clone(), pass)) else {
                continue;
            };
            let bl2_delta = PassDecompMetrics::compare(ref_pass, ref_fin)
                .unwrap_or_else(|e| panic!("BL2 delta failed for {} {}: {e}", bm.id, pass.key()));
            let bl2_note = if pass == OraclePassKind::Final {
                format!("ref base (p90/p10={})", fmt_f(bl2_delta.shadow_contrast_ratio, 2))
            } else {
                format!(
                    "dLuma={} rgbMAE={} SSIM={}",
                    fmt_f(bl2_delta.d_luma, 4),
                    fmt_f(bl2_delta.rgb_mae, 4),
                    fmt_f(bl2_delta.ssim, 4)
                )
            };
            if let Some(ow_pass) = ow_images.get(&(bm.id.clone(), pass)) {
                let m = if pass == OraclePassKind::Final {
                    let ow_noo = ow_images.get(&(bm.id.clone(), OraclePassKind::NoOutline));
                    PassDecompMetrics::compare_with_ink_isolation(
                        ow_pass, ref_pass, ref_noo, ow_noo,
                    )
                } else {
                    PassDecompMetrics::compare(ow_pass, ref_pass)
                }
                .unwrap_or_else(|e| panic!("pass metrics failed for {} {}: {e}", bm.id, pass.key()));
                assert!(m.ssim.is_finite() && (-1.0..=1.0).contains(&m.ssim));
                eprintln!(
                    "{:<6} | {:<23} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>6}/{:<6} | {}",
                    bm.id,
                    pass.key(),
                    fmt_f(m.d_luma, 4),
                    fmt_f(m.luma_mae, 4),
                    fmt_f(m.rgb_mae, 4),
                    fmt_f(m.sky_chroma, 4),
                    fmt_f(m.ssim, 4),
                    fmt_f(m.blk_corr, 4),
                    fmt_f(m.shadow_contrast_ratio, 2),
                    fmt_f(m.ref_shadow_contrast_ratio, 2),
                    bl2_note
                );
                pass_totals.entry(pass).or_default().push(m);
            } else {
                eprintln!(
                    "{:<6} | {:<23} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>6}/{:<6} | {}",
                    bm.id,
                    pass.key(),
                    "-",
                    "-",
                    "-",
                    "-",
                    "-",
                    "-",
                    "-",
                    fmt_f(bl2_delta.shadow_contrast_ratio, 2),
                    bl2_note
                );
            }
        }
    }
    if !pass_totals.is_empty() {
        eprintln!("\n--- Per-Pass Mean Summary Across Bookmarks (UNVERIFIED host diagnostics) ---");
        eprintln!(
            "{:<23} | {:>5} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>13}",
            "Pass", "Shots", "dLuma", "LumaMAE", "RgbMAE", "SkyChr", "SSIM", "BlkCorr", "ShdRat(OW/R)"
        );
        for (pass, items) in &pass_totals {
            let inv = 1.0 / (items.len() as f64);
            eprintln!(
                "{:<23} | {:>5} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>7} | {:>6}/{:<6}",
                pass.key(),
                items.len(),
                fmt_f(items.iter().map(|m| m.d_luma).sum::<f64>() * inv, 4),
                fmt_f(items.iter().map(|m| m.luma_mae).sum::<f64>() * inv, 4),
                fmt_f(items.iter().map(|m| m.rgb_mae).sum::<f64>() * inv, 4),
                fmt_f(items.iter().map(|m| m.sky_chroma).sum::<f64>() * inv, 4),
                fmt_f(items.iter().map(|m| m.ssim).sum::<f64>() * inv, 4),
                fmt_f(items.iter().map(|m| m.blk_corr).sum::<f64>() * inv, 4),
                fmt_f(
                    items.iter().map(|m| m.shadow_contrast_ratio).sum::<f64>() * inv,
                    2
                ),
                fmt_f(
                    items
                        .iter()
                        .map(|m| m.ref_shadow_contrast_ratio)
                        .sum::<f64>()
                        * inv,
                    2
                ),
            );
        }
    }

    // 6. Measure & print `hud_over_bright.png` vs `hud_over_dark.png` ground-truth HUD reference stats.
    let (bright_name, dark_name, gamma_flag) = match hud_manifest.as_ref() {
        Some(hm) => (
            hm.bright_file.as_str(),
            hm.dark_file.as_str(),
            hm.b_enable_gamma_correction,
        ),
        None => ("hud_over_bright.png", "hud_over_dark.png", None),
    };
    let bright_path = passes_dir.join(bright_name);
    let dark_path = passes_dir.join(dark_name);
    let mut hud_pngs_verified = 0usize;
    if bright_path.is_file() && dark_path.is_file() {
        let hud_bright = decode_png_file(&bright_path)
            .unwrap_or_else(|e| panic!("failed decoding {}: {e}", bright_path.display()));
        let hud_dark = decode_png_file(&dark_path)
            .unwrap_or_else(|e| panic!("failed decoding {}: {e}", dark_path.display()));
        hud_pngs_verified = 2;
        let hs = HudBrightDarkReferenceStats::compute(&hud_bright, &hud_dark)
            .expect("HUD bright/dark stats");
        assert!(
            hs.passes_crisp_srgb_check,
            "ORACLE-LIVE-3 reference hud_over_bright.png unexpectedly exceeded crisp sRGB threshold: p5={:?}",
            hs.hud_border_p5_luma
        );
        eprintln!(
            "\n=== ORACLE-LIVE-3 HUD Ground-Truth Reference (`{bright_name}` vs `{dark_name}`, for W8-2 verification) ==="
        );
        eprintln!(
            "Resolution: {}x{} | bEnableGammaCorrection: {:?} | Bright mean luma: {} | Dark mean luma: {} | Sky median luma: {}",
            hs.width,
            hs.height,
            gamma_flag,
            fmt_f(hs.bright_mean_luma, 2),
            fmt_f(hs.dark_mean_luma, 2),
            fmt_f(hs.sky_median_luma, 2),
        );
        eprintln!(
            "HUD border p5 luma (3 bottom bar crops, target ~13.8/255, UNVERIFIED crisp max <= {}): {} [{}]",
            fmt_f(HUD_BORDER_P5_CRISP_MAX_LUMA_255_UNVERIFIED, 1),
            fmt_f(hs.hud_border_p5_luma, 2),
            if hs.passes_crisp_srgb_check {
                "CRISP_SRGB_OK"
            } else {
                "LINEAR_WASHOUT_WARN"
            }
        );
        eprintln!(
            "Per-widget bright p5 luma: XP_bar={} | Health/Shield={} | Ammo={} | Minimap={}",
            fmt_f(hs.xp_bar_p5_luma, 2),
            fmt_f(hs.health_shield_p5_luma, 2),
            fmt_f(hs.ammo_p5_luma, 2),
            fmt_f(hs.minimap_p5_luma, 2),
        );
        eprintln!(
            "Isolated dark HUD border pixels (n={}): bright p5={} p50={} mean={} | recovered eff_alpha p50={} p95={}",
            hs.isolated_border_pixels,
            fmt_f(hs.isolated_border_p5_luma, 2),
            fmt_f(hs.isolated_border_p50_luma, 2),
            fmt_f(hs.isolated_border_mean_luma, 2),
            fmt_f(hs.eff_alpha_p50, 3),
            fmt_f(hs.eff_alpha_p95, 3),
        );
    }

    let total_verified_pngs = decoded_ref_pngs + hud_pngs_verified;
    eprintln!(
        "\nORACLE-LIVE-3 Summary: {}/{} bookmarks rendered & scored, {} total ground-truth PNGs decoded & verified ({} pass PNGs + {} HUD PNGs).",
        final_metrics.len(),
        manifest.bookmarks.len(),
        total_verified_pngs,
        decoded_ref_pngs,
        hud_pngs_verified
    );
    assert!(
        total_verified_pngs >= manifest.captured_png_count(),
        "expected every captured manifest PNG to be decoded"
    );
}
