//! Owner: lane IMPL-LINK67-KEY (queue 0ah). Link 6's `key`, the pickup's cost: `WillowPlayerController`'s
//! `CanAffordToPickUpPickupable(Pickupable)` and `PayForPickupable(Pickupable)`. `UpdateAmmoCounts(bSilent)`, once a
//! `NotRead` here, is `crate::pickup_take`'s rule since lane IMPL-UPDATEAMMOCOUNTS. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_LINK67_KEY_AND_LOOK.md sections 2 and 4 alone (lane
//! ANALYST-LINK67-KEY-AND-LOOK, #772 with the hub's review fixes, on main c345fdb); this lane did not read the
//! executable. **Every rule is UNVERIFIED in the running game.** Off only; Reference binds nothing (the stub policy
//! answers).
//!
//! **`CanAffordToPickUpPickupable`** (section 2.4), a preflight that writes, loads and interns nothing:
//! 1. no pickupable: true;
//! 2. a pickupable the store has not loaded: [`PICKUPABLE_NOT_LOADED`] (`NotRead`);
//!
//!    (Each shared refusal text starts with the asking native's name, [`CAN_AFFORD_NAME`] or [`PAY_FOR_NAME`]:
//!    review of #774.)
//! 3. **the cost query, by fit (UNVERIFIED):** the pickupable's own `bCostsToPickUp` (bool), `CostsToPickUpType`
//!    (byte) and `CostsToPickUpAmount` (int), read by name. A class that declares any of them otherwise, or not at all,
//!    is [`COST_QUERY`] (`NotRead`): its own answer was not read;
//! 4. no cost: true;
//! 5. golden keys (type 3): [`GOLDEN_KEY_COUNT`] (`NotRead`);
//! 6. the controller's `PlayerReplicationInfo`: a handle the store has not loaded is [`INFO_NOT_LOADED`] (`NotRead`),
//!    before the class test; None, or not a `WillowPlayerReplicationInfo`, true; otherwise `amount <=
//!    GetCurrencyOnHand(type)`, asked through the VM (the bound native).
//!
//! **`PayForPickupable`** (section 2.2): steps 1 to 4 and step 6's not-loaded check and cast only, not step 5. Golden
//! keys raise the controller's `SpendGoldenKey` once per unit (an amount of 0 or less: none). Any other type, with the
//! cast replication info, calls `AddCurrencyOnHand(type, -amount)` last; a failed cast does nothing. Every refusal
//! of the checks comes before the first call. A raised `SpendGoldenKey` is a write, and so is whatever a handler does
//! before it refuses: an error of either call is marked "stopped after partial writes" when a key was raised before it
//! or #518's counters moved since the native was entered (reviews of #774, rounds 1 and 2; `pickup_rb`'s
//! `WriteCounters`). The note's `GetCurrencyOnHand` read whose answer is dropped is not made (it writes
//! nothing).
//!
//!
//! A method the VM resolves from a class whose code is not loaded is a named `NotRead` (a class load is a write).

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::ids::ObjRef;
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::equip::{bad, object_of, read};

/// The record of the rules.
pub const RECORD: &str = "NATIVE_LINK67_KEY_AND_LOOK.md";
/// The record of the closed pickup-cost and golden-key gaps (decision 2026-12-05-24, UNVERIFIED in game).
pub const RECORD_GAPS: &str = "NATIVE_INVENTORY_PICKUP_GAPS.md";
/// The native keys.
pub const CAN_AFFORD: &str = "WillowPlayerController.CanAffordToPickUpPickupable(interface)";
pub const PAY_FOR: &str = "WillowPlayerController.PayForPickupable(interface)";
/// The refusals.
/// The two natives' names, which start their shared refusals' texts (`"<name>: <text>"`).
pub const CAN_AFFORD_NAME: &str = "CanAffordToPickUpPickupable";
pub const PAY_FOR_NAME: &str = "PayForPickupable";
pub const PICKUPABLE_NOT_LOADED: &str = "a pickupable the store has not loaded (a load is a write)";
/// `"<name>: the cost query of <class>"`.
pub const COST_QUERY: &str = "the cost query of";
pub const GOLDEN_KEY_COUNT: &str = "CanAffordToPickUpPickupable: the controller's golden-key count";
pub const INFO_NOT_LOADED: &str = "a replication info the store has not loaded (a load is a write)";
/// The currency type of golden keys.
pub const GOLDEN_KEYS: u8 = 3;
/// The replication info class the cast asks for.
pub const REPLICATION_INFO: &str = "WillowGame.WillowPlayerReplicationInfo";
/// The pickupable classes whose `IPickupable` cost virtual was read (NATIVE_INVENTORY_PICKUP_GAPS.md section 3.1).
pub const DROPPED_PICKUP: &str = "Engine.DroppedPickup";
pub const WILLOW_PICKUP: &str = "WillowGame.WillowPickup";
pub const LOCAL_PLAYER: &str = "Engine.LocalPlayer";
/// The cooked `GetProfileSettings` function path whose body returns `CachedProfileSettings`
/// (NATIVE_INVENTORY_PICKUP_GAPS.md section 3.2-3.3, UNVERIFIED).
pub const GEARBOX_GET_PROFILE_SETTINGS: &str = "GearboxFramework.GearboxPlayerController.GetProfileSettings";

