//! Mission kill-credit (`MissionTracker.NotifyPawnDied`), kill-stat multimap lifecycle, and `KillRestrictions`
//! filtering in `ParityMode::Off` (clean room from `docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md`
//! sections 2.2, 2.3 and 4.1). AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Every rule in this module is `UNVERIFIED` in the running game.** `ParityMode::Reference` never enters these
//! helpers. Every preflight is strictly read-only and load-free: an unloaded, failed, or slotless object is
//! `NotYet { NotRead }`, never lazily loaded; every scalar property and struct field check enforces `array_dim == 1`.

use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

/// Verification record for the mission kill-credit and `ow-mission` closure rules.
pub const RECORD: &str = "docs/verification/NATIVE_MISSION_KILL_CREDIT_AND_SECOND_WIND.md";

/// Maximum sub-objective sets registered for a collection objective set (section 2.2, UNVERIFIED).
pub const MAX_COLLECTION_SUB_SETS: usize = 4;

/// Maximum fallback events retained by [`KillCreditFallbackOff`] (UNVERIFIED).
pub const MAX_KILL_CREDIT_FALLBACK_EVENTS: usize = 64;

/// Explicit opt-in `ParityMode::Off` fallback returning `damage_causer_type::UNKNOWN` for non-Actor `DamageCauser`
/// handles and skipping non-empty `DefendMissions` during `NotifyPawnDied` preflight (UNVERIFIED in game).
/// `ParityMode::Reference` refuses enablement with `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct KillCreditFallbackOff;

/// Read-only snapshot of [`KillCreditFallbackOff`] telemetry (UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KillCreditFallbackSnapshot {
    pub total_events: u64,
    pub dropped_oldest: u64,
    pub recent_reasons: Vec<String>,
}

#[derive(Debug, Default)]
struct KillCreditFallbackLog {
    total_events: u64,
    dropped_oldest: u64,
    recent_reasons: std::collections::VecDeque<String>,
}

/// Enables [`KillCreditFallbackOff`] in `ParityMode::Off`. Refused in `ParityMode::Reference` (and on duplicate
/// enablement) with `VmError::Registration`.
pub fn enable_kill_credit_fallback_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "KillCreditFallbackOff".to_string(),
            reason: "kill-credit Off fallback is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(KillCreditFallbackOff)?;
    if vm.service::<KillCreditFallbackLog>().is_none() {
        vm.add_service(KillCreditFallbackLog::default())?;
    }
    vm.log.push(
        "harness input: kill-credit Off fallback enabled (non-Actor causer -> UNKNOWN, DefendMissions skipped; UNVERIFIED)"
            .to_string(),
    );
    Ok(())
}

/// Returns a read-only snapshot of [`KillCreditFallbackOff`] telemetry (`Ok(None)` when disabled).
pub fn kill_credit_fallback_snapshot(vm: &Vm) -> Result<Option<KillCreditFallbackSnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "KillCreditFallbackOff".to_string(),
            reason: "kill_credit_fallback_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<KillCreditFallbackLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("KillCreditFallbackLog"))?;
    Ok(Some(KillCreditFallbackSnapshot {
        total_events: state.total_events,
        dropped_oldest: state.dropped_oldest,
        recent_reasons: state.recent_reasons.iter().cloned().collect(),
    }))
}

fn record_kill_credit_fallback(vm: &Vm, reason: String) {
    if let Some(sink) = vm.service::<KillCreditFallbackLog>()
        && let Ok(mut state) = sink.try_borrow_mut()
    {
        state.total_events = state.total_events.saturating_add(1);
        if state.recent_reasons.len() >= MAX_KILL_CREDIT_FALLBACK_EVENTS {
            state.recent_reasons.pop_front();
            state.dropped_oldest = state.dropped_oldest.saturating_add(1);
        }
        state.recent_reasons.push_back(reason);
    }
}

/// `WillowPlayerStats.EDamageCauserType` byte values (section 2.3, UNVERIFIED).
pub mod damage_causer_type {
    pub const UNKNOWN: u8 = 0;
    pub const PISTOL: u8 = 1;
    pub const SHOTGUN: u8 = 2;
    pub const ASSAULT_RIFLE: u8 = 3;
    pub const SNIPER_RIFLE: u8 = 4;
    pub const SMG: u8 = 5;
    pub const FRAG_GRENADE: u8 = 6;
    pub const PROTEAN_GRENADE: u8 = 7;
    pub const VEHICLE: u8 = 8;
    pub const VEHICLE_WEAPON: u8 = 9;
    pub const MELEE: u8 = 10;
    pub const TURRET: u8 = 11;
    pub const LAUNCHER: u8 = 12;
}

/// `WillowProjectile.EProjectileType` byte values (section 2.3, UNVERIFIED).
pub mod projectile_type {
    pub const UNKNOWN: u8 = 0;
    pub const FRAG_GRENADE: u8 = 1;
    pub const PROTEAN_GRENADE: u8 = 2;
    pub const ROCKET: u8 = 3;
}

/// `WillowWeaponTypes.EWeaponType` byte values (section 2.3, UNVERIFIED).
pub mod weapon_type {
    pub const PISTOL: u8 = 0;
    pub const SHOTGUN: u8 = 1;
    pub const SMG: u8 = 2;
    pub const SNIPER_RIFLE: u8 = 3;
    pub const ASSAULT_RIFLE: u8 = 4;
    pub const ROCKET_LAUNCHER: u8 = 5;
}

const ENGINE_ACTOR_CLASS: &str = "Engine.Actor";
const BRANCHING_SET_CLASS: &str = "WillowGame.MissionObjectiveSetBranchingDefinition";
const COLLECTION_SET_CLASS: &str = "WillowGame.MissionObjectiveSetCollectionDefinition";
const CHARACTER_CLASS_DEF: &str = "WillowGame.WillowCharacterClassDefinition";
const DAMAGE_AREA_CLASS: &str = "WillowGame.WillowDamageArea";
const ENGINE_PROJECTILE_CLASS: &str = "Engine.Projectile";
const WILLOW_PROJECTILE_CLASS: &str = "WillowGame.WillowProjectile";
const ENGINE_VEHICLE_CLASS: &str = "Engine.Vehicle";
const WILLOW_VEHICLE_CLASS: &str = "WillowGame.WillowVehicle";
const WILLOW_WEAPON_CLASS: &str = "WillowGame.WillowWeapon";
const VEHICLE_WEAPON_CLASS: &str = "WillowGame.WillowVehicleWeapon";
const TURRET_WEAPON_CLASS: &str = "WillowGame.WillowTurretWeapon";
const WILLOW_AI_PAWN_CLASS: &str = "WillowGame.WillowAIPawn";
const MELEE_DAMAGE_SOURCE_CLASS: &str = "WillowGame.WillowDmgSource_Melee";
const WILLOW_DAMAGE_TYPE_DEF_CLASS: &str = "WillowGame.WillowDamageTypeDefinition";
const MISSION_WEAPON_BALANCE_CLASS: &str = "WillowGame.MissionWeaponBalanceDefinition";
const BEHAVIOR_BASE_CLASS: &str = "Engine.BehaviorBase";
const FIRING_MODE_DEF_CLASS: &str = "WillowGame.FiringModeDefinition";

