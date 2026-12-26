//! Owner: lane IMPL-UPDATEAMMOCOUNTS. Link 6's take after affordability, the natives of `ow-inventory`'s side, in
//! `ParityMode::Off`: `WillowPlayerController.UpdateAmmoCounts`, `WillowPickup.GetSaveRotation`,
//! `WillowInventory.IsDLCRequirementMet`, `WillowWeapon.GetResourcePoolContext` and
//! `AttributeExpression.EvaluateExpressions`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md` sections 3.1, 3.2, 3.6,
//! 3.8 and 4.2 alone (lane ANALYST-UPDATEAMMOCOUNTS, #785, landed at 0195ce94) and
//! `docs/verification/NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md` section 1 (decision 2026-12-05-99); this
//! lane did not read the executable. **Every rule is UNVERIFIED in the running game.** Reference binds nothing (the
//! stub policy answers).
//!
//! **`UpdateAmmoCounts(bSilent)`** (3.1; gaps 1.1). The preflight writes and loads nothing:
//! - no world globals object: nothing;
//! - the globals definition resident (`globals::globals_definition_resident`'s refusals);
//! - the eight definition fields declared as scalar objects on its class, and the eight caches as scalar floats on the
//!   controller's (verified writable before any lookup), else `VmError::Script`;
//! - each set definition resident, else [`AMMO_NOT_LOADED`] (`NotPorted`, host residency: zero lazy loads in native);
//! - all eight lookups' own pre-write refusals checked against the state before the call (the hub's correction on
//!   #785), through `pools::controller_pool_preflight` (review r1 of #789), which mirrors `pools::controller_pool`: a
//!   controller whose pawn is a vehicle and whose existing manager holds no pool for that definition is
//!   [`VEHICLE_POOL`]; one whose manager already holds the pool is not refused; with an existing manager,
//!   a missing pool-map service is its `LayerAbsent`. A later lookup's refusal (a pool definition's load, a creation)
//!   comes after a write and carries the prefix.
//!
//! The commit, in [`AMMO`]'s order, per set definition: the controller's pool through
//! `pools::controller_pool(.., create = true)` (the lookup with creation, NATIVE_COMBAT_GROUNDWORK.md 1.5: a missing
//! pool is made); its `CurrentValue` through the resolved handle, else 0; when it differs from the cache, the script
//! event `ScriptAnnounceAmmoGain(kind, gain)` when it is larger and `bSilent` is false (gain = (value − cache)
//! truncated to an int), then the cache := the value. A refusal after the first write (a creation, a cache, the event)
//! is marked "stopped after partial writes" (#518's counters).
//!
//! **`GetSaveRotation()`**, by NATIVE_PICKUP_SAVE_ROTATION.md section 5 (the hub's correction on #785, which replaces
//! #785's section 3.2), reads only: `Physics` compared with `PHYS_RigidBody`, the value found in the declared
//! `EPhysics` enum by name; not rigid body: the actor's `Rotation`; a None `CollisionComponent`: the actor's
//! `Rotation`; rigid body with a `CollisionComponent`: [`BODY_POSE`] (`LayerAbsent`, the physics layer), the note's
//! default. **The hub's at-rest ruling** (on #785, extending #574): in a world whose set-up turned on
//! [`AtRestBodyPose`] (the slice's pickup world, as `PhysXLevel` is a harness setting), that case answers the actor's
//! `Rotation`, with the stand-in line [`AT_REST_LINE`], UNVERIFIED. Every other world, Reference included, keeps the
//! `LayerAbsent`. Malformed `Physics`, `CollisionComponent` or `Rotation`: `VmError::Script`.
//!
//! **`IsDLCRequirementMet(Other)`** (3.6; gaps 1.2–1.3), complete 15-class `Engine.WillowInventory` census:
//! - base group (`Engine.WillowInventory`, `Engine.Weapon`, plus synthetic `WillowGame.WillowInventory`): returns
//!   **true** unconditionally without reading `DefinitionData`;
//! - `WillowWeapon` family (4 classes) and `WillowItem` family (9 classes): reads `DefinitionData.BalanceDefinition`
//!   (scalar struct and scalar object, else `VmError::Script`). None `BalanceDefinition` or None `DlcItemSet`: true.
//!   An unloaded/failed `BalanceDefinition` or `DlcItemSet` is `NotPorted` (zero lazy loads). When `DlcItemSet` is
//!   non-None and resident: declare-checks scalar `PackageDef` (object) and `LicenseMask` (int); None `PackageDef` or
//!   zero `LicenseMask` returns **false** immediately (`IsContentInstalled` guarantees false without a DLC manager);
//!   otherwise returns typed `LayerAbsent` ([`DLC_ENTITLEMENT_LAYER`]);
//! - any synthetic native class outside the 15-class census is [`OTHER_INVENTORY`] (`NotPorted`). Reads only.
//!
//! **`GetResourcePoolContext()`** (3.8): the weapon's `Instigator`'s `Controller`, else that `Instigator`'s
//! `DrivenVehicle`'s `Controller`; no `Instigator`: None. Each field declared as an object, else `VmError::Script`.
//!
//! **`EvaluateExpressions(Mode, ContextSource, Expressions, OptionalOverrideContextSource)`** (4.2): `ow-attr`'s rule
//! (NATIVE_ATTRIBUTES.md section 11): mode 0 And, 1 Or, an empty list true. A mode outside 0..=1 is `VmError::Script`.