/// The pickupable's cost, as its fields hold it (by fit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cost {
    currency: u8,
    amount: i32,
}

fn unloaded(vm: &Vm, o: ObjRef) -> bool {
    ow_world::touch_trace::is_unloaded(vm, o) || vm.defs.is_failed(&vm.space, o)
}

/// Steps 1 to 4 for the native `name`: `Ok(None)` for no pickupable, exact `Engine.DroppedPickup` (whose `IPickupable`
/// cost virtual returns `false` unconditionally), or a `WillowPickup` with `bCostsToPickUp == false`
/// (NATIVE_INVENTORY_PICKUP_GAPS.md section 3.1, UNVERIFIED).
fn cost_of(vm: &Vm, pickupable: Option<ObjRef>, name: &str) -> Result<Option<Cost>, VmError> {
    let fallback = crate::pickup::fallback_enabled(vm);
    let Some(p) = pickupable else {
        return Ok(None);
    };
    if unloaded(vm, p) {
        if fallback {
            // UNVERIFIED Off-mode First-Hour fallback: unloaded pickupable treated as free.
            return Ok(None);
        }
        return Err(NotYet::not_read(format!("{name}: {PICKUPABLE_NOT_LOADED}"), RECORD).into());
    }
    let class = vm.space.heap.get(p)?.class;
    // Exact `Engine.DroppedPickup`: its `IPickupable` cost virtual returns `false` unconditionally (no cost).
    if vm.space.classes.by_path(DROPPED_PICKUP) == Some(class) {
        return Ok(None);
    }
    let is_willow = vm.space.classes.by_path(WILLOW_PICKUP).is_some_and(|w| vm.space.classes.is_child_of(class, w));
    if !is_willow {
        if fallback {
            return Ok(None);
        }
        let path = ow_attr::eval::class_path(&vm.space, p);
        return Err(NotYet::not_read(format!("{name}: {COST_QUERY} {path}"), RECORD).into());
    }
    let declared = |name: &str, ok: fn(&PropKind) -> bool| {
        vm.space.prop(class, name).and_then(|id| vm.space.classes.decl(id)).is_some_and(|d| ok(&d.kind))
    };
    let shaped = declared("bCostsToPickUp", |k| matches!(k, PropKind::Bool))
        && declared("CostsToPickUpType", |k| matches!(k, PropKind::Byte { .. }))
        && declared("CostsToPickUpAmount", |k| matches!(k, PropKind::Int));
    if !shaped {
        if fallback {
            return Ok(None);
        }
        let path = ow_attr::eval::class_path(&vm.space, p);
        return Err(NotYet::not_read(format!("{name}: {COST_QUERY} {path}"), RECORD).into());
    }
    let what = format!("WillowPlayerController.{name}");
    let what = what.as_str();
    if let Err(e) = crate::pickup::check_not_skipped(vm, p, "bCostsToPickUp", what, RECORD_GAPS) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(None);
        }
        return Err(e);
    }
    let costs = match read(vm, p, "bCostsToPickUp")? {
        Some(Value::Bool(b)) => b,
        other => return Err(bad(what, format!("bCostsToPickUp holds {other:?}"))),
    };
    if !costs {
        return Ok(None);
    }
    if let Err(e) = crate::pickup::check_not_skipped(vm, p, "CostsToPickUpType", what, RECORD_GAPS) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(None);
        }
        return Err(e);
    }
    let currency = match read(vm, p, "CostsToPickUpType")? {
        Some(Value::Byte(b)) => b,
        other => return Err(bad(what, format!("CostsToPickUpType holds {other:?}"))),
    };
    if let Err(e) = crate::pickup::check_not_skipped(vm, p, "CostsToPickUpAmount", what, RECORD_GAPS) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(None);
        }
        return Err(e);
    }
    let amount = match read(vm, p, "CostsToPickUpAmount")? {
        Some(Value::Int(i)) => i,
        other => return Err(bad(what, format!("CostsToPickUpAmount holds {other:?}"))),
    };
    Ok(Some(Cost { currency, amount }))
}

