//! Owner: lane IMPL-UPDATEAMMOCOUNTS, extended by lane IMPL-ACTOR-TAKE-GAPS. The engine natives link 6's take reaches
//! (`PickupPickupable` -> `GiveTo` -> `AddInventory`), in `ParityMode::Off`: `Actor.ComponentList`, `Actor.MakeNoise`,
//! `Controller.IsUsingVehicle` and `Actor.SetOwner`. AI-assisted (Claude Code / Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md` sections 3.3, 3.4, 3.5
//! and 3.7 (#785) and `docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` section 3 (decision `2026-12-05-89`,
//! implemented in decision `2026-12-05-92`) alone; this lane did not read the executable. **Every rule is UNVERIFIED in
//! the running game.** Reference binds nothing (the stub policy answers).
//!
//! - **`ComponentList(BaseClass, out Component)`** (3.3 / AT1): a None class iterates nothing; otherwise each non-None
//!   entry of the resident actor's scalar `Components` (array of objects) whose class is `BaseClass` or below it, in
//!   array order, by the class table only. The game re-reads `Components` live by index on each step, while `ow-vm`'s
//!   snapshot `IteratorResult` API takes a list at call time; the iterator guard detects a body mutating `Components`
//!   and stops with `NotPorted` ([`COMPONENTS_CHANGED`], marked `after_partial_writes`).
//! - **`MakeNoise(Loudness, NoiseType)`** (3.4): exact no-op.
//! - **`IsUsingVehicle(bCheckDrivenVehicle)`** (3.5 / AT2–AT4): exhaustive across all 21 cooked `Pawn` subclasses (11
//!   non-`Vehicle` return false, 10 `Engine.Vehicle` subclasses return true). No `Pawn`: false. Unloaded, failed, or
//!   slotless `Pawn`: `NotPorted` ([`NOT_LOADED`]). If `Pawn` is an `Engine.Vehicle` (or subclass): true without
//!   reading `DrivenVehicle`. Else with scalar `DrivenVehicle` declared as an object: if `bCheckDrivenVehicle` is true
//!   and `DrivenVehicle` is non-None, returns whether `DrivenVehicle` is an `Engine.Vehicle` (by heap class chain,
//!   without loading `DrivenVehicle`'s slots); else false.
//! - **`SetOwner(NewOwner)`** (3.7 / AT5–AT6): `ow_world::actors::set_owner`'s rule, then when it completes, live
//!   post-event owner-visibility refresh on `AllComponents` (no pre-event snapshot comparison: changes made by
//!   `LostChild`/`GainedChild` to `AllComponents` or visibility flags are applied live), followed by `bNetDirty = true`.
//!   For each non-None `Engine.PrimitiveComponent` (or subclass) in `AllComponents` when `actor.bOnlyOwnerSee`,
//!   `comp.bOnlyOwnerSee`, or `comp.bOwnerNoSee` is set, inline `BeginDeferredReattach` sets `comp.bNeedsReattach =
//!   true`: when `comp.Owner` is None it stops with `NotPorted` ([`DEFERRED_REATTACH_QUEUE`], global deferred-reattach
//!   list not ported; `comp.Scene` is never read); when `comp.Owner` is non-None, an unloaded/slotless owner stops with
//!   `NotPorted` ([`REATTACH_OWNER_NOT_LOADED`]) and a non-default live owner with `bStatic` or `bTickIsDisabled` and
//!   `!bDeleteMe` stops with `NotPorted` ([`REATTACH_OWNER`], immediate `UpdateComponentsInternal(false)` not ported).
//!   Pre-write schema/preflight runs before `set_owner_completed`; any refusal after the first write carries
//!   `after_partial_writes`.

use std::rc::Rc;

