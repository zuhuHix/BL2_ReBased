//! Owner: lane W7-WORLDLOGIC. Interactive objects: which object the use key reaches, the cost of a use, and what of
//! the use is not read yet. AI-assisted (Claude Code). Decision 2026-11-16-60.
//!
//! **Every rule here is UNVERIFIED in the running game.** The records are NATIVE_USE_INTERACTION.md (the per-frame
//! choice of the usable object, read from native code), NATIVE_CONTROLLER_HELPERS.md (the cost natives, read from
//! native code) and the installed script (`WillowPlayerController.PerformedUseAction` and friends,
//! `WillowInteractiveObject.UseObject`, `UsedBy`, `ConditionalReactToUse`, read with `research/script_disasm.py`).
//!
//! **What is script, and so not here (architecture rule R2).** The press of the use key, the afford check before the
//! use, the use itself and the payment after it are installed script, which the VM runs. Read from the script (own
//! words): the key reaches `PerformedUseAction` on the authority; it needs a current usable object and no revive
//! target; it asks `CanAffordToUseUsableObject`; a golden-key cost (currency 3) asks for confirmation first; the use
//! (`UseObject`) comes **before** the payment (`PayForUsedObject`); a refused afford check calls the object's
//! `NotifyUserCouldNotAffordAttemptedUse` instead. An interactive object's primary use remembers the used component,
//! then fires its definition's `OnUsedBy` behavior event when the object's `bCanBeUsed` entry for that use type is set
//! or the component is usable (`IsComponentUsable`), passing the component only when it is usable; the secondary use
//! fires `OnSecondaryUsedBy` the same way and always answers false.
//!
//! **What this module owns.**
//! - [`choose_usable`]: the per-frame choice of the usable object along the view ray (a native rule, offline: the
//!   caller gives the ray's hits).
//! - [`next_evaluation`]: the per-frame throttle (`UsableObjectUpdateRate`, class default 30 per second).
//! - [`cost_of`], [`can_afford`], [`golden_keys_available_from_profile`] and [`payment`]: the cost natives' rules on
//!   plain inputs.
//! - [`census`]: the interactive objects a map places or spawns at its opportunity points, with the definition each
//!   one's use would reach (package data), for the headless count.
//! - [`Pack`]: `WillowPlayerController.CanAffordToUseUsableObject`, `PayForUsedObject`, `GetNumGoldenKeysAvailable`,
//!   and `WillowInteractiveObject.IsComponentUsable` bound into the VM in [`ParityMode::Off`] (Reference binds nothing:
//!   the C++ reference binds none of these, so the VM's stub policy answers there as before).
//!
//! **Closed gaps (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §2, decision 2026-12-05-116, UNVERIFIED in game):**
//! golden-key count via `GetNumGoldenKeysAvailable` (local 3-byte profile records / remote `RemoteNumGoldenKeysAvailable`),
//! exhaustive 5-tree / 28-class `IUsable` cost query (`WillowInteractiveObject`, `WillowAIPawn`, `WillowPawn`,
//! `InteractionProxy`, `WillowTrigger`, `WillowVehicle`), silent no-op in `PayForUsedObject` without
//! `WillowPlayerReplicationInfo`, and `WillowInteractiveObject.IsComponentUsable` component-table scan.

use std::rc::Rc;

use ow_combat::hit::access::{get, integer, is_a, object_of};
use ow_combat::hit::{arg_object, call_method, this};
use ow_core::{DetMap, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, NativePack, Vm};
use ow_vm::error::VmError;

use crate::vendors::{MapView, Skip};
use ow_items::registry::Pv;

#[cfg(test)]
mod tests;

/// The record of the use-target choice and the use key's path.
pub const RECORD_USE: &str = "docs/verification/NATIVE_USE_INTERACTION.md";
/// The record of the cost natives.
pub const RECORD_COST: &str =
    "docs/verification/NATIVE_CONTROLLER_HELPERS.md (CanAffordToUseUsableObject / PayForUsedObject)";
/// The gaps record closing the remaining `NotRead` stops in this module.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md";

/// `GlobalsDefinition.PlayerInteractionDistance` as the package holds it (`GD_Globals.General.Globals`): the length of
/// the view ray, in uu (package data, NATIVE_USE_INTERACTION.md; UNVERIFIED that the game reads no other value).
pub const PLAYER_INTERACTION_DISTANCE: f32 = 350.0;
/// `WillowPlayerController.UsableObjectUpdateRate`'s class default: evaluations per second.
pub const USABLE_OBJECT_UPDATE_RATE: f32 = 30.0;
/// `IUsable.EUsabilityType`.
pub const UT_PRIMARY: u8 = 0;
pub const UT_SECONDARY: u8 = 1;
/// The currency type of golden keys (`ECurrencyType` 3), which the controller counts, not the replication info.
pub const GOLDEN_KEYS: u8 = 3;
/// The largest golden-key cost [`payment`] spends key by key; above it the cost is refused as bad data. A guard of
/// ours, UNVERIFIED as anything the game does: NATIVE_CONTROLLER_HELPERS.md reads that the native `PayForUsedObject`
/// never refuses, and fires `SpendGoldenKey` once per unit of any cost. The guard keeps bad data from looping; the
/// golden chest costs one.
pub const MAX_GOLDEN_KEY_COST: i32 = 1_000;