/// Step 6's not-loaded check and cast: the controller's `PlayerReplicationInfo` when it is a
/// `WillowPlayerReplicationInfo` (by the class table, nothing loaded), else `None`.
fn replication_info(vm: &Vm, controller: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let fallback = crate::pickup::fallback_enabled(vm);
    if let Err(e) = crate::pickup::check_not_skipped(vm, controller, "PlayerReplicationInfo", name, RECORD) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(None);
        }
        return Err(e);
    }
    let Some(info) = read(vm, controller, "PlayerReplicationInfo")?.map(|v| object_of(&v, "PlayerReplicationInfo")).transpose()?.flatten()
    else {
        return Ok(None);
    };
    if unloaded(vm, info) {
        if fallback {
            return Ok(None);
        }
        return Err(NotYet::not_read(format!("{name}: {INFO_NOT_LOADED}"), RECORD).into());
    }
    let class = vm.space.heap.get(info)?.class;
    let cast = vm.space.classes.by_path(REPLICATION_INFO).is_some_and(|w| vm.space.classes.is_child_of(class, w));
    Ok(cast.then_some(info))
}

/// `o`'s method `name`, resolved without a load: a class of the chain whose code is not loaded is a named `NotRead`;
/// no such method, a data error.
fn method(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<ow_object::ids::FuncId, VmError> {
    let (class, state) = {
        let x = vm.space.heap.get(o)?;
        (x.class, x.state)
    };
    match vm.find_loaded_method(class, name, state) {
        None => Err(NotYet::not_read(
            format!("{what}: {name} on {}, whose class code is not loaded (a class load is a write)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD,
        )
        .into()),
        Some(None) => Err(bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o)))),
        Some(Some(f)) => Ok(f),
    }
}

fn int_of(v: &Value, what: &str) -> Result<i64, VmError> {
    match v {
        Value::Int(i) => Ok(i64::from(*i)),
        Value::Byte(b) => Ok(i64::from(*b)),
        other => Err(bad(what, format!("GetCurrencyOnHand answered {}, not an int", other.kind_name()))),
    }
}

fn pickupable_arg(c: &NativeCall<'_>, what: &str) -> Result<Option<ObjRef>, VmError> {
    object_of(c.arg(0)?, what)
}