use std::rc::Rc;

use ow_attr::api::{EvalCx, ExprMode};
use ow_core::NotYet;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::equip::{bad, field, object_of, read};

/// The record of the rules.
pub const RECORD: &str = "NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md";
/// The gaps record closing the remaining `NotRead` stops in this module.
pub const RECORD_GAPS: &str = "NATIVE_INVENTORY_PICKUP_TAKE_AND_HUD_HARNESS_GAPS.md";
/// The native keys.
pub const UPDATE_AMMO_COUNTS: &str = "WillowPlayerController.UpdateAmmoCounts(bool)";
pub const GET_SAVE_ROTATION: &str = "WillowPickup.GetSaveRotation()";
pub const IS_DLC_REQUIREMENT_MET: &str = "WillowInventory.IsDLCRequirementMet(object)";
pub const GET_RESOURCE_POOL_CONTEXT: &str = "WillowWeapon.GetResourcePoolContext()";
pub const EVALUATE_EXPRESSIONS: &str = "AttributeExpression.EvaluateExpressions(byte,object,array,object)";
/// The refusals.
pub const AMMO_NOT_LOADED: &str = "UpdateAmmoCounts: an ammo definition the store has not loaded (a load is a write)";
pub const DLC_ITEM_SET: &str = "IsDLCRequirementMet: the DLC item set's own check";
pub const DLC_ENTITLEMENT_LAYER: &str = "downloadable content entitlement manager";
pub const BALANCE_NOT_LOADED: &str = "IsDLCRequirementMet: a balance definition the store has not loaded (a load is a write)";
pub const DLC_SET_NOT_LOADED: &str = "IsDLCRequirementMet: a DLC item set definition the store has not loaded (a load is a write)";
pub const OTHER_INVENTORY: &str = "IsDLCRequirementMet: the DLC check of";
pub const VEHICLE_POOL: &str = ow_world::pools::VEHICLE_POOL_LOOKUP;
pub const BODY_POSE: &str = "WillowPickup.GetSaveRotation: a rigid-body pickup's body pose";
pub const PHYSICS_LAYER: &str = "a physics layer (rigid bodies)";

/// Base inventory native classes whose `IsDLCRequirementMet` returns true unconditionally (gaps 1.2).
/// Includes the synthetic `WillowGame.WillowInventory` path used by older fixtures.
const DLC_BASE_CLASSES: [&str; 3] = [
    "Engine.WillowInventory",
    "Engine.Weapon",
    "WillowGame.WillowInventory",
];