/// The classes whose cost query was read, and the native keys this module binds.
pub const INTERACTIVE_OBJECT: &str = "WillowGame.WillowInteractiveObject";
pub const AI_PAWN: &str = "WillowGame.WillowAIPawn";
pub const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
pub const INTERACTION_PROXY: &str = "WillowGame.InteractionProxy";
pub const WILLOW_TRIGGER: &str = "WillowGame.WillowTrigger";
pub const WILLOW_VEHICLE: &str = "WillowGame.WillowVehicle";
pub const REPLICATION_INFO: &str = "WillowGame.WillowPlayerReplicationInfo";
pub const CAN_AFFORD: &str = "WillowGame.WillowPlayerController.CanAffordToUseUsableObject";
pub const PAY: &str = "WillowGame.WillowPlayerController.PayForUsedObject";
pub const GET_NUM_GOLDEN_KEYS_AVAILABLE: &str = "WillowGame.WillowPlayerController.GetNumGoldenKeysAvailable";
pub const IS_COMPONENT_USABLE: &str = "WillowGame.WillowInteractiveObject.IsComponentUsable";

// ---------------------------------------------------------------------------------------------------------------
// The use target (per-frame evaluation)
// ---------------------------------------------------------------------------------------------------------------

/// What the per-frame evaluation learns of one hit of the view ray. The caller asks the world; this module only
/// applies the order.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UseHit {
    /// The hit actor carries the flag the walk skips without blocking (read as "pending destroy").
    pub skipped: bool,
    /// The actor implements `IUsable` and says it is usable by this user. `None`: not usable at all.
    pub usable: Option<Usability>,
    /// The hit is another player's trade proxy (its primary icon is of the trade type).
    pub trade_proxy: bool,
    /// Had it not been accepted, the hit would block the ray (the actor's or the component's blocking flag, and not
    /// a pawn with the exemption flag).
    pub blocks: bool,
}

/// The primary-use answers of a usable hit.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usability {
    /// The hit component's instance-data entry: its `bIsUsable`, `None` when the actor has no entry for it.
    pub component_primary: Option<bool>,
    /// The object's own `CanBeUsed(User, Component, UT_Primary)` answer.
    pub object_primary: bool,
}

impl Usability {
    pub fn new(component_primary: Option<bool>, object_primary: bool) -> Self {
        Usability {
            component_primary,
            object_primary,
        }
    }
}

/// The evaluation's result: the hit that is the current usable object, and the trade proxy remembered on the way.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UseChoice {
    pub usable: Option<usize>,
    pub trade_proxy: Option<usize>,
}

/// The per-frame choice of the usable object (NATIVE_USE_INTERACTION.md, "Per-frame usable evaluation"), over the
/// hits of one ray from the camera, nearest first. `gate_open` is false under a cinematic input lock, without a pawn
/// or with a pending-destroy pawn: then nothing is chosen.
///
/// | Hit | Result |
/// |---|---|
/// | carries the skip flag | passed over; it neither is chosen nor blocks |
/// | another player's trade proxy | remembered as the trade proxy (the first one); never the usable object |
/// | usable, none chosen yet, primary use available (the component entry's flag, else the object's answer) | chosen; later hits are looked at only for a trade proxy (UNVERIFIED reading: the record says the walk then continues only to look for a trade proxy, which this reads as a blocking hit after the choice changing nothing) |
/// | anything else that blocks | ends the walk |
/// | anything else | passed over |
///
/// So the nearest usable hit in front of the first blocking hit wins; there is no cone and no priority between NPCs
/// and objects. Status: UNVERIFIED (read from native code).
pub fn choose_usable(hits: &[UseHit], gate_open: bool) -> UseChoice {
    let mut choice = UseChoice::default();
    if !gate_open {
        return choice;
    }
    for (i, hit) in hits.iter().enumerate() {
        if hit.skipped {
            continue;
        }
        if hit.trade_proxy {
            if choice.trade_proxy.is_none() {
                choice.trade_proxy = Some(i);
            }
            continue;
        }
        if choice.usable.is_some() {
            continue;
        }
        if let Some(u) = hit.usable
            && (u.component_primary == Some(true) || u.object_primary)
        {
            choice.usable = Some(i);
            continue;
        }
        if hit.blocks {
            break;
        }
    }
    choice
}

/// When the next fresh evaluation may run, after one at `now` (seconds of game time): `now + 1 / rate`. A rate that
/// is not a positive finite number gives `None` (no throttle can be formed; the class default is 30). After a
/// successful use the script writes 0 into the stored time, so the next frame evaluates again.
pub fn next_evaluation(now: f32, rate: f32) -> Option<f32> {
    if !(rate.is_finite() && rate > 0.0) {
        return None;
    }
    Some(now + 1.0 / rate)
}

// ---------------------------------------------------------------------------------------------------------------
// The cost of a use
// ---------------------------------------------------------------------------------------------------------------

/// What a use costs: a currency type and an amount.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseCost {
    pub currency: u8,
    pub amount: i32,
}

impl UseCost {
    pub fn new(currency: u8, amount: i32) -> Self {
        UseCost { currency, amount }
    }
}

/// The cost query of `WillowInteractiveObject` and `WillowAIPawn` for one usability type: the object costs when its
/// `bCostsToUse` entry is nonzero, and then reports its `CostsToUseType` and `CostsToUseAmount` entries.
pub fn cost_of(costs_to_use: u8, currency: u8, amount: i32) -> Option<UseCost> {
    (costs_to_use != 0).then_some(UseCost::new(currency, amount))
}

/// `CanAffordToUseUsableObject`: true for no cost, else `amount <= on_hand` (the replication info's
/// `GetCurrencyOnHand(currency)`, or for currency 3 the controller's `GetNumGoldenKeysAvailable()`).
/// `NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §2.1, UNVERIFIED in the running game.
pub fn can_afford(cost: Option<UseCost>, on_hand: i64) -> Result<bool, NotYet> {
    match cost {
        None => Ok(true),
        Some(c) => Ok(i64::from(c.amount) <= on_hand),
    }
}

