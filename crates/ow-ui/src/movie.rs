//! Owner: lane W7-UI / H5-RUFFLE-DEPS. The engine-agnostic `MoviePlayer` trait and GFx bridge types
//! (`docs/rust-port/ARCHITECTURE.md` section 3.9, `docs/verification/NATIVE_GFX_BRIDGE.md`).
//!
//! `ow-ui` defines the UI movie contract and calls only [`MoviePlayer`]; the concrete host backend
//! (Ruffle on `wgpu` in `ow-host`) implements this trait above the simulation boundary (architecture R1).
//!
//! **Status: UNVERIFIED in the running game.** Every GFx / Scaleform bridge rule encoded here comes from
//! the clean-room native analysis in `docs/verification/NATIVE_GFX_BRIDGE.md` and has not been confirmed
//! against the running game via `bl-sdk`.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::rc::Rc;

use ow_core::num::trunc_i32_f64;
use ow_core::{DetMap, Missing, NotYet, OrderedMap, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::StructId;
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

/// Verification record naming the GFx bridge contract implemented here.
pub const GFX_BRIDGE_RECORD: &str = "docs/verification/NATIVE_GFX_BRIDGE.md";

/// Opaque handle to a loaded Flash / Scaleform movie inside a [`MoviePlayer`] implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MovieHandle(u64);

impl MovieHandle {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Opaque identity handle for an ActionScript object, array, or display object owned by a loaded movie.
///
/// Per `NATIVE_GFX_BRIDGE.md` ("Wrapper objects", UNVERIFIED), each `GFxObject` script wrapper wraps one
/// ActionScript value and multiple wrappers may refer to the same underlying ActionScript object; compare
/// ActionScript object identity with this handle rather than by wrapper object identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AsObjectHandle(u64);

impl AsObjectHandle {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Which kind of ActionScript heap object an [`AsObjectHandle`] refers to (`NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsObjectKind {
    Object,
    Array,
    /// A MovieClip or TextField display object (required for `GFxObject.SetText` display-object gating).
    DisplayObject,
}

/// The `GFxMoviePlayer.ASType` enum tag values (confirmed from the package in `NATIVE_GFX_BRIDGE.md`;
/// runtime conversion behaviour remains UNVERIFIED in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum AsType {
    #[default]
    Undefined = 0,
    Null = 1,
    Number = 2,
    String = 3,
    Boolean = 4,
    Max = 5,
}

impl AsType {
    /// Converts a raw `ASType` byte (`0..=5`) into [`AsType`], refusing any out-of-range value.
    pub const fn from_byte(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Undefined),
            1 => Some(Self::Null),
            2 => Some(Self::Number),
            3 => Some(Self::String),
            4 => Some(Self::Boolean),
            5 => Some(Self::Max),
            _ => None,
        }
    }

    pub const fn as_byte(self) -> u8 {
        self as u8
    }
}

/// An ActionScript value exchanged across the [`MoviePlayer`] boundary (`NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
///
/// Numbers are always 64-bit IEEE floats on the ActionScript side (the script `ASValue.N` field widens to
/// `f64` on entry and narrows back to `f32` on exit). Structured records use [`OrderedMap`] so field
/// declaration order is preserved deterministically (architecture rule N7).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum AsValue {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Object(AsObjectHandle),
    Array(Vec<AsValue>),
    Record(OrderedMap<String, AsValue>),
}

impl AsValue {
    /// Validates that this value (and any nested array elements or record fields) contains no non-finite
    /// floating-point numbers. Call during write-free preflight before touching player state.
    pub fn validate_finite(&self, operation: &'static str) -> Result<(), MovieError> {
        match self {
            AsValue::Number(n) if !n.is_finite() => Err(MovieError::InvalidArgument {
                operation,
                reason: "ActionScript number must be finite".to_string(),
            }),
            AsValue::Array(items) => {
                for item in items {
                    item.validate_finite(operation)?;
                }
                Ok(())
            }
            AsValue::Record(fields) => {
                for (_, value) in fields.iter() {
                    value.validate_finite(operation)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Converts an ActionScript value into the script struct [`AsScriptValue`] following `NATIVE_GFX_BRIDGE.md`
    /// (`GFxMoviePlayer.Invoke` and `GFxMoviePlayer.GetVariable`, UNVERIFIED): null, boolean, number (narrowed
    /// to `f32`), and string map to their `ASType` variants; undefined, objects, arrays, and records become an
    /// all-zero `AS_Undefined` value.
    pub fn to_script_value(&self) -> AsScriptValue {
        match self {
            AsValue::Null => AsScriptValue::null(),
            AsValue::Bool(b) => AsScriptValue::boolean(*b),
            AsValue::Number(n) => {
                if !n.is_finite() {
                    return AsScriptValue::undefined();
                }
                let narrowed = *n as f32;
                if narrowed.is_finite() {
                    AsScriptValue::number(narrowed)
                } else {
                    AsScriptValue::undefined()
                }
            }
            AsValue::String(s) => AsScriptValue::string(s.clone()),
            AsValue::Undefined | AsValue::Object(_) | AsValue::Array(_) | AsValue::Record(_) => {
                AsScriptValue::undefined()
            }
        }
    }

    /// Truncates an ActionScript number toward zero to `i32` through `ow_core::num::trunc_i32_f64`
    /// (`NATIVE_GFX_BRIDGE.md` "Locale of numbers", UNVERIFIED; architecture rule N5 avoids raw `as i32`).
    pub fn to_as_int(&self) -> Option<i32> {
        match self {
            AsValue::Number(n) if n.is_finite() => Some(trunc_i32_f64(*n)),
            _ => None,
        }
    }

    /// Extracts the low 8 bits of the truncated ActionScript number (`NATIVE_GFX_BRIDGE.md` "Locale of numbers",
    /// UNVERIFIED).
    pub fn to_as_byte(&self) -> Option<u8> {
        self.to_as_int().map(|v| (v as u32 & 0xFF) as u8)
    }

    /// Narrows an ActionScript number to `f32` (`NATIVE_GFX_BRIDGE.md` "Locale of numbers", UNVERIFIED).
    /// Returns `None` when the source or narrowed `f32` is non-finite (e.g. `f64` overflow past `f32::MAX`).
    pub fn to_as_float(&self) -> Option<f32> {
        match self {
            AsValue::Number(n) if n.is_finite() => {
                let narrowed = *n as f32;
                narrowed.is_finite().then_some(narrowed)
            }
            _ => None,
        }
    }
}

/// Rust mirror of the UnrealScript struct `GFxMoviePlayer.ASValue` (`NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AsScriptValue {
    pub kind: AsType,
    pub b: bool,
    pub n: f32,
    pub s: String,
}

impl AsScriptValue {
    pub fn undefined() -> Self {
        Self {
            kind: AsType::Undefined,
            b: false,
            n: 0.0,
            s: String::new(),
        }
    }

    pub fn null() -> Self {
        Self {
            kind: AsType::Null,
            b: false,
            n: 0.0,
            s: String::new(),
        }
    }

    pub fn boolean(b: bool) -> Self {
        Self {
            kind: AsType::Boolean,
            b,
            n: 0.0,
            s: String::new(),
        }
    }

    pub fn number(n: f32) -> Self {
        Self {
            kind: AsType::Number,
            b: false,
            n,
            s: String::new(),
        }
    }

    pub fn string(s: impl Into<String>) -> Self {
        Self {
            kind: AsType::String,
            b: false,
            n: 0.0,
            s: s.into(),
        }
    }

    /// Converts a script `ASValue` into [`AsValue`] (`NATIVE_GFX_BRIDGE.md` `Invoke` / `SetVariable`, UNVERIFIED).
    /// Rejects non-finite `n` when `kind == AsType::Number` during preflight.
    pub fn to_as_value(&self, operation: &'static str) -> Result<AsValue, MovieError> {
        match self.kind {
            AsType::Null => Ok(AsValue::Null),
            AsType::Boolean => Ok(AsValue::Bool(self.b)),
            AsType::Number => {
                if !self.n.is_finite() {
                    return Err(MovieError::InvalidArgument {
                        operation,
                        reason: "ASValue.N must be finite".to_string(),
                    });
                }
                Ok(AsValue::Number(f64::from(self.n)))
            }
            AsType::String => Ok(AsValue::String(self.s.clone())),
            AsType::Undefined | AsType::Max => Ok(AsValue::Undefined),
        }
    }
}

/// Strictly reads a `GFxMoviePlayer.ASValue` script [`Value::Struct`] from `space`.
///
/// Validates that the struct layout exists, that each of `Type`, `B`, `N`, and `S` is a scalar field
/// (`array_dim == 1`) with its exact expected property kind (`Byte`, `Bool`, `Float`, `Str`), that `Type`
/// is a valid `ASType` byte (`0..=5`), and that `N` is finite. Performs no heap writes.
pub fn read_script_as_value(
    space: &ObjectSpace,
    value: &Value,
    operation: &'static str,
) -> Result<AsScriptValue, MovieError> {
    let Value::Struct(sv) = value else {
        return Err(MovieError::BadScriptStruct {
            operation,
            reason: format!("expected ASValue struct, got {}", value.kind_name()),
        });
    };
    let layout = space
        .classes
        .struct_layout(sv.ty)
        .ok_or_else(|| MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct layout is not registered".to_string(),
        })?;
    let expected_slots = layout.slot_count() as usize;
    if sv.fields.len() != expected_slots {
        return Err(MovieError::BadScriptStruct {
            operation,
            reason: format!(
                "ASValue struct has {} slots, expected {}",
                sv.fields.len(),
                expected_slots
            ),
        });
    }

    let mut kind: Option<AsType> = None;
    let mut b: Option<bool> = None;
    let mut n: Option<f32> = None;
    let mut s: Option<String> = None;

    for (slot_u32, field) in layout.fields() {
        let name = space.names.text(field.name);
        let slot = slot_u32 as usize;
        let check_scalar = |expected: &str| -> Result<(), MovieError> {
            if field.array_dim != 1 {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!(
                        "ASValue.{name} must be scalar (array_dim == 1), got {}",
                        field.array_dim
                    ),
                });
            }
            if slot >= sv.fields.len() {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.{name} slot out of range for {expected}"),
                });
            }
            Ok(())
        };

        if name.eq_ignore_ascii_case("Type") {
            check_scalar("Byte")?;
            if !matches!(field.kind, PropKind::Byte { .. }) {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.Type must be Byte, got {:?}", field.kind),
                });
            }
            let Value::Byte(raw) = sv.fields[slot] else {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!(
                        "ASValue.Type value must be Byte, got {}",
                        sv.fields[slot].kind_name()
                    ),
                });
            };
            kind = Some(
                AsType::from_byte(raw).ok_or_else(|| MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.Type byte {raw} is outside ASType 0..=5"),
                })?,
            );
        } else if name.eq_ignore_ascii_case("B") {
            check_scalar("Bool")?;
            if field.kind != PropKind::Bool {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.B must be Bool, got {:?}", field.kind),
                });
            }
            let Value::Bool(flag) = sv.fields[slot] else {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!(
                        "ASValue.B value must be Bool, got {}",
                        sv.fields[slot].kind_name()
                    ),
                });
            };
            b = Some(flag);
        } else if name.eq_ignore_ascii_case("N") {
            check_scalar("Float")?;
            if field.kind != PropKind::Float {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.N must be Float, got {:?}", field.kind),
                });
            }
            let Value::Float(num) = sv.fields[slot] else {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!(
                        "ASValue.N value must be Float, got {}",
                        sv.fields[slot].kind_name()
                    ),
                });
            };
            if !num.is_finite() {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: "ASValue.N must be finite".to_string(),
                });
            }
            n = Some(num);
        } else if name.eq_ignore_ascii_case("S") {
            check_scalar("Str")?;
            if field.kind != PropKind::Str {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.S must be Str, got {:?}", field.kind),
                });
            }
            let Value::Str(ref text) = sv.fields[slot] else {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!(
                        "ASValue.S value must be Str, got {}",
                        sv.fields[slot].kind_name()
                    ),
                });
            };
            s = Some(text.to_string());
        }
    }

    Ok(AsScriptValue {
        kind: kind.ok_or_else(|| MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct missing Type field".to_string(),
        })?,
        b: b.ok_or_else(|| MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct missing B field".to_string(),
        })?,
        n: n.ok_or_else(|| MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct missing N field".to_string(),
        })?,
        s: s.ok_or_else(|| MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct missing S field".to_string(),
        })?,
    })
}