/// `WillowWeapon` and `WillowItem` native families sharing the `DefinitionData.BalanceDefinition.DlcItemSet` rule (gaps 1.2).
const DLC_BALANCE_CLASSES: [&str; 13] = [
    "WillowGame.WillowWeapon",
    "WillowGame.WillowBuzzaxeWeapon",
    "WillowGame.WillowTurretWeapon",
    "WillowGame.WillowVehicleWeapon",
    "WillowGame.WillowItem",
    "WillowGame.WillowEquipAbleItem",
    "WillowGame.WillowArtifact",
    "WillowGame.WillowClassMod",
    "WillowGame.WillowGrenadeMod",
    "WillowGame.WillowShield",
    "WillowGame.WillowUsableItem",
    "WillowGame.WillowMissionItem",
    "WillowGame.WillowUsableCustomizationItem",
];
/// The eight ammo kinds, in the native's order: (the definition field on `GlobalsDefinition`, the cache field on
/// `WillowPlayerController`, the event's kind).
pub const AMMO: [(&str, &str, i32); 8] = [
    ("AmmoDefinition_RepeaterPistol", "LastKnownAmmoCount_RepeaterPistol", 3),
    ("AmmoDefinition_RevolverPistol", "LastKnownAmmoCount_RevolverPistol", 2),
    ("AmmoDefinition_SMG", "LastKnownAmmoCount_SMG", 1),
    ("AmmoDefinition_Shotgun", "LastKnownAmmoCount_Shotgun", 4),
    ("AmmoDefinition_CombatRifle", "LastKnownAmmoCount_CombatRifle", 0),
    ("AmmoDefinition_SniperRifle", "LastKnownAmmoCount_SniperRifle", 5),
    ("AmmoDefinition_RocketLauncher", "LastKnownAmmoCount_RocketLauncher", 6),
    ("GrenadeAmmoDefinition", "LastKnownAmmoCount_Grenades", 7),
];

/// Whether `o` is an unloaded/failed definition handle, a slotless stand-in whose class has slots, or a short
/// `Origin::Resource` stand-in. Non-empty truncated `Origin::Runtime` objects are not marked unloaded so
/// `HeapError::SlotMissing` propagates.
fn unloaded(vm: &Vm, o: ObjRef) -> bool {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return true;
    }
    let Ok(x) = vm.space.heap.get(o) else {
        return false;
    };
    let Some(layout) = vm.space.classes.get_layout(x.class) else {
        return false;
    };
    let slotless = x.slots.is_empty() && layout.slot_count() > 0;
    let short_resource =
        matches!(x.origin, ow_object::heap::Origin::Resource { .. }) && x.slots.len() < layout.slot_count() as usize;
    slotless || short_resource
}

/// `name` on `o`'s class declared as a scalar (`array_dim == 1`) of `want`, else a data error.
fn declared(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    want: fn(&PropKind) -> bool,
    kind: &str,
    what: &str,
) -> Result<(ow_object::ids::PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| {
        bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o)))
    })?;
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(bad(what, format!("{name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} is declared as a fixed array [{}], not a scalar {kind}", decl.array_dim)));
    }
    if !want(&decl.kind) {
        return Err(bad(what, format!("{name} is declared as {}, not {kind}", decl.kind.kind_name())));
    }
    Ok((p, decl.kind.clone()))
}

fn require_not_skipped(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(());
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn object_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    declared(vm, o, name, |k| matches!(k, PropKind::Object { .. }), "an object", what)?;
    require_not_skipped(vm, o, name, what)?;
    match read(vm, o, name)? {
        Some(v) => object_of(&v, what),
        None => Ok(None),
    }
}