use ow_core::{DetSet, NotYet};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{IteratorFn, IteratorResult, NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use super::component_setters::{REATTACH_OWNER, REATTACH_OWNER_NOT_LOADED, bad, bool_of, object_of};

/// The original record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md";
/// The gaps record closing all 6 `NotRead` paths in this module.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md (section 3)";
/// The native keys.
pub const COMPONENT_LIST: &str = "Actor.ComponentList(class,object)";
pub const MAKE_NOISE: &str = "Actor.MakeNoise(float,name)";
pub const IS_USING_VEHICLE: &str = "Controller.IsUsingVehicle(bool)";
pub const SET_OWNER: &str = "Actor.SetOwner(object)";
/// `IsUsingVehicle`'s host residency boundary refusal (AT2).
pub const NOT_LOADED: &str = "Controller.IsUsingVehicle: a pawn the store has not loaded (a load is a write)";
/// `IsUsingVehicle`'s controller residency boundary refusal.
pub const CONTROLLER_NOT_LOADED: &str = "Controller.IsUsingVehicle: a controller the store has not loaded (a load is a write)";
/// `ComponentList`'s actor residency boundary refusal.
pub const COMPONENT_LIST_NOT_LOADED: &str = "Actor.ComponentList: an actor the store has not loaded (a load is a write)";
/// `ComponentList`'s refusal for a loop body that changed `Components` under snapshot iteration (AT1).
pub const COMPONENTS_CHANGED: &str = "ComponentList: the loop body changed Components";
/// `SetOwner`'s residency refusals.
pub const ACTOR_NOT_LOADED: &str = "Actor.SetOwner: an actor the store has not loaded (a load is a write)";
pub const COMPONENT_NOT_LOADED: &str = "Actor.SetOwner: a component the store has not loaded (a load is a write)";
/// `SetOwner`'s unported global deferred-reattach queue when `comp.Owner == None` (AT6).
pub const DEFERRED_REATTACH_QUEUE: &str =
    "Actor.SetOwner: BeginDeferredReattach on an ownerless component (world deferred-reattach list not ported)";

const PRIMITIVE: &str = "Engine.PrimitiveComponent";
const VEHICLE: &str = "Engine.Vehicle";

/// `o` resident without loading: unloaded, failed, or slotless/no-layout stops with `NotPorted`.
fn resident(vm: &Vm, o: ObjRef, what_msg: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).map_or(true, |l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless {
        return Err(NotYet::not_ported(what_msg, GAPS_RECORD).into());
    }
    Ok(())
}

fn is_a_checked(vm: &Vm, class: ClassId, path: &str, what: &str) -> Result<bool, VmError> {
    let mut cursor = Some(class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("{what}: class {c:?} has no layout (ancestry to {path} unknown)"),
                GAPS_RECORD,
            )
            .into());
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        if !layout.is_defined() {
            return Err(NotYet::not_read(
                format!(
                    "{what}: class {} layout is not defined (ancestry to {path} unknown)",
                    layout.path().as_str()
                ),
                GAPS_RECORD,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn is_child_of_checked(vm: &Vm, class: ClassId, base: ClassId, what: &str) -> Result<bool, VmError> {
    if vm.space.classes.is_child_of(class, base) {
        return Ok(true);
    }
    let mut cursor = Some(class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("{what}: class {c:?} has no layout"),
                GAPS_RECORD,
            )
            .into());
        };
        if !layout.is_defined() {
            return Err(NotYet::not_read(
                format!("{what}: class {} layout is not defined", layout.path().as_str()),
                GAPS_RECORD,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Scalar (`array_dim == 1`) property declaration `name` on `o`: its `PropId` and declared `PropKind`.
fn decl_scalar(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let d = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is a fixed array of {}, not a scalar property", d.array_dim)));
    }
    Ok((p, d.kind.clone()))
}

/// Scalar (`array_dim == 1`) property `name` on `o`: validates declaration, refuses skipped/inherited decode marks
/// with `NotYet { NotRead }`, and returns its `PropId`, declared `PropKind`, and current value.
fn read_scalar(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind, Value), VmError> {
    let (p, kind) = decl_scalar(vm, o, name, what)?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped during decode", ow_attr::eval::class_path(&vm.space, o)),
            GAPS_RECORD,
        )
        .into());
    }
    Ok((p, kind, vm.space.read(o, PropAddr::scalar(p))?.clone()))
}

fn decl_bool_scalar(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<PropId, VmError> {
    match decl_scalar(vm, o, name, what)? {
        (p, PropKind::Bool) => Ok(p),
        (_, kind) => Err(bad(what, format!("{name} is declared as {}, not a bool", kind.kind_name()))),
    }
}

fn bool_scalar(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    match read_scalar(vm, o, name, what)? {
        (_, PropKind::Bool, Value::Bool(b)) => Ok(b),
        (_, kind, _) => Err(bad(what, format!("{name} is declared as {}, not a bool", kind.kind_name()))),
    }
}

fn object_scalar(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match read_scalar(vm, o, name, what)? {
        (_, PropKind::Object { .. }, Value::Object(x)) => Ok(x),
        (_, kind, _) => Err(bad(what, format!("{name} is declared as {}, not an object", kind.kind_name()))),
    }
}

fn write_bool_scalar(vm: &mut Vm, o: ObjRef, name: &str, value: bool, what: &str) -> Result<(), VmError> {
    let p = decl_bool_scalar(vm, o, name, what)?;
    vm.space.write(o, PropAddr::scalar(p), Value::Bool(value))?;
    Ok(())
}

/// Scalar `name` on `o` declared as an array of objects, its entries (None kept), else a data error.
fn objects(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let (_, kind, v) = read_scalar(vm, o, name, what)?;
    match kind {
        PropKind::Array(inner) if matches!(*inner, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {}, not an array of objects", other.kind_name()))),
    }
    let items = v.elements().ok_or_else(|| bad(what, format!("{name} holds {}, not an array", v.kind_name())))?;
    items.iter().map(|e| object_of(e, what)).collect()
}

/// `ComponentList` (module documentation, AT1).
fn component_list() -> IteratorFn {
    Rc::new(|c: &mut NativeCall<'_>| {
        const WHAT: &str = "Actor.ComponentList";
        let actor = c.this.ok_or_else(|| bad(WHAT, "called without an actor"))?;
        let base = match c.arg(0)? {
            Value::Class(cl) => *cl,
            Value::Object(None) | Value::None => None,
            other => return Err(bad(WHAT, format!("BaseClass holds {}, not a class", other.kind_name()))),
        };
        let Some(base) = base else {
            return Ok(IteratorResult::new(1, Vec::new()));
        };
        let vm: &Vm = c.vm;
        resident(vm, actor, COMPONENT_LIST_NOT_LOADED)?;
        let copy = objects(vm, actor, "Components", WHAT)?;
        let mut items = Vec::new();
        for entry in copy.iter().flatten() {
            let class = vm.space.heap.get(*entry)?.class;
            if is_child_of_checked(vm, class, base, WHAT)? {
                items.push(Value::Object(Some(*entry)));
            }
        }
        let guard: ow_vm::api::IteratorGuard = Rc::new(move |vm: &Vm| {
            resident(vm, actor, COMPONENT_LIST_NOT_LOADED)?;
            if objects(vm, actor, "Components", WHAT)? != copy {
                return Err(NotYet::not_ported(COMPONENTS_CHANGED, GAPS_RECORD).after_partial_writes().into());
            }
            Ok(())
        });
        Ok(IteratorResult::new(1, items).with_guard(guard))
    })
}

/// `IsUsingVehicle` (module documentation, AT2–AT4). Reads only.
fn is_using_vehicle(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Controller.IsUsingVehicle";
    let controller = c.this.ok_or_else(|| bad(WHAT, "called without a controller"))?;
    let check_driven = bool_of(c.arg(0)?, "bCheckDrivenVehicle", WHAT)?;
    let vm: &Vm = c.vm;
    resident(vm, controller, CONTROLLER_NOT_LOADED)?;
    let Some(pawn) = object_scalar(vm, controller, "Pawn", WHAT)? else {
        return Ok(Value::Bool(false));
    };
    let pawn_class = vm.space.heap.get(pawn)?.class;
    if is_a_checked(vm, pawn_class, VEHICLE, WHAT)? {
        return Ok(Value::Bool(true));
    }
    resident(vm, pawn, NOT_LOADED)?;
    let driven = object_scalar(vm, pawn, "DrivenVehicle", WHAT)?;
    if check_driven
        && let Some(dv) = driven
    {
        let dv_class = vm.space.heap.get(dv)?.class;
        return Ok(Value::Bool(is_a_checked(vm, dv_class, VEHICLE, WHAT)?));
    }
    Ok(Value::Bool(false))
}

/// Inline `BeginDeferredReattach` preflight for `Actor.SetOwner`'s owner-visibility refresh (section 3.4 / AT6).
/// Does not inspect `comp.Scene`. Reads only.
fn set_owner_reattach_check(vm: &Vm, component: ObjRef, what: &str) -> Result<(), VmError> {
    let _ = decl_bool_scalar(vm, component, "bNeedsReattach", what)?;
    let Some(comp_owner) = object_scalar(vm, component, "Owner", what)? else {
        return Err(NotYet::not_ported(DEFERRED_REATTACH_QUEUE, GAPS_RECORD).into());
    };
    resident(vm, comp_owner, REATTACH_OWNER_NOT_LOADED)?;
    let b_static = bool_scalar(vm, comp_owner, "bStatic", what)?;
    let b_tick_disabled = bool_scalar(vm, comp_owner, "bTickIsDisabled", what)?;
    let b_delete_me = bool_scalar(vm, comp_owner, "bDeleteMe", what)?;
    let is_default = matches!(vm.space.heap.get(comp_owner)?.origin, Origin::Default { .. });
    if (b_static || b_tick_disabled) && !b_delete_me && !is_default {
        return Err(NotYet::not_ported(REATTACH_OWNER, GAPS_RECORD).into());
    }
    Ok(())
}

/// The components `SetOwner`'s owner-visibility refresh reattaches (module documentation), each checked by
/// [`set_owner_reattach_check`]. Reads only.
fn refresh_plan(vm: &Vm, actor: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    const WHAT: &str = "Actor.SetOwner";
    let all = bool_scalar(vm, actor, "bOnlyOwnerSee", WHAT)?;
    let _ = decl_bool_scalar(vm, actor, "bNetDirty", WHAT)?;
    let mut planned = Vec::new();
    for component in objects(vm, actor, "AllComponents", WHAT)?.into_iter().flatten() {
        let class = vm.space.heap.get(component)?.class;
        if !is_a_checked(vm, class, PRIMITIVE, WHAT)? {
            continue;
        }
        resident(vm, component, COMPONENT_NOT_LOADED)?;
        let only_owner = bool_scalar(vm, component, "bOnlyOwnerSee", WHAT)?;
        let owner_no = bool_scalar(vm, component, "bOwnerNoSee", WHAT)?;
        if !(all || only_owner || owner_no) {
            continue;
        }
        set_owner_reattach_check(vm, component, WHAT)?;
        planned.push(component);
    }
    Ok(planned)
}

/// `SetOwner` (module documentation, AT5–AT6).
fn set_owner_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SetOwner";
    let actor = c.this.ok_or_else(|| bad(WHAT, "called without an actor"))?;
    let owner = object_of(c.arg(0)?, WHAT)?;
    resident(c.vm, actor, ACTOR_NOT_LOADED)?;
    let old = object_scalar(c.vm, actor, "Owner", WHAT)?;
    let _ = bool_scalar(c.vm, actor, "bDeleteMe", WHAT)?;
    if old == owner || crate::actors::is_destroyed(&c.vm.space, actor)? {
        return Ok(Value::None);
    }
    if let Some(new) = owner {
        let mut seen = DetSet::new();
        let mut cursor = Some(new);
        while let Some(cur) = cursor {
            if cur == actor {
                return Ok(Value::None);
            }
            if !seen.insert(cur) {
                break;
            }
            resident(c.vm, cur, ACTOR_NOT_LOADED)?;
            cursor = object_scalar(c.vm, cur, "Owner", WHAT)?;
        }
    }
    if let Some(prev) = old {
        resident(c.vm, prev, ACTOR_NOT_LOADED)?;
    }
    if crate::actors::set_owner_is_noop(c.vm, actor, owner)? {
        return Ok(Value::None);
    }
    // Pre-write schema and reattach preflight before mutating `Owner` or firing `LostChild`/`GainedChild`.
    let _pre_refresh = refresh_plan(c.vm, actor)?;
    let before = crate::pools::Counters::read(c.vm);
    let done = (|| -> Result<(), VmError> {
        if !crate::actors::set_owner_completed(c.vm, actor, owner)? {
            return Ok(());
        }
        // Live post-event refresh on the state `LostChild`/`GainedChild` left (section 3.4 / AT5).
        let post_refresh = refresh_plan(c.vm, actor)?;
        for component in post_refresh {
            write_bool_scalar(c.vm, component, "bNeedsReattach", true, WHAT)?;
        }
        write_bool_scalar(c.vm, actor, "bNetDirty", true, WHAT)
    })();
    done.map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))?;
    Ok(Value::None)
}

/// Binds the four keys (Off only; the caller checks the mode). No pack binds them since `ow-combat` gave up its
/// `IsUsingVehicle` placeholder, so a duplicate is a registration error.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let natives: [(&str, NativeFn); 3] = [
        (MAKE_NOISE, Rc::new(|_: &mut NativeCall<'_>| Ok(Value::None))),
        (IS_USING_VEHICLE, Rc::new(is_using_vehicle)),
        (SET_OWNER, Rc::new(set_owner_native)),
    ];
    for (key, f) in natives {
        vm.register_native(key, f)?;
    }
    vm.register_iterator(COMPONENT_LIST, component_list())
}

#[cfg(test)]
#[path = "actor_take_tests.rs"]
mod tests;