/// Builds a `GFxMoviePlayer.ASValue` script [`Value::Struct`] for `struct_id` after validating its layout
/// and field types (`array_dim == 1`, exact kinds, finite `val.n`). Performs no heap writes.
pub fn write_script_as_value(
    space: &ObjectSpace,
    struct_id: StructId,
    val: &AsScriptValue,
    operation: &'static str,
) -> Result<Value, MovieError> {
    if !val.n.is_finite() {
        return Err(MovieError::InvalidArgument {
            operation,
            reason: "ASValue.N must be finite".to_string(),
        });
    }
    let layout = space
        .classes
        .struct_layout(struct_id)
        .ok_or_else(|| MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct layout is not registered".to_string(),
        })?;
    let Value::Struct(default_sv) = layout.zero() else {
        return Err(MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct layout is declared but not defined".to_string(),
        });
    };
    let mut fields = default_sv.fields.clone();
    let mut saw_type = false;
    let mut saw_b = false;
    let mut saw_n = false;
    let mut saw_s = false;

    for (slot_u32, field) in layout.fields() {
        let name = space.names.text(field.name);
        let slot = slot_u32 as usize;
        let check_scalar_dim = || -> Result<(), MovieError> {
            if field.array_dim != 1 {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!(
                        "ASValue.{name} must be scalar (array_dim == 1), got {}",
                        field.array_dim
                    ),
                });
            }
            if slot >= fields.len() {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.{name} slot {slot} out of range (len {})", fields.len()),
                });
            }
            Ok(())
        };

        if name.eq_ignore_ascii_case("Type") {
            check_scalar_dim()?;
            if !matches!(field.kind, PropKind::Byte { .. }) {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.{name} must be Byte, got {:?}", field.kind),
                });
            }
            fields[slot] = Value::Byte(val.kind.as_byte());
            saw_type = true;
        } else if name.eq_ignore_ascii_case("B") {
            check_scalar_dim()?;
            if field.kind != PropKind::Bool {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.{name} must be Bool, got {:?}", field.kind),
                });
            }
            fields[slot] = Value::Bool(val.b);
            saw_b = true;
        } else if name.eq_ignore_ascii_case("N") {
            check_scalar_dim()?;
            if field.kind != PropKind::Float {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.{name} must be Float, got {:?}", field.kind),
                });
            }
            fields[slot] = Value::Float(val.n);
            saw_n = true;
        } else if name.eq_ignore_ascii_case("S") {
            check_scalar_dim()?;
            if field.kind != PropKind::Str {
                return Err(MovieError::BadScriptStruct {
                    operation,
                    reason: format!("ASValue.{name} must be Str, got {:?}", field.kind),
                });
            }
            fields[slot] = Value::string(&val.s);
            saw_s = true;
        }
    }

    if !(saw_type && saw_b && saw_n && saw_s) {
        return Err(MovieError::BadScriptStruct {
            operation,
            reason: "ASValue struct layout must declare Type, B, N, and S fields".to_string(),
        });
    }

    Ok(Value::Struct(Rc::new(StructValue {
        ty: struct_id,
        fields,
    })))
}