fn int_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    declared(vm, o, name, |k| matches!(k, PropKind::Int), "an int", what)?;
    require_not_skipped(vm, o, name, what)?;
    match read(vm, o, name)? {
        Some(Value::Int(i)) => Ok(i),
        other => Err(bad(what, format!("{name} holds {other:?}, not an int"))),
    }
}

fn float_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    require_not_skipped(vm, o, name, what)?;
    match read(vm, o, name)? {
        Some(Value::Float(x)) => Ok(x),
        other => Err(bad(what, format!("{name} holds {other:?}, not a float"))),
    }
}

/// `UpdateAmmoCounts(bSilent)` (module documentation).
fn update_ammo_counts(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let controller = c.this.ok_or_else(|| bad(AMMO_WHAT, "called without a controller"))?;
    let silent = match c.arg(0)? {
        Value::Bool(b) => *b,
        other => return Err(bad(AMMO_WHAT, format!("bSilent holds {}, not a bool", other.kind_name()))),
    };
    // "No globals: nothing" (3.1). `world_globals`' only `LayerAbsent` is the world's missing globals object, so this
    // also covers a world whose globals were never set up (no `WorldQuery::set_globals`), not only a game without one.
    let globals = match crate::globals::world_globals(c.vm) {
        Ok(g) => g,
        Err(VmError::NotYet(n)) if matches!(n.missing, ow_core::Missing::LayerAbsent(_)) => return Ok(Value::None),
        Err(e) => return Err(e),
    };
    let definition = match crate::globals::globals_definition_resident(c.vm, globals, AMMO_WHAT) {
        Ok(d) => d,
        Err(VmError::NotYet(_)) if crate::pickup::fallback_enabled(c.vm) => return Ok(Value::None),
        Err(e) => return Err(e),
    };
    update_ammo(c.vm, controller, definition, silent, &mut pool_value)?;
    Ok(Value::None)
}

const AMMO_WHAT: &str = "WillowPlayerController.UpdateAmmoCounts";

/// The value of `controller`'s pool for `ammo` by the lookup with creation (module documentation): its `CurrentValue`
/// through the resolved handle, else 0 (`pools::controller_pool_value`, tested in `ow-world`'s pool tests).
fn pool_value(vm: &mut Vm, controller: ObjRef, ammo: ObjRef) -> Result<f32, VmError> {
    ow_world::pools::controller_pool_value(vm, controller, ammo, true)
}

/// The pool lookup [`update_ammo`] uses: (the controller, the ammo definition) to the value.
pub(crate) type PoolValue<'a> = dyn FnMut(&mut Vm, ObjRef, ObjRef) -> Result<f32, VmError> + 'a;

/// `UpdateAmmoCounts`' rule on `controller` with the globals definition `definition` (module documentation); the
/// pool lookup is `lookup` (the native passes the real one; the tests a toy).
pub(crate) fn update_ammo(
    vm: &mut Vm,
    controller: ObjRef,
    definition: ObjRef,
    silent: bool,
    lookup: &mut PoolValue<'_>,
) -> Result<(), VmError> {
    let counters = ow_world::pools::Counters::read(vm);
    let planned = ammo_plan(vm, controller, definition)?;
    ammo_commit(vm, controller, planned, silent, lookup, counters)
}