// ---------------------------------------------------------------------------------------------------------------
// Strict read-only, load-free preflight helpers (array_dim == 1 scalar checks + residency)
// ---------------------------------------------------------------------------------------------------------------

pub(crate) fn script_err(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

pub(crate) fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

/// Checks that `o` is resident (neither an unloaded or failed definition handle nor a slotless stand-in),
/// without loading anything. Refuses with `NotYet { NotRead }` otherwise.
pub(crate) fn resident(vm: &Vm, o: ObjRef, what: &str, record: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(
            format!("{what}: {} is not resident (a load is a write)", class_path(vm, o)),
            record,
        )
        .into());
    }
    Ok(())
}

/// Whether class `cls` is `path` or a subclass of it, using the class table only (load-free). Refuses with
/// `NotYet { NotRead }` if `cls` or a traversed ancestor is an unloaded/undefined class stub whose inheritance chain
/// cannot be checked without loading.
pub(crate) fn class_id_is(
    vm: &Vm,
    cls: ow_object::ids::ClassId,
    path: &str,
    what: &str,
) -> Result<bool, VmError> {
    let mut cur = Some(cls);
    let mut steps = 0usize;
    while let Some(c) = cur {
        steps += 1;
        if steps > 256 {
            return Err(script_err(what, "cyclic class inheritance chain"));
        }
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("{what}: class {c:?} is not loaded (a load is a write)"),
                RECORD,
            )
            .into());
        };
        if !layout.is_defined() {
            return Err(NotYet::not_read(
                format!("{what}: class {} is not loaded (a load is a write)", layout.path().as_str()),
                RECORD,
            )
            .into());
        }
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        cur = layout.super_class();
    }
    Ok(false)
}

/// Whether `o`'s class is `path` or a subclass of it, using the class table only (load-free).
pub(crate) fn class_is(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let cls = vm.space.heap.get(o)?.class;
    class_id_is(vm, cls, path, "MissionTracker.KillCredit")
}

/// Reads a declared scalar property (`array_dim == 1`) of `o`, returning its value and declared kind. Refuses with
/// `NotYet { NotRead }` if the property (including any nested struct field or inherited CDO/archetype value) was
/// skipped during `ow-defs` decode.
pub(crate) fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(Value, PropKind), VmError> {
    let cls = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(cls, name)
        .ok_or_else(|| script_err(what, format!("{} declares no {name}", class_path(vm, o))))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD,
        )
        .into());
    }
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script_err(what, format!("{name} has no property declaration")))?;
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{}.{name} has array_dim {}, expected scalar 1", class_path(vm, o), decl.array_dim),
        ));
    }
    let val = vm.space.read(o, PropAddr::scalar(p))?.clone();
    Ok((val, decl.kind.clone()))
}

/// Reads a declared scalar property (`array_dim == 1`) if declared on `o`'s class; returns `Ok(None)` when absent.
pub(crate) fn optional_scalar_prop(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<Option<(Value, PropKind)>, VmError> {
    let cls = vm.space.heap.get(o)?.class;
    if vm.space.prop(cls, name).is_none() {
        return Ok(None);
    }
    scalar_prop(vm, o, name, what).map(Some)
}

pub(crate) fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar Bool", class_path(vm, o)))),
    }
}

pub(crate) fn optional_scalar_bool(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    default: bool,
    what: &str,
) -> Result<bool, VmError> {
    match optional_scalar_prop(vm, o, name, what)? {
        None => Ok(default),
        Some((Value::Bool(b), PropKind::Bool)) => Ok(b),
        Some(_) => Err(script_err(what, format!("{}.{name} is not a scalar Bool", class_path(vm, o)))),
    }
}

pub(crate) fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (Value::Byte(b), PropKind::Byte { .. }) => Ok(b),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar Byte", class_path(vm, o)))),
    }
}

/// Reads a scalar `Int` or sign-extended `Byte` property (`array_dim == 1`).
/// Real BL2 packages declare `MissionObjectiveDefinition.ObjectiveCount` as a `Byte`, while synthetic fixtures may
/// declare it as `Int`; both are accepted strictly.
pub(crate) fn scalar_int_or_signed_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (Value::Int(i), PropKind::Int) => Ok(i),
        (Value::Byte(b), PropKind::Byte { .. }) => Ok(i32::from(b as i8)),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar Int or Byte", class_path(vm, o)))),
    }
}

pub(crate) fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (Value::Object(x), PropKind::Object { .. }) | (Value::Interface(x), PropKind::Interface { .. }) => Ok(x),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar Object/Interface", class_path(vm, o)))),
    }
}

pub(crate) fn optional_scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match optional_scalar_prop(vm, o, name, what)? {
        None => Ok(None),
        Some((Value::Object(x), PropKind::Object { .. }))
        | Some((Value::Interface(x), PropKind::Interface { .. })) => Ok(x),
        Some(_) => Err(script_err(what, format!("{}.{name} is not a scalar Object/Interface", class_path(vm, o)))),
    }
}

/// Refuses with `NotYet { NotRead }` if property `name` is declared on `o`'s class and was skipped during decode
/// (directly or inherited from its archetype/CDO without a clean override).
pub(crate) fn check_not_skipped(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let cls = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(cls, name)
        && vm.defs.is_skipped_or_inherited(&vm.space, o, p)
    {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD,
        )
        .into());
    }
    Ok(())
}

/// Checked name-table lookup: returns `VmError::Script` instead of panicking on an out-of-range `NameId`.
pub(crate) fn checked_name(vm: &Vm, n: ow_object::ids::NameId, what: &str) -> Result<String, VmError> {
    vm.space
        .names
        .get(n)
        .map(|s| s.into_owned())
        .ok_or_else(|| script_err(what, format!("out-of-range NameId {n:?}")))
}