/// Input needed to load one Flash / Scaleform movie into a [`MoviePlayer`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieDescriptor {
    /// Unreal object path (`Package.Name` or `Package.Group.Name`) or logical movie path.
    pub path: String,
    /// Raw SWF or Scaleform GFX movie bytes supplied to the host backend.
    pub bytes: Vec<u8>,
    /// Whether playback starts paused (`GFxMoviePlayer.Start(StartPaused)`, UNVERIFIED).
    pub start_paused: bool,
}

impl MovieDescriptor {
    pub fn new(path: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            path: path.into(),
            bytes,
            start_paused: false,
        }
    }

    pub fn with_start_paused(mut self, start_paused: bool) -> Self {
        self.start_paused = start_paused;
        self
    }

    /// Write-free preflight validation before loading into a [`MoviePlayer`].
    pub fn validate(&self) -> Result<(), MovieError> {
        if self.path.trim().is_empty() {
            return Err(MovieError::InvalidArgument {
                operation: "MoviePlayer::load",
                reason: "movie path must not be empty".to_string(),
            });
        }
        if self.bytes.is_empty() {
            return Err(MovieError::InvalidArgument {
                operation: "MoviePlayer::load",
                reason: "movie payload must not be empty".to_string(),
            });
        }
        Ok(())
    }
}

/// ActionScript-to-script callbacks emitted by a movie during `invoke` or `advance`
/// (`NATIVE_GFX_BRIDGE.md` "How `ext*` callbacks reach script", UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum MovieCallback {
    /// `ExternalInterface.call(method, args...)`.
    ExternalInterface { method: String, args: Vec<AsValue> },
    /// `fscommand(command, arg)`.
    FsCommand { command: String, arg: String },
    /// `_global.CLIK_loadCallback(WidgetName, WidgetPath, Widget)`.
    ClikWidgetInitialized {
        widget_name: String,
        widget_path: String,
        widget: Option<AsObjectHandle>,
    },
    /// `_global.CLIK_unloadCallback(WidgetName, WidgetPath, Widget)`.
    ClikWidgetUnloaded {
        widget_name: String,
        widget_path: String,
        widget: Option<AsObjectHandle>,
    },
    /// `_global.gfxProcessSound(UIEvent)`.
    ProcessSound { event_name: String },
}

/// Result of one [`MoviePlayer::advance`] step (`NATIVE_GFX_BRIDGE.md` `Advance(Time)`, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AdvanceReport {
    /// Callbacks queued by ActionScript while advancing the timeline.
    pub callbacks: Vec<MovieCallback>,
    /// True when at least one CLIK widget initialised during this step (`PostWidgetInit` due once).
    pub post_widget_init_due: bool,
}

impl AdvanceReport {
    pub fn new(callbacks: Vec<MovieCallback>) -> Self {
        let post_widget_init_due = callbacks
            .iter()
            .any(|cb| matches!(cb, MovieCallback::ClikWidgetInitialized { .. }));
        Self {
            callbacks,
            post_widget_init_due,
        }
    }
}

/// Why a [`MoviePlayer`] or [`MovieBridge`] operation failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MovieError {
    /// Operation or backend capability is not available yet (architecture rule R3).
    NotYet(NotYet),
    /// Handle does not refer to a loaded movie in this player.
    InvalidMovie(MovieHandle),
    /// Caller supplied an invalid path, method, delta time, or non-finite value (caught in preflight).
    InvalidArgument {
        operation: &'static str,
        reason: String,
    },
    /// Script `ASValue` struct layout or field value failed strict validation (caught in preflight).
    BadScriptStruct {
        operation: &'static str,
        reason: String,
    },
    /// Host backend error (for example, malformed SWF bytes or render-target failure).
    Backend(String),
}

impl fmt::Display for MovieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MovieError::NotYet(n) => n.fmt(f),
            MovieError::InvalidMovie(h) => write!(f, "movie handle {} is not loaded", h.raw()),
            MovieError::InvalidArgument { operation, reason } => {
                write!(f, "{operation}: invalid argument: {reason}")
            }
            MovieError::BadScriptStruct { operation, reason } => {
                write!(f, "{operation}: bad ASValue struct: {reason}")
            }
            MovieError::Backend(msg) => write!(f, "movie backend error: {msg}"),
        }
    }
}

impl std::error::Error for MovieError {}

impl From<NotYet> for MovieError {
    fn from(n: NotYet) -> Self {
        MovieError::NotYet(n)
    }
}

impl From<MovieError> for VmError {
    fn from(err: MovieError) -> Self {
        match err {
            MovieError::NotYet(n) => VmError::NotYet(n),
            other => VmError::Script {
                function: "ow_ui::movie".to_string(),
                message: other.to_string(),
            },
        }
    }
}