/// [`update_ammo`]'s preflight (module documentation): reads only.
fn ammo_plan(vm: &Vm, controller: ObjRef, definition: ObjRef) -> Result<Vec<(ObjRef, &'static str, i32)>, VmError> {
    const WHAT: &str = AMMO_WHAT;
    let fallback = crate::pickup::fallback_enabled(vm);
    if unloaded(vm, controller) {
        if fallback {
            return Ok(Vec::new());
        }
        return Err(NotYet::not_ported("UpdateAmmoCounts: controller not loaded (a load is a write)", RECORD_GAPS).into());
    }
    if unloaded(vm, definition) {
        if fallback {
            return Ok(Vec::new());
        }
        return Err(NotYet::not_ported("UpdateAmmoCounts: globals definition not loaded (a load is a write)", RECORD_GAPS).into());
    }
    let mut planned: Vec<(ObjRef, &'static str, i32)> = Vec::new();
    for (def_field, cache, kind) in AMMO {
        let ammo = match object_field(vm, definition, def_field, WHAT) {
            Ok(a) => a,
            Err(VmError::NotYet(_)) if fallback => continue,
            Err(e) => return Err(e),
        };
        let (cache_prop, _) = declared(vm, controller, cache, |k| matches!(k, PropKind::Float), "a float", WHAT)?;
        if let Err(e) = float_field(vm, controller, cache, WHAT) {
            if fallback && matches!(e, VmError::NotYet(_)) {
                continue;
            }
            return Err(e);
        }
        vm.space.heap.check_write_in(&vm.space.classes, controller, PropAddr::scalar(cache_prop), &[], &Value::Float(0.0))?;
        if let Some(a) = ammo {
            if unloaded(vm, a) {
                if fallback {
                    continue;
                }
                return Err(NotYet::not_ported(AMMO_NOT_LOADED, RECORD_GAPS).into());
            }
            planned.push((a, cache, kind));
        }
    }
    // The lookups' own pre-write refusals, each against the state before the call (review r1 of #789).
    if fallback {
        planned.retain(|(ammo, _, _)| {
            !matches!(ow_world::pools::controller_pool_preflight(vm, controller, Some(*ammo)), Err(VmError::NotYet(_)))
        });
    } else {
        for (ammo, _, _) in &planned {
            ow_world::pools::controller_pool_preflight(vm, controller, Some(*ammo))?;
        }
    }
    Ok(planned)
}

/// [`update_ammo`]'s commit, after its preflight ([`ammo_plan`]).
fn ammo_commit(
    vm: &mut Vm,
    controller: ObjRef,
    planned: Vec<(ObjRef, &'static str, i32)>,
    silent: bool,
    lookup: &mut PoolValue<'_>,
    counters: ow_world::pools::Counters,
) -> Result<(), VmError> {
    const WHAT: &str = AMMO_WHAT;
    let fallback = crate::pickup::fallback_enabled(vm);
    let mark = |vm: &Vm, e: VmError| ow_world::pools::after_counted_writes(vm, counters, e);
    for (ammo, cache, kind) in planned {
        let value = match lookup(vm, controller, ammo) {
            Ok(v) => v,
            Err(VmError::NotYet(_)) if fallback => continue,
            Err(e) => return Err(mark(vm, e)),
        };
        let old = float_field(vm, controller, cache, WHAT).map_err(|e| mark(vm, e))?;
        if fallback && (!value.is_finite() || !old.is_finite()) {
            continue;
        }
        if value == old {
            continue;
        }
        if value > old && !silent {
            // Truncated toward zero, as the note gives it (an f32 cast saturates at the int range).
            let gain = (value - old) as i32;
            ow_world::actors::send_event(vm, controller, "ScriptAnnounceAmmoGain", vec![Value::Int(kind), Value::Int(gain)])
                .map_err(|e| mark(vm, e))?;
        }
        ow_world::world::component_setters::write(vm, controller, cache, Value::Float(value), WHAT)
            .map_err(|e| mark(vm, e))?;
    }
    Ok(())
}

/// `GetSaveRotation()` (module documentation). Reads only.
fn get_save_rotation(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPickup.GetSaveRotation";
    let pickup = c.this.ok_or_else(|| bad(WHAT, "called without a pickup"))?;
    let vm: &Vm = c.vm;
    if unloaded(vm, pickup) {
        return Err(NotYet::not_ported("WillowPickup.GetSaveRotation: pickup not loaded (a load is a write)", RECORD_GAPS).into());
    }
    declared(vm, pickup, "Rotation", |k| matches!(k, PropKind::Struct(_)), "a struct", WHAT)?;
    require_not_skipped(vm, pickup, "Rotation", WHAT)?;
    let rotation = read(vm, pickup, "Rotation")?.ok_or_else(|| bad(WHAT, "the pickup holds no Rotation"))?;
    let rigid = enum_value(vm, pickup, "Physics", "PHYS_RigidBody", WHAT)?;
    require_not_skipped(vm, pickup, "Physics", WHAT)?;
    let physics = match read(vm, pickup, "Physics")? {
        Some(Value::Byte(b)) => b,
        other => return Err(bad(WHAT, format!("Physics holds {other:?}, not a byte"))),
    };
    if physics != rigid || object_field(vm, pickup, "CollisionComponent", WHAT)?.is_none() {
        return Ok(rotation);
    }
    if vm.service::<AtRestBodyPose>().is_some() || crate::pickup::fallback_enabled(vm) {
        c.vm.log.push(AT_REST_LINE.to_string());
        return Ok(rotation);
    }
    Err(NotYet::layer_absent(BODY_POSE, PHYSICS_LAYER, RECORD_SAVE_ROTATION).into())
}

/// GetSaveRotation's record.
pub const RECORD_SAVE_ROTATION: &str = "NATIVE_PICKUP_SAVE_ROTATION.md";

/// The harness setting of the hub's at-rest ruling for `GetSaveRotation` (a VM service; its presence turns it on).
#[derive(Debug, Clone, Copy, Default)]
pub struct AtRestBodyPose;

/// The stand-in line `GetSaveRotation` logs under the ruling.
pub const AT_REST_LINE: &str = "harness input: GetSaveRotation: a rigid-body pickup at rest, its body pose taken as \
     the actor's Rotation (hub ruling; UNVERIFIED)";

/// Turns the at-rest ruling on for `vm`'s world (world set-up; Off only, else a registration refusal). Turning it on
/// twice is a registration refusal too.
pub fn enable_at_rest_body_pose(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Err(VmError::Registration {
            key: "AtRestBodyPose".to_string(),
            reason: "the at-rest ruling is an Off harness setting; Reference keeps the LayerAbsent",
        });
    }
    vm.add_service(AtRestBodyPose).map(|_| ())
}

/// The value of enum value `name` in the scalar enum `field` of `o`'s class declares, by name (a lookup only), else a
/// data error.
fn enum_value(vm: &Vm, o: ObjRef, field: &str, name: &str, what: &str) -> Result<u8, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let missing = || bad(what, format!("{field} declares no enum with {name}"));
    let p = vm.space.prop(class, field).ok_or_else(missing)?;
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(missing());
    };
    if decl.array_dim != 1 {
        return Err(missing());
    }
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return Err(missing());
    };
    let layout = vm.space.classes.enum_layout(e).ok_or_else(missing)?;
    let i = layout.values().iter().position(|v| vm.space.names.text(*v) == name).ok_or_else(missing)?;
    u8::try_from(i).map_err(|_| missing())
}

