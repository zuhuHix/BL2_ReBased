//! Owner: lane IMPL-COMBAT-ADD-MODIFIER-AND-PROT-TIMER (decision 2026-12-04-03). The combat world's
//! `AttributeDefinitionBase.AddAttributeModifier` binding and `WillowPlayerPawn`'s four protection-timer natives, in
//! `ParityMode::Off`. AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_ADD_ATTRIBUTE_MODIFIER.md` and
//! `docs/verification/NATIVE_DOWN_TIMERS.md` (section "The protection timer") alone; this lane did not read the
//! executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED in the running game.** Reference
//! binds nothing. Each field is read with its declared kind, else `VmError::Script`; each object read must be
//! resident, else `NotRead`.
//!
//! - **`AttributeDefinitionBase.AddAttributeModifier(Context, Modifier, bSuppressNotify)`** in the combat world
//!   ([`bind_add_modifier`]): the shared wrapper (`ow_inventory::equip::natives::add_modifier_native`, over `ow-attr`'s
//!   `add_modifier_native`), with any `NotYet`'s partial-writes prefix decided by #518's three counters
//!   ([`crate::links5_13_14::counted_prefix`]), keeping its `Missing` kind and record.
//! - **The protection timer** (`NATIVE_DOWN_TIMERS.md`, lines 204-230, and
//!   `NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md` section 1, UNVERIFIED in game):
//!   - [`is_protection_timer_active`]: returns `WillowPlayerPawn.bIsProtectionTimerActive` (read-only); classes
//!     outside `WillowPlayerPawn` return `VmError::Script`.
//!   - [`minimum_health_maintained`]: returns `WillowPlayerPawn.MinimumHealthMaintainedByProtectionTimer` (read-only);
//!     classes outside `WillowPlayerPawn` return `VmError::Script`.
//!   - [`protection_timer_elapsed`]: clears `WillowPlayerPawn.bIsProtectionTimerActive`, leaving
//!     `MinimumHealthMaintainedByProtectionTimer` unchanged; classes outside `WillowPlayerPawn` return `VmError::Script`.
//!   - [`enable_protection_timer`]: does nothing on a non-player `WillowPawn` (including `WillowAIPawn`); classes
//!     outside `WillowPawn` return `VmError::Script`. On a `WillowPlayerPawn`: does nothing when
//!     `bIsProtectionTimerActive` is already true, or when the world has no globals object or its
//!     `TheGlobalsDefinition` is None. Otherwise, after a write-free, load-free, RNG-free preflight (declarations,
//!     residency, `Timers` service when non-static, finite duration — including `<= 0.0` passed unmodified as in native
//!     — and finite health/pct), sets `bIsProtectionTimerActive = true`, arms a one-shot timer on the pawn for
//!     `GlobalsDefinition.ProtectionTimerDurationInSeconds` calling `ProtectionTimerElapsed` (unless `bStatic`), draws
//!     one MSVC C-runtime `rand()` from `vm.rng.crt(PROTECTION_STREAM)` (`frand_f32 = rand15 / 32767`), computes
//!     `floor = min(current_health, 1 + rand01 * (max(max_health * pct, 1) - 1))`, and writes
//!     `MinimumHealthMaintainedByProtectionTimer = floor`.
//!
//! **Open hub question:** `NATIVE_DOWN_TIMERS.md` notes the game calls C runtime `rand()`, whose seed is not Unreal's.
//! This module draws from the existing world-seeded `CrtRand` stream [`PROTECTION_STREAM`] (`CrtStream::StatusEffect`,
//! unused elsewhere) using `frand_f32` (`rand15 / 32767`) so the draw is deterministic, counts on #518's draw counter,
//! and matches the note's formula without inventing a fixed stand-in or adding a new `ow-core` stream variant before a
//! hub ruling.

use ow_core::ParityMode;
use ow_core::rand::{CrtStream, frand_f32};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::Counters;
use ow_world::query::WorldQuery;

use crate::combat_music::{bad, resident, this};
use crate::hit::bind_fn;

/// The record of the protection timer rules.
pub const RECORD: &str = "docs/verification/NATIVE_DOWN_TIMERS.md (The protection timer)";
/// The follow-up analyst record closing all remaining `NotRead` stops in this module (UNVERIFIED in game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_COMBAT_TIMERS_AND_RECENT_DAMAGE_GAPS.md";
/// The record of `AddAttributeModifier`.
pub const RECORD_ADD_MODIFIER: &str = "docs/verification/NATIVE_ADD_ATTRIBUTE_MODIFIER.md";
/// The timer callback function name armed by `EnableProtectionTimer`.
pub const TIMER_CALLBACK: &str = "ProtectionTimerElapsed";
/// The `GameRng` `CrtRand` stream drawn by `EnableProtectionTimer` (MSVC `rand() / 32767`, deterministic per world
/// seed; UNVERIFIED stream choice, see module documentation).
pub const PROTECTION_STREAM: CrtStream = CrtStream::StatusEffect;