/// Engine-agnostic movie player interface implemented by the host (`ow-host` via Ruffle) and called by
/// `ow-ui` (`docs/rust-port/ARCHITECTURE.md` section 3.9, `docs/verification/NATIVE_GFX_BRIDGE.md`).
///
/// Implementations must treat a failed call as write-free where possible and must never panic on a
/// missing ActionScript path or method (return `Ok(AsValue::Undefined)` per `NATIVE_GFX_BRIDGE.md`).
pub trait MoviePlayer {
    /// Loads a movie from `descriptor` and returns its live [`MovieHandle`].
    fn load(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError>;

    /// Stops playback (`unload == false`) or destroys the movie (`unload == true`).
    fn close(&mut self, movie: MovieHandle, unload: bool) -> Result<(), MovieError>;

    /// Pauses (`paused == true`) or resumes (`paused == false`) movie playback.
    fn set_paused(&mut self, movie: MovieHandle, paused: bool) -> Result<(), MovieError>;

    /// Whether `movie` is currently loaded and live in this player.
    fn is_loaded(&self, movie: MovieHandle) -> bool;

    /// Reads an ActionScript variable at dotted `path` from the root timeline.
    /// A missing path returns `Ok(AsValue::Undefined)` (no error; `NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
    fn get_variable(&mut self, movie: MovieHandle, path: &str) -> Result<AsValue, MovieError>;

    /// Sets an ActionScript variable at dotted `path` from the root timeline.
    fn set_variable(
        &mut self,
        movie: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError>;

    /// Synchronously invokes ActionScript method `method` with `args`.
    /// A missing method returns `Ok(AsValue::Undefined)` (no error; `NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
    fn invoke(
        &mut self,
        movie: MovieHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError>;

    /// Synchronously advances the loaded movie by `delta_seconds` (finite, non-negative).
    fn advance(
        &mut self,
        movie: MovieHandle,
        delta_seconds: f32,
    ) -> Result<AdvanceReport, MovieError>;

    /// Reads member `member` on a live ActionScript object wrapper (`GFxObject.Get*`, UNVERIFIED).
    fn get_member(
        &mut self,
        _movie: MovieHandle,
        _object: AsObjectHandle,
        _member: &str,
    ) -> Result<AsValue, MovieError> {
        Err(MovieError::NotYet(NotYet::not_ported(
            "MoviePlayer::get_member",
            GFX_BRIDGE_RECORD,
        )))
    }

    /// Writes member `member` on a live ActionScript object wrapper (`GFxObject.Set*`, UNVERIFIED).
    fn set_member(
        &mut self,
        _movie: MovieHandle,
        _object: AsObjectHandle,
        _member: &str,
        _value: AsValue,
    ) -> Result<(), MovieError> {
        Err(MovieError::NotYet(NotYet::not_ported(
            "MoviePlayer::set_member",
            GFX_BRIDGE_RECORD,
        )))
    }

    /// Invokes `method` on a live ActionScript object with `object` as `this` (`GFxObject.Invoke`, UNVERIFIED).
    fn invoke_on(
        &mut self,
        _movie: MovieHandle,
        _object: AsObjectHandle,
        _method: &str,
        _args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        Err(MovieError::NotYet(NotYet::not_ported(
            "MoviePlayer::invoke_on",
            GFX_BRIDGE_RECORD,
        )))
    }

    /// Instantiates a new ActionScript object of `as_class` (`GFxMoviePlayer.CreateObject`, UNVERIFIED).
    fn create_object(
        &mut self,
        _movie: MovieHandle,
        _as_class: &str,
    ) -> Result<Option<AsObjectHandle>, MovieError> {
        Err(MovieError::NotYet(NotYet::not_ported(
            "MoviePlayer::create_object",
            GFX_BRIDGE_RECORD,
        )))
    }

    /// Instantiates an empty ActionScript array (`GFxMoviePlayer.CreateArray`, UNVERIFIED).
    fn create_array(&mut self, _movie: MovieHandle) -> Result<Option<AsObjectHandle>, MovieError> {
        Err(MovieError::NotYet(NotYet::not_ported(
            "MoviePlayer::create_array",
            GFX_BRIDGE_RECORD,
        )))
    }

    /// Reports whether `object` is a plain object, array, or display object (`NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
    fn object_kind(
        &self,
        _movie: MovieHandle,
        _object: AsObjectHandle,
    ) -> Result<Option<AsObjectKind>, MovieError> {
        Err(MovieError::NotYet(NotYet::not_ported(
            "MoviePlayer::object_kind",
            GFX_BRIDGE_RECORD,
        )))
    }
}

/// Maximum synthetic ActionScript objects retained by [`MovieBridge`]'s opt-in `ParityMode::Off` fallback store.
pub const MAX_OFF_OBJECTS: usize = 4096;

/// Maximum members stored per synthetic ActionScript object in [`MovieBridge`]'s opt-in `ParityMode::Off` fallback.
pub const MAX_OFF_MEMBERS_PER_OBJECT: usize = 256;

/// Starting synthetic handle ID for [`MovieBridge`]'s opt-in `ParityMode::Off` object fallback (high range avoids
/// colliding with low backend-assigned handles).
const OFF_OBJECT_ID_BASE: u64 = 0x4000_0000_0000_0001;

#[derive(Debug, Clone)]
struct OffAsObject {
    kind: AsObjectKind,
    members: DetMap<String, AsValue>,
}

/// Stateful, validated GFx movie bridge wrapping any [`MoviePlayer`] (`NATIVE_GFX_BRIDGE.md`, UNVERIFIED).
///
/// Enforces:
/// - **Write-free preflight:** validates descriptors, paths, method names, finite numbers, and delta times
///   before mutating bridge state or invoking the underlying [`MoviePlayer`].
/// - **Missing-movie gate:** when no movie is loaded, `set_variable`, `set_paused`, and `close` are no-ops,
///   `get_variable` and `invoke` return `AsValue::Undefined`, and `advance` returns an empty report.
/// - **Wrapper lifecycle:** tracks registered [`AsObjectHandle`] wrappers and clears them on unloading
///   `close(true)` so wrappers become inert.
/// - **Explicit `ParityMode` value:** never reads `OW_PARITY` (architecture rule R3).
/// - **Opt-in `ParityMode::Off` object fallback (UNVERIFIED):** disabled by default; when explicitly enabled via
///   [`MovieBridge::enable_object_fallback_off`] in `ParityMode::Off`, `NotYet { NotPorted }` responses from the
///   underlying [`MoviePlayer`]'s 6 object-level methods (`get_member`, `set_member`, `invoke_on`, `create_object`,
///   `create_array`, `object_kind`) fall back to a bounded in-memory object store. `ParityMode::Reference` and
///   default `ParityMode::Off` remain strictly unchanged.
pub struct MovieBridge<P: MoviePlayer> {
    player: P,
    mode: ParityMode,
    active: Option<MovieHandle>,
    paused: bool,
    wrappers: BTreeSet<AsObjectHandle>,
    post_widget_init_pending: bool,
    object_fallback_off: bool,
    off_objects: DetMap<AsObjectHandle, OffAsObject>,
    next_off_object_id: u64,
    off_fallback_hits: u64,
}

impl<P: MoviePlayer> MovieBridge<P> {
    pub fn new(player: P, mode: ParityMode) -> Self {
        Self {
            player,
            mode,
            active: None,
            paused: false,
            wrappers: BTreeSet::new(),
            post_widget_init_pending: false,
            object_fallback_off: false,
            off_objects: DetMap::new(),
            next_off_object_id: OFF_OBJECT_ID_BASE,
            off_fallback_hits: 0,
        }
    }

    /// Enables the bounded in-memory fallback for unported [`MoviePlayer`] object-level methods in
    /// `ParityMode::Off` (UNVERIFIED in the running game). Returns `false` and does nothing in
    /// `ParityMode::Reference`.
    pub fn enable_object_fallback_off(&mut self) -> bool {
        if self.mode != ParityMode::Off {
            return false;
        }
        self.object_fallback_off = true;
        true
    }

    pub const fn is_object_fallback_enabled(&self) -> bool {
        matches!(self.mode, ParityMode::Off) && self.object_fallback_off
    }

    pub fn off_objects_count(&self) -> usize {
        self.off_objects.len()
    }

    pub const fn off_fallback_hits(&self) -> u64 {
        self.off_fallback_hits
    }

    fn alloc_off_object(&mut self, kind: AsObjectKind) -> Option<AsObjectHandle> {
        if self.off_objects.len() >= MAX_OFF_OBJECTS {
            return None;
        }
        let id = self.next_off_object_id;
        self.next_off_object_id = id.checked_add(1)?;
        let handle = AsObjectHandle::new(id);
        self.off_objects.insert(
            handle,
            OffAsObject {
                kind,
                members: DetMap::new(),
            },
        );
        self.wrappers.insert(handle);
        self.off_fallback_hits = self.off_fallback_hits.saturating_add(1);
        Some(handle)
    }

    fn set_member_inner(
        &mut self,
        handle: MovieHandle,
        object: AsObjectHandle,
        member: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        match self.player.set_member(handle, object, member, value.clone()) {
            Ok(()) => Ok(()),
            Err(MovieError::NotYet(ny))
                if self.is_object_fallback_enabled() && ny.missing == Missing::NotPorted =>
            {
                if let Some(entry) = self.off_objects.get_mut(&object) {
                    if !entry.members.contains_key(member)
                        && entry.members.len() >= MAX_OFF_MEMBERS_PER_OBJECT
                    {
                        return Err(MovieError::Backend(
                            "off-mode AS object member cap exceeded".to_string(),
                        ));
                    }
                    entry.members.insert(member.to_string(), value);
                } else {
                    if self.off_objects.len() >= MAX_OFF_OBJECTS {
                        return Err(MovieError::Backend(
                            "off-mode AS object cap exceeded".to_string(),
                        ));
                    }
                    let mut members = DetMap::new();
                    members.insert(member.to_string(), value);
                    self.off_objects.insert(
                        object,
                        OffAsObject {
                            kind: AsObjectKind::Object,
                            members,
                        },
                    );
                }
                self.off_fallback_hits = self.off_fallback_hits.saturating_add(1);
                Ok(())
            }
            Err(other) => Err(other),
        }
    }

    fn invoke_on_inner(
        &mut self,
        handle: MovieHandle,
        object: AsObjectHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        match self.player.invoke_on(handle, object, method, args) {
            Ok(v) => Ok(v),
            Err(MovieError::NotYet(ny))
                if self.is_object_fallback_enabled() && ny.missing == Missing::NotPorted =>
            {
                self.off_fallback_hits = self.off_fallback_hits.saturating_add(1);
                Ok(AsValue::Undefined)
            }
            Err(other) => Err(other),
        }
    }

    pub const fn mode(&self) -> ParityMode {
        self.mode
    }

    pub fn active_movie(&self) -> Option<MovieHandle> {
        self.active.filter(|&h| self.player.is_loaded(h))
    }

    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    pub const fn post_widget_init_pending(&self) -> bool {
        self.post_widget_init_pending
    }

    pub fn player(&self) -> &P {
        &self.player
    }

    pub fn player_mut(&mut self) -> &mut P {
        &mut self.player
    }

    pub fn registered_wrappers(&self) -> &BTreeSet<AsObjectHandle> {
        &self.wrappers
    }

    /// Starts playback (`GFxMoviePlayer.Start(StartPaused)`, UNVERIFIED).
    ///
    /// If a movie is already loaded, only applies `descriptor.start_paused` and returns the existing handle.
    /// Otherwise validates `descriptor` write-free before loading into the player.
    pub fn start(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        if let Some(handle) = self.active_movie() {
            self.player.set_paused(handle, descriptor.start_paused)?;
            self.paused = descriptor.start_paused;
            return Ok(handle);
        }
        descriptor.validate()?;
        let handle = self.player.load(descriptor)?;
        self.active = Some(handle);
        self.paused = descriptor.start_paused;
        self.post_widget_init_pending = false;
        Ok(handle)
    }

    /// Stops (`unload == false`) or unloads (`unload == true`) the active movie (`GFxMoviePlayer.Close`,
    /// UNVERIFIED). On an unloading close, every registered wrapper handle is cleared and becomes inert.
    pub fn close(&mut self, unload: bool) -> Result<(), MovieError> {
        let Some(handle) = self.active_movie() else {
            return Ok(());
        };
        self.player.close(handle, unload)?;
        if unload {
            self.active = None;
            self.paused = false;
            self.wrappers.clear();
            self.off_objects.clear();
            self.post_widget_init_pending = false;
        } else {
            self.paused = true;
        }
        Ok(())
    }

    /// Updates pause state (`GFxMoviePlayer.SetPause`, UNVERIFIED). No-op when no movie is loaded.
    pub fn set_paused(&mut self, paused: bool) -> Result<(), MovieError> {
        let Some(handle) = self.active_movie() else {
            return Ok(());
        };
        self.player.set_paused(handle, paused)?;
        self.paused = paused;
        Ok(())
    }

    /// Reads a root-timeline ActionScript variable (`GFxMoviePlayer.GetVariable`, UNVERIFIED).
    /// Rejects an empty path in preflight; returns `AsValue::Undefined` when no movie is loaded.
    pub fn get_variable(&mut self, path: &str) -> Result<AsValue, MovieError> {
        validate_non_empty_name(path, "MovieBridge::get_variable", "variable path")?;
        let Some(handle) = self.active_movie() else {
            return Ok(AsValue::Undefined);
        };
        self.player.get_variable(handle, path)
    }

    /// Reads a root-timeline variable converted to [`AsScriptValue`].
    pub fn get_variable_script(&mut self, path: &str) -> Result<AsScriptValue, MovieError> {
        Ok(self.get_variable(path)?.to_script_value())
    }

    /// Writes a root-timeline ActionScript variable (`GFxMoviePlayer.SetVariable`, UNVERIFIED).
    /// Validates path and finite numbers write-free before delegating; drops writes when no movie is loaded.
    pub fn set_variable(&mut self, path: &str, value: AsValue) -> Result<(), MovieError> {
        validate_non_empty_name(path, "MovieBridge::set_variable", "variable path")?;
        value.validate_finite("MovieBridge::set_variable")?;
        let Some(handle) = self.active_movie() else {
            return Ok(());
        };
        self.player.set_variable(handle, path, value)
    }

    /// Writes a root-timeline variable from a script [`AsScriptValue`].
    pub fn set_variable_script(
        &mut self,
        path: &str,
        value: &AsScriptValue,
    ) -> Result<(), MovieError> {
        validate_non_empty_name(path, "MovieBridge::set_variable_script", "variable path")?;
        let converted = value.to_as_value("MovieBridge::set_variable_script")?;
        let Some(handle) = self.active_movie() else {
            return Ok(());
        };
        self.player.set_variable(handle, path, converted)
    }

    /// Synchronously invokes ActionScript method `method` with `args` (`GFxMoviePlayer.Invoke`, UNVERIFIED).
    /// Validates method name and all arguments write-free before delegating.
    pub fn invoke(&mut self, method: &str, args: &[AsValue]) -> Result<AsValue, MovieError> {
        validate_non_empty_name(method, "MovieBridge::invoke", "method path")?;
        for arg in args {
            arg.validate_finite("MovieBridge::invoke")?;
        }
        let Some(handle) = self.active_movie() else {
            return Ok(AsValue::Undefined);
        };
        self.player.invoke(handle, method, args)
    }

    /// Synchronously invokes `method` using script [`AsScriptValue`] arguments and result conversion.
    pub fn invoke_script(
        &mut self,
        method: &str,
        args: &[AsScriptValue],
    ) -> Result<AsScriptValue, MovieError> {
        validate_non_empty_name(method, "MovieBridge::invoke_script", "method path")?;
        let mut converted = Vec::with_capacity(args.len());
        for arg in args {
            converted.push(arg.to_as_value("MovieBridge::invoke_script")?);
        }
        let Some(handle) = self.active_movie() else {
            return Ok(AsScriptValue::undefined());
        };
        let result = self.player.invoke(handle, method, &converted)?;
        Ok(result.to_script_value())
    }

    /// Advances the active movie by `delta_seconds` (`GFxMoviePlayer.Advance`, UNVERIFIED).
    /// Rejects negative or non-finite `delta_seconds` in write-free preflight before delegating.
    pub fn advance(&mut self, delta_seconds: f32) -> Result<AdvanceReport, MovieError> {
        if !delta_seconds.is_finite() || delta_seconds < 0.0 {
            return Err(MovieError::InvalidArgument {
                operation: "MovieBridge::advance",
                reason: "delta_seconds must be finite and non-negative".to_string(),
            });
        }
        let Some(handle) = self.active_movie() else {
            return Ok(AdvanceReport::default());
        };
        let report = self.player.advance(handle, delta_seconds)?;
        self.post_widget_init_pending = report.post_widget_init_due;
        Ok(report)
    }

    /// Registers an ActionScript object handle with this session (`GFxMoviePlayer.RegisterGFxObject`,
    /// UNVERIFIED). Ignored when no movie is loaded.
    pub fn register_wrapper(&mut self, object: AsObjectHandle) -> bool {
        if self.active_movie().is_none() {
            return false;
        }
        self.wrappers.insert(object)
    }

    /// Removes an ActionScript object handle from this session (`GFxMoviePlayer.UnregisterGFxObject`,
    /// UNVERIFIED).
    pub fn unregister_wrapper(&mut self, object: AsObjectHandle) -> bool {
        self.wrappers.remove(&object)
    }

    /// Whether `object` belongs to the currently loaded movie session (false after unloading `close(true)`).
    pub fn is_wrapper_live(&self, object: AsObjectHandle) -> bool {
        self.active_movie().is_some() && self.wrappers.contains(&object)
    }

    /// Reads member `member` on a live ActionScript object wrapper (`GFxObject.Get*`, UNVERIFIED).
    /// Validates `member` write-free; returns `AsValue::Undefined` when no movie is loaded or `object`
    /// is not a live registered wrapper in this session.
    pub fn get_member(
        &mut self,
        object: AsObjectHandle,
        member: &str,
    ) -> Result<AsValue, MovieError> {
        validate_non_empty_name(member, "MovieBridge::get_member", "member name")?;
        let Some(handle) = self.active_movie() else {
            return Ok(AsValue::Undefined);
        };
        if !self.wrappers.contains(&object) {
            return Ok(AsValue::Undefined);
        }
        match self.player.get_member(handle, object, member) {
            Ok(v) => Ok(v),
            Err(MovieError::NotYet(ny))
                if self.is_object_fallback_enabled() && ny.missing == Missing::NotPorted =>
            {
                self.off_fallback_hits = self.off_fallback_hits.saturating_add(1);
                Ok(self
                    .off_objects
                    .get(&object)
                    .and_then(|o| o.members.get(member))
                    .cloned()
                    .unwrap_or(AsValue::Undefined))
            }
            Err(other) => Err(other),
        }
    }

    /// Reads member `member` on a live ActionScript object wrapper converted to [`AsScriptValue`]
    /// (UNVERIFIED).
    pub fn get_member_script(
        &mut self,
        object: AsObjectHandle,
        member: &str,
    ) -> Result<AsScriptValue, MovieError> {
        Ok(self.get_member(object, member)?.to_script_value())
    }

    /// Writes member `member` on a live ActionScript object wrapper (`GFxObject.Set*`, UNVERIFIED).
    /// Validates `member` and finite numbers write-free; drops writes when no movie is loaded or
    /// `object` is not a live registered wrapper.
    pub fn set_member(
        &mut self,
        object: AsObjectHandle,
        member: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        validate_non_empty_name(member, "MovieBridge::set_member", "member name")?;
        value.validate_finite("MovieBridge::set_member")?;
        let Some(handle) = self.active_movie() else {
            return Ok(());
        };
        if !self.wrappers.contains(&object) {
            return Ok(());
        }
        self.set_member_inner(handle, object, member, value)
    }

    /// Writes member `member` on a live ActionScript object wrapper from [`AsScriptValue`] (UNVERIFIED).
    pub fn set_member_script(
        &mut self,
        object: AsObjectHandle,
        member: &str,
        value: &AsScriptValue,
    ) -> Result<(), MovieError> {
        validate_non_empty_name(member, "MovieBridge::set_member_script", "member name")?;
        let converted = value.to_as_value("MovieBridge::set_member_script")?;
        let Some(handle) = self.active_movie() else {
            return Ok(());
        };
        if !self.wrappers.contains(&object) {
            return Ok(());
        }
        self.set_member_inner(handle, object, member, converted)
    }

    /// Invokes `method` on a live ActionScript object wrapper (`GFxObject.Invoke`, UNVERIFIED).
    /// Validates `method` and all arguments write-free; returns `AsValue::Undefined` when no movie
    /// is loaded or `object` is not a live registered wrapper.
    pub fn invoke_on(
        &mut self,
        object: AsObjectHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        validate_non_empty_name(method, "MovieBridge::invoke_on", "method name")?;
        for arg in args {
            arg.validate_finite("MovieBridge::invoke_on")?;
        }
        let Some(handle) = self.active_movie() else {
            return Ok(AsValue::Undefined);
        };
        if !self.wrappers.contains(&object) {
            return Ok(AsValue::Undefined);
        }
        self.invoke_on_inner(handle, object, method, args)
    }

    /// Invokes `method` on a live ActionScript object wrapper using [`AsScriptValue`] arguments and
    /// result conversion (UNVERIFIED).
    pub fn invoke_on_script(
        &mut self,
        object: AsObjectHandle,
        method: &str,
        args: &[AsScriptValue],
    ) -> Result<AsScriptValue, MovieError> {
        validate_non_empty_name(method, "MovieBridge::invoke_on_script", "method name")?;
        let mut converted = Vec::with_capacity(args.len());
        for arg in args {
            converted.push(arg.to_as_value("MovieBridge::invoke_on_script")?);
        }
        let Some(handle) = self.active_movie() else {
            return Ok(AsScriptValue::undefined());
        };
        if !self.wrappers.contains(&object) {
            return Ok(AsScriptValue::undefined());
        }
        let result = self.invoke_on_inner(handle, object, method, &converted)?;
        Ok(result.to_script_value())
    }

    /// Instantiates a new ActionScript object of `as_class` (`GFxMoviePlayer.CreateObject`, UNVERIFIED)
    /// and registers the returned handle as a live wrapper in this session.
    pub fn create_object(
        &mut self,
        as_class: &str,
    ) -> Result<Option<AsObjectHandle>, MovieError> {
        validate_non_empty_name(as_class, "MovieBridge::create_object", "ActionScript class")?;
        let Some(handle) = self.active_movie() else {
            return Ok(None);
        };
        match self.player.create_object(handle, as_class) {
            Ok(created) => {
                if let Some(obj) = created {
                    self.wrappers.insert(obj);
                }
                Ok(created)
            }
            Err(MovieError::NotYet(ny))
                if self.is_object_fallback_enabled() && ny.missing == Missing::NotPorted =>
            {
                Ok(self.alloc_off_object(AsObjectKind::Object))
            }
            Err(other) => Err(other),
        }
    }

    /// Instantiates an empty ActionScript array (`GFxMoviePlayer.CreateArray`, UNVERIFIED) and registers
    /// the returned handle as a live wrapper in this session.
    pub fn create_array(&mut self) -> Result<Option<AsObjectHandle>, MovieError> {
        let Some(handle) = self.active_movie() else {
            return Ok(None);
        };
        match self.player.create_array(handle) {
            Ok(created) => {
                if let Some(obj) = created {
                    self.wrappers.insert(obj);
                }
                Ok(created)
            }
            Err(MovieError::NotYet(ny))
                if self.is_object_fallback_enabled() && ny.missing == Missing::NotPorted =>
            {
                Ok(self.alloc_off_object(AsObjectKind::Array))
            }
            Err(other) => Err(other),
        }
    }

    /// Reports whether live wrapper `object` is a plain object, array, or display object
    /// (`NATIVE_GFX_BRIDGE.md`, UNVERIFIED). Returns `Ok(None)` when no movie is loaded or `object` is
    /// not a live registered wrapper.
    pub fn object_kind(&self, object: AsObjectHandle) -> Result<Option<AsObjectKind>, MovieError> {
        let Some(handle) = self.active_movie() else {
            return Ok(None);
        };
        if !self.wrappers.contains(&object) {
            return Ok(None);
        }
        match self.player.object_kind(handle, object) {
            Ok(kind) => Ok(kind),
            Err(MovieError::NotYet(ny))
                if self.is_object_fallback_enabled() && ny.missing == Missing::NotPorted =>
            {
                Ok(self.off_objects.get(&object).map(|o| o.kind))
            }
            Err(other) => Err(other),
        }
    }
}

fn validate_non_empty_name(
    text: &str,
    operation: &'static str,
    label: &'static str,
) -> Result<(), MovieError> {
    if text.trim().is_empty() {
        return Err(MovieError::InvalidArgument {
            operation,
            reason: format!("{label} must not be empty"),
        });
    }
    Ok(())
}

/// `!Send` VM service holding the host's [`MoviePlayer`] backend (architecture section 3.9, decision D18).
///
/// Installed on [`Vm`] only in `ParityMode::Off` via [`install_movie_service`]; under
/// `ParityMode::Reference`, no service is attached so existing Reference-mode stub/bridge behaviour is
/// unchanged.
pub struct MovieService {
    bridge: MovieBridge<Box<dyn MoviePlayer>>,
}

impl MoviePlayer for Box<dyn MoviePlayer> {
    fn load(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        (**self).load(descriptor)
    }

    fn close(&mut self, movie: MovieHandle, unload: bool) -> Result<(), MovieError> {
        (**self).close(movie, unload)
    }

    fn set_paused(&mut self, movie: MovieHandle, paused: bool) -> Result<(), MovieError> {
        (**self).set_paused(movie, paused)
    }

    fn is_loaded(&self, movie: MovieHandle) -> bool {
        (**self).is_loaded(movie)
    }

    fn get_variable(&mut self, movie: MovieHandle, path: &str) -> Result<AsValue, MovieError> {
        (**self).get_variable(movie, path)
    }

    fn set_variable(
        &mut self,
        movie: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        (**self).set_variable(movie, path, value)
    }

    fn invoke(
        &mut self,
        movie: MovieHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        (**self).invoke(movie, method, args)
    }

    fn advance(
        &mut self,
        movie: MovieHandle,
        delta_seconds: f32,
    ) -> Result<AdvanceReport, MovieError> {
        (**self).advance(movie, delta_seconds)
    }

    fn get_member(
        &mut self,
        movie: MovieHandle,
        object: AsObjectHandle,
        member: &str,
    ) -> Result<AsValue, MovieError> {
        (**self).get_member(movie, object, member)
    }

    fn set_member(
        &mut self,
        movie: MovieHandle,
        object: AsObjectHandle,
        member: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        (**self).set_member(movie, object, member, value)
    }

    fn invoke_on(
        &mut self,
        movie: MovieHandle,
        object: AsObjectHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        (**self).invoke_on(movie, object, method, args)
    }

    fn create_object(
        &mut self,
        movie: MovieHandle,
        as_class: &str,
    ) -> Result<Option<AsObjectHandle>, MovieError> {
        (**self).create_object(movie, as_class)
    }

    fn create_array(&mut self, movie: MovieHandle) -> Result<Option<AsObjectHandle>, MovieError> {
        (**self).create_array(movie)
    }

    fn object_kind(
        &self,
        movie: MovieHandle,
        object: AsObjectHandle,
    ) -> Result<Option<AsObjectKind>, MovieError> {
        (**self).object_kind(movie, object)
    }
}

impl MovieService {
    pub fn new(player: Box<dyn MoviePlayer>, mode: ParityMode) -> Self {
        Self {
            bridge: MovieBridge::new(player, mode),
        }
    }

    pub fn bridge(&self) -> &MovieBridge<Box<dyn MoviePlayer>> {
        &self.bridge
    }

    pub fn bridge_mut(&mut self) -> &mut MovieBridge<Box<dyn MoviePlayer>> {
        &mut self.bridge
    }
}

/// Installs `player` as the VM's [`MovieService`] in `ParityMode::Off`.
///
/// Under `ParityMode::Reference`, returns `Ok(None)` without modifying `vm` or touching `player`, keeping
/// Reference-mode behaviour strictly unchanged.
pub fn install_movie_service(
    vm: &mut Vm,
    player: Box<dyn MoviePlayer>,
) -> Result<Option<Rc<RefCell<MovieService>>>, VmError> {
    if vm.parity == ParityMode::Reference {
        return Ok(None);
    }
    let cell = vm.add_service(MovieService::new(player, vm.parity))?;
    Ok(Some(cell))
}

/// Native pack seam for `ow-ui` (`architecture.md` section 3.9).
///
/// Under `ParityMode::Reference`, [`NativePack::register`] is a guaranteed no-op so Reference-mode
/// mission/slice runs retain their existing stub surface unchanged. Full GFx bridge native bindings
/// land in the follow-up `W7-UI` / Wave 2 lane once `ow-host` provides the Ruffle [`MoviePlayer`].
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.parity == ParityMode::Reference {
            return Ok(());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wave25_tests {
    use super::*;

    struct MinimalMoviePlayer {
        next: u64,
        loaded: BTreeSet<MovieHandle>,
    }

    impl MinimalMoviePlayer {
        fn new() -> Self {
            Self {
                next: 1,
                loaded: BTreeSet::new(),
            }
        }
    }

    impl MoviePlayer for MinimalMoviePlayer {
        fn load(&mut self, _descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
            let h = MovieHandle::new(self.next);
            self.next = self.next.saturating_add(1);
            self.loaded.insert(h);
            Ok(h)
        }

        fn close(&mut self, movie: MovieHandle, unload: bool) -> Result<(), MovieError> {
            if !self.loaded.contains(&movie) {
                return Err(MovieError::InvalidMovie(movie));
            }
            if unload {
                self.loaded.remove(&movie);
            }
            Ok(())
        }

        fn set_paused(&mut self, movie: MovieHandle, _paused: bool) -> Result<(), MovieError> {
            if !self.loaded.contains(&movie) {
                return Err(MovieError::InvalidMovie(movie));
            }
            Ok(())
        }

        fn is_loaded(&self, movie: MovieHandle) -> bool {
            self.loaded.contains(&movie)
        }

        fn get_variable(&mut self, movie: MovieHandle, _path: &str) -> Result<AsValue, MovieError> {
            if !self.loaded.contains(&movie) {
                return Err(MovieError::InvalidMovie(movie));
            }
            Ok(AsValue::Undefined)
        }

        fn set_variable(
            &mut self,
            movie: MovieHandle,
            _path: &str,
            _value: AsValue,
        ) -> Result<(), MovieError> {
            if !self.loaded.contains(&movie) {
                return Err(MovieError::InvalidMovie(movie));
            }
            Ok(())
        }

        fn invoke(
            &mut self,
            movie: MovieHandle,
            _method: &str,
            _args: &[AsValue],
        ) -> Result<AsValue, MovieError> {
            if !self.loaded.contains(&movie) {
                return Err(MovieError::InvalidMovie(movie));
            }
            Ok(AsValue::Undefined)
        }

        fn advance(
            &mut self,
            movie: MovieHandle,
            _delta_seconds: f32,
        ) -> Result<AdvanceReport, MovieError> {
            if !self.loaded.contains(&movie) {
                return Err(MovieError::InvalidMovie(movie));
            }
            Ok(AdvanceReport::default())
        }
    }

    fn desc() -> MovieDescriptor {
        MovieDescriptor {
            path: "Synth.HudMovie".to_string(),
            bytes: vec![b'F', b'W', b'S', 9],
            start_paused: false,
        }
    }

    #[test]
    fn wave25_reference_and_default_off_keep_strict_not_ported() {
        for mode in [ParityMode::Reference, ParityMode::Off] {
            let mut bridge = MovieBridge::new(MinimalMoviePlayer::new(), mode);
            if mode == ParityMode::Reference {
                assert!(!bridge.enable_object_fallback_off());
                assert!(!bridge.is_object_fallback_enabled());
            }
            let start_res = bridge.start(&desc());
            assert!(start_res.is_ok());
            let ext = AsObjectHandle::new(7);
            assert!(bridge.register_wrapper(ext));
            for res in [
                bridge.create_object("Object").map(|_| ()),
                bridge.create_array().map(|_| ()),
                bridge.object_kind(ext).map(|_| ()),
                bridge.get_member(ext, "hp").map(|_| ()),
                bridge.set_member(ext, "hp", AsValue::Number(100.0)),
                bridge.invoke_on(ext, "tick", &[]).map(|_| ()),
            ] {
                assert!(matches!(
                    res,
                    Err(MovieError::NotYet(ny)) if ny.missing == Missing::NotPorted
                ));
            }
            assert_eq!(bridge.off_objects_count(), 0);
            assert_eq!(bridge.off_fallback_hits(), 0);
        }
    }

    #[test]
    fn wave25_off_object_fallback_handles_all_six_methods_bounds_and_unload() {
        let mut bridge = MovieBridge::new(MinimalMoviePlayer::new(), ParityMode::Off);
        assert!(bridge.enable_object_fallback_off());
        assert!(bridge.is_object_fallback_enabled());
        assert!(bridge.start(&desc()).is_ok());

        let obj = match bridge.create_object("Object") {
            Ok(Some(h)) => h,
            other => {
                assert!(false, "expected synthetic object, got {other:?}");
                return;
            }
        };
        let arr = match bridge.create_array() {
            Ok(Some(h)) => h,
            other => {
                assert!(false, "expected synthetic array, got {other:?}");
                return;
            }
        };
        assert_eq!(bridge.object_kind(obj), Ok(Some(AsObjectKind::Object)));
        assert_eq!(bridge.object_kind(arr), Ok(Some(AsObjectKind::Array)));
        assert_eq!(bridge.get_member(obj, "missing"), Ok(AsValue::Undefined));
        assert!(bridge.set_member(obj, "shield", AsValue::Number(55.0)).is_ok());
        assert_eq!(bridge.get_member(obj, "shield"), Ok(AsValue::Number(55.0)));

        // Script wrappers also use fallback cleanly.
        assert!(
            bridge
                .set_member_script(obj, "label", &AsScriptValue::string("Maya"))
                .is_ok()
        );
        assert_eq!(
            bridge.get_member_script(obj, "label"),
            Ok(AsScriptValue::string("Maya"))
        );
        assert_eq!(bridge.invoke_on(obj, "refresh", &[]), Ok(AsValue::Undefined));
        assert_eq!(
            bridge.invoke_on_script(obj, "refresh", &[]),
            Ok(AsScriptValue::undefined())
        );

        // Preflight still rejects empty names and non-finite numbers write-free.
        assert!(matches!(
            bridge.set_member(obj, "   ", AsValue::Number(1.0)),
            Err(MovieError::InvalidArgument { .. })
        ));
        assert!(matches!(
            bridge.set_member(obj, "bad", AsValue::Number(f64::NAN)),
            Err(MovieError::InvalidArgument { .. })
        ));
        assert!(matches!(
            bridge.create_object(""),
            Err(MovieError::InvalidArgument { .. })
        ));

        // Member cap enforced cleanly without dropping existing keys.
        let mut cap_bridge = MovieBridge::new(MinimalMoviePlayer::new(), ParityMode::Off);
        assert!(cap_bridge.enable_object_fallback_off());
        assert!(cap_bridge.start(&desc()).is_ok());
        let capped = match cap_bridge.create_object("Object") {
            Ok(Some(h)) => h,
            other => {
                assert!(false, "expected synthetic object, got {other:?}");
                return;
            }
        };
        for i in 0..MAX_OFF_MEMBERS_PER_OBJECT {
            assert!(
                cap_bridge
                    .set_member(capped, &format!("k{i}"), AsValue::Number(i as f64))
                    .is_ok()
            );
        }
        assert!(matches!(
            cap_bridge.set_member(capped, "overflow", AsValue::Bool(true)),
            Err(MovieError::Backend(_))
        ));
        // Updating an existing member stays allowed.
        assert!(
            cap_bridge
                .set_member(capped, "k0", AsValue::Number(999.0))
                .is_ok()
        );
        assert_eq!(
            cap_bridge.get_member(capped, "k0"),
            Ok(AsValue::Number(999.0))
        );

        // Unloading close clears fallback objects and wrappers.
        assert_eq!(bridge.off_objects_count(), 2);
        assert!(bridge.off_fallback_hits() >= 6);
        assert!(bridge.close(true).is_ok());
        assert_eq!(bridge.off_objects_count(), 0);
        assert!(!bridge.is_wrapper_live(obj));
        assert!(!bridge.is_wrapper_live(arr));
    }
}