/// `IsDLCRequirementMet(Other)` (module documentation). Reads only.
fn is_dlc_requirement_met(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowInventory.IsDLCRequirementMet";
    let fallback = crate::pickup::fallback_enabled(c.vm);
    let item = c.this.ok_or_else(|| bad(WHAT, "called without an item"))?;
    let vm: &Vm = c.vm;
    let class = vm.space.heap.get(item)?.class;
    let native = ow_world::world::render_hooks::first_native(vm, class);
    if native.as_deref().is_some_and(|n| DLC_BASE_CLASSES.iter().any(|c| n.eq_ignore_ascii_case(c))) {
        return Ok(Value::Bool(true));
    }
    if !native.as_deref().is_some_and(|n| DLC_BALANCE_CLASSES.iter().any(|c| n.eq_ignore_ascii_case(c))) {
        if fallback {
            // UNVERIFIED Off-mode First-Hour fallback: unmapped inventory class reports DLC requirement unmet.
            return Ok(Value::Bool(false));
        }
        let named = native.unwrap_or_else(|| ow_attr::eval::class_path(&vm.space, item));
        return Err(NotYet::not_ported(format!("{OTHER_INVENTORY} {named}"), RECORD_GAPS).into());
    }
    if unloaded(vm, item) {
        if fallback {
            return Ok(Value::Bool(false));
        }
        return Err(NotYet::not_ported("IsDLCRequirementMet: receiver not loaded (a load is a write)", RECORD_GAPS).into());
    }
    if c.arg_count() > 0 {
        let _ = object_of(c.arg(0)?, WHAT)?;
    }
    let (_, data_kind) = declared(vm, item, "DefinitionData", |k| matches!(k, PropKind::Struct(_)), "a struct", WHAT)?;
    let PropKind::Struct(ty) = data_kind else {
        return Err(bad(WHAT, format!("DefinitionData is declared as {}, not a struct", data_kind.kind_name())));
    };
    let Some(layout) = vm.space.classes.struct_layout(ty) else {
        return Err(bad(WHAT, "DefinitionData struct layout is undefined"));
    };
    let member = vm.space.names.find("BalanceDefinition").and_then(|n| layout.field(n));
    if !matches!(member, Some((_, d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. })) {
        return Err(bad(WHAT, "DefinitionData declares no scalar BalanceDefinition object"));
    }
    if let Err(e) = require_not_skipped(vm, item, "DefinitionData", WHAT) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(Value::Bool(false));
        }
        return Err(e);
    }
    let data = read(vm, item, "DefinitionData")?.ok_or_else(|| bad(WHAT, "the inventory item holds no DefinitionData"))?;
    let Some(balance) = object_of(&field(vm, &data, "BalanceDefinition")?, WHAT)? else {
        return Ok(Value::Bool(true));
    };
    if unloaded(vm, balance) {
        if fallback {
            return Ok(Value::Bool(false));
        }
        return Err(NotYet::not_ported(BALANCE_NOT_LOADED, RECORD_GAPS).into());
    }
    let Some(dlc_item_set) = (match object_field(vm, balance, "DlcItemSet", WHAT) {
        Ok(x) => x,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Bool(false)),
        Err(e) => return Err(e),
    }) else {
        return Ok(Value::Bool(true));
    };
    if unloaded(vm, dlc_item_set) {
        if fallback {
            return Ok(Value::Bool(false));
        }
        return Err(NotYet::not_ported(DLC_SET_NOT_LOADED, RECORD_GAPS).into());
    }
    let package_def = match object_field(vm, dlc_item_set, "PackageDef", WHAT) {
        Ok(x) => x,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Bool(false)),
        Err(e) => return Err(e),
    };
    let license_mask = match int_field(vm, dlc_item_set, "LicenseMask", WHAT) {
        Ok(x) => x,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Bool(false)),
        Err(e) => return Err(e),
    };
    if package_def.is_none() || license_mask == 0 || fallback {
        return Ok(Value::Bool(false));
    }
    Err(NotYet::layer_absent(DLC_ITEM_SET, DLC_ENTITLEMENT_LAYER, RECORD_GAPS).into())
}