pub(crate) fn scalar_name(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<String, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (Value::Name(n), PropKind::Name) => checked_name(vm, n, what),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar Name", class_path(vm, o)))),
    }
}

pub(crate) fn optional_scalar_name(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<String>, VmError> {
    match optional_scalar_prop(vm, o, name, what)? {
        None => Ok(None),
        Some((Value::Name(n), PropKind::Name)) => checked_name(vm, n, what).map(Some),
        Some(_) => Err(script_err(what, format!("{}.{name} is not a scalar Name", class_path(vm, o)))),
    }
}

pub(crate) fn scalar_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (v @ Value::Struct(_), PropKind::Struct(_)) => Ok(v),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar Struct", class_path(vm, o)))),
    }
}

pub(crate) fn scalar_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Value>, VmError> {
    match scalar_prop(vm, o, name, what)? {
        (Value::Array(items), PropKind::Array(_)) => Ok(items.as_ref().clone()),
        _ => Err(script_err(what, format!("{}.{name} is not a scalar dynamic Array", class_path(vm, o)))),
    }
}

pub(crate) fn optional_scalar_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<Vec<Value>>, VmError> {
    match optional_scalar_prop(vm, o, name, what)? {
        None => Ok(None),
        Some((Value::Array(items), PropKind::Array(_))) => Ok(Some(items.as_ref().clone())),
        Some(_) => Err(script_err(what, format!("{}.{name} is not a scalar dynamic Array", class_path(vm, o)))),
    }
}

pub(crate) fn struct_scalar_field(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(Value, PropKind), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("expected Struct to read {name}")))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| script_err(what, format!("struct declares no field {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script_err(what, format!("missing struct layout for {name}")))?;
    let (entry, decl) = layout
        .field(id)
        .ok_or_else(|| script_err(what, format!("struct declares no field {name}")))?;
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("struct field {name} has array_dim {}, expected scalar 1", decl.array_dim),
        ));
    }
    let val = s
        .fields
        .get(entry as usize)
        .ok_or_else(|| script_err(what, format!("struct field {name} slot out of range")))?
        .clone();
    Ok((val, decl.kind.clone()))
}

pub(crate) fn struct_bool(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<bool, VmError> {
    match struct_scalar_field(vm, v, name, what)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(script_err(what, format!("struct field {name} is not a scalar Bool"))),
    }
}

pub(crate) fn struct_byte(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<u8, VmError> {
    match struct_scalar_field(vm, v, name, what)? {
        (Value::Byte(b), PropKind::Byte { .. }) => Ok(b),
        _ => Err(script_err(what, format!("struct field {name} is not a scalar Byte"))),
    }
}

pub(crate) fn struct_name(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<String, VmError> {
    match struct_scalar_field(vm, v, name, what)? {
        (Value::Name(n), PropKind::Name) => checked_name(vm, n, what),
        _ => Err(script_err(what, format!("struct field {name} is not a scalar Name"))),
    }
}

pub(crate) fn struct_object(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match struct_scalar_field(vm, v, name, what)? {
        (Value::Object(x), PropKind::Object { .. }) | (Value::Interface(x), PropKind::Interface { .. }) => Ok(x),
        _ => Err(script_err(what, format!("struct field {name} is not a scalar Object"))),
    }
}

pub(crate) fn check_finite_f32(value: f32, what: &str) -> Result<f32, VmError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(script_err(what, "non-finite float value"))
    }
}

/// Returns `true` when `name` is an empty or `"None"` (case-insensitive) name value.
pub(crate) fn is_none_name(name: &str) -> bool {
    name.is_empty() || name.eq_ignore_ascii_case("None")
}

// ---------------------------------------------------------------------------------------------------------------
// Kill-stat multimap (section 2.2, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// One `(StatId, Objective)` registration in [`KillStatMultimap`] (UNVERIFIED).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillStatEntry {
    pub name: String,
    pub path: String,
    pub object: ObjRef,
}

/// `MissionTracker`'s `(StatId, Objective)` multimap (section 2.2, UNVERIFIED): keyed by canonical ASCII-lowercase
/// `StatId` name to ordered unique sets of objective registrations. Duplicate `(StatId, Objective)` pairs are
/// ignored on insert; remove deletes all matching pairs.
#[derive(Debug, Clone, Default)]
pub struct KillStatMultimap {
    entries: DetMap<String, Vec<KillStatEntry>>,
}

impl KillStatMultimap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts `(stat_id, entry)`, ignoring empty/`None` stat names and duplicate `(stat_id, entry.object)` pairs.
    pub fn insert(&mut self, stat_id: &str, entry: KillStatEntry) -> bool {
        if is_none_name(stat_id) {
            return false;
        }
        let key = stat_id.to_ascii_lowercase();
        let list = self.entries.entry(key).or_default();
        if list.iter().any(|existing| existing.object == entry.object) {
            return false;
        }
        list.push(entry);
        true
    }

    /// Removes all entries matching `(stat_id, object)`.
    pub fn remove(&mut self, stat_id: &str, object: ObjRef) -> bool {
        if is_none_name(stat_id) {
            return false;
        }
        let key = stat_id.to_ascii_lowercase();
        let Some(list) = self.entries.get_mut(&key) else {
            return false;
        };
        let before = list.len();
        list.retain(|entry| entry.object != object);
        let removed = list.len() != before;
        if list.is_empty() {
            self.entries.remove(&key);
        }
        removed
    }

    /// Snapshots every objective registered under `stat_id` in registration order (empty for `None` or missing).
    pub fn snapshot(&self, stat_id: &str) -> Vec<KillStatEntry> {
        if is_none_name(stat_id) {
            return Vec::new();
        }
        let key = stat_id.to_ascii_lowercase();
        self.entries.get(&key).cloned().unwrap_or_default()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.values().map(Vec::len).sum()
    }

    /// Registers every non-`None` `StatId` objective of a resident `MissionObjectiveSetDefinition` (and, for
    /// `MissionObjectiveSetBranchingDefinition`, its `BranchedObjectiveDefinitions` array). Read-only and load-free.
    pub fn register_set_object(&mut self, vm: &Vm, set_obj: ObjRef) -> Result<(), VmError> {
        let planned = collect_set_stat_entries(vm, set_obj)?;
        for (stat_id, entry) in planned {
            self.insert(&stat_id, entry);
        }
        Ok(())
    }

    /// Symmetrically unregisters every non-`None` `StatId` objective of a resident `MissionObjectiveSetDefinition`
    /// (and `BranchedObjectiveDefinitions` for branching sets). Read-only and load-free.
    pub fn unregister_set_object(&mut self, vm: &Vm, set_obj: ObjRef) -> Result<(), VmError> {
        let planned = collect_set_stat_entries(vm, set_obj)?;
        for (stat_id, entry) in planned {
            self.remove(&stat_id, entry.object);
        }
        Ok(())
    }
}