/// Decodes the 3-byte `(source_id, num_acquired, num_spent)` golden-key profile records (profile setting 162) and
/// returns the signed sum `sum((num_acquired as i32) - (num_spent as i32))` with no per-record or total clamp
/// (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §2.1, UNVERIFIED in the running game).
/// Returns `0` when `records` is empty or its byte length is not a multiple of 3.
pub fn golden_keys_available_from_profile(records: &[u8]) -> i32 {
    if records.is_empty() || !records.len().is_multiple_of(3) {
        return 0;
    }
    records.chunks_exact(3).fold(0i32, |acc, r| {
        acc.wrapping_add(i32::from(r[1]).wrapping_sub(i32::from(r[2])))
    })
}

/// Optional VM service storing raw 3-byte golden-key profile records (setting 162) per local controller.
/// When absent (or no records exist for a controller), `GetNumGoldenKeysAvailable` returns `0`.
#[derive(Debug, Default)]
pub struct GoldenKeyProfile {
    records: DetMap<ObjRef, Vec<u8>>,
}

impl GoldenKeyProfile {
    pub fn set_records(&mut self, controller: ObjRef, bytes: Vec<u8>) {
        self.records.insert(controller, bytes);
    }

    pub fn records(&self, controller: ObjRef) -> &[u8] {
        self.records.get(&controller).map_or(&[], Vec::as_slice)
    }
}

/// What `PayForUsedObject` does for a cost. It never checks affordability (the script asks first).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payment {
    /// No cost: nothing happens.
    Nothing,
    /// Golden keys: the controller's script event `SpendGoldenKey` fires once per unit.
    SpendGoldenKeys(u32),
    /// Any other currency: the replication info's `AddCurrencyOnHand(currency, delta)`, `delta` the negated amount
    /// (the caps and the floor of 0 are that native's, `ow_combat::down`).
    AddCurrency { currency: u8, delta: i32 },
}

/// The payment of a cost (module documentation). A golden-key amount above [`MAX_GOLDEN_KEY_COST`] is refused (our
/// guard). Any other amount is negated with wrapping, so `i32::MIN` stays `i32::MIN`, a negative delta that
/// `AddCurrencyOnHand` clamps to 0 (UNVERIFIED how the native negates; no data gives such a cost).
pub fn payment(cost: Option<UseCost>) -> Result<Payment, String> {
    let Some(c) = cost else {
        return Ok(Payment::Nothing);
    };
    if c.currency == GOLDEN_KEYS {
        if c.amount > MAX_GOLDEN_KEY_COST {
            return Err(format!("a golden-key cost of {} is out of range", c.amount));
        }
        // A cost of 0 or less spends no key; in range it converts exactly.
        return Ok(Payment::SpendGoldenKeys(u32::try_from(c.amount.max(0)).unwrap_or(0)));
    }
    let delta = c.amount.wrapping_neg();
    Ok(Payment::AddCurrency {
        currency: c.currency,
        delta,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The natives
// ---------------------------------------------------------------------------------------------------------------

/// Maximum number of fallback events retained by [`InteractiveFallbackOff`] (UNVERIFIED).
pub const MAX_INTERACTIVE_FALLBACK_EVENTS: usize = 64;

/// Explicit opt-in `ParityMode::Off` fallback making `IsComponentUsable` return `false` instead of failing on
/// unresident interactive objects or undefined class layouts (UNVERIFIED in game).
/// `ParityMode::Reference` refuses enablement with `VmError::Registration`.
#[derive(Debug, Clone, Copy, Default)]
pub struct InteractiveFallbackOff;

/// Read-only telemetry snapshot for [`InteractiveFallbackOff`] (UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InteractiveFallbackSnapshot {
    pub total_events: u64,
    pub dropped_oldest: u64,
    pub recent_reasons: Vec<String>,
}

#[derive(Debug, Default)]
struct InteractiveFallbackLog {
    total_events: u64,
    dropped_oldest: u64,
    recent_reasons: std::collections::VecDeque<String>,
}

/// Enables [`InteractiveFallbackOff`] in `ParityMode::Off`. Refused in `ParityMode::Reference` (and on duplicate
/// enablement) with `VmError::Registration`.
pub fn enable_interactive_fallback_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "InteractiveFallbackOff".to_string(),
            reason: "interactive Off fallback is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(InteractiveFallbackOff)?;
    if vm.service::<InteractiveFallbackLog>().is_none() {
        vm.add_service(InteractiveFallbackLog::default())?;
    }
    vm.log.push(
        "harness input: interactive Off fallback enabled (unresident/undefined IsComponentUsable -> false; UNVERIFIED)"
            .to_string(),
    );
    Ok(())
}

/// Returns a read-only snapshot of [`InteractiveFallbackOff`] telemetry (`Ok(None)` when disabled).
pub fn interactive_fallback_snapshot(vm: &Vm) -> Result<Option<InteractiveFallbackSnapshot>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "InteractiveFallbackOff".to_string(),
            reason: "interactive_fallback_snapshot is Off-only; Reference binds nothing",
        });
    }
    let Some(sink) = vm.service::<InteractiveFallbackLog>() else {
        return Ok(None);
    };
    let state = sink.try_borrow().map_err(|_| VmError::ServiceBorrowed("InteractiveFallbackLog"))?;
    Ok(Some(InteractiveFallbackSnapshot {
        total_events: state.total_events,
        dropped_oldest: state.dropped_oldest,
        recent_reasons: state.recent_reasons.iter().cloned().collect(),
    }))
}