/// `GetResourcePoolContext()` (module documentation). Reads only.
fn get_resource_pool_context(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowWeapon.GetResourcePoolContext";
    let fallback = crate::pickup::fallback_enabled(c.vm);
    let weapon = c.this.ok_or_else(|| bad(WHAT, "called without a weapon"))?;
    let vm: &Vm = c.vm;
    if unloaded(vm, weapon) {
        if fallback {
            return Ok(Value::Object(None));
        }
        return Err(NotYet::not_ported("GetResourcePoolContext: weapon not loaded (a load is a write)", RECORD_GAPS).into());
    }
    let Some(instigator) = (match object_field(vm, weapon, "Instigator", WHAT) {
        Ok(x) => x,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Object(None)),
        Err(e) => return Err(e),
    }) else {
        return Ok(Value::Object(None));
    };
    if unloaded(vm, instigator) {
        if fallback {
            return Ok(Value::Object(None));
        }
        return Err(NotYet::not_ported("GetResourcePoolContext: instigator not loaded (a load is a write)", RECORD_GAPS).into());
    }
    if let Some(controller) = match object_field(vm, instigator, "Controller", WHAT) {
        Ok(x) => x,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Object(None)),
        Err(e) => return Err(e),
    } {
        return Ok(Value::Object(Some(controller)));
    }
    let Some(vehicle) = (match object_field(vm, instigator, "DrivenVehicle", WHAT) {
        Ok(x) => x,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Object(None)),
        Err(e) => return Err(e),
    }) else {
        return Ok(Value::Object(None));
    };
    if unloaded(vm, vehicle) {
        if fallback {
            return Ok(Value::Object(None));
        }
        return Err(NotYet::not_ported("GetResourcePoolContext: driven vehicle not loaded (a load is a write)", RECORD_GAPS).into());
    }
    match object_field(vm, vehicle, "Controller", WHAT) {
        Ok(x) => Ok(Value::Object(x)),
        Err(VmError::NotYet(_)) if fallback => Ok(Value::Object(None)),
        Err(e) => Err(e),
    }
}