pub const OTHER_CLASS: &str = "IProtectionTimer: a class outside WillowPlayerPawn";
pub const ENABLE_OTHER_CLASS: &str = "EnableProtectionTimer: a class outside WillowPawn";
pub const NON_POSITIVE_DURATION: &str = "EnableProtectionTimer: a non-positive ProtectionTimerDurationInSeconds";

pub const ENABLE_KEYS: [&str; 3] = [
    "WillowGame.IProtectionTimer.EnableProtectionTimer",
    "WillowGame.WillowPawn.EnableProtectionTimer",
    "WillowGame.WillowPlayerPawn.EnableProtectionTimer",
];
pub const IS_ACTIVE_KEYS: [&str; 3] = [
    "WillowGame.IProtectionTimer.IsProtectionTimerActive",
    "WillowGame.WillowPawn.IsProtectionTimerActive",
    "WillowGame.WillowPlayerPawn.IsProtectionTimerActive",
];
pub const GET_MIN_HEALTH_KEYS: [&str; 3] = [
    "WillowGame.IProtectionTimer.GetMinimumHealthMaintainedByProtectionTimer",
    "WillowGame.WillowPawn.GetMinimumHealthMaintainedByProtectionTimer",
    "WillowGame.WillowPlayerPawn.GetMinimumHealthMaintainedByProtectionTimer",
];
pub const ELAPSED_KEYS: [&str; 2] = [
    "WillowGame.WillowPlayerPawn.ProtectionTimerElapsed",
    "WillowGame.WillowPawn.ProtectionTimerElapsed",
];

const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_PLAYER_PAWN: &str = "WillowGame.WillowPlayerPawn";

/// Whether `class` is the class at `path` or below it, by the class table's lookup only (load-free).
fn class_is(vm: &Vm, class: ClassId, path: &str) -> bool {
    vm.space.classes.by_path(path).is_some_and(|b| vm.space.classes.is_child_of(class, b))
}

