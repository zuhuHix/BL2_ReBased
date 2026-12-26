//! Owner: lane IMPL-STATUS-EFFECTS-LIFECYCLE. Clean-room `ParityMode::Off` implementation of
//! `StatusEffectsComponent` lifecycle natives (`RollChanceForStatusEffect`, `IsAffectedWithStatusEffectType`,
//! `IsRegionAffectedWithStatusEffect`), the native per-frame update helper (`tick_status_effects`), and Hub Ruling 1
//! explicit headless presentation stand-ins (`GetEmitterForSocketRegion`,
//! `StatusEffectReplicatedEmitter.UpdateEffect`, `UpdateBodyConsumptionPercent`, `UpdateAudio`, `StartEffectSound`,
//! `StopEffectSound`), from `docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` (§2, §5.1, §6, §8;
//! decision `2026-12-04-17`). AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented solely from tracked own-words docs (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`,
//! `NATIVE_DAMAGE_DEATH.md` §8, `NATIVE_WEAPON_FIRING.md` §4.2). **Every rule is UNVERIFIED in the running game.**
//! `ParityMode::Reference` binds nothing and stays unchanged.
//!
//! **Preflight & partial-writes discipline:**
//! - Every receiver and referenced object is checked resident without loading (`NotRead` on cold/failed/slotless).
//! - Every scalar property and struct field checks `array_dim == 1` and exact declared kind (`VmError::Script` on
//!   mismatch), rejecting non-finite floats (`NaN` / `±Inf`).
//! - All method lookups use load-free `Vm::find_loaded_method` (`NotRead` when code is unloaded).
//! - All heap writes, out-parameter writes, and call-entry checks (`Vm::check_call`) are dry-run before the first
//!   write or RNG draw; refusals after the first counted write / RNG draw / load transition carry
//!   `PARTIAL_WRITES_PREFIX` via `NotYet::after_partial_writes`.
//! - On owner death or `bStatusEffectsCleared` during a DoT tick, [`tick_status_effects`] returns immediately
//!   (skipping remaining active entries, step 5 `LastPrimaryStatusEffect`, and step 6 `UpdateAudio`).

use std::collections::BTreeSet;
use std::rc::Rc;

use ow_attr::api::EvalCx;
use ow_attr::math::BaseValueMode;
use ow_core::num::RoundingMode;
use ow_core::rand::{CrtStream, frand_f32};
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::hit::{acquire_pipeline, bind_fn, release_pipeline, this, with_state};

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md";

/// Number of `OngoingEffects` slots (`EStatusEffectType` 0..6, `STATUS_EFFECT_MAX` = 7).
pub const ONGOING_EFFECT_SLOTS: usize = crate::bleed_natives::ONGOING_EFFECT_SLOTS;
/// DoT cadence threshold in seconds (§2.4).
pub const DOT_TICK_INTERVAL: f32 = 0.33;
/// Minimum status-effect chance required to draw RNG and attempt application (§2.1).
pub const CHANCE_EPSILON: f32 = 0.0001;
/// Minimum `SpreadTimeInterval` for active status-effect spreading (§2.4, §5.1).
pub const SPREAD_INTERVAL_EPSILON: f32 = 0.0001;
/// Skill event ID fired when the last active entry of a status-effect type expires naturally (§2.4).
pub const SKILL_EVENT_STATUS_EFFECT_TYPE_END: u8 = 41;
/// `EDamageSurfaceType` slot for shields (`DamageDealtToShields > 0.0`).
pub const SURFACE_SHIELD: u8 = 3;
/// World-seeded CRT RNG stream used for status-effect chance rolls.
pub const STATUS_EFFECT_STREAM: CrtStream = CrtStream::StatusEffect;

/// Native paths bound by this module in `ParityMode::Off` (keep-existing).
pub const ROLL_CHANCE_FOR_STATUS_EFFECT: &str =
    "WillowGame.StatusEffectsComponent.RollChanceForStatusEffect";
pub const IS_AFFECTED_WITH_STATUS_EFFECT_TYPE: &str =
    "WillowGame.StatusEffectsComponent.IsAffectedWithStatusEffectType";
pub const IS_REGION_AFFECTED_WITH_STATUS_EFFECT: &str =
    "WillowGame.StatusEffectsComponent.IsRegionAffectedWithStatusEffect";

/// Hub Ruling 1 (`2026-12-04-17`) headless presentation native paths (Off only, keep-existing).
pub const GET_EMITTER_FOR_SOCKET_REGION: &str =
    "WillowGame.StatusEffectsComponent.GetEmitterForSocketRegion";
pub const EMITTER_UPDATE_EFFECT: &str =
    "WillowGame.StatusEffectReplicatedEmitter.UpdateEffect";
pub const UPDATE_BODY_CONSUMPTION_PERCENT: &str =
    "WillowGame.StatusEffectsComponent.UpdateBodyConsumptionPercent";
pub const UPDATE_AUDIO: &str = "WillowGame.StatusEffectsComponent.UpdateAudio";
pub const START_EFFECT_SOUND: &str = "WillowGame.StatusEffectsComponent.StartEffectSound";
pub const STOP_EFFECT_SOUND: &str = "WillowGame.StatusEffectsComponent.StopEffectSound";

/// All nine native keys bound by [`register`] in `ParityMode::Off`.
pub const ALL_NATIVE_PATHS: [&str; 9] = [
    ROLL_CHANCE_FOR_STATUS_EFFECT,
    IS_AFFECTED_WITH_STATUS_EFFECT_TYPE,
    IS_REGION_AFFECTED_WITH_STATUS_EFFECT,
    GET_EMITTER_FOR_SOCKET_REGION,
    EMITTER_UPDATE_EFFECT,
    UPDATE_BODY_CONSUMPTION_PERCENT,
    UPDATE_AUDIO,
    START_EFFECT_SOUND,
    STOP_EFFECT_SOUND,
];

/// Setup harness-input log line for [`enable_headless_status_effect_presentation`].
pub const HEADLESS_STATUS_EFFECT_PRESENTATION_INPUT: &str =
    "harness input: the world turns on headless status-effect presentation stand-ins for \
     GetEmitterForSocketRegion, StatusEffectReplicatedEmitter.UpdateEffect, \
     UpdateBodyConsumptionPercent, and UpdateAudio/StartEffectSound/StopEffectSound \
     (hub ruling 2026-12-04-17; UNVERIFIED)";

/// Per-call harness-input log lines for Hub Ruling 1 presentation stand-ins.
pub const GET_EMITTER_HEADLESS_LINE: &str =
    "harness input: StatusEffectsComponent.GetEmitterForSocketRegion returned None \
     (headless presentation stand-in, hub ruling 2026-12-04-17; UNVERIFIED)";
pub const EMITTER_UPDATE_EFFECT_HEADLESS_LINE: &str =
    "harness input: StatusEffectReplicatedEmitter.UpdateEffect skipped particle update \
     (headless presentation stand-in, hub ruling 2026-12-04-17; UNVERIFIED)";
pub const UPDATE_BODY_CONSUMPTION_HEADLESS_LINE: &str =
    "harness input: StatusEffectsComponent.UpdateBodyConsumptionPercent skipped material update \
     (headless presentation stand-in, hub ruling 2026-12-04-17; UNVERIFIED)";
pub const UPDATE_AUDIO_HEADLESS_LINE: &str =
    "harness input: StatusEffectsComponent.UpdateAudio cleared bUpdateAudio=false and skipped \
     Wwise audio update (headless presentation stand-in, hub ruling 2026-12-04-17; UNVERIFIED)";
pub const START_EFFECT_SOUND_HEADLESS_LINE: &str =
    "harness input: StatusEffectsComponent.StartEffectSound skipped Wwise sound start \
     (headless presentation stand-in, hub ruling 2026-12-04-17; UNVERIFIED)";
pub const STOP_EFFECT_SOUND_HEADLESS_LINE: &str =
    "harness input: StatusEffectsComponent.StopEffectSound skipped Wwise sound stop \
     (headless presentation stand-in, hub ruling 2026-12-04-17; UNVERIFIED)";

// ---------------------------------------------------------------------------------------------------------------
// Explicit Off headless presentation setting (Hub Ruling 1, decision 2026-12-04-17)
// ---------------------------------------------------------------------------------------------------------------

/// Explicit Off-only VM service enabling headless status-effect presentation stand-ins
/// (hub ruling 1 of decision `2026-12-04-17`, extending `2026-12-04-05`'s
/// [`crate::bleed_natives::HeadlessPresentation`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessStatusEffectPresentation;

/// Enables [`HeadlessStatusEffectPresentation`] in `ParityMode::Off`, logging
/// [`HEADLESS_STATUS_EFFECT_PRESENTATION_INPUT`]. Refuses in `Reference` or if already enabled.
pub fn enable_headless_status_effect_presentation(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessStatusEffectPresentation".to_string(),
            reason: "headless status-effect presentation stand-ins are an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessStatusEffectPresentation)?;
    vm.log.push(HEADLESS_STATUS_EFFECT_PRESENTATION_INPUT.to_string());
    Ok(())
}

/// Whether headless status-effect presentation stand-ins are explicitly enabled in `ParityMode::Off`.
/// Satisfied by either [`HeadlessStatusEffectPresentation`] or [`crate::bleed_natives::HeadlessPresentation`].
pub fn headless_presentation_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off
        && (vm.service::<HeadlessStatusEffectPresentation>().is_some()
            || vm.service::<crate::bleed_natives::HeadlessPresentation>().is_some())
}

/// Canonical struct path for cooked `AttributeInitializationData`.
const ATTRIBUTE_INIT_DATA_STRUCT: &str =
    "Engine.AttributeInitializationDefinition.AttributeInitializationData";
/// Maximum recursion depth for resident `AttributeInitializationData` preflight.
const MAX_INIT_PREFLIGHT_DEPTH: usize = 32;

/// Tracks the exact `FuncId`s installed by THIS module's presentation stand-in registrations.
/// Pre-existing bindings/overrides kept by registration are recorded as `None` so `Tick` and
/// `RollChanceForStatusEffect` never misclassify a working pre-existing implementation as this module's stand-in.
#[derive(Debug, Default)]
struct InstalledStandIns {
    get_emitter: Option<FuncId>,
    emitter_update: Option<FuncId>,
    update_body: Option<FuncId>,
    update_audio: Option<FuncId>,
    start_sound: Option<FuncId>,
    stop_sound: Option<FuncId>,
}

impl InstalledStandIns {
    fn any_installed(&self) -> bool {
        self.get_emitter.is_some()
            || self.emitter_update.is_some()
            || self.update_body.is_some()
            || self.update_audio.is_some()
            || self.start_sound.is_some()
            || self.stop_sound.is_some()
    }
}

fn installed_update_audio(vm: &Vm) -> Option<FuncId> {
    vm.service::<InstalledStandIns>()
        .and_then(|s| s.try_borrow().ok().and_then(|g| g.update_audio))
}

fn has_any_installed_presentation_standin(vm: &Vm) -> bool {
    vm.service::<InstalledStandIns>()
        .is_some_and(|s| s.try_borrow().is_ok_and(|g| g.any_installed()))
}

/// Binds native `f` to `path` (keep-existing) and returns `Some(id)` ONLY when THIS call installed it.
#[track_caller]
fn bind_fn_tracked(
    vm: &mut Vm,
    path: &str,
    f: impl Fn(&mut NativeCall<'_>) -> Result<Value, VmError> + 'static,
) -> Result<Option<FuncId>, VmError> {
    let Ok(id) = vm.find_function(path) else {
        return Ok(None);
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) {
        return Ok(None);
    }
    let was_bound = vm.is_bound_unaudited(id);
    bind_fn(vm, path, f)?;
    Ok((!was_bound && vm.is_bound_unaudited(id)).then_some(id))
}

/// Binds `f` to `path` (keep-existing): uses `hit::bind` when declared native, or `Vm::override_script` when
/// declared as a script function (as `GetEmitterForSocketRegion`, `StatusEffectReplicatedEmitter.UpdateEffect`, and
/// `StatusEffectsComponent.UpdateAudio` are in cooked `WillowGame.upk`). Returns `Some(id)` ONLY when THIS call
/// actually installed the binding or script override.
#[track_caller]
fn bind_or_override_tracked(
    vm: &mut Vm,
    path: &str,
    f: impl Fn(&mut NativeCall<'_>) -> Result<Value, VmError> + 'static,
) -> Result<Option<FuncId>, VmError> {
    let Ok(id) = vm.find_function(path) else {
        return Ok(None);
    };
    if vm.function(id).is_some_and(|d| d.is_native()) {
        return bind_fn_tracked(vm, path, f);
    }
    match vm.override_script(path, Rc::new(f)) {
        Ok(()) => Ok(Some(id)),
        Err(VmError::Registration { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Binds all `StatusEffectsComponent` lifecycle natives and Hub Ruling 1 presentation stand-ins in
/// `ParityMode::Off` (keep-existing). `ParityMode::Reference` binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, ROLL_CHANCE_FOR_STATUS_EFFECT, roll_chance_for_status_effect)?;
    bind_fn(vm, IS_AFFECTED_WITH_STATUS_EFFECT_TYPE, is_affected_with_status_effect_type)?;
    bind_fn(vm, IS_REGION_AFFECTED_WITH_STATUS_EFFECT, is_region_affected_with_status_effect)?;
    let get_emitter = bind_or_override_tracked(vm, GET_EMITTER_FOR_SOCKET_REGION, get_emitter_for_socket_region)?;
    let emitter_update = bind_or_override_tracked(vm, EMITTER_UPDATE_EFFECT, emitter_update_effect)?;
    let update_body = bind_fn_tracked(vm, UPDATE_BODY_CONSUMPTION_PERCENT, update_body_consumption_percent)?;
    let update_audio = bind_or_override_tracked(vm, UPDATE_AUDIO, update_audio)?;
    let start_sound = bind_fn_tracked(vm, START_EFFECT_SOUND, start_effect_sound)?;
    let stop_sound = bind_fn_tracked(vm, STOP_EFFECT_SOUND, stop_effect_sound)?;

    if vm.service::<InstalledStandIns>().is_none() {
        vm.add_service(InstalledStandIns::default())?;
    }
    if let Some(cell) = vm.service::<InstalledStandIns>() {
        let mut guard = cell
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("InstalledStandIns"))?;
        if let Some(id) = get_emitter {
            guard.get_emitter = Some(id);
        }
        if let Some(id) = emitter_update {
            guard.emitter_update = Some(id);
        }
        if let Some(id) = update_body {
            guard.update_body = Some(id);
        }
        if let Some(id) = update_audio {
            guard.update_audio = Some(id);
        }
        if let Some(id) = start_sound {
            guard.start_sound = Some(id);
        }
        if let Some(id) = stop_sound {
            guard.stop_sound = Some(id);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Shared strict load-free / write-free / name-intern-free helpers
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn map_out_err(what: &str, err: VmError) -> VmError {
    match err {
        VmError::NotYet(n) => VmError::NotYet(n),
        other => bad(what, format!("out parameter write check failed: {other}")),
    }
}

fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn after_counted_writes(vm: &Vm, before: (u64, u64, u64, u64), err: VmError) -> VmError {
    match err {
        VmError::NotYet(n) if marks(vm) != before => VmError::NotYet(n.after_partial_writes()),
        other => other,
    }
}

fn finite_f32(what: &str, name: &str, v: f32) -> Result<f32, VmError> {
    if !v.is_finite() {
        return Err(bad(what, format!("{name} holds a non-finite float")));
    }
    Ok(v)
}

fn finite_f64(what: &str, name: &str, v: f64) -> Result<f64, VmError> {
    if !v.is_finite() {
        return Err(bad(what, format!("{name} produced a non-finite float")));
    }
    Ok(v)
}

fn prop_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", path_of(vm, o))))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}'s {name} was skipped when decoded", path_of(vm, o)),
            RECORD,
        )
        .into());
    }
    let decl = vm
        .space
        .classes
        .decl(p)
        .cloned()
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    Ok((p, decl))
}

fn has_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm.space.prop(class, name).is_some())
}

fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Byte { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar byte")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_int_strict(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Int) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar int")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(n) => Ok((p, *n)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_float_strict(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Float) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => Ok((p, finite_f32(what, name, *f)?)),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_float_attr(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::FloatAttribute) || d.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} is not declared as a scalar FloatAttribute"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => Ok((p, finite_f32(what, name, *f)?)),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn validate_status_effect_type(ty: u8, what: &str) -> Result<u8, VmError> {
    if usize::from(ty) >= ONGOING_EFFECT_SLOTS {
        return Err(bad(
            what,
            format!("StatusEffectType {ty} is outside valid 0..{ONGOING_EFFECT_SLOTS} range"),
        ));
    }
    Ok(ty)
}

fn check_attribute_init_data_kind(
    vm: &Vm,
    kind: &PropKind,
    array_dim: i32,
    name: &str,
    what: &str,
) -> Result<StructId, VmError> {
    if array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} is not declared as a scalar AttributeInitializationData struct"),
        ));
    }
    let PropKind::Struct(sid) = *kind else {
        return Err(bad(
            what,
            format!("{name} is not declared as an AttributeInitializationData struct"),
        ));
    };
    let canonical = vm
        .space
        .classes
        .struct_by_path(ATTRIBUTE_INIT_DATA_STRUCT)
        .ok_or_else(|| bad(what, format!("{ATTRIBUTE_INIT_DATA_STRUCT} is not declared")))?;
    if sid != canonical {
        let got = vm
            .space
            .classes
            .struct_layout(sid)
            .map_or_else(|| format!("{sid:?}"), |l| l.path().to_string());
        return Err(bad(
            what,
            format!("{name} is declared as struct {got}, expected {ATTRIBUTE_INIT_DATA_STRUCT}"),
        ));
    }
    for (field, want_float) in [
        ("BaseValueConstant", true),
        ("BaseValueAttribute", false),
        ("InitializationDefinition", false),
        ("BaseValueScaleConstant", true),
    ] {
        let (_, fd) = struct_field_decl(vm, sid, field, what)?;
        let kind_ok = if want_float {
            matches!(fd.kind, PropKind::Float)
        } else {
            matches!(fd.kind, PropKind::Object { .. })
        };
        if !kind_ok || fd.array_dim != 1 {
            return Err(bad(
                what,
                format!("AttributeInitializationData.{field} has unexpected declaration"),
            ));
        }
    }
    Ok(sid)
}

fn read_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Object { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok((p, *r)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn read_obj_or_iface(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Object { .. } | PropKind::Interface { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object or interface")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => Ok((p, *r)),
        other => Err(bad(
            what,
            format!("{name} holds {}, not an object or interface", other.kind_name()),
        )),
    }
}

fn read_struct_array(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<(PropId, StructId, Vec<Value>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    let PropKind::Array(inner) = &d.kind else {
        return Err(bad(what, format!("{name} is not declared as an array of structs")));
    };
    let PropKind::Struct(sid) = **inner else {
        return Err(bad(what, format!("{name} is not declared as an array of structs")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a dynamic array of structs")));
    }
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    for item in items.iter() {
        match item {
            Value::Struct(s) if s.ty == sid => {}
            Value::Struct(_) => {
                return Err(bad(what, format!("{name} contains a struct of the wrong type")));
            }
            other => {
                return Err(bad(
                    what,
                    format!("{name} contains {}, not a struct", other.kind_name()),
                ));
            }
        }
    }
    Ok((p, sid, items.as_ref().clone()))
}

fn read_obj_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Value, Vec<Option<ObjRef>>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    match &d.kind {
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }) && d.array_dim == 1 => {}
        _ => return Err(bad(what, format!("{name} is not declared as a dynamic array of objects"))),
    }
    let raw = vm.space.read(o, PropAddr::scalar(p))?.clone();
    let Value::Array(ref items) = raw else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item {
            Value::Object(r) => out.push(*r),
            other => {
                return Err(bad(
                    what,
                    format!("{name} contains {}, not an object", other.kind_name()),
                ));
            }
        }
    }
    Ok((p, raw, out))
}

fn check_write(vm: &Vm, o: ObjRef, p: PropId, v: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, PropAddr::scalar(p), &[], v)
        .map_err(|e| bad(what, format!("write preflight failed: {e}")))
}

fn struct_field_decl<'a>(
    vm: &'a Vm,
    sid: StructId,
    name: &str,
    what: &str,
) -> Result<(usize, &'a PropertyDecl), VmError> {
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, format!("struct {sid:?} has no layout")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| bad(what, format!("struct {} declares no {name}", layout.path())))?;
    Ok((idx as usize, decl))
}

fn struct_has_field(vm: &Vm, sid: StructId, name: &str) -> bool {
    let Some(id) = vm.space.names.find(name) else {
        return false;
    };
    vm.space
        .classes
        .struct_layout(sid)
        .and_then(|l| l.field(id))
        .is_some()
}

fn struct_field<'a>(
    vm: &'a Vm,
    v: &'a Value,
    name: &str,
    what: &str,
) -> Result<(usize, &'a PropertyDecl, &'a Value), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("{name} holder is not a struct")))?;
    let (idx, decl) = struct_field_decl(vm, s.ty, name, what)?;
    let val = s
        .fields
        .get(idx)
        .ok_or_else(|| bad(what, format!("struct slot {name} out of range")))?;
    Ok((idx, decl, val))
}