/// `PlayerController.IsLocalController` read-only check (`NATIVE_INVENTORY_PICKUP_GAPS.md` section 3.2-3.3,
/// UNVERIFIED): `true` if `WorldInfo.NetMode == 0` (`NM_Standalone`), otherwise `true` iff `Player`'s handle class
/// chain reaches `Engine.LocalPlayer` (no fields on `Player` are read).
fn is_local_controller(vm: &Vm, controller: ObjRef, what: &str) -> Result<bool, VmError> {
    if unloaded(vm, controller) {
        return Err(NotYet::not_read(
            format!("{CAN_AFFORD_NAME}: controller not loaded (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    crate::pickup::check_not_skipped(vm, controller, "WorldInfo", what, RECORD_GAPS)?;
    let info = match read(vm, controller, "WorldInfo")? {
        Some(v) => object_of(&v, "WorldInfo")?,
        None => return Err(bad(what, "the controller declares no WorldInfo")),
    };
    let Some(info) = info else {
        return Err(bad(what, "WorldInfo is None (IsLocalController dereferences WorldInfo)"));
    };
    if unloaded(vm, info) {
        return Err(NotYet::not_read(
            format!("{CAN_AFFORD_NAME}: WorldInfo not loaded (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    crate::pickup::check_not_skipped(vm, info, "NetMode", what, RECORD_GAPS)?;
    let net_mode = match read(vm, info, "NetMode")? {
        Some(Value::Byte(b)) => b,
        other => return Err(bad(what, format!("WorldInfo.NetMode holds {other:?}, not a byte"))),
    };
    if net_mode == 0 {
        return Ok(true);
    }
    crate::pickup::check_not_skipped(vm, controller, "Player", what, RECORD_GAPS)?;
    let Some(player) = read(vm, controller, "Player")?.map(|v| object_of(&v, "Player")).transpose()?.flatten() else {
        return Ok(false);
    };
    // No fields on `Player` are read; only its handle's class chain is tested (`NATIVE_INVENTORY_PICKUP_GAPS.md` §3.3).
    let pclass = vm.space.heap.get(player)?.class;
    Ok(vm.space.classes.by_path(LOCAL_PLAYER).is_some_and(|lp| vm.space.classes.is_child_of(pclass, lp)))
}

/// Golden-key affordability (`CurrencyType == 3`, `NATIVE_INVENTORY_PICKUP_GAPS.md` section 3.2-3.3, UNVERIFIED):
/// - non-local controller: compares `cost_amount <= RemoteNumGoldenKeysAvailable`;
/// - local controller: resolves `GetProfileSettings` without loading; when it is `GearboxPlayerController.GetProfileSettings`
///   and `CachedProfileSettings == None`, available keys is `0` (`cost_amount <= 0`). Otherwise retains
///   [`GOLDEN_KEY_COUNT`] (`NotRead`) until binary profile setting `162` (`WPS_GoldenKeysEarned`) is ported.
fn can_afford_golden_keys(vm: &Vm, controller: ObjRef, cost_amount: i32, what: &str) -> Result<bool, VmError> {
    if !is_local_controller(vm, controller, what)? {
        crate::pickup::check_not_skipped(vm, controller, "RemoteNumGoldenKeysAvailable", what, RECORD_GAPS)?;
        let available = match read(vm, controller, "RemoteNumGoldenKeysAvailable")? {
            Some(Value::Int(i)) => i,
            other => return Err(bad(what, format!("RemoteNumGoldenKeysAvailable holds {other:?}, not an int"))),
        };
        return Ok(cost_amount <= available);
    }
    let (class, state) = {
        let x = vm.space.heap.get(controller)?;
        (x.class, x.state)
    };
    let Some(found) = vm.find_loaded_method(class, "GetProfileSettings", state) else {
        return Err(NotYet::not_read(
            format!(
                "{what}: GetProfileSettings on {}, whose class code is not loaded (a class load is a write)",
                ow_attr::eval::class_path(&vm.space, controller)
            ),
            RECORD_GAPS,
        )
        .into());
    };
    let Some(f) = found else {
        return Err(NotYet::not_read(GOLDEN_KEY_COUNT, RECORD).into());
    };
    let is_gearbox = !vm.is_bound_unaudited(f)
        && vm
            .function(f)
            .is_some_and(|d| d.path.as_str().eq_ignore_ascii_case(GEARBOX_GET_PROFILE_SETTINGS));
    if !is_gearbox {
        return Err(NotYet::not_read(
            format!("{CAN_AFFORD_NAME}: GetProfileSettings override not read"),
            RECORD_GAPS,
        )
        .into());
    }
    crate::pickup::check_not_skipped(vm, controller, "CachedProfileSettings", what, RECORD_GAPS)?;
    let cached = match read(vm, controller, "CachedProfileSettings")? {
        Some(v) => object_of(&v, "CachedProfileSettings")?,
        None => return Err(bad(what, "the controller declares no CachedProfileSettings")),
    };
    if cached.is_none() {
        return Ok(cost_amount <= 0);
    }
    Err(NotYet::not_read(GOLDEN_KEY_COUNT, RECORD).into())
}

/// `CanAffordToPickUpPickupable(Pickupable)` (module documentation).
fn can_afford(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.CanAffordToPickUpPickupable";
    let fallback = crate::pickup::fallback_enabled(c.vm);
    let controller = c.this.ok_or_else(|| bad(WHAT, "called without a controller"))?;
    let pickupable = pickupable_arg(c, WHAT)?;
    let Some(cost) = cost_of(c.vm, pickupable, CAN_AFFORD_NAME)? else {
        return Ok(Value::Bool(true));
    };
    if cost.currency == GOLDEN_KEYS {
        return match can_afford_golden_keys(c.vm, controller, cost.amount, WHAT) {
            Ok(ok) => Ok(Value::Bool(ok)),
            // UNVERIFIED Off-mode First-Hour fallback: unavailable golden-key count answers 0 keys on hand.
            Err(VmError::NotYet(_)) if fallback => Ok(Value::Bool(cost.amount <= 0)),
            Err(e) => Err(e),
        };
    }
    let Some(info) = replication_info(c.vm, controller, CAN_AFFORD_NAME)? else {
        return Ok(Value::Bool(true));
    };
    let f = match method(c.vm, info, "GetCurrencyOnHand", WHAT) {
        Ok(f) => f,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Bool(cost.amount <= 0)),
        Err(e) => return Err(e),
    };
    let on_hand = match c.vm.call(f, Some(info), vec![Value::Byte(cost.currency)]) {
        Ok(res) => res.ret,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::Bool(cost.amount <= 0)),
        Err(e) => return Err(e),
    };
    Ok(Value::Bool(i64::from(cost.amount) <= int_of(&on_hand, WHAT)?))
}

/// `PayForPickupable(Pickupable)` (module documentation).
fn pay_for(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.PayForPickupable";
    let fallback = crate::pickup::fallback_enabled(c.vm);
    let counters = crate::attach_mesh::pickup_rb::WriteCounters::of(c.vm);
    let controller = c.this.ok_or_else(|| bad(WHAT, "called without a controller"))?;
    let pickupable = pickupable_arg(c, WHAT)?;
    let Some(cost) = cost_of(c.vm, pickupable, PAY_FOR_NAME)? else {
        return Ok(Value::None);
    };
    if cost.currency == GOLDEN_KEYS {
        let units = cost.amount.max(0);
        if units > 0 {
            let f = match method(c.vm, controller, "SpendGoldenKey", WHAT) {
                Ok(f) => f,
                Err(VmError::NotYet(_)) if fallback => return Ok(Value::None),
                Err(e) => return Err(e),
            };
            for raised in 0..units {
                // A raised event is a write, and so is anything a handler did before refusing (review of #774).
                if let Err(e) = c.vm.call(f, Some(controller), vec![]) {
                    return Err(if raised > 0 { after_writes(e) } else { counters.mark(c.vm, e) });
                }
            }
        }
        return Ok(Value::None);
    }
    let Some(info) = replication_info(c.vm, controller, PAY_FOR_NAME)? else {
        return Ok(Value::None);
    };
    let f = match method(c.vm, info, "AddCurrencyOnHand", WHAT) {
        Ok(f) => f,
        Err(VmError::NotYet(_)) if fallback => return Ok(Value::None),
        Err(e) => return Err(e),
    };
    let delta = cost.amount.checked_neg().ok_or_else(|| bad(WHAT, "the cost amount cannot be negated"))?;
    if let Err(e) = c.vm.call(f, Some(info), vec![Value::Byte(cost.currency), Value::Int(delta)]) {
        return Err(counters.mark(c.vm, e));
    }
    Ok(Value::None)
}

/// `e` after a write: a `NotYet` marked once, its kind and record kept; any other error unchanged.
fn after_writes(e: VmError) -> VmError {
    ow_world::world::component_setters::after_writes(e)
}

/// Binds the three keys in Off (the caller checks the mode). No pack bound them before (checked by grep), so a
/// duplicate is a registration error.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let natives: [(&str, NativeFn); 2] = [
        (CAN_AFFORD, Rc::new(can_afford)),
        (PAY_FOR, Rc::new(pay_for)),
    ];
    for (key, f) in natives {
        vm.register_native(key, f)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "pickup_cost_tests.rs"]
mod tests;