/// Property id of `name` on `o` with declared scalar kind accepted by `fits`, else `VmError::Script`.
fn prop_checked(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not scalar {want}"))),
    }
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let p = prop_checked(vm, o, name, "a bool", |k| matches!(k, PropKind::Bool), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let p = prop_checked(vm, o, name, "a float", |k| matches!(k, PropKind::Float), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => Ok(*f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let p = prop_checked(vm, o, name, "an object", |k| matches!(k, PropKind::Object { .. }), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

// --- Protection timer natives ---------------------------------------------------------------------------------------

/// `WillowPlayerPawn.IsProtectionTimerActive()` (module documentation). Load-free, write-free.
pub fn is_protection_timer_active(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    const WHAT: &str = "WillowPlayerPawn.IsProtectionTimerActive";
    resident(vm, pawn)?;
    let class = vm.space.heap.get(pawn)?.class;
    if !class_is(vm, class, WILLOW_PLAYER_PAWN) {
        return Err(bad(WHAT, OTHER_CLASS));
    }
    scalar_bool(vm, pawn, "bIsProtectionTimerActive", WHAT)
}

/// `WillowPlayerPawn.GetMinimumHealthMaintainedByProtectionTimer()` (module documentation). Load-free, write-free.
pub fn minimum_health_maintained(vm: &Vm, pawn: ObjRef) -> Result<f32, VmError> {
    const WHAT: &str = "WillowPlayerPawn.GetMinimumHealthMaintainedByProtectionTimer";
    resident(vm, pawn)?;
    let class = vm.space.heap.get(pawn)?.class;
    if !class_is(vm, class, WILLOW_PLAYER_PAWN) {
        return Err(bad(WHAT, OTHER_CLASS));
    }
    scalar_float(vm, pawn, "MinimumHealthMaintainedByProtectionTimer", WHAT)
}

/// `WillowPlayerPawn.ProtectionTimerElapsed()` (module documentation): clears `bIsProtectionTimerActive` and leaves
/// `MinimumHealthMaintainedByProtectionTimer` unchanged. Load-free.
pub fn protection_timer_elapsed(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerPawn.ProtectionTimerElapsed";
    resident(vm, pawn)?;
    let class = vm.space.heap.get(pawn)?.class;
    if !class_is(vm, class, WILLOW_PLAYER_PAWN) {
        return Err(bad(WHAT, OTHER_CLASS));
    }
    let active_prop = prop_checked(vm, pawn, "bIsProtectionTimerActive", "a bool", |k| matches!(k, PropKind::Bool), WHAT)?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(active_prop), &[], &Value::Bool(false))
        .map_err(|e| bad(WHAT, e.to_string()))?;
    vm.space.write(pawn, PropAddr::scalar(active_prop), Value::Bool(false))?;
    Ok(())
}

/// Write-free, load-free, RNG-free preflight result for arming `WillowPlayerPawn`'s protection timer (shared by
/// [`enable_protection_timer`] and `AdjustDamage` stage 15 in [`crate::shield_stage`]).
#[derive(Debug)]
pub(crate) struct PreparedProtectionStart {
    pub(crate) pawn: ObjRef,
    pub(crate) active_prop: PropId,
    pub(crate) floor_prop: PropId,
    pub(crate) duration: f32,
    pub(crate) is_static: bool,
    pub(crate) health: f32,
    pub(crate) span: f32,
}

/// Validates all preconditions for arming `pawn`'s protection timer using already-resolved `definition`, `health`, and
/// `max_health`, without writing, loading, or drawing RNG.
pub(crate) fn preflight_enable_with_health(
    vm: &Vm,
    pawn: ObjRef,
    definition: ObjRef,
    health: f32,
    max_health: f32,
    what: &str,
) -> Result<PreparedProtectionStart, VmError> {
    let active_prop = prop_checked(vm, pawn, "bIsProtectionTimerActive", "a bool", |k| matches!(k, PropKind::Bool), what)?;
    let floor_prop = prop_checked(
        vm,
        pawn,
        "MinimumHealthMaintainedByProtectionTimer",
        "a float",
        |k| matches!(k, PropKind::Float),
        what,
    )?;
    let duration = scalar_float(vm, definition, "ProtectionTimerDurationInSeconds", what)?;
    let pct = scalar_float(vm, definition, "ProtectionTimerMaintainedMaxHealthPct", what)?;
    if !duration.is_finite() {
        return Err(bad(what, "ProtectionTimerDurationInSeconds is not finite"));
    }
    if !pct.is_finite() {
        return Err(bad(what, "ProtectionTimerMaintainedMaxHealthPct is not finite"));
    }
    if !health.is_finite() || !max_health.is_finite() {
        return Err(bad(what, format!("health ({health}) or max_health ({max_health}) is not finite")));
    }
    let is_static = scalar_bool(vm, pawn, "bStatic", what)?;
    if !is_static {
        let timers = ow_world::timers::timers_of(vm)?;
        let _ = timers.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("Timers"))?;
    }
    let scaled_max = max_health * pct;
    if !scaled_max.is_finite() {
        return Err(bad(what, format!("max health * pct ({max_health} * {pct}) is not finite")));
    }
    let ceiling = scaled_max.max(1.0);
    let span = ceiling - 1.0;
    if !span.is_finite() {
        return Err(bad(what, format!("protection floor range ({ceiling} - 1) is not finite")));
    }
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(active_prop), &[], &Value::Bool(true))
        .map_err(|e| bad(what, e.to_string()))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(floor_prop), &[], &Value::Float(health))
        .map_err(|e| bad(what, e.to_string()))?;
    Ok(PreparedProtectionStart { pawn, active_prop, floor_prop, duration, is_static, health, span })
}

/// Re-checks [`PreparedProtectionStart`]'s mutable `Timers` borrow and write dry-runs before commit.
pub(crate) fn check_enable_commit(vm: &Vm, p: &PreparedProtectionStart, what: &str) -> Result<(), VmError> {
    if !p.is_static {
        let timers = ow_world::timers::timers_of(vm)?;
        let _ = timers.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("Timers"))?;
    }
    vm.space
        .heap
        .check_write_in(&vm.space.classes, p.pawn, PropAddr::scalar(p.active_prop), &[], &Value::Bool(true))
        .map_err(|e| bad(what, e.to_string()))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, p.pawn, PropAddr::scalar(p.floor_prop), &[], &Value::Float(p.health))
        .map_err(|e| bad(what, e.to_string()))?;
    Ok(())
}