/// Lifecycle manager for active primary, collection sub-sets (up to 4), and branching objective sets over VM objects
/// (section 2.2, UNVERIFIED).
#[derive(Debug, Clone, Default)]
pub struct SetStatLifecycle {
    pub active_primary: Option<ObjRef>,
    pub active_sub_sets: Vec<ObjRef>,
    pub multimap: KillStatMultimap,
}

impl SetStatLifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Activates `new_primary` (or clears when `None`): first validates every referenced set/objective read-only,
    /// then unregisters the old primary and sub-sets, clears `active_sub_sets`, registers up to
    /// [`MAX_COLLECTION_SUB_SETS`] sub-sets when `new_primary` is a collection set, and registers `new_primary`.
    pub fn set_primary_set(&mut self, vm: &Vm, new_primary: Option<ObjRef>) -> Result<(), VmError> {
        const WHAT: &str = "MissionTracker.SetActiveObjectiveSet";
        // Write-free, load-free preflight of every set that will be touched.
        let mut old_remove = Vec::new();
        if let Some(old) = self.active_primary {
            old_remove.extend(collect_set_stat_entries(vm, old)?);
        }
        for &sub in &self.active_sub_sets {
            old_remove.extend(collect_set_stat_entries(vm, sub)?);
        }
        let mut new_subs = Vec::new();
        let mut new_add = Vec::new();
        if let Some(primary) = new_primary {
            resident(vm, primary, WHAT, RECORD)?;
            if class_is(vm, primary, COLLECTION_SET_CLASS)?
                && let Some(subs) = optional_scalar_array(vm, primary, "ObjectiveSetDefinitions", WHAT)?
            {
                for item in subs.iter().take(MAX_COLLECTION_SUB_SETS) {
                    match item {
                        Value::Object(Some(sub)) => {
                            new_add.extend(collect_set_stat_entries(vm, *sub)?);
                            new_subs.push(*sub);
                        }
                        Value::Object(None) => {}
                        other => {
                            return Err(script_err(
                                WHAT,
                                format!("ObjectiveSetDefinitions element holds {}, expected Object", other.kind_name()),
                            ));
                        }
                    }
                }
            }
            new_add.extend(collect_set_stat_entries(vm, primary)?);
        }
        // Commit.
        for (stat_id, entry) in old_remove {
            self.multimap.remove(&stat_id, entry.object);
        }
        self.active_sub_sets = new_subs;
        self.active_primary = new_primary;
        for (stat_id, entry) in new_add {
            self.multimap.insert(&stat_id, entry);
        }
        Ok(())
    }

    /// Advances an active sub-objective set to its `NextSet`, unregistering the old sub-set and registering `NextSet`
    /// (section 2.2, UNVERIFIED). Write-free preflight before committing.
    pub fn advance_sub_set(&mut self, vm: &Vm, old_sub: ObjRef) -> Result<bool, VmError> {
        const WHAT: &str = "MissionTracker.AdvanceSubObjectiveSet";
        let Some(pos) = self.active_sub_sets.iter().position(|&s| s == old_sub) else {
            return Ok(false);
        };
        resident(vm, old_sub, WHAT, RECORD)?;
        let old_entries = collect_set_stat_entries(vm, old_sub)?;
        let next_sub = optional_scalar_object(vm, old_sub, "NextSet", WHAT)?;
        let next_entries = match next_sub {
            Some(next) => collect_set_stat_entries(vm, next)?,
            None => Vec::new(),
        };
        for (stat_id, entry) in old_entries {
            self.multimap.remove(&stat_id, entry.object);
        }
        match next_sub {
            Some(next) => {
                self.active_sub_sets[pos] = next;
                for (stat_id, entry) in next_entries {
                    self.multimap.insert(&stat_id, entry);
                }
            }
            None => {
                self.active_sub_sets.remove(pos);
            }
        }
        Ok(true)
    }

    /// Clears active primary and sub-objective sets (used on `Complete`, `Failed`, or repeatable reset; section 2.2).
    pub fn clear_active_sets(&mut self, vm: &Vm) -> Result<(), VmError> {
        self.set_primary_set(vm, None)
    }
}