fn record_interactive_fallback(vm: &mut Vm, reason: String) {
    if let Some(sink) = vm.service::<InteractiveFallbackLog>()
        && let Ok(mut state) = sink.try_borrow_mut()
    {
        state.total_events = state.total_events.saturating_add(1);
        if state.recent_reasons.len() >= MAX_INTERACTIVE_FALLBACK_EVENTS {
            state.recent_reasons.pop_front();
            state.dropped_oldest = state.dropped_oldest.saturating_add(1);
        }
        state.recent_reasons.push_back(reason);
    }
}

fn script_error(text: impl Into<String>) -> VmError {
    VmError::Script {
        function: "interactive".to_string(),
        message: text.into(),
    }
}

fn require_class_defined(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_none_or(|l| !l.is_defined()) {
        return Err(NotYet::not_ported(format!("{what}: object has an undefined class layout"), RECORD_GAPS).into());
    }
    Ok(())
}

fn require_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let not_ready = match vm.space.classes.get_layout(entry.class) {
        Some(l) => !l.is_defined() || entry.slots.len() < l.slot_count() as usize,
        None => true,
    };
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || not_ready {
        return Err(NotYet::not_ported(format!("{what}: object is not resident"), RECORD_GAPS).into());
    }
    Ok(())
}

fn require_not_skipped(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, name)
        && vm.defs.is_skipped_or_inherited(&vm.space, o, p)
    {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped when loading this object or its archetype"),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// Element `index` of the property `name` of `o` (a static array, or a scalar at index 0); `None` when the class has
/// no such property. An index past the array's size is bad data.
fn element(vm: &mut Vm, o: ObjRef, name: &str, index: u8) -> Result<Option<Value>, VmError> {
    // Loads the object's definition data first, as every other read of this crate's helpers does.
    if get(vm, o, name)?.is_none() {
        return Ok(None);
    }
    require_not_skipped(vm, o, name, "query_cost")?;
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let dim = vm.space.classes.decl(p).map_or(1, |d| d.array_dim);
    if u32::from(index) >= u32::try_from(dim).unwrap_or(1) {
        return Err(script_error(format!(
            "{name}[{index}]: the property has {dim} element(s)"
        )));
    }
    Ok(Some(
        vm.space
            .read(o, PropAddr {
                prop: p,
                index: u32::from(index),
            })?
            .clone(),
    ))
}

fn scalar_prop_value(
    vm: &mut Vm,
    o: ObjRef,
    name: &str,
    want_kind: impl Fn(&PropKind) -> bool,
    label: &str,
) -> Result<Value, VmError> {
    if get(vm, o, name)?.is_none() {
        return Err(script_error(format!("the usable object's class has no {name}")));
    }
    require_not_skipped(vm, o, name, "query_cost")?;
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script_error(format!("the usable object's class has no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && want_kind(&d.kind) => {}
        _ => {
            return Err(script_error(format!("{name} is not declared as a scalar {label}")));
        }
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn scalar_cost_fields(
    vm: &mut Vm,
    object: ObjRef,
    flag_name: &str,
    type_name: &str,
    amount_name: &str,
) -> Result<Option<UseCost>, VmError> {
    let flag_v = scalar_prop_value(
        vm,
        object,
        flag_name,
        |k| matches!(k, PropKind::Bool | PropKind::Byte { .. }),
        "bool or byte",
    )?;
    let costs = match flag_v {
        Value::Bool(b) => u8::from(b),
        Value::Byte(b) => b,
        other => {
            return Err(script_error(format!(
                "{flag_name} holds {}, expected bool or byte",
                other.kind_name()
            )));
        }
    };
    let type_v = scalar_prop_value(
        vm,
        object,
        type_name,
        |k| matches!(k, PropKind::Byte { .. }),
        "byte",
    )?;
    let Value::Byte(currency) = type_v else {
        return Err(script_error(format!(
            "{type_name} holds {}, expected byte",
            type_v.kind_name()
        )));
    };
    let amount_v = scalar_prop_value(
        vm,
        object,
        amount_name,
        |k| matches!(k, PropKind::Int),
        "int",
    )?;
    let Value::Int(amount) = amount_v else {
        return Err(script_error(format!(
            "{amount_name} holds {}, expected int",
            amount_v.kind_name()
        )));
    };
    Ok(cost_of(costs, currency, amount))
}

/// The `IUsable` cost query of `object` for usability type `ty` (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md`
/// §2.2 exhaustive 28-class census, UNVERIFIED in game): `Ok(None)` for no cost.
pub fn query_cost(vm: &mut Vm, object: ObjRef, ty: u8) -> Result<Option<UseCost>, VmError> {
    require_class_defined(vm, object, "query_cost")?;
    if is_a(vm, object, INTERACTIVE_OBJECT)? || is_a(vm, object, AI_PAWN)? {
        require_resident(vm, object, "query_cost")?;
        let read = |vm: &mut Vm, name: &str| -> Result<i64, VmError> {
            element(vm, object, name, ty)?
                .map(|v| integer(&v))
                .ok_or_else(|| script_error(format!("the usable object's class has no {name}")))
        };
        let costs = read(vm, "bCostsToUse")?;
        let currency = read(vm, "CostsToUseType")?;
        let amount = read(vm, "CostsToUseAmount")?;
        // A byte and an int field: in range by their kinds.
        let costs = u8::try_from(costs).map_err(|_| script_error("bCostsToUse out of range"))?;
        let currency =
            u8::try_from(currency).map_err(|_| script_error("CostsToUseType out of range"))?;
        let amount =
            i32::try_from(amount).map_err(|_| script_error("CostsToUseAmount out of range"))?;
        return Ok(cost_of(costs, currency, amount));
    }
    if is_a(vm, object, WILLOW_PAWN)? {
        return Ok(None);
    }
    if is_a(vm, object, INTERACTION_PROXY)? {
        return match ty {
            UT_PRIMARY => {
                require_resident(vm, object, "query_cost")?;
                scalar_cost_fields(vm, object, "bCostsToUse", "CostsToUseType", "CostsToUseAmount")
            }
            UT_SECONDARY => {
                require_resident(vm, object, "query_cost")?;
                scalar_cost_fields(
                    vm,
                    object,
                    "bCostsToSecondaryUse",
                    "CostsToSecondaryUseType",
                    "CostsToSecondaryUseAmount",
                )
            }
            _ => Ok(None),
        };
    }
    if is_a(vm, object, WILLOW_TRIGGER)? || is_a(vm, object, WILLOW_VEHICLE)? {
        return match ty {
            UT_PRIMARY => {
                require_resident(vm, object, "query_cost")?;
                scalar_cost_fields(vm, object, "bCostsToUse", "CostsToUseType", "CostsToUseAmount")
            }
            _ => Ok(None),
        };
    }
    Ok(None)
}

/// Whether `controller` is treated as local for golden-key counting (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md`
/// §2.1, UNVERIFIED in game): always true in `NM_Standalone` (`NetMode == 0`) or without a `WorldInfo`; in networked
/// modes delegates to `Player` being an `Engine.LocalPlayer`.
fn is_local_controller(vm: &mut Vm, controller: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(controller)?.class;
    let mut wi = if let Some(wi_p) = vm.space.prop(class, "WorldInfo") {
        require_not_skipped(vm, controller, "WorldInfo", "GetNumGoldenKeysAvailable (Controller)")?;
        if !matches!(
            vm.space.classes.decl(wi_p).map(|d| (&d.kind, d.array_dim)),
            Some((PropKind::Object { .. }, 1))
        ) {
            return Err(script_error("WorldInfo is not declared as a scalar object property"));
        }
        match vm.space.read(controller, PropAddr::scalar(wi_p))?.clone() {
            Value::Object(o) => o,
            other => {
                return Err(script_error(format!(
                    "WorldInfo holds {}, expected object",
                    other.kind_name()
                )));
            }
        }
    } else {
        None
    };
    if wi.is_none()
        && let Some(actors) = vm.service::<ow_world::actors::Actors>()
    {
        wi = actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info();
    }
    if let Some(wi) = wi {
        require_resident(vm, wi, "GetNumGoldenKeysAvailable (WorldInfo)")?;
        let wi_class = vm.space.heap.get(wi)?.class;
        if let Some(nm_p) = vm.space.prop(wi_class, "NetMode") {
            require_not_skipped(vm, wi, "NetMode", "GetNumGoldenKeysAvailable (WorldInfo)")?;
            if !matches!(
                vm.space.classes.decl(nm_p).map(|d| (&d.kind, d.array_dim)),
                Some((PropKind::Byte { .. }, 1))
            ) {
                return Err(script_error("WorldInfo.NetMode is not declared as a scalar byte property"));
            }
            if let Value::Byte(nm) = vm.space.read(wi, PropAddr::scalar(nm_p))?
                && *nm != 0
            {
                if let Some(pl_p) = vm.space.prop(class, "Player") {
                    require_not_skipped(vm, controller, "Player", "GetNumGoldenKeysAvailable (Controller)")?;
                    if !matches!(
                        vm.space.classes.decl(pl_p).map(|d| (&d.kind, d.array_dim)),
                        Some((PropKind::Object { .. }, 1))
                    ) {
                        return Err(script_error("Player is not declared as a scalar object property"));
                    }
                    return match vm.space.read(controller, PropAddr::scalar(pl_p))?.clone() {
                        Value::Object(Some(p)) => {
                            require_resident(vm, p, "GetNumGoldenKeysAvailable (Player)")?;
                            is_a(vm, p, "Engine.LocalPlayer")
                        }
                        _ => Ok(false),
                    };
                }
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `WillowPlayerController.GetNumGoldenKeysAvailable()` (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §2.1,
/// UNVERIFIED in game).
pub fn golden_keys_available(vm: &mut Vm, controller: ObjRef) -> Result<i32, VmError> {
    require_resident(vm, controller, "GetNumGoldenKeysAvailable")?;
    if !is_local_controller(vm, controller)? {
        let class = vm.space.heap.get(controller)?.class;
        let Some(p) = vm.space.prop(class, "RemoteNumGoldenKeysAvailable") else {
            return Ok(0);
        };
        require_not_skipped(
            vm,
            controller,
            "RemoteNumGoldenKeysAvailable",
            "GetNumGoldenKeysAvailable (Controller)",
        )?;
        if !matches!(
            vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)),
            Some((PropKind::Int, 1))
        ) {
            return Err(script_error(
                "RemoteNumGoldenKeysAvailable is not declared as a scalar int property",
            ));
        }
        return match vm.space.read(controller, PropAddr::scalar(p))? {
            Value::Int(n) => Ok(*n),
            other => Err(script_error(format!(
                "RemoteNumGoldenKeysAvailable holds {}, expected int",
                other.kind_name()
            ))),
        };
    }
    let Some(svc) = vm.service::<GoldenKeyProfile>() else {
        return Ok(0);
    };
    let guard = svc
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("GoldenKeyProfile"))?;
    Ok(golden_keys_available_from_profile(guard.records(controller)))
}

fn get_num_golden_keys_available_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let controller = this(c, "GetNumGoldenKeysAvailable")?;
    Ok(Value::Int(golden_keys_available(c.vm, controller)?))
}

/// The controller's `PlayerReplicationInfo` when it is a `WillowPlayerReplicationInfo`.
fn replication_info(vm: &mut Vm, controller: ObjRef) -> Result<Option<ObjRef>, VmError> {
    require_resident(vm, controller, "PlayerReplicationInfo")?;
    require_not_skipped(vm, controller, "PlayerReplicationInfo", "interactive (Controller)")?;
    let info = get(vm, controller, "PlayerReplicationInfo")?
        .as_ref()
        .and_then(object_of);
    match info {
        Some(i) => {
            require_class_defined(vm, i, "PlayerReplicationInfo")?;
            if is_a(vm, i, REPLICATION_INFO)? {
                Ok(Some(i))
            } else {
                Ok(None)
            }
        }
        None => Ok(None),
    }
}

/// The usability type argument (a byte; a missing one is primary).
fn usability_type(c: &NativeCall<'_>, i: usize) -> Result<u8, VmError> {
    if i >= c.arg_count() {
        return Ok(UT_PRIMARY);
    }
    u8::try_from(integer(c.arg(i)?)).map_err(|_| script_error("a usability type out of range"))
}

/// `CanAffordToUseUsableObject(UsedObject, UsabilityType)` (module documentation).
fn can_afford_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let controller = this(c, "CanAffordToUseUsableObject")?;
    let Some(object) = arg_object(c, 0)? else {
        return Ok(Value::Bool(true));
    };
    let ty = usability_type(c, 1)?;
    let cost = query_cost(c.vm, object, ty)?;
    let Some(cost) = cost else {
        return Ok(Value::Bool(true));
    };
    if cost.currency == GOLDEN_KEYS {
        let available = match call_method(c.vm, controller, "GetNumGoldenKeysAvailable", Vec::new())? {
            Some(Value::Int(n)) => n,
            Some(other) => {
                return Err(script_error(format!(
                    "GetNumGoldenKeysAvailable returned {}, expected int",
                    other.kind_name()
                )));
            }
            None => golden_keys_available(c.vm, controller)?,
        };
        return Ok(Value::Bool(can_afford(Some(cost), i64::from(available))?));
    }
    let Some(info) = replication_info(c.vm, controller)? else {
        return Ok(Value::Bool(true));
    };
    let on_hand = call_method(c.vm, info, "GetCurrencyOnHand", vec![Value::Byte(cost.currency)])?
        .ok_or_else(|| script_error("the replication info has no GetCurrencyOnHand"))?;
    Ok(Value::Bool(can_afford(Some(cost), integer(&on_hand))?))
}

/// `PayForUsedObject(UsedObject, UsabilityType)` (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §2.3, UNVERIFIED
/// in game).
fn pay_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let controller = this(c, "PayForUsedObject")?;
    let Some(object) = arg_object(c, 0)? else {
        return Ok(Value::None);
    };
    let ty = usability_type(c, 1)?;
    let cost = query_cost(c.vm, object, ty)?;
    match payment(cost).map_err(script_error)? {
        Payment::Nothing => {}
        Payment::SpendGoldenKeys(n) => {
            for _ in 0..n {
                call_method(c.vm, controller, "SpendGoldenKey", Vec::new())?
                    .ok_or_else(|| script_error("the controller has no SpendGoldenKey"))?;
            }
        }
        Payment::AddCurrency { currency, delta } => {
            let Some(info) = replication_info(c.vm, controller)? else {
                // NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md §2.3: null/wrong-class PRI is a silent no-op.
                return Ok(Value::None);
            };
            call_method(c.vm, info, "GetCurrencyOnHand", vec![Value::Byte(currency)])?;
            call_method(
                c.vm,
                info,
                "AddCurrencyOnHand",
                vec![Value::Byte(currency), Value::Int(delta)],
            )?
            .ok_or_else(|| script_error("the replication info has no AddCurrencyOnHand"))?;
        }
    }
    Ok(Value::None)
}

fn struct_scalar_field(
    vm: &Vm,
    sid: StructId,
    name: &str,
    want_kind: impl Fn(&PropKind) -> bool,
    label: &str,
) -> Result<(usize, PropKind), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| script_error(format!("IsComponentUsable: struct {sid:?} has no layout")))?;
    let nid = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| script_error(format!("IsComponentUsable: struct {} declares no {name}", layout.path().as_str())))?;
    let (slot, decl) = layout
        .field(nid)
        .ok_or_else(|| script_error(format!("IsComponentUsable: struct {} declares no {name}", layout.path().as_str())))?;
    if decl.array_dim != 1 || !want_kind(&decl.kind) {
        return Err(script_error(format!(
            "IsComponentUsable: {}.{} is not a scalar {label}",
            layout.path().as_str(),
            name
        )));
    }
    let idx = usize::try_from(slot).map_err(|_| script_error(format!("IsComponentUsable: {name} slot out of range")))?;
    Ok((idx, decl.kind.clone()))
}