/// Commits [`PreparedProtectionStart`]: sets `bIsProtectionTimerActive = true`, schedules the one-shot
/// `ProtectionTimerElapsed` timer when `!is_static`, draws one `CrtStream::StatusEffect` `rand()` (`frand_f32`), writes
/// `MinimumHealthMaintainedByProtectionTimer = floor`, and returns `floor`.
pub(crate) fn commit_enable(vm: &mut Vm, p: &PreparedProtectionStart) -> Result<f32, VmError> {
    let timers = if !p.is_static { Some(ow_world::timers::timers_of(vm)?) } else { None };
    let mut timers_guard = match timers.as_ref() {
        Some(t) => Some(t.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("Timers"))?),
        None => None,
    };
    vm.space.write(p.pawn, PropAddr::scalar(p.active_prop), Value::Bool(true))?;
    if let Some(mut guard) = timers_guard.take() {
        let callback = vm.space.names.intern(TIMER_CALLBACK);
        guard.set(p.pawn, p.duration, false, callback, p.pawn);
    }
    let rand01 = frand_f32(vm.rng.crt(PROTECTION_STREAM));
    let drawn = 1.0 + rand01 * p.span;
    let floor = if p.health < drawn { p.health } else { drawn };
    vm.space.write(p.pawn, PropAddr::scalar(p.floor_prop), Value::Float(floor))?;
    Ok(floor)
}

/// `WillowPlayerPawn.EnableProtectionTimer()` (and `WillowPawn`'s empty version; module documentation). Preflight is
/// write-free, load-free and RNG-free.
pub fn enable_protection_timer(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerPawn.EnableProtectionTimer";
    resident(vm, pawn)?;
    let class = vm.space.heap.get(pawn)?.class;
    if !class_is(vm, class, WILLOW_PLAYER_PAWN) {
        if class_is(vm, class, WILLOW_PAWN) {
            return Ok(());
        }
        return Err(bad(WHAT, ENABLE_OTHER_CLASS));
    }
    let _ = prop_checked(vm, pawn, "bIsProtectionTimerActive", "a bool", |k| matches!(k, PropKind::Bool), WHAT)?;
    let _ = prop_checked(
        vm,
        pawn,
        "MinimumHealthMaintainedByProtectionTimer",
        "a float",
        |k| matches!(k, PropKind::Float),
        WHAT,
    )?;
    if scalar_bool(vm, pawn, "bIsProtectionTimerActive", WHAT)? {
        return Ok(());
    }
    let globals = match vm.service::<WorldQuery>() {
        Some(q) => q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals(),
        None => None,
    };
    let Some(globals) = globals else { return Ok(()) };
    resident(vm, globals)?;
    let Some(definition) = scalar_object(vm, globals, "TheGlobalsDefinition", WHAT)? else { return Ok(()) };
    resident(vm, definition)?;
    let (health, max_health) = crate::links5_13_14::victim_health_off(vm, pawn)?;
    let prepared = preflight_enable_with_health(vm, pawn, definition, health, max_health, WHAT)?;
    commit_enable(vm, &prepared)?;
    Ok(())
}

/// Binds `AttributeDefinitionBase.AddAttributeModifier` in the combat world (Off only, keep-existing): the shared
/// wrapper (`ow_inventory::equip::natives::add_modifier_native`), with its refusal's partial-writes prefix decided by
/// #518's counters ([`crate::links5_13_14::counted_prefix`]), keeping its `Missing` kind and record.
pub fn bind_add_modifier(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    use ow_inventory::equip::natives::{ADD_MODIFIER_FUNCTION, add_modifier_native};
    bind_fn(vm, ADD_MODIFIER_FUNCTION, |c| {
        let before = Counters::read(c.vm);
        add_modifier_native(c).map_err(|e| crate::links5_13_14::counted_prefix(c.vm, before, e))
    })
}

/// Binds the four protection-timer natives in Off (keep-existing). Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    for key in ENABLE_KEYS {
        bind_fn(vm, key, |c| {
            enable_protection_timer(c.vm, this(c, "EnableProtectionTimer")?)?;
            Ok(Value::None)
        })?;
    }
    for key in IS_ACTIVE_KEYS {
        bind_fn(vm, key, |c| Ok(Value::Bool(is_protection_timer_active(c.vm, this(c, "IsProtectionTimerActive")?)?)))?;
    }
    for key in GET_MIN_HEALTH_KEYS {
        bind_fn(vm, key, |c| {
            Ok(Value::Float(minimum_health_maintained(c.vm, this(c, "GetMinimumHealthMaintainedByProtectionTimer")?)?))
        })?;
    }
    for key in ELAPSED_KEYS {
        bind_fn(vm, key, |c| {
            protection_timer_elapsed(c.vm, this(c, "ProtectionTimerElapsed")?)?;
            Ok(Value::None)
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "protection_timer_tests.rs"]
mod tests;