/// `EvaluateExpressions(Mode, ContextSource, Expressions, OptionalOverrideContextSource)` (module documentation).
fn evaluate_expressions(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "AttributeExpression.EvaluateExpressions";
    let mode = match c.arg(0)? {
        Value::Byte(b) => ExprMode::from_raw(i64::from(*b)).ok_or_else(|| bad(WHAT, "Mode outside its enum"))?,
        other => return Err(bad(WHAT, format!("Mode holds {}, not a byte", other.kind_name()))),
    };
    let source = object_of(c.arg(1)?, WHAT)?;
    let rows = match c.arg(2)? {
        Value::Array(rows) => rows.clone(),
        other => return Err(bad(WHAT, format!("Expressions holds {}, not an array", other.kind_name()))),
    };
    let override_source = if c.arg_count() > 3 { object_of(c.arg(3)?, WHAT)? } else { None };
    Ok(Value::Bool(expressions(c.vm, mode, source, &rows, override_source)?))
}

/// `EvaluateExpressions`' rule over the script rows `rows` (module documentation).
pub(crate) fn expressions(
    vm: &mut Vm,
    mode: ExprMode,
    source: Option<ObjRef>,
    rows: &[Value],
    override_source: Option<ObjRef>,
) -> Result<bool, VmError> {
    const WHAT: &str = "AttributeExpression.EvaluateExpressions";
    let exprs = rows
        .iter()
        .map(|r| crate::equip::name_parts::expr_data_for(vm, r, WHAT))
        .collect::<Result<Vec<_>, _>>()?;
    let sys = vm.attrs.clone();
    Ok(sys.expressions_hold(&exprs, mode, source, override_source, &mut EvalCx::new(vm))?)
}

/// Binds the five keys in Off (the caller checks the mode). No pack bound them before (checked by grep; the
/// `UpdateAmmoCounts` `NotRead` of `pickup_cost` is replaced), so a duplicate is a registration error.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let natives: [(&str, NativeFn); 5] = [
        (UPDATE_AMMO_COUNTS, Rc::new(update_ammo_counts)),
        (GET_SAVE_ROTATION, Rc::new(get_save_rotation)),
        (IS_DLC_REQUIREMENT_MET, Rc::new(is_dlc_requirement_met)),
        (GET_RESOURCE_POOL_CONTEXT, Rc::new(get_resource_pool_context)),
        (EVALUATE_EXPRESSIONS, Rc::new(evaluate_expressions)),
    ];
    for (key, f) in natives {
        vm.register_native(key, f)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "pickup_take_tests.rs"]
mod tests;