/// `WillowInteractiveObject.IsComponentUsable(UsableComponent, UsedType)`
/// (`NATIVE_MISSION_VENDORS_AND_ATTR_RESOLVER_GAPS.md` §2.4, UNVERIFIED in game): linearly scans the object's
/// `InstanceDataState.Data` (or `InstanceState.Data`) component list by component identity and returns `bIsUsable`
/// (primary) or `bIsSecondaryUsable` (secondary), else `false`.
fn is_component_usable_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let obj = this(c, "IsComponentUsable")?;
    if let Err(err) = require_resident(c.vm, obj, "WillowInteractiveObject.IsComponentUsable") {
        if c.vm.parity == ParityMode::Off
            && c.vm.service::<InteractiveFallbackOff>().is_some()
            && matches!(err, VmError::NotYet(_))
        {
            record_interactive_fallback(c.vm, format!("IsComponentUsable unresident/undefined: {err}"));
            return Ok(Value::Bool(false));
        }
        return Err(err);
    }
    let Some(target) = arg_object(c, 0)? else {
        return Ok(Value::Bool(false));
    };
    let used_type = usability_type(c, 1)?;
    let class = c.vm.space.heap.get(obj)?.class;
    let (state_name, state_prop) = if let Some(p) = c.vm.space.prop(class, "InstanceDataState") {
        ("InstanceDataState", p)
    } else if let Some(p) = c.vm.space.prop(class, "InstanceState") {
        ("InstanceState", p)
    } else {
        return Err(script_error(
            "IsComponentUsable: receiver declares neither InstanceDataState nor InstanceState",
        ));
    };
    require_not_skipped(c.vm, obj, state_name, "WillowInteractiveObject.IsComponentUsable")?;
    let state_sid = match c.vm.space.classes.decl(state_prop) {
        Some(d) if d.array_dim == 1 => match d.kind {
            PropKind::Struct(sid) => sid,
            _ => return Err(script_error("IsComponentUsable: InstanceDataState is not a struct")),
        },
        _ => return Err(script_error("IsComponentUsable: InstanceDataState is not a scalar struct")),
    };
    let (data_idx, data_kind) = struct_scalar_field(
        c.vm,
        state_sid,
        "Data",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))),
        "array of structs",
    )?;
    let PropKind::Array(inner) = data_kind else {
        return Err(script_error("IsComponentUsable: InstanceDataState.Data is not an array"));
    };
    let PropKind::Struct(entry_sid) = *inner else {
        return Err(script_error("IsComponentUsable: InstanceDataState.Data element is not a struct"));
    };
    // Support both cooked `InstanceDataUnion { ComponentData: ComponentData { Component, bIsUsable, bIsSecondaryUsable } }`
    // and flat synthetic entries declaring `Component`, `bIsUsable`, `bIsSecondaryUsable` directly.
    let (cd_idx, flags_sid) = if let Some(nid) = c.vm.space.names.find("ComponentData")
        && c.vm
            .space
            .classes
            .struct_layout(entry_sid)
            .and_then(|l| l.field(nid))
            .is_some()
    {
        let (idx, kind) = struct_scalar_field(
            c.vm,
            entry_sid,
            "ComponentData",
            |k| matches!(k, PropKind::Struct(_)),
            "struct",
        )?;
        let PropKind::Struct(cd_sid) = kind else {
            return Err(script_error("IsComponentUsable: ComponentData is not a struct"));
        };
        (Some(idx), cd_sid)
    } else {
        (None, entry_sid)
    };
    let (comp_idx, _) = struct_scalar_field(
        c.vm,
        flags_sid,
        "Component",
        |k| matches!(k, PropKind::Object { .. }),
        "object",
    )?;
    let (primary_idx, _) = struct_scalar_field(
        c.vm,
        flags_sid,
        "bIsUsable",
        |k| matches!(k, PropKind::Bool),
        "bool",
    )?;
    let (secondary_idx, _) = struct_scalar_field(
        c.vm,
        flags_sid,
        "bIsSecondaryUsable",
        |k| matches!(k, PropKind::Bool),
        "bool",
    )?;
    let state_val = c.vm.space.read(obj, PropAddr::scalar(state_prop))?;
    let state_s = state_val
        .as_struct()
        .filter(|s| s.ty == state_sid)
        .ok_or_else(|| script_error("IsComponentUsable: InstanceDataState value has unexpected type"))?;
    let data_val = state_s
        .fields
        .get(data_idx)
        .ok_or_else(|| script_error("IsComponentUsable: InstanceDataState.Data slot out of bounds"))?;
    let Value::Array(entries) = data_val else {
        return Err(script_error(format!(
            "IsComponentUsable: InstanceDataState.Data holds {}, expected array",
            data_val.kind_name()
        )));
    };
    for entry in entries.iter() {
        let entry_s = entry
            .as_struct()
            .filter(|s| s.ty == entry_sid)
            .ok_or_else(|| script_error("IsComponentUsable: Data entry has unexpected struct type"))?;
        let cd_s = match cd_idx {
            Some(idx) => entry_s
                .fields
                .get(idx)
                .and_then(Value::as_struct)
                .filter(|s| s.ty == flags_sid)
                .ok_or_else(|| script_error("IsComponentUsable: ComponentData value has unexpected type"))?,
            None => entry_s,
        };
        let comp_val = cd_s
            .fields
            .get(comp_idx)
            .ok_or_else(|| script_error("IsComponentUsable: Component slot out of bounds"))?;
        let Value::Object(comp_ref) = comp_val else {
            return Err(script_error(format!(
                "IsComponentUsable: Component holds {}, expected object",
                comp_val.kind_name()
            )));
        };
        if *comp_ref == Some(target) {
            let answer = match used_type {
                UT_PRIMARY => match cd_s.fields.get(primary_idx) {
                    Some(Value::Bool(b)) => *b,
                    other => {
                        return Err(script_error(format!(
                            "IsComponentUsable: bIsUsable holds {:?}, expected bool",
                            other.map(Value::kind_name)
                        )));
                    }
                },
                UT_SECONDARY => match cd_s.fields.get(secondary_idx) {
                    Some(Value::Bool(b)) => *b,
                    other => {
                        return Err(script_error(format!(
                            "IsComponentUsable: bIsSecondaryUsable holds {:?}, expected bool",
                            other.map(Value::kind_name)
                        )));
                    }
                },
                _ => false,
            };
            return Ok(Value::Bool(answer));
        }
    }
    Ok(Value::Bool(false))
}