/// Collects `(StatId, KillStatEntry)` pairs for a resident objective set (primary + `BranchedObjectiveDefinitions`
/// when the set is a `MissionObjectiveSetBranchingDefinition`), read-only and load-free.
fn collect_set_stat_entries(vm: &Vm, set_obj: ObjRef) -> Result<Vec<(String, KillStatEntry)>, VmError> {
    const WHAT: &str = "MissionTracker.KillStatMultimap";
    resident(vm, set_obj, WHAT, RECORD)?;
    let mut out = Vec::new();
    let mut collect_list = |arr: Vec<Value>| -> Result<(), VmError> {
        for item in arr {
            let obj = match item {
                Value::Object(Some(o)) => o,
                Value::Object(None) => continue,
                other => {
                    return Err(script_err(
                        WHAT,
                        format!("objective array element holds {}, expected Object", other.kind_name()),
                    ));
                }
            };
            resident(vm, obj, WHAT, RECORD)?;
            if let Some(stat_id) = optional_scalar_name(vm, obj, "StatId", WHAT)?
                && !is_none_name(&stat_id)
            {
                let name = checked_name(vm, vm.space.heap.get(obj)?.name, WHAT)?;
                let path = ow_behavior::provider::stock_path(vm, obj).unwrap_or_else(|_| name.clone());
                out.push((
                    stat_id,
                    KillStatEntry {
                        name,
                        path,
                        object: obj,
                    },
                ));
            }
        }
        Ok(())
    };
    if let Some(objs) = optional_scalar_array(vm, set_obj, "ObjectiveDefinitions", WHAT)? {
        collect_list(objs)?;
    }
    if class_is(vm, set_obj, BRANCHING_SET_CLASS)?
        && let Some(branched) = optional_scalar_array(vm, set_obj, "BranchedObjectiveDefinitions", WHAT)?
    {
        collect_list(branched)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// DamageCauserType classifier (section 2.3, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Maps `WillowWeaponTypes.EWeaponType` byte to `WillowPlayerStats.EDamageCauserType` byte (section 2.3, UNVERIFIED).
/// Notice `WT_SMG` (2) -> `DAMAGE_CAUSER_TYPE_SMG` (5) and `WT_AssaultRifle` (4) -> `DAMAGE_CAUSER_TYPE_AssaultRifle` (3).
pub fn weapon_type_to_damage_causer_type(wt: u8) -> u8 {
    match wt {
        weapon_type::PISTOL => damage_causer_type::PISTOL,
        weapon_type::SHOTGUN => damage_causer_type::SHOTGUN,
        weapon_type::SMG => damage_causer_type::SMG,
        weapon_type::SNIPER_RIFLE => damage_causer_type::SNIPER_RIFLE,
        weapon_type::ASSAULT_RIFLE => damage_causer_type::ASSAULT_RIFLE,
        weapon_type::ROCKET_LAUNCHER => damage_causer_type::LAUNCHER,
        _ => damage_causer_type::UNKNOWN,
    }
}

fn is_projectile(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    Ok(class_is(vm, o, ENGINE_PROJECTILE_CLASS)? || class_is(vm, o, WILLOW_PROJECTILE_CLASS)?)
}

fn is_vehicle(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    Ok(class_is(vm, o, ENGINE_VEHICLE_CLASS)? || class_is(vm, o, WILLOW_VEHICLE_CLASS)?)
}

fn weapon_causer_type(vm: &Vm, weapon: ObjRef, what: &str) -> Result<u8, VmError> {
    resident(vm, weapon, what, RECORD)?;
    let def_data = scalar_struct(vm, weapon, "DefinitionData", what)?;
    let Some(wt_def) = struct_object(vm, &def_data, "WeaponTypeDefinition", what)? else {
        return Ok(damage_causer_type::UNKNOWN);
    };
    resident(vm, wt_def, what, RECORD)?;
    let wt = scalar_byte(vm, wt_def, "WeaponType", what)?;
    Ok(weapon_type_to_damage_causer_type(wt))
}

/// Shared damage-causer classifier (section 2.3, UNVERIFIED): computes `EDamageCauserType` from
/// `(DamageTypeClass, DamageCauser)` strictly read-only and load-free.
pub fn classify_damage_causer(
    vm: &Vm,
    damage_type_class: &Value,
    damage_causer: Option<ObjRef>,
) -> Result<u8, VmError> {
    const WHAT: &str = "MissionTracker.KillRestrictions.DamageCauserType";
    let dmg_cls = match damage_type_class {
        Value::Class(c) => *c,
        Value::Object(None) | Value::None => None,
        other => {
            return Err(script_err(
                WHAT,
                format!("DamageTypeClass holds {}, expected Class or None", other.kind_name()),
            ));
        }
    };
    // Step 1 (section 2.3): unwrap the DamageCauser handle to an Actor. A non-Actor implementer requires the
    // interface-to-actor getter (which is not read/invoked in this read-only classifier; refuse cleanly rather than
    // treating the interface object directly as an Actor). Do not require slot residency before class inspection so
    // non-dereferenced actors (e.g. a bare Engine.Vehicle) stay load-free.
    if let Some(obj) = damage_causer
        && !class_is(vm, obj, ENGINE_ACTOR_CLASS)?
    {
        if vm.parity == ParityMode::Off && vm.service::<KillCreditFallbackOff>().is_some() {
            record_kill_credit_fallback(
                vm,
                format!("non-Actor DamageCauser ({}) classified as UNKNOWN", class_path(vm, obj)),
            );
            return Ok(damage_causer_type::UNKNOWN);
        }
        return Err(NotYet::not_ported(
            format!("{WHAT}: non-Actor DamageCauser ({}) interface-to-actor getter", class_path(vm, obj)),
            RECORD,
        )
        .into());
    }
    let mut candidate = damage_causer;
    let mut result = damage_causer_type::UNKNOWN;

    if let Some(actor) = candidate {
        // WillowDamageArea owner promotion (section 2.3): projectile replaces candidate, vehicle yields VehicleWeapon (9).
        if !is_projectile(vm, actor)? && class_is(vm, actor, DAMAGE_AREA_CLASS)? {
            resident(vm, actor, WHAT, RECORD)?;
            if let Some(owner) = optional_scalar_object(vm, actor, "Owner", WHAT)? {
                if is_projectile(vm, owner)? {
                    candidate = Some(owner);
                } else if is_vehicle(vm, owner)? {
                    result = damage_causer_type::VEHICLE_WEAPON;
                }
            }
        }
    }

    if result == damage_causer_type::UNKNOWN
        && let Some(actor) = candidate
    {
        if is_projectile(vm, actor)? {
            resident(vm, actor, WHAT, RECORD)?;
            if let Some(instigator) = optional_scalar_object(vm, actor, "Instigator", WHAT)? {
                if is_vehicle(vm, instigator)? {
                    result = damage_causer_type::VEHICLE_WEAPON;
                } else if class_is(vm, actor, WILLOW_PROJECTILE_CLASS)?
                    && let Some(proj_def) = optional_scalar_object(vm, actor, "Definition", WHAT)?
                {
                    resident(vm, proj_def, WHAT, RECORD)?;
                    let ptype = scalar_byte(vm, proj_def, "ProjectileType", WHAT)?;
                    result = match ptype {
                        projectile_type::UNKNOWN => {
                            let source = match optional_scalar_object(vm, actor, "GearLikenessActor", WHAT)? {
                                Some(g) => Some(g),
                                None => optional_scalar_object(vm, actor, "Owner", WHAT)?,
                            };
                            match source {
                                Some(w) if class_is(vm, w, WILLOW_WEAPON_CLASS)? => {
                                    weapon_causer_type(vm, w, WHAT)?
                                }
                                _ => damage_causer_type::UNKNOWN,
                            }
                        }
                        projectile_type::FRAG_GRENADE => damage_causer_type::FRAG_GRENADE,
                        projectile_type::PROTEAN_GRENADE => damage_causer_type::PROTEAN_GRENADE,
                        projectile_type::ROCKET => damage_causer_type::LAUNCHER,
                        _ => damage_causer_type::UNKNOWN,
                    };
                }
            }
        } else if class_is(vm, actor, WILLOW_WEAPON_CLASS)? {
            if class_is(vm, actor, VEHICLE_WEAPON_CLASS)? {
                result = damage_causer_type::VEHICLE_WEAPON;
            } else if class_is(vm, actor, TURRET_WEAPON_CLASS)? {
                result = damage_causer_type::TURRET;
            } else {
                result = weapon_causer_type(vm, actor, WHAT)?;
            }
        } else if is_vehicle(vm, actor)? {
            result = damage_causer_type::VEHICLE;
        }
    }

    // Overrides applied after actor classification (section 2.3):
    // 1. WillowDmgSource_Melee (or subclass) -> Melee (10).
    if let Some(cls) = dmg_cls
        && class_id_is(vm, cls, MELEE_DAMAGE_SOURCE_CLASS, WHAT)?
    {
        result = damage_causer_type::MELEE;
    }
    // 2. WillowAIPawn with non-None PlayerMaster -> Turret (11) (minion kills).
    if let Some(actor) = candidate
        && class_is(vm, actor, WILLOW_AI_PAWN_CLASS)?
    {
        resident(vm, actor, WHAT, RECORD)?;
        if optional_scalar_object(vm, actor, "PlayerMaster", WHAT)?.is_some() {
            result = damage_causer_type::TURRET;
        }
    }

    Ok(result)
}

// ---------------------------------------------------------------------------------------------------------------
// KillRestrictions filter (section 2.3, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Parsed arguments of `MissionTracker.NotifyPawnDied` (section 2.2 / 2.3, UNVERIFIED).
#[derive(Debug, Clone)]
pub struct KillEvent {
    pub killed_pawn: ObjRef,
    pub instigated_by: Option<ObjRef>,
    pub damage_type_class: Value,
    pub damage_type_def: Option<ObjRef>,
    pub damage_causer: Option<ObjRef>,
    pub killed_by_critical: bool,
    pub hit_info: Option<Value>,
}

/// Evaluates `MissionObjectiveDefinition.KillRestrictions` strictly read-only and load-free (section 2.3, UNVERIFIED).
/// Returns `Ok(true)` when the objective has no `KillRestrictions` or `bUseKillRestrictions` is false, or when all
/// five clauses pass.
pub fn passes_kill_restrictions(vm: &Vm, objective: ObjRef, event: &KillEvent) -> Result<bool, VmError> {
    const WHAT: &str = "MissionTracker.NotifyPawnDied.KillRestrictions";
    resident(vm, objective, WHAT, RECORD)?;
    let Some((restrictions, kind)) = optional_scalar_prop(vm, objective, "KillRestrictions", WHAT)? else {
        return Ok(true);
    };
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(script_err(WHAT, "KillRestrictions is not a scalar Struct"));
    }
    if !struct_bool(vm, &restrictions, "bUseKillRestrictions", WHAT)? {
        return Ok(true);
    }

    // Strict preflight: validate all five KillRestrictions struct fields before short-circuiting.
    let req_causer_type = struct_byte(vm, &restrictions, "DamageCauserType", WHAT)?;
    let req_damage_type = struct_byte(vm, &restrictions, "DamageType", WHAT)?;
    let req_crit = struct_bool(vm, &restrictions, "bCriticalHit", WHAT)?;
    let req_not_crit = struct_bool(vm, &restrictions, "bNotCriticalHit", WHAT)?;
    let req_hit_region = struct_name(vm, &restrictions, "HitRegionName", WHAT)?;
    let req_not_hit_region = struct_bool(vm, &restrictions, "bNotHitRegion", WHAT)?;
    let req_mission_weapon = struct_bool(vm, &restrictions, "bMissionWeapon", WHAT)?;

    // Clause 1: DamageCauserType (skipped if 0).
    if req_causer_type != damage_causer_type::UNKNOWN {
        let actual = classify_damage_causer(vm, &event.damage_type_class, event.damage_causer)?;
        if actual != req_causer_type {
            return Ok(false);
        }
    }

    // Clause 2: DamageType (element byte; skipped if 0).
    if req_damage_type != 0 {
        let actual_dt = match event.damage_type_def {
            Some(dtd) if class_is(vm, dtd, WILLOW_DAMAGE_TYPE_DEF_CLASS)? => {
                resident(vm, dtd, WHAT, RECORD)?;
                scalar_byte(vm, dtd, "DamageType", WHAT)?
            }
            _ => 0,
        };
        if actual_dt != req_damage_type {
            return Ok(false);
        }
    }

    // Clause 3: Critical hit flags.
    if req_crit && !event.killed_by_critical {
        return Ok(false);
    }
    if req_not_crit && event.killed_by_critical {
        return Ok(false);
    }

    // Clause 4: HitRegionName and bNotHitRegion (skipped if None).
    if !is_none_name(&req_hit_region) {
        let region_name = lookup_hit_region_name(vm, event.killed_pawn, event.hit_info.as_ref(), WHAT)?;
        let matched = region_name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(&req_hit_region));
        if req_not_hit_region {
            if matched {
                return Ok(false);
            }
        } else if !matched {
            return Ok(false);
        }
    }

    // Clause 5: bMissionWeapon (skipped if false).
    if req_mission_weapon && !check_mission_weapon(vm, objective, event, WHAT)? {
        return Ok(false);
    }

    Ok(true)
}