fn struct_bool(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, bool), VmError> {
    let (idx, d, val) = struct_field(vm, v, name, what)?;
    if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar bool")));
    }
    match val {
        Value::Bool(b) => Ok((idx, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn struct_byte(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, u8), VmError> {
    let (idx, d, val) = struct_field(vm, v, name, what)?;
    if !matches!(d.kind, PropKind::Byte { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar byte")));
    }
    match val {
        Value::Byte(b) => Ok((idx, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn struct_float(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, f32), VmError> {
    let (idx, d, val) = struct_field(vm, v, name, what)?;
    if !matches!(d.kind, PropKind::Float) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float")));
    }
    match val {
        Value::Float(f) => Ok((idx, finite_f32(what, name, *f)?)),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn struct_obj(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, Option<ObjRef>), VmError> {
    let (idx, d, val) = struct_field(vm, v, name, what)?;
    if !matches!(d.kind, PropKind::Object { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object")));
    }
    match val {
        Value::Object(r) => Ok((idx, *r)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn struct_obj_or_iface(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, Option<ObjRef>), VmError> {
    let (idx, d, val) = struct_field(vm, v, name, what)?;
    if !matches!(d.kind, PropKind::Object { .. } | PropKind::Interface { .. }) || d.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} is not declared as a scalar object or interface"),
        ));
    }
    match val {
        Value::Object(r) | Value::Interface(r) => Ok((idx, *r)),
        other => Err(bad(
            what,
            format!("{name} holds {}, not an object or interface", other.kind_name()),
        )),
    }
}

fn struct_class(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, Option<ClassId>), VmError> {
    let (idx, d, val) = struct_field(vm, v, name, what)?;
    if !matches!(d.kind, PropKind::Class { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar class")));
    }
    match val {
        Value::Class(c) => Ok((idx, *c)),
        other => Err(bad(what, format!("{name} holds {}, not a class", other.kind_name()))),
    }
}

fn set_struct_field(v: &mut Value, idx: usize, new_val: Value, what: &str) -> Result<(), VmError> {
    let Value::Struct(rc) = v else {
        return Err(bad(what, "expected struct value"));
    };
    let s = std::rc::Rc::make_mut(rc);
    let slot = s
        .fields
        .get_mut(idx)
        .ok_or_else(|| bad(what, "struct field index out of range"))?;
    *slot = new_val;
    Ok(())
}

/// Strictly load-free method lookup: returns `NotRead` if the class's code is not loaded.
fn find_loaded_method_strict(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<FuncId>, VmError> {
    let entry = vm.space.heap.get(o)?;
    match vm.find_loaded_method(entry.class, name, entry.state) {
        None => Err(NotYet::not_read(
            format!("{what}: {}.{name} code is not loaded (a load is a write)", path_of(vm, o)),
            RECORD,
        )
        .into()),
        Some(found) => Ok(found),
    }
}

fn opt_obj_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if i >= c.arg_count() || !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::None => Ok(None),
        Value::Object(r) | Value::Interface(r) => Ok(*r),
        other => Err(bad(
            what,
            format!("argument {i} holds {}, not an object", other.kind_name()),
        )),
    }
}

fn opt_struct_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<Value>, VmError> {
    if i >= c.arg_count() || !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::None => Ok(None),
        v @ Value::Struct(_) => Ok(Some(v.clone())),
        other => Err(bad(
            what,
            format!("argument {i} holds {}, not a struct", other.kind_name()),
        )),
    }
}

fn opt_float_arg(c: &NativeCall<'_>, i: usize, default: f32, what: &str) -> Result<f32, VmError> {
    if i >= c.arg_count() || !c.has(i) {
        return Ok(default);
    }
    match c.arg(i)? {
        Value::None => Ok(default),
        Value::Float(f) => finite_f32(what, "ChanceModifier", *f),
        other => Err(bad(
            what,
            format!("argument {i} holds {}, not a float", other.kind_name()),
        )),
    }
}

/// Validates a resident `AttributeInitializationData` struct and every attribute / initialization definition
/// reachable from it without loading any object, writing any state, or drawing RNG. Returns `Ok(uses_rng)` where
/// `uses_rng` is true if any reachable `InitializationDefinition` has `RandomVariance.bEnabled == true`.
fn preflight_init_resident(
    vm: &mut Vm,
    val: &Value,
    name: &str,
    what: &str,
) -> Result<bool, VmError> {
    let mut path = Vec::new();
    let mut done = Vec::new();
    let (_, uses_rng) = preflight_init_resident_in(vm, val, name, what, 0, &mut path, &mut done)?;
    Ok(uses_rng)
}

fn preflight_init_resident_in(
    vm: &mut Vm,
    val: &Value,
    name: &str,
    what: &str,
    depth: usize,
    path: &mut Vec<ObjRef>,
    done: &mut Vec<(ObjRef, usize, bool)>,
) -> Result<(usize, bool), VmError> {
    if depth > MAX_INIT_PREFLIGHT_DEPTH {
        return Err(bad(
            what,
            format!("{name} nested deeper than {MAX_INIT_PREFLIGHT_DEPTH}"),
        ));
    }
    let s = val.as_struct().ok_or_else(|| {
        bad(
            what,
            format!("{name} holds {}, expected {ATTRIBUTE_INIT_DATA_STRUCT}", val.kind_name()),
        )
    })?;
    check_attribute_init_data_kind(vm, &PropKind::Struct(s.ty), 1, name, what)?;
    let init = ow_attr::eval::init_data(&vm.space, val)
        .map_err(|e| bad(what, format!("{name} is not valid AttributeInitializationData: {e}")))?;
    finite_f32(what, "BaseValueConstant", init.base_value_constant)?;
    finite_f32(what, "BaseValueScaleConstant", init.base_value_scale_constant)?;

    if let Some(attr) = init.base_value_attribute {
        resident(vm, attr)?;
        let attrs = vm.attrs.clone();
        attrs.preflight_read_resident(attr, &mut EvalCx::new(vm))?;
    }

    let Some(def) = init.initialization_definition else {
        return Ok((0, false));
    };
    if path.contains(&def) {
        return Err(bad(what, format!("{name} has a cyclic InitializationDefinition")));
    }
    if let Some(&(_, height, rng)) = done.iter().find(|(d, _, _)| *d == def) {
        if depth + height > MAX_INIT_PREFLIGHT_DEPTH {
            return Err(bad(
                what,
                format!("{name} nested deeper than {MAX_INIT_PREFLIGHT_DEPTH}"),
            ));
        }
        return Ok((height, rng));
    }

    resident(vm, def)?;
    let (_, mode_raw) = read_byte(vm, def, "BaseValueMode", what)?;
    if BaseValueMode::from_raw(i64::from(mode_raw)).is_none() {
        return Err(bad(what, format!("BaseValueMode {mode_raw} is outside the enum")));
    }
    let (_, round_raw) = read_byte(vm, def, "RoundingMode", what)?;
    if RoundingMode::from_value(round_raw).is_none() {
        return Err(bad(what, format!("RoundingMode {round_raw} is outside the enum")));
    }

    let read_def_struct = |vm: &Vm, field: &str| -> Result<Value, VmError> {
        let (p, d) = prop_decl(vm, def, field, what)?;
        if !matches!(d.kind, PropKind::Struct(_)) || d.array_dim != 1 {
            return Err(bad(what, format!("{field} is not declared as a scalar struct")));
        }
        let v = vm.space.read(def, PropAddr::scalar(p))?.clone();
        if v.as_struct().is_none() {
            return Err(bad(what, format!("{field} holds {}, not a struct", v.kind_name())));
        }
        Ok(v)
    };

    let formula = read_def_struct(vm, "ValueFormula")?;
    let conditional = read_def_struct(vm, "ConditionalInitialization")?;
    let variance = read_def_struct(vm, "RandomVariance")?;
    let range = read_def_struct(vm, "RangeRestriction")?;

    let mut nested_terms: Vec<(&'static str, Value)> = Vec::new();
    let mut uses_rng = false;

    if struct_bool(vm, &formula, "bEnabled", what)?.1 {
        for field in ["Multiplier", "Level", "Power", "Offset"] {
            let term = struct_field(vm, &formula, field, what)?.2.clone();
            nested_terms.push((field, term));
        }
    } else if struct_bool(vm, &conditional, "bEnabled", what)?.1 {
        let (_, list_decl, list_val) = struct_field(vm, &conditional, "ConditionalExpressionList", what)?;
        if !matches!(list_decl.kind, PropKind::Array(_)) || list_decl.array_dim != 1 {
            return Err(bad(what, "ConditionalExpressionList is not declared as a dynamic array"));
        }
        let entries = match list_val {
            Value::Array(items) => items.as_ref().clone(),
            other => {
                return Err(bad(
                    what,
                    format!("ConditionalExpressionList holds {}, not an array", other.kind_name()),
                ));
            }
        };
        let mut always = false;
        for entry in &entries {
            let (_, expr_decl, expr_val) = struct_field(vm, entry, "Expressions", what)?;
            if !matches!(expr_decl.kind, PropKind::Array(_)) || expr_decl.array_dim != 1 {
                return Err(bad(what, "Expressions is not declared as a dynamic array"));
            }
            let expr_items = match expr_val {
                Value::Array(items) => items.as_ref().clone(),
                other => {
                    return Err(bad(
                        what,
                        format!("Expressions holds {}, not an array", other.kind_name()),
                    ));
                }
            };
            for ex in &expr_items {
                if let Some(first) = struct_obj(vm, ex, "AttributeOperand1", what)?.1 {
                    resident(vm, first)?;
                    let attrs = vm.attrs.clone();
                    attrs.preflight_read_resident(first, &mut EvalCx::new(vm))?;
                    if let Some(second) = struct_obj(vm, ex, "AttributeOperand2", what)?.1 {
                        resident(vm, second)?;
                        let attrs = vm.attrs.clone();
                        attrs.preflight_read_resident(second, &mut EvalCx::new(vm))?;
                    }
                }
            }
            let bv = struct_field(vm, entry, "BaseValueIfTrue", what)?.2.clone();
            nested_terms.push(("BaseValueIfTrue", bv));
            if expr_items.is_empty() {
                always = true;
                break;
            }
        }
        if !always {
            let def_bv = struct_field(vm, &conditional, "DefaultBaseValue", what)?.2.clone();
            nested_terms.push(("DefaultBaseValue", def_bv));
        }
    }

    if struct_bool(vm, &variance, "bEnabled", what)?.1 {
        uses_rng = true;
        let low = struct_field(vm, &variance, "LowerBound", what)?.2.clone();
        let high = struct_field(vm, &variance, "UpperBound", what)?.2.clone();
        let _ = struct_bool(vm, &variance, "bUseIntegerRandomization", what)?;
        nested_terms.push(("LowerBound", low));
        nested_terms.push(("UpperBound", high));
    }
    if struct_bool(vm, &range, "bEnableMinValueRestriction", what)?.1 {
        let min_v = struct_field(vm, &range, "MinValue", what)?.2.clone();
        nested_terms.push(("MinValue", min_v));
    }
    if struct_bool(vm, &range, "bEnableMaxValueRestriction", what)?.1 {
        let max_v = struct_field(vm, &range, "MaxValue", what)?.2.clone();
        nested_terms.push(("MaxValue", max_v));
    }

    path.push(def);
    let mut height = 0usize;
    let res = (|| -> Result<(), VmError> {
        for (term_name, term_val) in &nested_terms {
            let (h, r) = preflight_init_resident_in(vm, term_val, term_name, what, depth + 1, path, done)?;
            height = height.max(1 + h);
            uses_rng |= r;
        }
        Ok(())
    })();
    path.pop();
    res?;
    done.push((def, height, uses_rng));
    Ok((height, uses_rng))
}

/// Evaluates a preflighted `AttributeInitializationData` struct inside a strict `load_free` scope.
fn eval_init_value_load_free(
    vm: &mut Vm,
    val: &Value,
    context_source: Option<ObjRef>,
    name: &str,
    what: &'static str,
) -> Result<f32, VmError> {
    let init = ow_attr::eval::init_data(&vm.space, val)
        .map_err(|e| bad(what, format!("{name} is not valid AttributeInitializationData: {e}")))?;
    if init.base_value_attribute.is_none() && init.initialization_definition.is_none() {
        let prod = f64::from(init.base_value_constant) * f64::from(init.base_value_scale_constant);
        return finite_f32(what, name, finite_f64(what, name, prod)? as f32);
    }
    let result = ow_attr::eval::load_free(what, || -> Result<f32, VmError> {
        let attrs = vm.attrs.clone();
        Ok(attrs.evaluate_init(&init, context_source, None, &mut EvalCx::new(vm))?)
    })?;
    finite_f32(what, name, result)
}

/// Strictly load-free, read-only evaluation of `Pawn.IsFriendly` / `WillowPawn.GetOpinion` / `Pawn.GetOpinion`
/// (mirroring `crate::hit::opinion` without loading any unloaded `Allegiance` or class code). Returns `Ok(Some(b))`
/// when resolved read-only, or `Ok(None)` when `IsFriendly` / `GetOpinion` has a custom non-stock implementation.
fn try_is_friendly_read_only(
    vm: &Vm,
    owner: ObjRef,
    other: ObjRef,
    is_friendly_fn: FuncId,
    what: &str,
) -> Result<Option<bool>, VmError> {
    let is_stock_friendly = vm
        .function(is_friendly_fn)
        .is_some_and(|d| d.path.as_str().eq_ignore_ascii_case("Engine.Pawn.IsFriendly"));
    if !is_stock_friendly {
        return Ok(None);
    }
    eval_opinion_read_only(vm, owner, Some(other), what, 0)
        .map(|opt| opt.map(|op| op == crate::hit::opinion::FRIENDLY))
}

fn eval_opinion_read_only(
    vm: &Vm,
    me: ObjRef,
    other: Option<ObjRef>,
    what: &str,
    depth: usize,
) -> Result<Option<u8>, VmError> {
    if depth > 8 {
        return Err(NotYet::not_read("StatusEffectsComponent: recursive charm opinion check", RECORD).into());
    }
    resident(vm, me)?;
    let Some(get_op) = find_loaded_method_strict(vm, me, "GetOpinion", what)? else {
        return Err(NotYet::not_read(
            format!("GetOpinion on a {} (its class declares none)", path_of(vm, me)),
            crate::hit::opinion::RECORD,
        )
        .into());
    };
    let path = vm.function(get_op).map(|d| d.path.as_str()).unwrap_or("");
    if path.eq_ignore_ascii_case("WillowGame.WillowPawn.GetOpinion") {
        let child = read_obj(vm, me, "CharmedChild", what)?.1;
        if other == Some(me) && child == Some(me) {
            return Err(NotYet::not_read(
                "a WillowPawn asking about itself while its CharmedChild is itself",
                crate::hit::opinion::RECORD,
            )
            .into());
        }
        if other.is_some() && child == other {
            return Ok(Some(crate::hit::opinion::ENEMY));
        }
        let parent = read_obj(vm, me, "CharmedParent", what)?.1;
        if other == Some(me) && parent == Some(me) {
            return Err(NotYet::not_read(
                "a WillowPawn asking about itself while its CharmedParent is itself",
                crate::hit::opinion::RECORD,
            )
            .into());
        }
        if let Some(o) = other {
            if parent == Some(o) {
                return Ok(Some(crate::hit::opinion::FRIENDLY));
            }
            if parent.is_none() && is_a(vm, o, "WillowGame.WillowPawn")? {
                resident(vm, o)?;
                if let Some(their_parent) = read_obj(vm, o, "CharmedParent", what)?.1 {
                    resident(vm, their_parent)?;
                    let Some(parent_op) = eval_opinion_read_only(vm, their_parent, Some(me), what, depth + 1)? else {
                        return Ok(None);
                    };
                    if parent_op == crate::hit::opinion::FRIENDLY {
                        return Ok(Some(crate::hit::opinion::ENEMY));
                    }
                }
            }
        }
        return generic_opinion_read_only(vm, me, other, what).map(Some);
    }
    if path.eq_ignore_ascii_case("Engine.Pawn.GetOpinion") {
        return generic_opinion_read_only(vm, me, other, what).map(Some);
    }
    Ok(None)
}

fn generic_opinion_read_only(
    vm: &Vm,
    me: ObjRef,
    other: Option<ObjRef>,
    what: &str,
) -> Result<u8, VmError> {
    let Some(own) = read_obj(vm, me, "Allegiance", what)?.1 else {
        return Ok(crate::hit::opinion::NEUTRAL);
    };
    resident(vm, own)?;
    if other == Some(me) {
        return Ok(read_byte(vm, own, "SelfOpinion", what)?.1);
    }
    let Some(other_obj) = other else {
        return Ok(crate::hit::opinion::NEUTRAL);
    };
    let theirs = if is_a(vm, other_obj, "WillowGame.WillowPawn")? {
        resident(vm, other_obj)?;
        read_obj(vm, other_obj, "Allegiance", what)?.1
    } else if is_a(vm, other_obj, "Engine.Pawn")? {
        return Err(NotYet::not_read(
            format!("the opinion of a {}", path_of(vm, other_obj)),
            crate::hit::opinion::RECORD,
        )
        .into());
    } else if is_a(vm, other_obj, "Engine.PawnAllegiance")? {
        Some(other_obj)
    } else if is_a(vm, other_obj, "Engine.Controller")? {
        None
    } else {
        return Err(NotYet::not_read(
            format!("the opinion of a {}", path_of(vm, other_obj)),
            crate::hit::opinion::RECORD,
        )
        .into());
    };
    let Some(theirs) = theirs else {
        return Ok(crate::hit::opinion::NEUTRAL);
    };
    resident(vm, theirs)?;
    if theirs == own {
        return Ok(read_byte(vm, own, "SelfOpinion", what)?.1);
    }
    let find_listed = |owner_al: ObjRef, list_name: &str, wanted: ObjRef| -> Result<Option<u8>, VmError> {
        let (_, _, items) = read_struct_array(vm, owner_al, list_name, what)?;
        for entry in &items {
            let (_, named) = struct_obj(vm, entry, "Allegiance", what)?;
            if named == Some(wanted) {
                return Ok(Some(struct_byte(vm, entry, "Opinion", what)?.1));
            }
        }
        Ok(None)
    };
    if let Some(op) = find_listed(own, "MyOpinions", theirs)? {
        return Ok(op);
    }
    if let Some(op) = find_listed(theirs, "OtherOpinions", own)? {
        return Ok(op);
    }
    if read_bool(vm, theirs, "bForceAllOtherOpinions", what)?.1 {
        Ok(read_byte(vm, theirs, "ForcedOtherOpinion", what)?.1)
    } else {
        Ok(read_byte(vm, own, "DefaultOpinion", what)?.1)
    }
}

/// Strictly load-free lookup of a resident `GlobalsDefinition` (never calls `stock_object` which loads).
fn resident_globals(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    if vm.service::<crate::hit::CombatState>().is_some()
        && let Some(g) = with_state(vm, |s| s.globals)?
    {
        resident(vm, g)?;
        return Ok(Some(g));
    }
    Ok(None)
}

/// Strictly load-free read of an actor's experience level (`ExpLevel`, or via `Pawn`/`PlayerReplicationInfo`).
fn load_free_exp_level(vm: &Vm, actor: ObjRef, what: &str) -> Result<Option<i32>, VmError> {
    resident(vm, actor)?;
    if has_prop(vm, actor, "PlayerReplicationInfo")?
        && let Some(pri) = read_obj(vm, actor, "PlayerReplicationInfo", what)?.1
    {
        resident(vm, pri)?;
        if has_prop(vm, pri, "ExpLevel")? {
            return Ok(Some(read_int_strict(vm, pri, "ExpLevel", what)?.1));
        }
    }
    if has_prop(vm, actor, "Pawn")?
        && let Some(pawn) = read_obj(vm, actor, "Pawn", what)?.1
    {
        resident(vm, pawn)?;
        if has_prop(vm, pawn, "ExpLevel")? {
            return Ok(Some(read_int_strict(vm, pawn, "ExpLevel", what)?.1));
        }
    }
    if has_prop(vm, actor, "ExpLevel")? {
        return Ok(Some(read_int_strict(vm, actor, "ExpLevel", what)?.1));
    }
    Ok(None)
}

/// Resolves `WorldInfo` load-free (from actor's `WorldInfo`, `Actors` service, or `CombatState.world`).
fn resolve_world_info(vm: &Vm, actor: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    if has_prop(vm, actor, "WorldInfo")?
        && let Some(w) = read_obj(vm, actor, "WorldInfo", what)?.1
    {
        return Ok(Some(w));
    }
    if let Some(actors) = vm.service::<ow_world::actors::Actors>()
        && let Some(w) = actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info()
    {
        return Ok(Some(w));
    }
    if vm.service::<crate::hit::CombatState>().is_some() {
        return with_state(vm, |s| s.world);
    }
    Ok(None)
}

/// Validates every element of `ActiveStatusEffects` for query helpers (`OwnerComponent`, `StatusEffectDefinition` +
/// `StatusEffectType`, and optionally `HitRegion`). Strictly write-free and load-free.
fn inspect_active_for_queries(
    vm: &Vm,
    comp: ObjRef,
    need_region: bool,
    what: &str,
) -> Result<Vec<(Option<u8>, Option<ObjRef>)>, VmError> {
    let (_, sid, items) = read_struct_array(vm, comp, "ActiveStatusEffects", what)?;
    // Validate struct declaration even when empty.
    let (_, owner_decl) = struct_field_decl(vm, sid, "OwnerComponent", what)?;
    if !matches!(owner_decl.kind, PropKind::Object { .. }) || owner_decl.array_dim != 1 {
        return Err(bad(what, "ActiveStatusEffect.OwnerComponent is not declared as a scalar object"));
    }
    let (_, def_decl) = struct_field_decl(vm, sid, "StatusEffectDefinition", what)?;
    if !matches!(def_decl.kind, PropKind::Object { .. }) || def_decl.array_dim != 1 {
        return Err(bad(what, "ActiveStatusEffect.StatusEffectDefinition is not declared as a scalar object"));
    }
    if need_region {
        let (_, reg_decl) = struct_field_decl(vm, sid, "HitRegion", what)?;
        if !matches!(reg_decl.kind, PropKind::Object { .. }) || reg_decl.array_dim != 1 {
            return Err(bad(what, "ActiveStatusEffect.HitRegion is not declared as a scalar object"));
        }
    }
    let mut out = Vec::with_capacity(items.len());
    for entry in &items {
        let (_, owner_comp) = struct_obj(vm, entry, "OwnerComponent", what)?;
        if owner_comp != Some(comp) {
            return Err(bad(
                what,
                "ActiveStatusEffect.OwnerComponent does not match this StatusEffectsComponent",
            ));
        }
        let (_, def_opt) = struct_obj(vm, entry, "StatusEffectDefinition", what)?;
        let ty = if let Some(def) = def_opt {
            resident(vm, def)?;
            Some(read_byte(vm, def, "StatusEffectType", what)?.1)
        } else {
            None
        };
        let region = if need_region {
            let (_, r) = struct_obj(vm, entry, "HitRegion", what)?;
            if let Some(reg) = r {
                resident(vm, reg)?;
            }
            r
        } else {
            None
        };
        out.push((ty, region));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// §2.2 Query helpers (native): IsAffectedWithStatusEffectType, IsRegionAffectedWithStatusEffect
// ---------------------------------------------------------------------------------------------------------------

/// `StatusEffectsComponent.IsAffectedWithStatusEffectType(EStatusEffectType Type) -> bool` (§2.2).
fn is_affected_with_status_effect_type(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.IsAffectedWithStatusEffectType";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !c.has(0) {
        return Err(bad(WHAT, "missing byte argument 0 (Type)"));
    }
    let target_type = match c.arg(0)? {
        Value::Byte(b) => *b,
        other => {
            return Err(bad(
                WHAT,
                format!("argument 0 (Type) holds {}, not a byte", other.kind_name()),
            ));
        }
    };
    let entries = inspect_active_for_queries(c.vm, me, false, WHAT)?;
    let found = entries.iter().any(|(ty, _)| *ty == Some(target_type));
    Ok(Value::Bool(found))
}

/// `StatusEffectsComponent.IsRegionAffectedWithStatusEffect(BodyHitRegionDefinition Region,
/// StatusEffectDefinition StatusEffect, optional out int AffectedIndex) -> bool` (§2.2).
fn is_region_affected_with_status_effect(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.IsRegionAffectedWithStatusEffect";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;

    // Early-exit gate (§2.2): StatusEffect == None returns false immediately BEFORE inspecting Region,
    // out AffectedIndex, or ActiveStatusEffects.
    let status_def = opt_obj_arg(c, 1, WHAT)?;
    let Some(def) = status_def else {
        return Ok(Value::Bool(false));
    };
    resident(c.vm, def)?;
    let want_type = read_byte(c.vm, def, "StatusEffectType", WHAT)?.1;

    let region = opt_obj_arg(c, 0, WHAT)?;
    if let Some(r) = region {
        resident(c.vm, r)?;
    }

    // Preflight optional `out int AffectedIndex` when supplied so malformed out slots fail deterministically.
    let has_out = c.arg_count() > 2 && c.has(2);
    if has_out {
        c.check_out(2, &Value::Int(0)).map_err(|e| map_out_err(WHAT, e))?;
    }

    let entries = inspect_active_for_queries(c.vm, me, true, WHAT)?;
    if entries.is_empty() {
        return Ok(Value::Bool(false));
    }

    for (idx, (ty, entry_region)) in entries.iter().enumerate() {
        if *ty == Some(want_type) && *entry_region == region {
            let idx_i32 = i32::try_from(idx)
                .map_err(|_| bad(WHAT, "ActiveStatusEffects index exceeds i32"))?;
            if has_out {
                c.set_out(2, Value::Int(idx_i32))
                    .map_err(|e| map_out_err(WHAT, e))?;
            }
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

// ---------------------------------------------------------------------------------------------------------------
// §2.1 StatusEffectsComponent.RollChanceForStatusEffect (native)
// ---------------------------------------------------------------------------------------------------------------

fn element_chance_field(status_type: u8) -> Option<&'static str> {
    match status_type {
        1 => Some("InstigatedIncendiaryStatusChanceModifier"),
        2 => Some("InstigatedCorrosiveStatusChanceModifier"),
        3 => Some("InstigatedShockStatusChanceModifier"),
        4 => Some("InstigatedAmpStatusChanceModifier"),
        _ => None,
    }
}

fn call_causer_f32(
    vm: &mut Vm,
    causer: ObjRef,
    method: &str,
    args: Vec<Value>,
    what: &str,
) -> Result<f32, VmError> {
    let f = find_loaded_method_strict(vm, causer, method, what)?
        .ok_or_else(|| bad(what, format!("{} declares no {method}", path_of(vm, causer))))?;
    vm.check_call(f, args.clone())?;
    let ret = vm.call(f, Some(causer), args)?.ret;
    match ret {
        Value::Float(v) => finite_f32(what, method, v),
        other => Err(bad(what, format!("{method} returned {}, not a float", other.kind_name()))),
    }
}

fn check_struct_defined_rec(
    vm: &Vm,
    sid: StructId,
    seen: &mut Vec<StructId>,
    what: &str,
) -> Result<(), VmError> {
    if seen.contains(&sid) {
        return Err(bad(what, format!("cyclic struct layout {sid:?}")));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, format!("struct {sid:?} has no layout")))?;
    seen.push(sid);
    let nested: Vec<StructId> = layout
        .fields()
        .filter_map(|(_, d)| match d.kind {
            PropKind::Struct(inner) => Some(inner),
            _ => None,
        })
        .collect();
    for inner in nested {
        check_struct_defined_rec(vm, inner, seen, what)?;
    }
    seen.pop();
    Ok(())
}

fn safe_zero_value(vm: &Vm, kind: &PropKind, what: &str) -> Result<Value, VmError> {
    if let PropKind::Struct(sid) = kind {
        check_struct_defined_rec(vm, *sid, &mut Vec::new(), what)?;
    }
    Ok(vm.space.classes.zero_value(kind))
}

fn build_apply_args(
    vm: &Vm,
    apply_fn: FuncId,
    instigated_by: Option<ObjRef>,
    hit_location: Option<&Value>,
    momentum: Option<&Value>,
    damage_type: &Value,
    status_def: ObjRef,
    damage_summary: Option<&Value>,
    hit_info: Option<&Value>,
    damage_causer: Option<ObjRef>,
    hit_region: Option<ObjRef>,
    what: &str,
) -> Result<Vec<Value>, VmError> {
    let params = vm
        .function(apply_fn)
        .map(|d| d.params.clone())
        .unwrap_or_default();
    let mut args = Vec::with_capacity(params.len());
    for p in &params {
        let lower = vm.space.names.text(p.name).to_ascii_lowercase();
        let val = match lower.as_str() {
            "instigatedby" | "eventinstigator" => Value::Object(instigated_by),
            "hitlocation" => match hit_location {
                Some(v) => v.clone(),
                None => safe_zero_value(vm, &p.kind, what)?,
            },
            "momentum" => match momentum {
                Some(v) => v.clone(),
                None => safe_zero_value(vm, &p.kind, what)?,
            },
            "damagetype" => {
                if matches!(damage_type, Value::None) {
                    safe_zero_value(vm, &p.kind, what)?
                } else {
                    damage_type.clone()
                }
            }
            "statuseffectdefinition" | "in_statuseffectdefinition" | "statuseffect" => {
                Value::Object(Some(status_def))
            }
            "damagesummary" => match damage_summary {
                Some(v) => v.clone(),
                None => safe_zero_value(vm, &p.kind, what)?,
            },
            "hitinfo" => match hit_info {
                Some(v) => v.clone(),
                None => safe_zero_value(vm, &p.kind, what)?,
            },
            "damagecauser" => crate::hit::causer_arg(vm, &p.kind, damage_causer),
            "hitregion" => Value::Object(hit_region),
            "bisfromspreading" => Value::Bool(false),
            _ => safe_zero_value(vm, &p.kind, what)?,
        };
        args.push(val);
    }
    Ok(args)
}

fn resolve_roll_surface(
    vm: &Vm,
    owner: ObjRef,
    shield_damage: f32,
    hit_region: Option<ObjRef>,
    hit_info: Option<&Value>,
    what: &str,
) -> Result<(u8, Option<ObjRef>), VmError> {
    let effective_region = if let Some(hr) = hit_region {
        Some(hr)
    } else if has_prop(vm, owner, "MyHitRegionHelper")? && has_prop(vm, owner, "BodyClass")? {
        let dummy = Value::None;
        let hit_val = hit_info.unwrap_or(&dummy);
        crate::link34::hit_region_from_hit(vm, owner, hit_val, what)?
    } else {
        None
    };
    if let Some(reg) = effective_region {
        resident(vm, reg)?;
    }
    if shield_damage > 0.0 {
        return Ok((SURFACE_SHIELD, effective_region));
    }
    if let Some(reg) = effective_region {
        let surf = crate::link34::region_surface(vm, reg, what)?;
        return Ok((surf, Some(reg)));
    }
    if has_prop(vm, owner, "DefaultDamageSurfaceType")? {
        return Ok((read_byte(vm, owner, "DefaultDamageSurfaceType", what)?.1, None));
    }
    Ok((0, None))
}

/// `StatusEffectsComponent.RollChanceForStatusEffect(InstigatedBy, HitLocation, Momentum, DamageType,
/// StatusEffectDefinition, DamageSummary, HitInfo, DamageCauser, HitRegion, optional ChanceModifier)` (§2.1).
fn roll_chance_for_status_effect(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.RollChanceForStatusEffect";
    let before = marks(c.vm);

    let me = this(c, WHAT)?;
    resident(c.vm, me)?;

    // Step 1: Entry gates before unrelated reads, queries, or RNG draws.
    let (_, enabled) = read_bool(c.vm, me, "bEnabled", WHAT)?;
    let (_, owner_died) = read_bool(c.vm, me, "bOwnerDied", WHAT)?;
    let (_, can_apply) = read_bool(c.vm, me, "bCanApplyStatusEffects", WHAT)?;
    if !enabled || owner_died || !can_apply {
        return Ok(Value::None);
    }
    let status_def = opt_obj_arg(c, 4, WHAT)?;
    let (_, owner) = read_obj(c.vm, me, "Owner", WHAT)?;
    let (Some(status_def), Some(owner)) = (status_def, owner) else {
        return Ok(Value::None);
    };
    resident(c.vm, status_def)?;
    resident(c.vm, owner)?;

    // --- Strictly write-free / load-free / RNG-free preflight before ANY query dispatch or RNG draw ---
    let instigated_by = opt_obj_arg(c, 0, WHAT)?;
    if let Some(inst) = instigated_by {
        resident(c.vm, inst)?;
    }
    let hit_location = opt_struct_arg(c, 1, WHAT)?;
    let momentum = opt_struct_arg(c, 2, WHAT)?;
    let damage_type = if c.arg_count() > 3 && c.has(3) {
        match c.arg(3)? {
            v @ (Value::Class(_) | Value::Object(None) | Value::None) => v.clone(),
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 3 (DamageType) holds {}, not a class", other.kind_name()),
                ));
            }
        }
    } else {
        Value::None
    };
    let damage_summary = opt_struct_arg(c, 5, WHAT)?;
    let hit_info = opt_struct_arg(c, 6, WHAT)?;
    let damage_causer = opt_obj_arg(c, 7, WHAT)?;
    if let Some(causer) = damage_causer {
        resident(c.vm, causer)?;
    }
    let hit_region = opt_obj_arg(c, 8, WHAT)?;
    if let Some(hr) = hit_region {
        resident(c.vm, hr)?;
    }
    let chance_modifier = opt_float_arg(c, 9, 1.0, WHAT)?;

    let owner_target = if has_prop(c.vm, me, "OwnerTarget")? {
        let (_, t) = read_obj_or_iface(c.vm, me, "OwnerTarget", WHAT)?;
        if let Some(target) = t {
            resident(c.vm, target)?;
        }
        t
    } else {
        None
    };
    let guaranteed = if has_prop(c.vm, me, "bAlwaysApplyStatusEffects")? {
        read_bool(c.vm, me, "bAlwaysApplyStatusEffects", WHAT)?.1
    } else {
        false
    };

    // Preflight ApplyStatusEffect lookup, call-entry check, and presentation reachability BEFORE any query or RNG.
    let apply_fn = find_loaded_method_strict(c.vm, me, "ApplyStatusEffect", WHAT)?
        .ok_or_else(|| bad(WHAT, format!("{} declares no ApplyStatusEffect", path_of(c.vm, me))))?;
    let apply_args = build_apply_args(
        c.vm,
        apply_fn,
        instigated_by,
        hit_location.as_ref(),
        momentum.as_ref(),
        &damage_type,
        status_def,
        damage_summary.as_ref(),
        hit_info.as_ref(),
        damage_causer,
        hit_region,
        WHAT,
    )?;
    c.vm.check_call(apply_fn, apply_args.clone())?;
    let apply_is_script = c.vm.function(apply_fn).is_some_and(|d| !d.is_native());
    let reaches_disabled_presentation = apply_is_script
        && !headless_presentation_enabled(c.vm)
        && (has_any_installed_presentation_standin(c.vm)
            || [
                "GetEmitterForSocketRegion",
                "UpdateBodyConsumptionPercent",
                "UpdateAudio",
                "StartEffectSound",
                "StopEffectSound",
            ]
            .iter()
            .any(|m| {
                matches!(
                    find_loaded_method_strict(c.vm, me, m, WHAT),
                    Ok(Some(fid))
                        if c.vm.function(fid).is_some_and(|d| d.is_native())
                            && !c.vm.is_bound_unaudited(fid)
                )
            }));
    if reaches_disabled_presentation {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.ApplyStatusEffect: reaches headless status-effect presentation stand-ins (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }

    let can_recv_call = if let Some(target) = owner_target {
        let can_recv_fn = find_loaded_method_strict(c.vm, target, "CanReceiveStatusEffects", WHAT)?
            .ok_or_else(|| bad(WHAT, format!("{} declares no CanReceiveStatusEffects", path_of(c.vm, target))))?;
        let args = match c.vm.function(can_recv_fn).map(|d| d.params.len()) {
            Some(0) => Vec::new(),
            _ => vec![Value::Object(Some(status_def))],
        };
        c.vm.check_call(can_recv_fn, args.clone())?;
        Some((target, can_recv_fn, args))
    } else {
        None
    };

    let ctx_fn_opt = if let Some(target) = owner_target {
        if let Some(ctx_fn) = find_loaded_method_strict(c.vm, target, "GetAttributeContextSource", WHAT)? {
            c.vm.check_call(ctx_fn, Vec::new())?;
            Some((target, ctx_fn))
        } else {
            None
        }
    } else {
        None
    };

    let (_, status_type_raw) = read_byte(c.vm, status_def, "StatusEffectType", WHAT)?;
    let status_type = validate_status_effect_type(status_type_raw, WHAT)?;

    // Validate DamageSummary.DamageDealtToShields if present.
    let shield_damage = if let Some(ref summary) = damage_summary {
        let Value::Struct(s) = summary else {
            return Err(bad(WHAT, "DamageSummary is not a struct"));
        };
        if struct_has_field(c.vm, s.ty, "DamageDealtToShields") {
            struct_float(c.vm, summary, "DamageDealtToShields", WHAT)?.1
        } else {
            0.0
        }
    } else {
        0.0
    };

    // Reuse material & default-region surface selection (link34::hit_region_from_hit / region_surface), with
    // shield selection driven by DamageDealtToShields. Strictly read-only, zero VM calls.
    let (surface, effective_region) =
        resolve_roll_surface(c.vm, owner, shield_damage, hit_region, hit_info.as_ref(), WHAT)?;

    // Validate HitRegion.StatusEffectResistanceOverride (Object) & StatusEffectBaseChanceOverride
    // (AttributeInitializationData) per cooked WillowGame.upk declarations.
    let mut region_override_val: Option<Value> = None;
    if let Some(hr) = effective_region
        && has_prop(c.vm, hr, "StatusEffectResistanceOverride")?
    {
        let (_, ov_def) = read_obj(c.vm, hr, "StatusEffectResistanceOverride", WHAT)?;
        if let Some(d) = ov_def {
            resident(c.vm, d)?;
            if d == status_def {
                let (p_bc, d_bc) = prop_decl(c.vm, hr, "StatusEffectBaseChanceOverride", WHAT)?;
                check_attribute_init_data_kind(
                    c.vm,
                    &d_bc.kind,
                    d_bc.array_dim,
                    "StatusEffectBaseChanceOverride",
                    WHAT,
                )?;
                let val = c.vm.space.read(hr, PropAddr::scalar(p_bc))?.clone();
                region_override_val = Some(val);
            }
        }
    }

    // Validate DamageSurfaceChanceModifiers schema (SurfaceType: Byte, BaseChance: AttributeInitializationData).
    let (_, surf_sid, surf_entries) =
        read_struct_array(c.vm, status_def, "DamageSurfaceChanceModifiers", WHAT)?;
    let (_, st_decl) = struct_field_decl(c.vm, surf_sid, "SurfaceType", WHAT)?;
    if !matches!(st_decl.kind, PropKind::Byte { .. }) || st_decl.array_dim != 1 {
        return Err(bad(WHAT, "SurfaceType is not declared as a scalar byte"));
    }
    let (_, bc_decl) = struct_field_decl(c.vm, surf_sid, "BaseChance", WHAT)?;
    check_attribute_init_data_kind(c.vm, &bc_decl.kind, bc_decl.array_dim, "BaseChance", WHAT)?;
    let mut matched_base_val: Option<Value> = None;
    for entry in &surf_entries {
        let (_, entry_surface) = struct_byte(c.vm, entry, "SurfaceType", WHAT)?;
        let (_, _, bc_val) = struct_field(c.vm, entry, "BaseChance", WHAT)?;
        let bc_val = bc_val.clone();
        if region_override_val.is_none() && matched_base_val.is_none() && entry_surface == surface {
            matched_base_val = Some(bc_val);
        }
    }

    // Validate TargetStatusEffectChanceModifier declaration (strictly AttributeInitializationData).
    let (p_tm, tm_decl) = prop_decl(c.vm, status_def, "TargetStatusEffectChanceModifier", WHAT)?;
    check_attribute_init_data_kind(
        c.vm,
        &tm_decl.kind,
        tm_decl.array_dim,
        "TargetStatusEffectChanceModifier",
        WHAT,
    )?;
    let tm_val = c.vm.space.read(status_def, PropAddr::scalar(p_tm))?.clone();

    // Preflight the FULL resident attribute graph for every reachable AttributeInitializationData
    // BEFORE any query dispatch or RNG draw.
    let base_init_val = region_override_val.or(matched_base_val);
    let base_uses_rng = if let Some(ref bv) = base_init_val {
        preflight_init_resident(c.vm, bv, "BaseChance", WHAT)?
    } else {
        false
    };
    let tm_uses_rng = preflight_init_resident(c.vm, &tm_val, "TargetStatusEffectChanceModifier", WHAT)?;

    // Preflight DamageCauser methods & call-entry checks before any VM call.
    if let Some(causer) = damage_causer {
        let f_fire = find_loaded_method_strict(c.vm, causer, "GetFireIntervalChanceModifier", WHAT)?
            .ok_or_else(|| bad(WHAT, format!("{} declares no GetFireIntervalChanceModifier", path_of(c.vm, causer))))?;
        c.vm.check_call(f_fire, Vec::new())?;
        for m in ["GetStatusEffectBaseChanceModifier", "GetStatusEffectChanceModifier"] {
            let f = find_loaded_method_strict(c.vm, causer, m, WHAT)?
                .ok_or_else(|| bad(WHAT, format!("{} declares no {m}", path_of(c.vm, causer))))?;
            c.vm.check_call(f, vec![Value::Object(Some(status_def))])?;
        }
    }

    // Preflight friendly check target & IsFriendly (read-only for stock Engine.Pawn.IsFriendly).
    enum FriendlyPlan {
        NotFriendly,
        FriendlyKnown,
        CallMethod(FuncId, Vec<Value>),
    }
    let friendly_plan = if let Some(inst) = instigated_by
        && is_a(c.vm, owner, "Engine.Pawn")?
    {
        let inst_pawn = if is_a(c.vm, inst, "Engine.Controller")? {
            if has_prop(c.vm, inst, "Pawn")? {
                let p = read_obj(c.vm, inst, "Pawn", WHAT)?.1;
                if let Some(ip) = p {
                    resident(c.vm, ip)?;
                }
                p
            } else {
                None
            }
        } else if is_a(c.vm, inst, "Engine.Pawn")? {
            Some(inst)
        } else {
            None
        };
        if let Some(ip) = inst_pawn
            && ip != owner
            && let Some(is_friendly_fn) = find_loaded_method_strict(c.vm, owner, "IsFriendly", WHAT)?
        {
            let args = vec![Value::Object(Some(ip))];
            c.vm.check_call(is_friendly_fn, args.clone())?;
            match try_is_friendly_read_only(c.vm, owner, ip, is_friendly_fn, WHAT)? {
                Some(true) => FriendlyPlan::FriendlyKnown,
                Some(false) => FriendlyPlan::NotFriendly,
                None => FriendlyPlan::CallMethod(is_friendly_fn, args),
            }
        } else {
            FriendlyPlan::NotFriendly
        }
    } else {
        FriendlyPlan::NotFriendly
    };

    // Preflight instigator controller modifiers (strictly FloatAttribute per cooked Engine.Controller).
    let (inst_global, inst_elem) = if let Some(inst) = instigated_by {
        let is_wpc = is_a(c.vm, inst, "WillowGame.WillowPlayerController")?;
        let g = if has_prop(c.vm, inst, "InstigatedStatusEffectStatusChanceModifier")? {
            read_float_attr(c.vm, inst, "InstigatedStatusEffectStatusChanceModifier", WHAT)?.1
        } else if is_wpc {
            return Err(bad(
                WHAT,
                format!(
                    "{} declares no InstigatedStatusEffectStatusChanceModifier",
                    path_of(c.vm, inst)
                ),
            ));
        } else {
            1.0
        };
        let e = if let Some(elem_name) = element_chance_field(status_type) {
            if has_prop(c.vm, inst, elem_name)? {
                read_float_attr(c.vm, inst, elem_name, WHAT)?.1
            } else if is_wpc {
                return Err(bad(
                    WHAT,
                    format!("{} declares no {elem_name}", path_of(c.vm, inst)),
                ));
            } else {
                1.0
            }
        } else {
            1.0
        };
        (g, e)
    } else {
        (1.0, 1.0)
    };

    // Preflight level-difference scale: equal levels -> 1.0; unequal levels -> NotRead before ANY VM call.
    if let Some(inst) = instigated_by {
        let target_lvl = load_free_exp_level(c.vm, owner, WHAT)?;
        let inst_lvl = load_free_exp_level(c.vm, inst, WHAT)?;
        if let (Some(tl), Some(il)) = (target_lvl, inst_lvl)
            && tl != il
        {
            return Err(NotYet::not_read(
                "StatusEffectsComponent.RollChanceForStatusEffect: unequal-level StatusEffectChanceScales direction is unread",
                RECORD,
            )
            .into());
        }
    }

    // If friendly is already known true read-only, validate GlobalsDefinition before any query dispatch.
    let known_friendly_scale = if matches!(friendly_plan, FriendlyPlan::FriendlyKnown) {
        let Some(g) = resident_globals(c.vm)? else {
            return Err(NotYet::not_read(
                "StatusEffectsComponent.RollChanceForStatusEffect: resident GlobalsDefinition for FriendlyStatusEffectChanceModifier",
                RECORD,
            )
            .into());
        };
        Some(read_float_strict(c.vm, g, "FriendlyStatusEffectChanceModifier", WHAT)?.1)
    } else {
        None
    };

    // --- Read-only query phase (before any RNG draw or ApplyStatusEffect dispatch) ---

    if let Some((target, can_recv_fn, args)) = can_recv_call {
        let ret = c
            .vm
            .call(can_recv_fn, Some(target), args)
            .map_err(|e| after_counted_writes(c.vm, before, e))?
            .ret;
        match ret {
            Value::Bool(true) => {}
            Value::Bool(false) => return Ok(Value::None),
            other => {
                return Err(bad(
                    WHAT,
                    format!("CanReceiveStatusEffects returned {}, not a bool", other.kind_name()),
                ));
            }
        }
    }

    // Friendly / PvP scale (GlobalsDefinition.FriendlyStatusEffectChanceModifier is strictly Float).
    let friendly_scale = match friendly_plan {
        FriendlyPlan::NotFriendly => 1.0f32,
        FriendlyPlan::FriendlyKnown => known_friendly_scale.unwrap_or(1.0),
        FriendlyPlan::CallMethod(is_friendly_fn, args) => {
            let ret = c
                .vm
                .call(is_friendly_fn, Some(owner), args)
                .map_err(|e| after_counted_writes(c.vm, before, e))?
                .ret;
            let friendly = match ret {
                Value::Bool(b) => b,
                other => {
                    return Err(bad(
                        WHAT,
                        format!("IsFriendly returned {}, not a bool", other.kind_name()),
                    ));
                }
            };
            if friendly {
                let Some(g) = resident_globals(c.vm)
                    .map_err(|e| after_counted_writes(c.vm, before, e))?
                else {
                    return Err(after_counted_writes(
                        c.vm,
                        before,
                        NotYet::not_read(
                            "StatusEffectsComponent.RollChanceForStatusEffect: resident GlobalsDefinition for FriendlyStatusEffectChanceModifier",
                            RECORD,
                        )
                        .into(),
                    ));
                };
                read_float_strict(c.vm, g, "FriendlyStatusEffectChanceModifier", WHAT)
                    .map_err(|e| after_counted_writes(c.vm, before, e))?
                    .1
            } else {
                1.0
            }
        }
    };

    // Resolve attribute context source from OwnerTarget.GetAttributeContextSource() when declared.
    let context_source = if let Some((target, ctx_fn)) = ctx_fn_opt {
        let ret = c
            .vm
            .call(ctx_fn, Some(target), Vec::new())
            .map_err(|e| after_counted_writes(c.vm, before, e))?
            .ret;
        match ret {
            Value::Object(src) => {
                if let Some(s) = src {
                    resident(c.vm, s).map_err(|e| after_counted_writes(c.vm, before, e))?;
                }
                src
            }
            other => {
                return Err(bad(
                    WHAT,
                    format!("GetAttributeContextSource returned {}, not an object", other.kind_name()),
                ));
            }
        }
    } else {
        Some(owner)
    };

    // DamageCauser factors (fire-interval, base chance, chance modifier) before any attribute variance RNG.
    let (causer_fire, causer_base, causer_chance) = if let Some(causer) = damage_causer {
        let fire = call_causer_f32(c.vm, causer, "GetFireIntervalChanceModifier", Vec::new(), WHAT)
            .map_err(|e| after_counted_writes(c.vm, before, e))?;
        let base = call_causer_f32(
            c.vm,
            causer,
            "GetStatusEffectBaseChanceModifier",
            vec![Value::Object(Some(status_def))],
            WHAT,
        )
        .map_err(|e| after_counted_writes(c.vm, before, e))?;
        let ch = call_causer_f32(
            c.vm,
            causer,
            "GetStatusEffectChanceModifier",
            vec![Value::Object(Some(status_def))],
            WHAT,
        )
        .map_err(|e| after_counted_writes(c.vm, before, e))?;
        (fire, base, ch)
    } else {
        (1.0, 1.0, 1.0)
    };

    // Evaluate preflighted AttributeInitializationData inside load_free (deterministic terms ahead of variance).
    let (base_chance, target_mod) = if base_uses_rng && !tm_uses_rng {
        let tm = eval_init_value_load_free(
            c.vm,
            &tm_val,
            context_source,
            "TargetStatusEffectChanceModifier",
            WHAT,
        )
        .map_err(|e| after_counted_writes(c.vm, before, e))?;
        let bc = if let Some(ref bv) = base_init_val {
            eval_init_value_load_free(c.vm, bv, context_source, "BaseChance", WHAT)
                .map_err(|e| after_counted_writes(c.vm, before, e))?
        } else {
            0.0
        };
        (bc, tm)
    } else {
        let bc = if let Some(ref bv) = base_init_val {
            eval_init_value_load_free(c.vm, bv, context_source, "BaseChance", WHAT)
                .map_err(|e| after_counted_writes(c.vm, before, e))?
        } else {
            0.0
        };
        let tm = eval_init_value_load_free(
            c.vm,
            &tm_val,
            context_source,
            "TargetStatusEffectChanceModifier",
            WHAT,
        )
        .map_err(|e| after_counted_writes(c.vm, before, e))?;
        (bc, tm)
    };

    // Combine all factors, scale by 0.01, clamp to [0.0, 1.0].
    let raw = f64::from(base_chance)
        * f64::from(target_mod)
        * f64::from(causer_fire)
        * f64::from(causer_base)
        * f64::from(causer_chance)
        * f64::from(friendly_scale)
        * f64::from(inst_global)
        * f64::from(inst_elem)
        * f64::from(chance_modifier)
        * 0.01;
    let raw = finite_f64(WHAT, "chance", raw)?;
    let chance = raw.clamp(0.0, 1.0) as f32;

    // Step 3: Roll and dispatch ApplyStatusEffect with bIsFromSpreading = false.
    if !(chance > CHANCE_EPSILON || guaranteed) {
        return Ok(Value::None);
    }

    let passes = if guaranteed {
        true
    } else {
        let roll = frand_f32(c.vm.rng.crt(STATUS_EFFECT_STREAM));
        roll <= chance
    };

    if passes {
        c.vm.call(apply_fn, Some(me), apply_args)
            .map_err(|e| after_counted_writes(c.vm, before, e))?;
    }

    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §2.4 & §5.1 Native StatusEffectsComponent.Tick helper (`tick_status_effects`)
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone)]
struct ActiveEntryInfo {
    status_def: Option<ObjRef>,
    status_type: Option<u8>,
    does_dot: bool,
    damage_type_def: Option<ObjRef>,
    on_duration_end: Option<Value>,
    duration: f32,
    total_elapsed: f32,
    accumulated: f32,
    dps: f32,
    instigator: Option<ObjRef>,
    causer: Option<ObjRef>,
    damage_source: Option<ClassId>,
    hit_info: Option<Value>,
    is_infinite: bool,
    can_spread: bool,
    spread_interval: f32,
    idx_total_elapsed: usize,
    idx_accumulated: usize,
}

fn validate_active_struct_schema(vm: &Vm, sid: StructId, what: &str) -> Result<(), VmError> {
    for (name, check) in [
        ("StatusEffectDefinition", "object"),
        ("OwnerComponent", "object"),
        ("HitRegion", "object"),
        ("Duration", "float"),
        ("TotalElapsedTime", "float"),
        ("AccumulatedTime", "float"),
        ("DamagePerSecond", "float"),
        ("EventInstigator", "object"),
        ("DamageCauser", "obj_or_iface"),
        ("DamageSource", "class"),
        ("bIsInfiniteDuration", "bool"),
        ("SpreadTimeInterval", "float"),
        ("AccumulatedSpreadTime", "float"),
    ] {
        let (_, d) = struct_field_decl(vm, sid, name, what)?;
        if d.array_dim != 1 {
            return Err(bad(what, format!("ActiveStatusEffect.{name} is not scalar")));
        }
        let ok = match check {
            "object" => matches!(d.kind, PropKind::Object { .. }),
            "obj_or_iface" => matches!(d.kind, PropKind::Object { .. } | PropKind::Interface { .. }),
            "float" => matches!(d.kind, PropKind::Float),
            "bool" => matches!(d.kind, PropKind::Bool),
            "class" => matches!(d.kind, PropKind::Class { .. }),
            _ => false,
        };
        if !ok {
            return Err(bad(what, format!("ActiveStatusEffect.{name} has wrong declared kind")));
        }
    }
    if struct_has_field(vm, sid, "HitInfo") {
        let (_, d) = struct_field_decl(vm, sid, "HitInfo", what)?;
        if !matches!(d.kind, PropKind::Struct(_)) || d.array_dim != 1 {
            return Err(bad(what, "ActiveStatusEffect.HitInfo is not a scalar struct"));
        }
    }
    Ok(())
}

fn parse_active_entry(
    vm: &Vm,
    entry: &Value,
    comp: ObjRef,
    what: &str,
) -> Result<ActiveEntryInfo, VmError> {
    let (_, owner_comp) = struct_obj(vm, entry, "OwnerComponent", what)?;
    if owner_comp != Some(comp) {
        return Err(bad(
            what,
            "ActiveStatusEffect.OwnerComponent does not match this StatusEffectsComponent",
        ));
    }

    let (_, status_def) = struct_obj(vm, entry, "StatusEffectDefinition", what)?;
    let (status_type, does_dot, can_spread, damage_type_def, on_duration_end) = if let Some(def) = status_def {
        resident(vm, def)?;
        let (_, ty_raw) = read_byte(vm, def, "StatusEffectType", what)?;
        let ty = validate_status_effect_type(ty_raw, what)?;
        let (_, dot) = read_bool(vm, def, "bDoesDamageOverTime", what)?;
        let (_, spread) = read_bool(vm, def, "bCanSpread", what)?;
        let (_, dt) = read_obj(vm, def, "DamageTypeDefinition", what)?;
        if let Some(d) = dt {
            resident(vm, d)?;
        }
        let (_, end_val, end_objs) = read_obj_array(vm, def, "OnDurationEnd", what)?;
        for b in end_objs.into_iter().flatten() {
            resident(vm, b)?;
        }
        (Some(ty), dot, spread, dt, Some(end_val))
    } else {
        (None, false, false, None, None)
    };

    let (_, hit_region) = struct_obj(vm, entry, "HitRegion", what)?;
    if let Some(r) = hit_region {
        resident(vm, r)?;
    }
    let (_, duration) = struct_float(vm, entry, "Duration", what)?;
    let (idx_total_elapsed, total_elapsed) = struct_float(vm, entry, "TotalElapsedTime", what)?;
    let (idx_accumulated, accumulated) = struct_float(vm, entry, "AccumulatedTime", what)?;
    let (_, dps) = struct_float(vm, entry, "DamagePerSecond", what)?;
    if dps < 0.0 {
        return Err(bad(what, format!("ActiveStatusEffect.DamagePerSecond must be non-negative ({dps})")));
    }
    let (_, instigator) = struct_obj(vm, entry, "EventInstigator", what)?;
    if let Some(i) = instigator {
        resident(vm, i)?;
    }
    let (_, causer) = struct_obj_or_iface(vm, entry, "DamageCauser", what)?;
    if let Some(c) = causer {
        resident(vm, c)?;
    }
    let (_, damage_source) = struct_class(vm, entry, "DamageSource", what)?;
    let hit_info = {
        let s = entry.as_struct().ok_or_else(|| bad(what, "ActiveStatusEffect is not a struct"))?;
        if struct_has_field(vm, s.ty, "HitInfo") {
            Some(struct_field(vm, entry, "HitInfo", what)?.2.clone())
        } else {
            None
        }
    };
    let (_, is_infinite) = struct_bool(vm, entry, "bIsInfiniteDuration", what)?;
    let (_, spread_interval) = struct_float(vm, entry, "SpreadTimeInterval", what)?;
    let _ = struct_float(vm, entry, "AccumulatedSpreadTime", what)?;

    Ok(ActiveEntryInfo {
        status_def,
        status_type,
        does_dot,
        damage_type_def,
        on_duration_end,
        duration,
        total_elapsed,
        accumulated,
        dps,
        instigator,
        causer,
        damage_source,
        hit_info,
        is_infinite,
        can_spread,
        spread_interval,
        idx_total_elapsed,
        idx_accumulated,
    })
}

fn validate_ongoing_schema(vm: &Vm, sid: StructId, items: &[Value], what: &str) -> Result<(usize, usize, usize), VmError> {
    if items.len() < ONGOING_EFFECT_SLOTS {
        return Err(bad(
            what,
            format!(
                "OngoingEffects length {} is less than required {ONGOING_EFFECT_SLOTS}",
                items.len()
            ),
        ));
    }
    let (idx_health, d_h) = struct_field_decl(vm, sid, "TotalDamageDealtToHealth", what)?;
    if !matches!(d_h.kind, PropKind::Float) || d_h.array_dim != 1 {
        return Err(bad(what, "OngoingEffectInfo.TotalDamageDealtToHealth is not a scalar float"));
    }
    let (idx_shields, d_s) = struct_field_decl(vm, sid, "TotalDamageDealtToShields", what)?;
    if !matches!(d_s.kind, PropKind::Float) || d_s.array_dim != 1 {
        return Err(bad(what, "OngoingEffectInfo.TotalDamageDealtToShields is not a scalar float"));
    }
    let (idx_duration, d_d) = struct_field_decl(vm, sid, "Duration", what)?;
    if !matches!(d_d.kind, PropKind::Float) || d_d.array_dim != 1 {
        return Err(bad(what, "OngoingEffectInfo.Duration is not a scalar float"));
    }
    for item in items.iter().take(ONGOING_EFFECT_SLOTS) {
        let _ = struct_float(vm, item, "TotalDamageDealtToHealth", what)?;
        let _ = struct_float(vm, item, "TotalDamageDealtToShields", what)?;
        let _ = struct_float(vm, item, "Duration", what)?;
    }
    Ok((idx_health, idx_shields, idx_duration))
}

fn build_take_damage_args(
    vm: &Vm,
    take_fn: FuncId,
    damage: f32,
    instigator: Option<ObjRef>,
    source: Option<ClassId>,
    hit_info: Option<&Value>,
    causer: Option<ObjRef>,
    pipeline: ObjRef,
    what: &str,
) -> Result<Vec<Value>, VmError> {
    let params = vm
        .function(take_fn)
        .map(|d| d.params.clone())
        .unwrap_or_default();
    let mut args = Vec::with_capacity(params.len());
    for p in &params {
        let name = vm.space.names.text(p.name).to_ascii_lowercase();
        let v = match name.as_str() {
            "damage" | "damageamount" => Value::Float(damage),
            "instigatedby" | "eventinstigator" => Value::Object(instigator),
            "damagetype" => Value::Class(source),
            "hitinfo" => match hit_info {
                Some(v) => v.clone(),
                None => safe_zero_value(vm, &p.kind, what)?,
            },
            "damagecauser" => crate::hit::causer_arg(vm, &p.kind, causer),
            "pipeline" => Value::Object(Some(pipeline)),
            _ => safe_zero_value(vm, &p.kind, what)?,
        };
        args.push(v);
    }
    Ok(args)
}

fn build_notify_skill_event_args(
    vm: &Vm,
    func: FuncId,
    event_type: u8,
    instigator: Option<ObjRef>,
    recipient: Option<ObjRef>,
    status_def: Option<ObjRef>,
    what: &str,
) -> Result<Vec<Value>, VmError> {
    let params = vm
        .function(func)
        .map(|d| d.params.clone())
        .unwrap_or_default();
    let mut args = Vec::with_capacity(params.len());
    for (idx, p) in params.iter().enumerate() {
        let v = match idx {
            0 => Value::Byte(event_type),
            1 => Value::Object(instigator),
            2 => Value::Object(recipient),
            3 | 4 => safe_zero_value(vm, &p.kind, what)?,
            5 => Value::Object(status_def),
            _ => safe_zero_value(vm, &p.kind, what)?,
        };
        args.push(v);
    }
    Ok(args)
}

fn resolve_owner_skill_manager(vm: &mut Vm, wpc: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    if let Some(f) = find_loaded_method_strict(vm, wpc, "GetSkillManager", what)? {
        vm.check_call(f, Vec::new())?;
        let ret = vm.call(f, Some(wpc), Vec::new())?.ret;
        return match ret {
            Value::Object(mgr) => {
                if let Some(m) = mgr {
                    resident(vm, m)?;
                }
                Ok(mgr)
            }
            other => Err(bad(
                what,
                format!("GetSkillManager returned {}, not an object", other.kind_name()),
            )),
        };
    }
    // Fallback to direct WorldInfo.Game.GlobalSkillManager lookup when GetSkillManager isn't declared on the
    // synthetic controller class.
    if let Some(wi) = resolve_world_info(vm, wpc, what)? {
        resident(vm, wi)?;
        if has_prop(vm, wi, "Game")?
            && let Some(game) = read_obj(vm, wi, "Game", what)?.1
            && is_a(vm, game, "WillowGame.WillowGameInfo")?
        {
            resident(vm, game)?;
            if has_prop(vm, game, "GlobalSkillManager")? {
                let mgr = read_obj(vm, game, "GlobalSkillManager", what)?.1;
                if let Some(m) = mgr {
                    resident(vm, m)?;
                }
                return Ok(mgr);
            }
        }
    }
    Ok(None)
}

fn owner_died_or_cleared(vm: &Vm, comp: ObjRef, what: &str) -> Result<bool, VmError> {
    let (_, owner_died) = read_bool(vm, comp, "bOwnerDied", what)?;
    let (_, cleared) = read_bool(vm, comp, "bStatusEffectsCleared", what)?;
    if owner_died || cleared {
        return Ok(true);
    }
    let (_, owner) = read_obj(vm, comp, "Owner", what)?;
    let Some(o) = owner else {
        return Ok(true);
    };
    resident(vm, o)?;
    if has_prop(vm, o, "bIsDead")? && read_bool(vm, o, "bIsDead", what)?.1 {
        return Ok(true);
    }
    Ok(false)
}

/// Write-free, load-free preflight of `WillowGame.WillowDamagePipeline` defaults, all four initializer fields
/// (`DamageTypeDef`, `ImpactDefinition`, `bCanHitFriendly`, `DirectHitObject`), `dt_def` assignability, and
/// `DamageSummary.{DamageDealtToShields, FinalDamage}` before any Tick write.
fn preflight_pipeline_for_dot(vm: &Vm, dt_def: ObjRef, what: &str) -> Result<(), VmError> {
    let pipe_cls = vm
        .space
        .classes
        .by_path("WillowGame.WillowDamagePipeline")
        .filter(|&c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()));
    let Some(pipe_cls) = pipe_cls else {
        return Err(NotYet::not_read(
            "StatusEffectsComponent.Tick: WillowGame.WillowDamagePipeline class is not loaded",
            RECORD,
        )
        .into());
    };
    if vm.defs.code().key_of(pipe_cls).is_none() {
        return Err(NotYet::not_read(
            "StatusEffectsComponent.Tick: WillowGame.WillowDamagePipeline has no loaded package defaults",
            RECORD,
        )
        .into());
    }
    let dt_class = vm.space.heap.get(dt_def)?.class;
    for (field, want_bool) in [
        ("DamageTypeDef", false),
        ("ImpactDefinition", false),
        ("bCanHitFriendly", true),
        ("DirectHitObject", false),
    ] {
        let p = vm
            .space
            .prop(pipe_cls, field)
            .ok_or_else(|| bad(what, format!("WillowDamagePipeline declares no {field}")))?;
        let d = vm
            .space
            .classes
            .decl(p)
            .ok_or_else(|| bad(what, format!("WillowDamagePipeline.{field} has no declaration")))?;
        if d.array_dim != 1 {
            return Err(bad(what, format!("WillowDamagePipeline.{field} is not scalar")));
        }
        if want_bool {
            if !matches!(d.kind, PropKind::Bool) {
                return Err(bad(
                    what,
                    format!("WillowDamagePipeline.{field} is not declared as a scalar bool"),
                ));
            }
        } else {
            let PropKind::Object { class: expected_cls } = d.kind else {
                return Err(bad(
                    what,
                    format!("WillowDamagePipeline.{field} is not declared as a scalar object"),
                ));
            };
            if field == "DamageTypeDef" && !vm.space.classes.is_child_of(dt_class, expected_cls) {
                return Err(bad(
                    what,
                    format!(
                        "DamageTypeDefinition {} is not assignable to WillowDamagePipeline.DamageTypeDef",
                        path_of(vm, dt_def)
                    ),
                ));
            }
        }
    }
    let p_sum = vm
        .space
        .prop(pipe_cls, "DamageSummary")
        .ok_or_else(|| bad(what, "WillowDamagePipeline declares no DamageSummary"))?;
    let d_sum = vm
        .space
        .classes
        .decl(p_sum)
        .ok_or_else(|| bad(what, "WillowDamagePipeline.DamageSummary has no declaration"))?;
    let PropKind::Struct(sum_sid) = d_sum.kind else {
        return Err(bad(what, "DamageSummary is not declared as a scalar struct"));
    };
    if d_sum.array_dim != 1 {
        return Err(bad(what, "DamageSummary is not declared as a scalar struct"));
    }
    for sum_field in ["DamageDealtToShields", "FinalDamage"] {
        let (_, fd) = struct_field_decl(vm, sum_sid, sum_field, what)?;
        if !matches!(fd.kind, PropKind::Float) || fd.array_dim != 1 {
            return Err(bad(
                what,
                format!("DamageSummary.{sum_field} is not declared as a scalar float"),
            ));
        }
    }
    Ok(())
}

/// Write-free, load-free preflight of `OnDurationEnd` behaviors matching `ow_behavior::kernel::run::Walk::preflight`.
fn preflight_duration_end_behaviors(
    vm: &mut Vm,
    behaviors: &Value,
    owner: Option<ObjRef>,
    instigator: Option<ObjRef>,
    what: &str,
) -> Result<(), VmError> {
    let Value::Array(items) = behaviors else {
        return Err(bad(
            what,
            format!("OnDurationEnd holds {}, not an array", behaviors.kind_name()),
        ));
    };
    if items.iter().any(|v| matches!(v, Value::Object(Some(_)))) {
        let Some(kernel) = vm.service::<ow_behavior::kernel::natives::Kernel>() else {
            return Err(NotYet::layer_absent(
                "the behavior kernel natives",
                "ow-behavior (kernel::natives::Pack)",
                ow_behavior::kernel::natives::RECORD,
            )
            .into());
        };
        kernel
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_behavior::kernel::natives::Kernel"))?;
    }
    let mut record: Option<Value> = None;
    for item in items.iter() {
        let bo = match item {
            Value::Object(Some(bo)) => *bo,
            Value::Object(None) => continue,
            other => {
                return Err(bad(
                    what,
                    format!("OnDurationEnd contains {}, not an object", other.kind_name()),
                ));
            }
        };
        resident(vm, bo)?;
        let f = find_loaded_method_strict(vm, bo, "ApplyBehavior", what)?
            .ok_or_else(|| bad(what, format!("{} has no ApplyBehavior", path_of(vm, bo))))?;
        let params = vm
            .function(f)
            .map(|d| d.params.clone())
            .ok_or_else(|| bad(what, "ApplyBehavior is not in this VM"))?;
        if params.len() < 5 {
            return Err(bad(
                what,
                format!("ApplyBehavior has {} parameters, expected at least 5", params.len()),
            ));
        }
        let PropKind::Struct(ksid) = params[1].kind else {
            return Err(bad(what, "ApplyBehavior's record parameter is not a struct"));
        };
        if record.is_none() {
            let (idx_init, init_decl) = struct_field_decl(vm, ksid, "bIsInitialRunOfThisBehavior", what)?;
            if !matches!(init_decl.kind, PropKind::Bool) || init_decl.array_dim != 1 {
                return Err(bad(what, "kernel-info bIsInitialRunOfThisBehavior is not a scalar bool"));
            }
            if !struct_has_field(vm, ksid, "NextExecutionDelayTime") {
                return Err(NotYet::not_read(
                    "BehaviorBase.RunBehaviors: a kernel-info record that declares no NextExecutionDelayTime (a wait request could not be seen)",
                    ow_behavior::kernel::run::RECORD,
                )
                .into());
            }
            let (_, delay_decl) = struct_field_decl(vm, ksid, "NextExecutionDelayTime", what)?;
            if !matches!(delay_decl.kind, PropKind::Float) || delay_decl.array_dim != 1 {
                return Err(bad(what, "kernel-info NextExecutionDelayTime is not a scalar float"));
            }
            let mut rec = safe_zero_value(vm, &params[1].kind, what)?;
            set_struct_field(&mut rec, idx_init, Value::Bool(true), what)?;
            record = Some(rec);
        }
        let event_zero = safe_zero_value(vm, &params[4].kind, what)?;
        let args = vec![
            Value::Object(owner),
            record.clone().unwrap_or(Value::None),
            Value::Object(instigator),
            Value::Object(None),
            event_zero,
        ];
        vm.check_call(f, args)?;
    }
    Ok(())
}

/// Accumulates `DamageSummary.{DamageDealtToShields, FinalDamage}` from `pipeline` into `OngoingEffects[ty]`.
#[allow(clippy::too_many_arguments)]
fn accumulate_dot_summary(
    vm: &mut Vm,
    comp: ObjRef,
    pipeline: ObjRef,
    status_type: Option<u8>,
    p_ongoing: PropId,
    idx_shields: usize,
    idx_health: usize,
    what: &str,
) -> Result<(), VmError> {
    let Some(ty) = status_type else {
        return Ok(());
    };
    let ty = validate_status_effect_type(ty, what)?;
    let (p_sum, d_sum) = prop_decl(vm, pipeline, "DamageSummary", what)?;
    if !matches!(d_sum.kind, PropKind::Struct(_)) || d_sum.array_dim != 1 {
        return Err(bad(what, "DamageSummary is not declared as a scalar struct"));
    }
    let sum_val = vm.space.read(pipeline, PropAddr::scalar(p_sum))?.clone();
    let _ = sum_val
        .as_struct()
        .ok_or_else(|| bad(what, "DamageSummary is not a struct"))?;
    let dealt_shields = struct_float(vm, &sum_val, "DamageDealtToShields", what)?.1;
    let final_damage = struct_float(vm, &sum_val, "FinalDamage", what)?.1;
    let (_, _, mut ongoing) = read_struct_array(vm, comp, "OngoingEffects", what)?;
    if usize::from(ty) >= ongoing.len() {
        return Err(bad(
            what,
            format!("OngoingEffects length {} is less than StatusEffectType {ty}", ongoing.len()),
        ));
    }
    let slot = &mut ongoing[usize::from(ty)];
    let (_, cur_s) = struct_float(vm, slot, "TotalDamageDealtToShields", what)?;
    let (_, cur_h) = struct_float(vm, slot, "TotalDamageDealtToHealth", what)?;
    let next_s = finite_f32(what, "TotalDamageDealtToShields", cur_s + dealt_shields)?;
    let next_h = finite_f32(what, "TotalDamageDealtToHealth", cur_h + final_damage)?;
    set_struct_field(slot, idx_shields, Value::Float(next_s), what)?;
    set_struct_field(slot, idx_health, Value::Float(next_h), what)?;
    vm.space
        .write(comp, PropAddr::scalar(p_ongoing), Value::array(ongoing))?;
    Ok(())
}

/// Native `StatusEffectsComponent.Tick(DeltaTime)` in `ParityMode::Off` (§2.4, §5.1).
///
/// Runs a strictly write-free / load-free / RNG-free preflight before committing in exact §2.4 order:
/// 1. Entry gate: verifies load-free `StatusEffectsComponent` ancestry before residency and returns immediately if
///    `!bEnabled || bOwnerDied` (before inspecting unrelated fields or arrays).
/// 2. Once-per-type `OngoingEffects[type].Duration += DeltaTime`.
/// 3. Clears `bStatusEffectsCleared = false`.
/// 4. Per-entry loop: clamped `step_dt`, 0.33 s / expiration DoT `TakeDamage` (clearing and restoring
///    `bCanApplyStatusEffects` and releasing the pipeline on every exit, accumulating `OngoingEffects` shield/health
///    damage, and returning immediately on owner death or `bStatusEffectsCleared` — skipping remaining entries, step 5,
///    and step 6), then expiration (`OnStatusEffectEnd`, `OnDurationEnd`, removal, last-of-type `RemoveDenStat` +
///    `NotifySkillEvent(41, OwnerWPC, OwnerWPC, None, None, StatusEffectDefinition)`).
/// 5. Tail-entry `LastPrimaryStatusEffect` update + `OwnerTarget.ReactToPrimaryStatusEffect` on change.
/// 6. `UpdateAudio()` dispatch when `bUpdateAudio` is true.
pub fn tick_status_effects(vm: &mut Vm, comp: ObjRef, delta_time: f32) -> Result<(), VmError> {
    const WHAT: &str = "StatusEffectsComponent.Tick";

    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.Tick is Off-only; Reference is unchanged",
            RECORD,
        )
        .into());
    }
    let delta_time = finite_f32(WHAT, "DeltaTime", delta_time)?;
    if delta_time < 0.0 {
        return Err(bad(WHAT, "DeltaTime must be non-negative"));
    }

    // Load-free receiver ancestry check BEFORE residency so wrong-class objects fail as Script, not NotRead.
    if !is_a(vm, comp, "WillowGame.StatusEffectsComponent")? {
        return Err(bad(
            WHAT,
            format!("{} is not a WillowGame.StatusEffectsComponent", path_of(vm, comp)),
        ));
    }
    resident(vm, comp)?;

    // Entry gate (§2.4 step 1): inactive or dead owner returns immediately BEFORE reading unrelated fields/arrays.
    let (_, enabled) = read_bool(vm, comp, "bEnabled", WHAT)?;
    let (_, owner_died) = read_bool(vm, comp, "bOwnerDied", WHAT)?;
    if !enabled || owner_died {
        return Ok(());
    }

    // --- Strictly write-free / load-free / RNG-free preflight ---
    let (p_cleared, _) = read_bool(vm, comp, "bStatusEffectsCleared", WHAT)?;
    let (p_can_apply, _) = read_bool(vm, comp, "bCanApplyStatusEffects", WHAT)?;
    let (_, initial_update_audio) = read_bool(vm, comp, "bUpdateAudio", WHAT)?;
    let (_, initial_owner) = read_obj(vm, comp, "Owner", WHAT)?;
    if let Some(o) = initial_owner {
        resident(vm, o)?;
    }
    let initial_owner_target = if has_prop(vm, comp, "OwnerTarget")? {
        let (_, t) = read_obj_or_iface(vm, comp, "OwnerTarget", WHAT)?;
        if let Some(target) = t {
            resident(vm, target)?;
        }
        t
    } else {
        None
    };
    let (p_last_primary, initial_last_primary) = read_obj(vm, comp, "LastPrimaryStatusEffect", WHAT)?;
    if let Some(lp) = initial_last_primary {
        resident(vm, lp)?;
    }
    let (p_active, ase_sid, initial_active) = read_struct_array(vm, comp, "ActiveStatusEffects", WHAT)?;
    validate_active_struct_schema(vm, ase_sid, WHAT)?;
    let (p_ongoing, ongoing_sid, initial_ongoing) = read_struct_array(vm, comp, "OngoingEffects", WHAT)?;
    let (idx_health, idx_shields, idx_duration) =
        validate_ongoing_schema(vm, ongoing_sid, &initial_ongoing, WHAT)?;

    // Dry-run all top-level heap writes before any mutation.
    check_write(vm, comp, p_cleared, &Value::Bool(false), WHAT)?;
    check_write(vm, comp, p_can_apply, &Value::Bool(false), WHAT)?;
    check_write(vm, comp, p_last_primary, &Value::Object(None), WHAT)?;
    check_write(vm, comp, p_active, &Value::array(initial_active.clone()), WHAT)?;
    check_write(vm, comp, p_ongoing, &Value::array(initial_ongoing.clone()), WHAT)?;

    let has_active_emitters_nonempty = if has_prop(vm, comp, "ActiveEmitters")? {
        let (p_em, d_em) = prop_decl(vm, comp, "ActiveEmitters", WHAT)?;
        if !matches!(d_em.kind, PropKind::Array(_)) || d_em.array_dim != 1 {
            return Err(bad(WHAT, "ActiveEmitters is not declared as a dynamic array"));
        }
        match vm.space.read(comp, PropAddr::scalar(p_em))? {
            Value::Array(items) => !items.is_empty(),
            other => {
                return Err(bad(
                    WHAT,
                    format!("ActiveEmitters holds {}, not an array", other.kind_name()),
                ));
            }
        }
    } else {
        false
    };

    // Preflight every active entry, DoT call targets, pipeline defaults/fields/summary, expiration handlers,
    // behavior walks, skill-event 41 plan, spreading, and audio/primary transitions.
    let mut parsed = Vec::with_capacity(initial_active.len());
    let mut any_will_expire = false;
    let mut predicted_surviving: Vec<Option<ObjRef>> = Vec::new();
    let mut expiring_types: BTreeSet<u8> = BTreeSet::new();
    let mut surviving_types: BTreeSet<u8> = BTreeSet::new();

    for raw in &initial_active {
        let info = parse_active_entry(vm, raw, comp, WHAT)?;
        if info.can_spread && info.spread_interval > SPREAD_INTERVAL_EPSILON {
            return Err(NotYet::not_read(
                "StatusEffectsComponent.Tick: inter-actor status spreading is not ported",
                RECORD,
            )
            .into());
        }
        let (step_dt, expired) = if !info.is_infinite && (info.total_elapsed + delta_time >= info.duration) {
            ((info.duration - info.total_elapsed).max(0.0), true)
        } else {
            (delta_time, false)
        };
        finite_f32(WHAT, "step_dt", step_dt)?;
        let next_elapsed = finite_f32(WHAT, "TotalElapsedTime", info.total_elapsed + step_dt)?;
        let _ = next_elapsed;
        let next_accum = finite_f32(WHAT, "AccumulatedTime", info.accumulated + step_dt)?;

        // DoT preflight
        if info.status_def.is_some()
            && info.does_dot
            && let Some(dt_def) = info.damage_type_def
            && !info.is_infinite
            && (expired || next_accum > DOT_TICK_INTERVAL)
        {
            let dot_damage = finite_f32(WHAT, "dot_damage", next_accum * info.dps)?;
            if dot_damage > 0.0 {
                if vm.service::<crate::hit::CombatState>().is_none() {
                    return Err(NotYet::layer_absent(
                        "the combat state",
                        "ow-combat (hit::Pack)",
                        RECORD,
                    )
                    .into());
                }
                let owner = initial_owner
                    .ok_or_else(|| bad(WHAT, "DoT tick requires a non-None Owner"))?;
                let take_fn = find_loaded_method_strict(vm, owner, "TakeDamage", WHAT)?
                    .ok_or_else(|| bad(WHAT, format!("{} declares no TakeDamage", path_of(vm, owner))))?;
                preflight_pipeline_for_dot(vm, dt_def, WHAT)?;
                let damage_source = info.damage_source.or_else(|| {
                    vm.space
                        .classes
                        .by_path("WillowGame.WillowDmgSource_StatusEffect")
                });
                let pre_args = build_take_damage_args(
                    vm,
                    take_fn,
                    dot_damage,
                    info.instigator,
                    damage_source,
                    info.hit_info.as_ref(),
                    info.causer,
                    comp, // placeholder ObjRef for call-entry type validation only
                    WHAT,
                )?;
                vm.check_call(take_fn, pre_args)?;
            }
        }

        if expired {
            any_will_expire = true;
            if let Some(ty) = info.status_type {
                expiring_types.insert(ty);
            }
            if has_active_emitters_nonempty {
                return Err(NotYet::not_read(
                    "StatusEffectsComponent.Tick: non-empty ActiveEmitters teardown",
                    RECORD,
                )
                .into());
            }
            // Preflight OnStatusEffectEnd if declared on comp.
            if let Some(end_fn) = find_loaded_method_strict(vm, comp, "OnStatusEffectEnd", WHAT)? {
                vm.check_call(end_fn, vec![raw.clone()])?;
            }
            // Preflight OnDurationEnd behavior walk write-free (ApplyBehavior, 5 params, kernel-info record
            // with bIsInitialRunOfThisBehavior & NextExecutionDelayTime, check_call).
            if let Some(ref end_behaviors) = info.on_duration_end {
                preflight_duration_end_behaviors(vm, end_behaviors, initial_owner, info.instigator, WHAT)?;
            }
        } else {
            predicted_surviving.push(info.status_def);
            if let Some(ty) = info.status_type {
                surviving_types.insert(ty);
            }
        }
        parsed.push(info);
    }

    // Preflight last-of-type expiration handlers (RemoveDenStat + skill event 41 write-free).
    let any_last_of_type = expiring_types.iter().any(|ty| !surviving_types.contains(ty));
    if any_last_of_type {
        let remove_den_fn = find_loaded_method_strict(vm, comp, "RemoveDenStat", WHAT)?;
        if let Some(f) = remove_den_fn {
            vm.check_call(f, vec![Value::Byte(0)])?;
        } else if let Some(o) = initial_owner
            && is_a(vm, o, "WillowGame.WillowAIPawn")?
            && has_prop(vm, o, "MyWillowMind")?
            && read_obj(vm, o, "MyWillowMind", WHAT)?.1.is_some()
        {
            return Err(NotYet::not_read(
                "StatusEffectsComponent.Tick: RemoveDenStat on WillowAIPawn den",
                RECORD,
            )
            .into());
        }
        if let Some(o) = initial_owner
            && is_a(vm, o, "Engine.Pawn")?
            && has_prop(vm, o, "Controller")?
            && let Some(ctrl) = read_obj(vm, o, "Controller", WHAT)?.1
            && is_a(vm, ctrl, "WillowGame.WillowPlayerController")?
        {
            resident(vm, ctrl)?;
            {
                if let Some(get_mgr_fn) = find_loaded_method_strict(vm, ctrl, "GetSkillManager", WHAT)? {
                    vm.check_call(get_mgr_fn, Vec::new())?;
                    let is_canonical = vm.function(get_mgr_fn).is_some_and(|d| {
                        d.path
                            .as_str()
                            .eq_ignore_ascii_case("WillowGame.WillowPlayerController.GetSkillManager")
                    });
                    if !is_canonical {
                        return Err(NotYet::not_read(
                            "StatusEffectsComponent.Tick: custom GetSkillManager cannot be preflighted write-free",
                            RECORD,
                        )
                        .into());
                    }
                }
                // Check resident GlobalSkillManager if available via WorldInfo.
                if let Some(wi) = resolve_world_info(vm, ctrl, WHAT)? {
                    resident(vm, wi)?;
                    if has_prop(vm, wi, "Game")?
                        && let Some(game) = read_obj(vm, wi, "Game", WHAT)?.1
                        && is_a(vm, game, "WillowGame.WillowGameInfo")?
                    {
                        resident(vm, game)?;
                        if has_prop(vm, game, "GlobalSkillManager")?
                            && let Some(mgr) = read_obj(vm, game, "GlobalSkillManager", WHAT)?.1
                        {
                            resident(vm, mgr)?;
                            let installed_skill = vm
                                .service::<crate::skill_event::InstalledSkillEvent>()
                                .and_then(|s| s.try_borrow().ok().map(|g| g.0));
                            match find_loaded_method_strict(vm, mgr, "NotifySkillEvent", WHAT)? {
                                Some(notify_fn) => {
                                    let pre_args = build_notify_skill_event_args(
                                        vm,
                                        notify_fn,
                                        SKILL_EVENT_STATUS_EFFECT_TYPE_END,
                                        Some(ctrl),
                                        Some(ctrl),
                                        None,
                                        WHAT,
                                    )?;
                                    vm.check_call(notify_fn, pre_args)?;
                                    if installed_skill == Some(notify_fn) {
                                        crate::skill_event::preflight_notify_skill_event(
                                            vm,
                                            mgr,
                                            SKILL_EVENT_STATUS_EFFECT_TYPE_END,
                                            Some(ctrl),
                                            false,
                                        )?;
                                    }
                                }
                                None => {
                                    crate::skill_event::preflight_notify_skill_event(
                                        vm,
                                        mgr,
                                        SKILL_EVENT_STATUS_EFFECT_TYPE_END,
                                        Some(ctrl),
                                        false,
                                    )?;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Preflight step 5 (`ReactToPrimaryStatusEffect`) when predicted primary changes.
    let predicted_primary = predicted_surviving.last().copied().flatten();
    if predicted_primary != initial_last_primary
        && let Some(target) = initial_owner_target
    {
        let Some(react_fn) = find_loaded_method_strict(vm, target, "ReactToPrimaryStatusEffect", WHAT)? else {
            return Err(NotYet::not_read(
                "StatusEffectsComponent.Tick: OwnerTarget.ReactToPrimaryStatusEffect on unsupported target class",
                RECORD,
            )
            .into());
        };
        vm.check_call(react_fn, vec![Value::Object(predicted_primary)])?;
    }

    // Preflight step 6 (`UpdateAudio`) when already scheduled OR when an expiring entry will run OnStatusEffectEnd
    // (which sets bUpdateAudio = true in cooked WillowGame.upk). Only gate on headless presentation when THIS
    // module's stand-in was actually installed (or UpdateAudio is absent); pre-existing bindings run normally.
    let will_schedule_audio = any_will_expire
        && find_loaded_method_strict(vm, comp, "OnStatusEffectEnd", WHAT)?.is_some();
    if initial_update_audio || will_schedule_audio {
        let our_audio = installed_update_audio(vm);
        match find_loaded_method_strict(vm, comp, "UpdateAudio", WHAT)? {
            Some(f) => {
                vm.check_call(f, Vec::new())?;
                if our_audio == Some(f) && !headless_presentation_enabled(vm) {
                    return Err(NotYet::not_ported(
                        "StatusEffectsComponent.UpdateAudio: Wwise status-effect audio (enable HeadlessStatusEffectPresentation in Off)",
                        RECORD,
                    )
                    .into());
                }
            }
            None => {
                if !headless_presentation_enabled(vm) {
                    return Err(NotYet::not_ported(
                        "StatusEffectsComponent.UpdateAudio: Wwise status-effect audio (enable HeadlessStatusEffectPresentation in Off)",
                        RECORD,
                    )
                    .into());
                }
            }
        }
    }

    // --- Commit phase (exact §2.4 order + LOW-4 early return) ---
    let before = marks(vm);

    // Step 2: Once-per-type OngoingEffects[type].Duration += DeltaTime.
    let mut distinct_types: BTreeSet<u8> = BTreeSet::new();
    for info in &parsed {
        if let Some(ty) = info.status_type {
            distinct_types.insert(ty);
        }
    }
    if !distinct_types.is_empty() {
        let mut ongoing = initial_ongoing;
        for ty in distinct_types {
            let slot = &mut ongoing[usize::from(ty)];
            let (_, cur_dur) = struct_float(vm, slot, "Duration", WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?;
            let next_dur = finite_f32(WHAT, "OngoingEffects.Duration", cur_dur + delta_time)
                .map_err(|e| after_counted_writes(vm, before, e))?;
            set_struct_field(slot, idx_duration, Value::Float(next_dur), WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?;
        }
        vm.space
            .write(comp, PropAddr::scalar(p_ongoing), Value::array(ongoing))
            .map_err(|e| after_counted_writes(vm, before, e.into()))?;
    }

    // Step 3: Clear re-entry sentinel.
    vm.space
        .write(comp, PropAddr::scalar(p_cleared), Value::Bool(false))
        .map_err(|e| after_counted_writes(vm, before, e.into()))?;

    // Step 4: Per-entry update loop over live ActiveStatusEffects.
    let mut idx: usize = 0;
    loop {
        let (_, _, mut active) = read_struct_array(vm, comp, "ActiveStatusEffects", WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        if idx >= active.len() {
            break;
        }
        let info = parse_active_entry(vm, &active[idx], comp, WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;

        let (step_dt, expired) = if !info.is_infinite && (info.total_elapsed + delta_time >= info.duration) {
            ((info.duration - info.total_elapsed).max(0.0), true)
        } else {
            (delta_time, false)
        };
        let next_elapsed = finite_f32(WHAT, "TotalElapsedTime", info.total_elapsed + step_dt)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        let next_accum = finite_f32(WHAT, "AccumulatedTime", info.accumulated + step_dt)
            .map_err(|e| after_counted_writes(vm, before, e))?;

        set_struct_field(&mut active[idx], info.idx_total_elapsed, Value::Float(next_elapsed), WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        set_struct_field(&mut active[idx], info.idx_accumulated, Value::Float(next_accum), WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?;
        vm.space
            .write(comp, PropAddr::scalar(p_active), Value::array(active))
            .map_err(|e| after_counted_writes(vm, before, e.into()))?;

        // DoT tick (0.33 s cadence plus final partial tick on expiration).
        if info.status_def.is_some()
            && info.does_dot
            && let Some(dt_def) = info.damage_type_def
            && !info.is_infinite
            && (expired || next_accum > DOT_TICK_INTERVAL)
        {
            let dot_damage = finite_f32(WHAT, "dot_damage", next_accum * info.dps)
                .map_err(|e| after_counted_writes(vm, before, e))?;
            if dot_damage > 0.0 {
                let owner = read_obj(vm, comp, "Owner", WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?
                    .1
                    .ok_or_else(|| after_counted_writes(vm, before, bad(WHAT, "DoT tick requires non-None Owner")))?;
                resident(vm, owner).map_err(|e| after_counted_writes(vm, before, e))?;
                let take_fn = find_loaded_method_strict(vm, owner, "TakeDamage", WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?
                    .ok_or_else(|| {
                        after_counted_writes(
                            vm,
                            before,
                            bad(WHAT, format!("{} declares no TakeDamage", path_of(vm, owner))),
                        )
                    })?;

                // Acquire pipeline BEFORE clearing bCanApplyStatusEffects so an acquisition failure never
                // leaves bCanApplyStatusEffects false.
                let pipeline = acquire_pipeline(
                    vm,
                    Value::Object(Some(dt_def)),
                    Value::Object(None),
                    false,
                    Value::Object(None),
                )
                .map_err(|e| after_counted_writes(vm, before, e))?;

                let damage_source = info.damage_source.or_else(|| {
                    vm.space
                        .classes
                        .by_path("WillowGame.WillowDmgSource_StatusEffect")
                });
                let take_args = match build_take_damage_args(
                    vm,
                    take_fn,
                    dot_damage,
                    info.instigator,
                    damage_source,
                    info.hit_info.as_ref(),
                    info.causer,
                    pipeline,
                    WHAT,
                ) {
                    Ok(args) => args,
                    Err(e) => {
                        let _ = release_pipeline(vm, pipeline);
                        return Err(after_counted_writes(vm, before, e));
                    }
                };

                let saved_can_apply = match read_bool(vm, comp, "bCanApplyStatusEffects", WHAT) {
                    Ok((_, v)) => v,
                    Err(e) => {
                        let _ = release_pipeline(vm, pipeline);
                        return Err(after_counted_writes(vm, before, e));
                    }
                };
                if let Err(e) = vm.space.write(comp, PropAddr::scalar(p_can_apply), Value::Bool(false)) {
                    let _ = release_pipeline(vm, pipeline);
                    return Err(after_counted_writes(vm, before, e.into()));
                }
                let call_res = vm.call(take_fn, Some(owner), take_args);

                // Always restore bCanApplyStatusEffects and release the acquired pipeline on EVERY exit.
                let restore_res = vm
                    .space
                    .write(comp, PropAddr::scalar(p_can_apply), Value::Bool(saved_can_apply))
                    .map_err(VmError::from);

                let summary_res = if call_res.is_ok() && restore_res.is_ok() {
                    accumulate_dot_summary(
                        vm,
                        comp,
                        pipeline,
                        info.status_type,
                        p_ongoing,
                        idx_shields,
                        idx_health,
                        WHAT,
                    )
                } else {
                    Ok(())
                };

                let release_res = release_pipeline(vm, pipeline);

                if let Err(e) = call_res {
                    return Err(after_counted_writes(vm, before, e));
                }
                if let Err(e) = restore_res {
                    return Err(after_counted_writes(vm, before, e));
                }
                if let Err(e) = summary_res {
                    return Err(after_counted_writes(vm, before, e));
                }
                release_res.map_err(|e| after_counted_writes(vm, before, e))?;

                // LOW-4 (commit 672bce4): on owner death/None or bStatusEffectsCleared, return immediately
                // from StatusEffectsComponent.Tick (skipping remaining entries, step 5, and step 6).
                if owner_died_or_cleared(vm, comp, WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?
                {
                    return Ok(());
                }
            }

            // Subtract 0.33 s from AccumulatedTime on live entry.
            let (_, _, mut active_after) = read_struct_array(vm, comp, "ActiveStatusEffects", WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?;
            if idx < active_after.len() {
                let (_, cur_acc) = struct_float(vm, &active_after[idx], "AccumulatedTime", WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?;
                let dec_acc = finite_f32(WHAT, "AccumulatedTime", (cur_acc - DOT_TICK_INTERVAL).max(0.0))
                    .map_err(|e| after_counted_writes(vm, before, e))?;
                set_struct_field(&mut active_after[idx], info.idx_accumulated, Value::Float(dec_acc), WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?;
                vm.space
                    .write(comp, PropAddr::scalar(p_active), Value::array(active_after))
                    .map_err(|e| after_counted_writes(vm, before, e.into()))?;
            }
        }

        // Mid-tick spreading check (in case a callback mutated bCanSpread).
        if info.can_spread && info.spread_interval > SPREAD_INTERVAL_EPSILON {
            return Err(after_counted_writes(
                vm,
                before,
                NotYet::not_read(
                    "StatusEffectsComponent.Tick: inter-actor status spreading is not ported",
                    RECORD,
                )
                .into(),
            ));
        }

        // Expiration (`expired == true`).
        if expired {
            let (_, _, active_now) = read_struct_array(vm, comp, "ActiveStatusEffects", WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?;
            if idx >= active_now.len() {
                break;
            }
            let expiring_entry = active_now[idx].clone();

            // 1. Invoke script OnStatusEffectEnd(entry) when declared.
            if let Some(end_fn) = find_loaded_method_strict(vm, comp, "OnStatusEffectEnd", WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?
            {
                vm.call(end_fn, Some(comp), vec![expiring_entry])
                    .map_err(|e| after_counted_writes(vm, before, e))?;
            }

            // 2. Run StatusEffectDefinition.OnDurationEnd behaviors with Owner.
            if let Some(ref end_behaviors) = info.on_duration_end
                && end_behaviors.elements().is_some_and(|e| !e.is_empty())
            {
                let cur_owner = read_obj(vm, comp, "Owner", WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?
                    .1;
                ow_behavior::kernel::run::run_behaviors_counted(
                    vm,
                    end_behaviors,
                    cur_owner,
                    info.instigator,
                )
                .map_err(|e| after_counted_writes(vm, before, e))?;
            }

            // 3. Remove entry from ActiveStatusEffects.
            let (_, _, mut active_rem) = read_struct_array(vm, comp, "ActiveStatusEffects", WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?;
            if idx < active_rem.len() {
                active_rem.remove(idx);
                vm.space
                    .write(comp, PropAddr::scalar(p_active), Value::array(active_rem.clone()))
                    .map_err(|e| after_counted_writes(vm, before, e.into()))?;
            }

            // 4. If no remaining entry shares StatusEffectType: RemoveDenStat + skill event 41 (OwnerWPC, OwnerWPC).
            if let (Some(def), Some(ty)) = (info.status_def, info.status_type) {
                let mut still_has_type = false;
                for rem in &active_rem {
                    let (_, rem_def) = struct_obj(vm, rem, "StatusEffectDefinition", WHAT)
                        .map_err(|e| after_counted_writes(vm, before, e))?;
                    if let Some(rd) = rem_def {
                        resident(vm, rd).map_err(|e| after_counted_writes(vm, before, e))?;
                        if read_byte(vm, rd, "StatusEffectType", WHAT)
                            .map_err(|e| after_counted_writes(vm, before, e))?
                            .1
                            == ty
                        {
                            still_has_type = true;
                            break;
                        }
                    }
                }
                if !still_has_type {
                    let cur_owner = read_obj(vm, comp, "Owner", WHAT)
                        .map_err(|e| after_counted_writes(vm, before, e))?
                        .1;
                    if let Some(rem_den_fn) = find_loaded_method_strict(vm, comp, "RemoveDenStat", WHAT)
                        .map_err(|e| after_counted_writes(vm, before, e))?
                    {
                        vm.call(rem_den_fn, Some(comp), vec![Value::Byte(ty)])
                            .map_err(|e| after_counted_writes(vm, before, e))?;
                    } else if let Some(o) = cur_owner
                        && is_a(vm, o, "WillowGame.WillowAIPawn")
                            .map_err(|e| after_counted_writes(vm, before, e))?
                    {
                        resident(vm, o).map_err(|e| after_counted_writes(vm, before, e))?;
                        if has_prop(vm, o, "MyWillowMind")
                            .map_err(|e| after_counted_writes(vm, before, e))?
                            && read_obj(vm, o, "MyWillowMind", WHAT)
                                .map_err(|e| after_counted_writes(vm, before, e))?
                                .1
                                .is_some()
                        {
                            return Err(after_counted_writes(
                                vm,
                                before,
                                NotYet::not_read(
                                    "StatusEffectsComponent.Tick: RemoveDenStat on WillowAIPawn den",
                                    RECORD,
                                )
                                .into(),
                            ));
                        }
                    }
                    if let Some(o) = cur_owner
                        && is_a(vm, o, "Engine.Pawn")
                            .map_err(|e| after_counted_writes(vm, before, e))?
                    {
                        resident(vm, o).map_err(|e| after_counted_writes(vm, before, e))?;
                        if has_prop(vm, o, "Controller")
                            .map_err(|e| after_counted_writes(vm, before, e))?
                            && let Some(ctrl) = read_obj(vm, o, "Controller", WHAT)
                                .map_err(|e| after_counted_writes(vm, before, e))?
                                .1
                        {
                            if is_a(vm, ctrl, "WillowGame.WillowPlayerController")
                                .map_err(|e| after_counted_writes(vm, before, e))?
                            {
                                resident(vm, ctrl).map_err(|e| after_counted_writes(vm, before, e))?;
                                if let Some(mgr) = resolve_owner_skill_manager(vm, ctrl, WHAT)
                                    .map_err(|e| after_counted_writes(vm, before, e))?
                                {
                                    // Natural expiration passes OwnerWPC as BOTH EventInstigator and EventRecipient (§2.4).
                                    if let Some(notify_fn) =
                                        find_loaded_method_strict(vm, mgr, "NotifySkillEvent", WHAT)
                                            .map_err(|e| after_counted_writes(vm, before, e))?
                                    {
                                        let args = build_notify_skill_event_args(
                                            vm,
                                            notify_fn,
                                            SKILL_EVENT_STATUS_EFFECT_TYPE_END,
                                            Some(ctrl),
                                            Some(ctrl),
                                            Some(def),
                                            WHAT,
                                        )
                                        .map_err(|e| after_counted_writes(vm, before, e))?;
                                        vm.call(notify_fn, Some(mgr), args)
                                            .map_err(|e| after_counted_writes(vm, before, e))?;
                                    } else {
                                        crate::skill_event::notify_skill_event(
                                            vm,
                                            mgr,
                                            SKILL_EVENT_STATUS_EFFECT_TYPE_END,
                                            Some(ctrl),
                                            false,
                                        )
                                        .map_err(|e| after_counted_writes(vm, before, e))?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Do not increment `idx`; next element shifted into `idx`.
        } else {
            idx += 1;
        }
    }

    // Step 5: `LastPrimaryStatusEffect` tail-entry priority & ReactToPrimaryStatusEffect on change.
    let (_, _, final_active) = read_struct_array(vm, comp, "ActiveStatusEffects", WHAT)
        .map_err(|e| after_counted_writes(vm, before, e))?;
    let new_primary = if let Some(last) = final_active.last() {
        struct_obj(vm, last, "StatusEffectDefinition", WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?
            .1
    } else {
        None
    };
    let (_, current_last_primary) = read_obj(vm, comp, "LastPrimaryStatusEffect", WHAT)
        .map_err(|e| after_counted_writes(vm, before, e))?;
    if new_primary != current_last_primary {
        vm.space
            .write(comp, PropAddr::scalar(p_last_primary), Value::Object(new_primary))
            .map_err(|e| after_counted_writes(vm, before, e.into()))?;
        let target = if has_prop(vm, comp, "OwnerTarget")
            .map_err(|e| after_counted_writes(vm, before, e))?
        {
            read_obj_or_iface(vm, comp, "OwnerTarget", WHAT)
                .map_err(|e| after_counted_writes(vm, before, e))?
                .1
        } else {
            None
        };
        if let Some(target) = target {
            resident(vm, target).map_err(|e| after_counted_writes(vm, before, e))?;
            let Some(react_fn) =
                find_loaded_method_strict(vm, target, "ReactToPrimaryStatusEffect", WHAT)
                    .map_err(|e| after_counted_writes(vm, before, e))?
            else {
                return Err(after_counted_writes(
                    vm,
                    before,
                    NotYet::not_read(
                        "StatusEffectsComponent.Tick: OwnerTarget.ReactToPrimaryStatusEffect on unsupported target class",
                        RECORD,
                    )
                    .into(),
                ));
            };
            vm.call(react_fn, Some(target), vec![Value::Object(new_primary)])
                .map_err(|e| after_counted_writes(vm, before, e))?;
        }
    }

    // Step 6: Audio update when bUpdateAudio is true.
    let (_, need_audio) = read_bool(vm, comp, "bUpdateAudio", WHAT)
        .map_err(|e| after_counted_writes(vm, before, e))?;
    if need_audio {
        match find_loaded_method_strict(vm, comp, "UpdateAudio", WHAT)
            .map_err(|e| after_counted_writes(vm, before, e))?
        {
            Some(audio_fn) => {
                vm.call(audio_fn, Some(comp), Vec::new())
                    .map_err(|e| after_counted_writes(vm, before, e))?;
            }
            None => {
                update_audio_inner(vm, comp).map_err(|e| after_counted_writes(vm, before, e))?;
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Hub Ruling 1 (decision 2026-12-04-17): Explicit headless status-effect presentation stand-ins (Off only)
// ---------------------------------------------------------------------------------------------------------------

fn get_emitter_for_socket_region(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.GetEmitterForSocketRegion";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if c.arg_count() > 0 && c.has(0) {
        let _ = opt_obj_arg(c, 0, WHAT)?;
    }
    if c.arg_count() > 1 && c.has(1) {
        match c.arg(1)? {
            Value::Name(_) | Value::None => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 1 (SocketName) holds {}, not a name", other.kind_name()),
                ));
            }
        }
    }
    if c.arg_count() > 2 && c.has(2) {
        match c.arg(2)? {
            Value::Bool(_) | Value::None => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 2 (bCreateNew) holds {}, not a bool", other.kind_name()),
                ));
            }
        }
    }
    if !headless_presentation_enabled(c.vm) {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.GetEmitterForSocketRegion: particle emitter lookup (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(GET_EMITTER_HEADLESS_LINE.to_string());
    Ok(Value::Object(None))
}

fn emitter_update_effect(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectReplicatedEmitter.UpdateEffect";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if c.arg_count() > 0 && c.has(0) {
        match c.arg(0)? {
            Value::Byte(_) => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 0 (Type) holds {}, not a byte", other.kind_name()),
                ));
            }
        }
    }
    if c.arg_count() > 1 && c.has(1) {
        match c.arg(1)? {
            Value::Bool(_) => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 1 (bEnabled) holds {}, not a bool", other.kind_name()),
                ));
            }
        }
    }
    if !headless_presentation_enabled(c.vm) {
        return Err(NotYet::not_ported(
            "StatusEffectReplicatedEmitter.UpdateEffect: particle effect update (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(EMITTER_UPDATE_EFFECT_HEADLESS_LINE.to_string());
    Ok(Value::None)
}

fn update_body_consumption_percent(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.UpdateBodyConsumptionPercent";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if !headless_presentation_enabled(c.vm) {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.UpdateBodyConsumptionPercent: body material update (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(UPDATE_BODY_CONSUMPTION_HEADLESS_LINE.to_string());
    Ok(Value::None)
}

fn update_audio_inner(vm: &mut Vm, me: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "StatusEffectsComponent.UpdateAudio";
    resident(vm, me)?;
    let (p_audio, _) = read_bool(vm, me, "bUpdateAudio", WHAT)?;
    check_write(vm, me, p_audio, &Value::Bool(false), WHAT)?;
    if !headless_presentation_enabled(vm) {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.UpdateAudio: Wwise status-effect audio (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }
    vm.space.write(me, PropAddr::scalar(p_audio), Value::Bool(false))?;
    vm.log.push(UPDATE_AUDIO_HEADLESS_LINE.to_string());
    Ok(())
}

fn update_audio(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.UpdateAudio";
    let me = this(c, WHAT)?;
    update_audio_inner(c.vm, me)?;
    Ok(Value::None)
}

fn start_effect_sound(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.StartEffectSound";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if c.arg_count() > 0 && c.has(0) {
        match c.arg(0)? {
            Value::Byte(_) => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 0 (StatusEffectType) holds {}, not a byte", other.kind_name()),
                ));
            }
        }
    }
    if !headless_presentation_enabled(c.vm) {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.StartEffectSound: Wwise sound start (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(START_EFFECT_SOUND_HEADLESS_LINE.to_string());
    Ok(Value::None)
}

fn stop_effect_sound(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.StopEffectSound";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    if c.arg_count() > 0 && c.has(0) {
        match c.arg(0)? {
            Value::Byte(_) => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 0 (StatusEffectType) holds {}, not a byte", other.kind_name()),
                ));
            }
        }
    }
    if c.arg_count() > 1 && c.has(1) {
        match c.arg(1)? {
            Value::Bool(_) | Value::None => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 1 (bCleanly) holds {}, not a bool", other.kind_name()),
                ));
            }
        }
    }
    if !headless_presentation_enabled(c.vm) {
        return Err(NotYet::not_ported(
            "StatusEffectsComponent.StopEffectSound: Wwise sound stop (enable HeadlessStatusEffectPresentation in Off)",
            RECORD,
        )
        .into());
    }
    c.vm.log.push(STOP_EFFECT_SOUND_HEADLESS_LINE.to_string());
    Ok(Value::None)
}

#[cfg(test)]
#[path = "status_effects_tests.rs"]
mod tests;