/// Binds `f` to the native at `path` when the package set declares it native and no pack bound it yet (the binding
/// rule of `ow_combat::hit::bind`).
fn bind(vm: &mut Vm, path: &str, f: NativeFn) -> Result<(), VmError> {
    ow_combat::hit::bind(vm, path, f)
}

/// The interactive-object natives (module documentation). Off only; Reference binds nothing. The currency natives
/// it calls (`GetCurrencyOnHand`, `AddCurrencyOnHand`) are `ow-combat`'s (register `ow_combat::hit::Pack` too).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.parity != ParityMode::Off {
            return Ok(());
        }
        bind(vm, CAN_AFFORD, Rc::new(can_afford_native))?;
        bind(vm, PAY, Rc::new(pay_native))?;
        bind(vm, GET_NUM_GOLDEN_KEYS_AVAILABLE, Rc::new(get_num_golden_keys_available_native))?;
        bind(vm, IS_COMPONENT_USABLE, Rc::new(is_component_usable_native))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The census of a map (package data)
// ---------------------------------------------------------------------------------------------------------------

/// The population definitions of lootables, chests and ammo crates are below this path (`prepare_interactives.py`).
pub const TREASURE: &str = "GD_Population_Treasure.";

/// How an interactive object gets into the level.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    /// An actor the level places.
    Placed,
    /// Spawned at an opportunity point by its population's factory.
    Spawned,
}