/// Read-only, load-free hit region lookup on `killed_pawn` using `BodyClass.{HitRegionList, DefaultHitRegion}`
/// (section 2.3 clause 4, UNVERIFIED).
fn lookup_hit_region_name(
    vm: &Vm,
    killed_pawn: ObjRef,
    hit_info: Option<&Value>,
    what: &str,
) -> Result<Option<String>, VmError> {
    resident(vm, killed_pawn, what, RECORD)?;
    let Some(body) = optional_scalar_object(vm, killed_pawn, "BodyClass", what)? else {
        return Ok(None);
    };
    resident(vm, body, what, RECORD)?;

    let bone = match hit_info {
        None | Some(Value::None) => String::new(),
        Some(info) if info.as_struct().is_some() => struct_name(vm, info, "BoneName", what)?,
        Some(other) => {
            return Err(script_err(
                what,
                format!("HitInfo holds {}, expected Struct or None", other.kind_name()),
            ));
        }
    };

    let mut found_region = None;
    if !is_none_name(&bone)
        && let Some(list) = optional_scalar_array(vm, body, "HitRegionList", what)?
    {
        for entry in list.iter() {
            let region = match entry {
                Value::Object(Some(region)) => *region,
                Value::Object(None) => continue,
                other => {
                    return Err(script_err(
                        what,
                        format!("HitRegionList element holds {}, expected Object", other.kind_name()),
                    ));
                }
            };
            resident(vm, region, what, RECORD)?;
            let bones = scalar_array(vm, region, "RegionBoneNames", what)?;
            let mut matches_bone = false;
            for b in &bones {
                match b {
                    Value::Name(n) => {
                        if checked_name(vm, *n, what)?.eq_ignore_ascii_case(&bone) {
                            matches_bone = true;
                        }
                    }
                    other => {
                        return Err(script_err(
                            what,
                            format!("RegionBoneNames element holds {}, expected Name", other.kind_name()),
                        ));
                    }
                }
            }
            if matches_bone {
                found_region = Some(region);
                break;
            }
        }
    }
    if found_region.is_none()
        && let Some(default_region) = optional_scalar_object(vm, body, "DefaultHitRegion", what)?
    {
        resident(vm, default_region, what, RECORD)?;
        found_region = Some(default_region);
    }

    let Some(region) = found_region else {
        return Ok(None);
    };
    if let Some(region_name) = optional_scalar_name(vm, region, "HitRegionName", what)?
        && !is_none_name(&region_name)
    {
        return Ok(Some(region_name));
    }
    checked_name(vm, vm.space.heap.get(region)?.name, what).map(Some)
}

/// Read-only, load-free `WillowWeapon.GetFiringModeDefinition()` rule (barrel -> elemental -> weapon type).
fn weapon_firing_mode(vm: &Vm, weapon: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    resident(vm, weapon, what, RECORD)?;
    let def_data = scalar_struct(vm, weapon, "DefinitionData", what)?;
    for (part_field, mode_field) in [
        ("BarrelPartDefinition", "CustomFiringModeDefinition"),
        ("ElementalPartDefinition", "CustomFiringModeDefinition"),
        ("WeaponTypeDefinition", "DefaultFiringModeDefinition"),
    ] {
        let s = def_data
            .as_struct()
            .ok_or_else(|| script_err(what, "DefinitionData is not a Struct"))?;
        let has_field = vm
            .space
            .names
            .find(part_field)
            .and_then(|id| vm.space.classes.struct_layout(s.ty)?.field(id))
            .is_some();
        if !has_field {
            continue;
        }
        if let Some(part) = struct_object(vm, &def_data, part_field, what)? {
            resident(vm, part, what, RECORD)?;
            if let Some(mode) = optional_scalar_object(vm, part, mode_field, what)? {
                return Ok(Some(mode));
            }
        }
    }
    Ok(None)
}

/// Resolves a `WillowWeapon`'s firing-mode `ProjectileDefinition` read-only and load-free.
fn weapon_projectile_def(vm: &Vm, weapon: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(mode) = weapon_firing_mode(vm, weapon, what)? else {
        return Ok(None);
    };
    resident(vm, mode, what, RECORD)?;
    optional_scalar_object(vm, mode, "ProjectileDefinition", what)
}

/// Clause 5 (`bMissionWeapon`, section 2.3, UNVERIFIED): Cases A (`WillowWeapon`), B (`WillowProjectile` against
/// primary `Weapon` and fitted `OffHandWeapon`), and C (`BehaviorBase` outer `FiringModeDefinition`).
fn check_mission_weapon(vm: &Vm, objective: ObjRef, event: &KillEvent, what: &str) -> Result<bool, VmError> {
    let Some(causer) = event.damage_causer else {
        return Ok(false);
    };

    let resolved_weapon = if class_is(vm, causer, WILLOW_WEAPON_CLASS)? {
        // Case A: DamageCauser is directly a WillowWeapon.
        Some(causer)
    } else if class_is(vm, causer, WILLOW_PROJECTILE_CLASS)? {
        // Case B: DamageCauser is a WillowProjectile -> match Definition against Instigator's Weapon / OffHandWeapon.
        resident(vm, causer, what, RECORD)?;
        let Some(instigator) = optional_scalar_object(vm, causer, "Instigator", what)? else {
            return Ok(false);
        };
        let Some(proj_def) = optional_scalar_object(vm, causer, "Definition", what)? else {
            return Ok(false);
        };
        resident(vm, instigator, what, RECORD)?;
        let mut matched = None;
        // Primary `Weapon`, then fitted `OffHandWeapon` (section 2.3, UNVERIFIED (fitted)).
        for slot in ["Weapon", "OffHandWeapon"] {
            if let Some(w) = optional_scalar_object(vm, instigator, slot, what)?
                && class_is(vm, w, WILLOW_WEAPON_CLASS)?
                && weapon_projectile_def(vm, w, what)? == Some(proj_def)
            {
                matched = Some(w);
                break;
            }
        }
        matched
    } else if class_is(vm, causer, BEHAVIOR_BASE_CLASS)? {
        // Case C: BehaviorBase whose Outer is a FiringModeDefinition matching an equipped weapon of InstigatedBy.Pawn.
        // Returns true immediately on match without the balance check (section 2.3, UNVERIFIED).
        let Some(outer) = vm.space.heap.get(causer)?.outer else {
            return Ok(false);
        };
        if !class_is(vm, outer, FIRING_MODE_DEF_CLASS)? {
            return Ok(false);
        }
        let Some(ctrl) = event.instigated_by else {
            return Ok(false);
        };
        resident(vm, ctrl, what, RECORD)?;
        let Some(pawn) = optional_scalar_object(vm, ctrl, "Pawn", what)? else {
            return Ok(false);
        };
        resident(vm, pawn, what, RECORD)?;
        for slot in ["Weapon", "OffHandWeapon"] {
            if let Some(w) = optional_scalar_object(vm, pawn, slot, what)?
                && class_is(vm, w, WILLOW_WEAPON_CLASS)?
                && weapon_firing_mode(vm, w, what)? == Some(outer)
            {
                return Ok(true);
            }
        }
        return Ok(false);
    } else {
        None
    };

    let Some(weapon) = resolved_weapon else {
        return Ok(false);
    };
    // Balance-definition check (Cases A and B): DefinitionData.BalanceDefinition cast to MissionWeaponBalanceDefinition
    // must have MissionObjective == objective.
    resident(vm, weapon, what, RECORD)?;
    let def_data = scalar_struct(vm, weapon, "DefinitionData", what)?;
    let Some(balance) = struct_object(vm, &def_data, "BalanceDefinition", what)? else {
        return Ok(false);
    };
    if !class_is(vm, balance, MISSION_WEAPON_BALANCE_CLASS)? {
        return Ok(false);
    }
    resident(vm, balance, what, RECORD)?;
    let mission_obj = scalar_object(vm, balance, "MissionObjective", what)?;
    Ok(mission_obj == Some(objective))
}