/// What the use of one object reaches, as far as package data tells.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CensusObject {
    pub level: String,
    /// The placed actor, or the opportunity point.
    pub path: String,
    pub origin: Origin,
    /// The placed actor's class, or the population factory's class.
    pub class: String,
    /// The interactive object definition its use fires events on, when it resolves.
    pub definition: Option<String>,
    /// The definition holds a behavior provider (where `OnUsedBy` would be answered).
    pub has_provider: bool,
    /// The definition holds a behavior that sets or changes the use cost.
    pub has_cost_behavior: bool,
}

fn text(v: &Pv) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty() && *s != "None").map(str::to_string)
}

fn short(class: &str) -> &str {
    class.rsplit('.').next().unwrap_or(class)
}

/// Whether a placed actor's class is one this census counts: `WillowInteractiveObject` and the classes named after
/// it, the travel stations and the vending machines (the class hierarchy is not read offline; names only).
fn interactive_class(class: &str) -> bool {
    let c = short(class);
    c.contains("InteractiveObject") || c.ends_with("TravelStation") || c.contains("VendingMachine")
}

/// The interactive objects of every level of `view`: placed actors of an interactive class, then opportunity points
/// whose population is a treasure or shop population, each with the definition its use reaches, and what had to be
/// left out (an actor, point, factory or balance that did not decode), with the reason. The factory of a population
/// is the tool's (`LevelView::factory_of`). A use runs as script on the VM; in Off mode it stops at
/// `IsComponentUsable` (`NotYet`), so no object's use resolves there yet.
pub fn census(view: &MapView) -> (Vec<CensusObject>, Vec<Skip>) {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    for level in &view.levels {
        // A referenced object: `None` when absent; a decode failure is recorded and also gives `None`.
        let follow = |path: &str, skipped: &mut Vec<Skip>| match level.props(path) {
            Ok(p) => p,
            Err(e) => {
                skipped.push(Skip::new(&level.name, path, e));
                None
            }
        };
        let below = |definition: &Option<String>| -> (bool, bool) {
            let Some(d) = definition else {
                return (false, false);
            };
            let subs = level.lookup.below(d);
            let provider = subs.iter().any(|(_, c)| short(c) == "BehaviorProviderDefinition");
            let cost = subs
                .iter()
                .any(|(_, c)| matches!(short(c), "Behavior_SetUsabilityCost" | "Behavior_ChangeUsabilityCost"));
            (provider, cost)
        };
        for (path, class) in &level.exports {
            if path.matches('.').count() != 2 || !path.starts_with("TheWorld.PersistentLevel.") {
                continue;
            }
            if !interactive_class(class) && short(class) != "WillowPopulationOpportunityPoint" {
                continue;
            }
            let props = match level.props(path) {
                Ok(Some(p)) => p,
                Ok(None) => continue,
                Err(e) => {
                    skipped.push(Skip::new(&level.name, path, e));
                    continue;
                }
            };
            if interactive_class(class) {
                let definition = text(props.at("InteractiveObjectDefinition"));
                let (has_provider, has_cost_behavior) = below(&definition);
                out.push(CensusObject {
                    level: level.name.clone(),
                    path: path.clone(),
                    origin: Origin::Placed,
                    class: short(class).to_string(),
                    definition,
                    has_provider,
                    has_cost_behavior,
                });
                continue;
            }
            if short(class) != "WillowPopulationOpportunityPoint" {
                continue;
            }
            let Some(popdef) = text(props.at("PopulationDef")) else { continue };
            if !popdef.starts_with(TREASURE) && !popdef.starts_with(crate::vendors::POPULATION) {
                continue;
            }
            let (class, definition) = match level.factory_of(&popdef) {
                Some((f, c)) => {
                    let fp = follow(&f, &mut skipped).unwrap_or(Pv::Null);
                    let balance = text(fp.at("ObjectBalanceDefinition")).and_then(|b| follow(&b, &mut skipped));
                    let definition = text(fp.at("ObjectDefinition"))
                        .or_else(|| balance.as_ref().and_then(|b| text(b.at("DefaultInteractiveObject"))));
                    (short(&c).to_string(), definition)
                }
                None => (String::new(), None),
            };
            let (has_provider, has_cost_behavior) = below(&definition);
            out.push(CensusObject {
                level: level.name.clone(),
                path: path.clone(),
                origin: Origin::Spawned,
                class,
                definition,
                has_provider,
                has_cost_behavior,
            });
        }
    }
    (out, skipped)
}