// ---------------------------------------------------------------------------------------------------------------
// NotifyPawnDied preflight & planning (section 2.2 / 2.3 / 4.1(5), UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Entry preflight for `MissionTracker.NotifyPawnDied` (section 2.2 / 4.1(5), UNVERIFIED): checks tracker and dead
/// pawn residency, refuses non-empty `DefendMissions` (`NotPorted`), and checks the dead pawn's direct
/// `MissionObjectiveToUpdateOnDeath` (including `CanUpdateObjective` and `KillRestrictions`). Read-only and load-free.
pub(crate) fn preflight_pawn_died_entry(
    vm: &Vm,
    tracker_obj: ObjRef,
    can_update_death_objective: impl Fn(ObjRef) -> Result<Option<String>, VmError>,
    event: &KillEvent,
) -> Result<Option<String>, VmError> {
    const WHAT: &str = "MissionTracker.NotifyPawnDied";
    resident(vm, tracker_obj, WHAT, RECORD)?;
    resident(vm, event.killed_pawn, WHAT, RECORD)?;

    // Step 1 (NotifyActorDied): defend entries stay NotPorted before any mutation unless opted into Off fallback.
    if let Some(defends) = optional_scalar_array(vm, tracker_obj, "DefendMissions", WHAT)?
        && !defends.is_empty()
    {
        if vm.parity == ParityMode::Off && vm.service::<KillCreditFallbackOff>().is_some() {
            record_kill_credit_fallback(
                vm,
                format!("DefendMissions (len={}) skipped during NotifyPawnDied preflight", defends.len()),
            );
        } else {
            return Err(NotYet::not_ported("MissionTracker.NotifyPawnDied: defend entries", RECORD).into());
        }
    }

    // Step 2: dead pawn's own MissionObjectiveToUpdateOnDeath (pre-checks CanUpdateObjective).
    if let Some(death_obj) = optional_scalar_object(vm, event.killed_pawn, "MissionObjectiveToUpdateOnDeath", WHAT)?
        && let Some(path) = can_update_death_objective(death_obj)?
        && passes_kill_restrictions(vm, death_obj, event)?
    {
        return Ok(Some(path));
    }

    Ok(None)
}

/// Reads `KilledPawn.Controller.CharacterClass.KilledStatID` for `NotifyPawnDied` Pass 3A (section 2.2, UNVERIFIED).
/// Read-only and load-free; returns `Ok(None)` when absent, non-`WillowCharacterClassDefinition`, or `None` name.
pub(crate) fn killed_stat_id_for_pawn(vm: &Vm, killed_pawn: ObjRef) -> Result<Option<String>, VmError> {
    const WHAT: &str = "MissionTracker.NotifyPawnDied";
    resident(vm, killed_pawn, WHAT, RECORD)?;
    let Some(ctrl) = optional_scalar_object(vm, killed_pawn, "Controller", WHAT)? else {
        return Ok(None);
    };
    resident(vm, ctrl, WHAT, RECORD)?;
    let Some(char_cls) = optional_scalar_object(vm, ctrl, "CharacterClass", WHAT)? else {
        return Ok(None);
    };
    if !class_is(vm, char_cls, CHARACTER_CLASS_DEF)? {
        return Ok(None);
    }
    resident(vm, char_cls, WHAT, RECORD)?;
    let stat_id = scalar_name(vm, char_cls, "KilledStatID", WHAT)?;
    if is_none_name(&stat_id) {
        return Ok(None);
    }
    Ok(Some(stat_id))
}

/// Reads `KilledPawn.Allegiance.AllegianceKilledStat` for `NotifyPawnDied` Pass 3B (section 2.2, UNVERIFIED).
/// Read-only and load-free; returns `Ok(None)` when absent or `None` name.
pub(crate) fn allegiance_stat_id_for_pawn(vm: &Vm, killed_pawn: ObjRef) -> Result<Option<String>, VmError> {
    const WHAT: &str = "MissionTracker.NotifyPawnDied";
    resident(vm, killed_pawn, WHAT, RECORD)?;
    let Some(allegiance) = optional_scalar_object(vm, killed_pawn, "Allegiance", WHAT)? else {
        return Ok(None);
    };
    resident(vm, allegiance, WHAT, RECORD)?;
    let stat_id = scalar_name(vm, allegiance, "AllegianceKilledStat", WHAT)?;
    if is_none_name(&stat_id) {
        return Ok(None);
    }
    Ok(Some(stat_id))
}

/// Plans all objective updates to enqueue for a static `KillStatMultimap` snapshot (used by unit tests; production
/// `MissionSystem::notify_pawn_died` invokes the staged pass helpers so later passes see set transitions from earlier
/// passes).
#[cfg(test)]
pub(crate) fn plan_pawn_died(
    vm: &Vm,
    tracker_obj: ObjRef,
    multimap: &KillStatMultimap,
    can_update_death_objective: impl Fn(ObjRef) -> Option<String>,
    event: &KillEvent,
) -> Result<Vec<String>, VmError> {
    let mut to_enqueue: Vec<String> = Vec::new();
    if let Some(path) = preflight_pawn_died_entry(vm, tracker_obj, |o| Ok(can_update_death_objective(o)), event)? {
        to_enqueue.push(path);
    }
    if let Some(stat_id) = killed_stat_id_for_pawn(vm, event.killed_pawn)? {
        for entry in multimap.snapshot(&stat_id) {
            if passes_kill_restrictions(vm, entry.object, event)? {
                to_enqueue.push(entry.path);
            }
        }
    }
    if let Some(stat_id) = allegiance_stat_id_for_pawn(vm, event.killed_pawn)? {
        for entry in multimap.snapshot(&stat_id) {
            if passes_kill_restrictions(vm, entry.object, event)? {
                to_enqueue.push(entry.path);
            }
        }
    }
    Ok(to_enqueue)
}

/// Checks `NextSet` chain residency and cycle-freedom for `ShouldGrantAlternateReward` (section 4.1(4), UNVERIFIED).
/// Returns the final `MissionObjectiveSetDefinition` `ObjRef` in the chain (or `None` when `InitialObjectiveSet` is
/// `None`). Read-only and load-free.
pub(crate) fn final_objective_set_readonly(vm: &Vm, mission: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    resident(vm, mission, what, RECORD)?;
    let Some(mut set_obj) = scalar_object(vm, mission, "InitialObjectiveSet", what)? else {
        return Ok(None);
    };
    let mut visited: DetSet<ObjRef> = DetSet::new();
    loop {
        resident(vm, set_obj, what, RECORD)?;
        if !visited.insert(set_obj) {
            return Err(script_err(what, "cyclic NextSet chain in MissionDefinition"));
        }
        match optional_scalar_object(vm, set_obj, "NextSet", what)? {
            Some(next) => set_obj = next,
            None => return Ok(Some(set_obj)),
        }
    }
}

#[cfg(test)]
#[path = "kill_credit_tests.rs"]
mod tests;
