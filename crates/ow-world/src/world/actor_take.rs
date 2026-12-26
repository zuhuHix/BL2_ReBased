//! Owner: lane IMPL-UPDATEAMMOCOUNTS, extended by lane IMPL-ACTOR-TAKE-GAPS. The engine natives link 6's take reaches
//! (`PickupPickupable` -> `GiveTo` -> `AddInventory`), in `ParityMode::Off`: `Actor.ComponentList`, `Actor.MakeNoise`,
//! `Controller.IsUsingVehicle` and `Actor.SetOwner`. AI-assisted (Claude Code / Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_UPDATE_AMMO_COUNTS_AND_TAKE.md` sections 3.3, 3.4, 3.5
//! and 3.7 (#785) and `docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md` section 3 (decision `2026-12-05-89`,
//! implemented in decision `2026-12-05-92`) alone; this lane did not read the executable. **Every rule is UNVERIFIED in
//! the running game.** Reference binds nothing (the stub policy answers).
//!
//! - **`ComponentList(BaseClass, out Component)`** (3.3 / AT1): a None class iterates nothing; otherwise lazily walks
//!   the resident actor's live scalar `Components` (array of objects) by index via
//!   [`IteratorResult::lazy_including_pending_kill`], yielding each non-None entry whose class is `BaseClass` or below
//!   it by the class table only. Appends and removals performed by the loop body take effect on the live array.
//! - **`MakeNoise(Loudness, NoiseType)`** (3.4): exact no-op.
//! - **`IsUsingVehicle(bCheckDrivenVehicle)`** (3.5 / AT2–AT4): exhaustive across all 21 cooked `Pawn` subclasses (11
//!   non-`Vehicle` return false, 10 `Engine.Vehicle` subclasses return true). No `Pawn`: false. Unloaded, failed, or
//!   slotless `Pawn`: `NotPorted` ([`NOT_LOADED`]) checked before `Engine.Vehicle` ancestry. If `Pawn` is an
//!   `Engine.Vehicle` (or subclass): true without reading `DrivenVehicle`. Else if `bCheckDrivenVehicle` is false:
//!   false without checking `DrivenVehicle`. Else reads scalar `DrivenVehicle` (object): if non-None, returns whether
//!   `DrivenVehicle` is an `Engine.Vehicle` (by heap class chain, without loading `DrivenVehicle`'s slots); else false.
//! - **`SetOwner(NewOwner)`** (3.7 / AT5–AT6): `ow_world::actors::set_owner`'s rule, then when it completes, live
//!   post-event owner-visibility refresh on `AllComponents` (no pre-event snapshot comparison: changes made by
//!   `LostChild`/`GainedChild` to `AllComponents`, component `Owner`, or visibility flags are applied live), followed by
//!   `bNetDirty = true`. For each non-None `Engine.PrimitiveComponent` (or subclass) in `AllComponents` when
//!   `actor.bOnlyOwnerSee`, `comp.bOnlyOwnerSee`, or `comp.bOwnerNoSee` is set, inline deferred reattach sets
//!   `comp.bNeedsReattach = true`: when `comp.Owner` is None it stops with `NotPorted` ([`DEFERRED_REATTACH_QUEUE`],
//!   global deferred-reattach list not ported; `comp.Scene` is never read); when `comp.Owner` is non-None, an
//!   unloaded/slotless owner stops with `NotPorted` ([`REATTACH_OWNER_NOT_LOADED`]) and a non-template, non-pending-kill
//!   live owner with `bStatic` or `bTickIsDisabled` and `!bDeleteMe` stops with `NotPorted` ([`REATTACH_OWNER`],
//!   immediate component update not ported). When neither `LostChild` nor `GainedChild` can execute, pre-write refresh
//!   preflight runs before `set_owner_completed`; when a callback may run, component-dependent refresh checks defer
//!   until the live post-event refresh; any refusal after the first write carries `after_partial_writes`.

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
        resident(c.vm, actor, COMPONENT_LIST_NOT_LOADED)?;
        let _ = objects(c.vm, actor, "Components", WHAT)?;
        let index = std::cell::Cell::new(0usize);
        let step: ow_vm::api::IteratorStep = Rc::new(move |vm: &Vm| {
            loop {
                resident(vm, actor, COMPONENT_LIST_NOT_LOADED)?;
                let current = objects(vm, actor, "Components", WHAT)?;
                let i = index.get();
                if i >= current.len() {
                    return Ok(None);
                }
                index.set(i + 1);
                let Some(entry) = current[i] else {
                    continue;
                };
                let class = vm.space.heap.get(entry)?.class;
                if is_child_of_checked(vm, class, base, WHAT)? {
                    return Ok(Some(Value::Object(Some(entry))));
                }
            }
        });
        Ok(IteratorResult::lazy_including_pending_kill(1, step))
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
    resident(vm, pawn, NOT_LOADED)?;
    let pawn_class = vm.space.heap.get(pawn)?.class;
    if is_a_checked(vm, pawn_class, VEHICLE, WHAT)? {
        return Ok(Value::Bool(true));
    }
    if !check_driven {
        return Ok(Value::Bool(false));
    }
    if let Some(dv) = object_scalar(vm, pawn, "DrivenVehicle", WHAT)? {
        let dv_class = vm.space.heap.get(dv)?.class;
        return Ok(Value::Bool(is_a_checked(vm, dv_class, VEHICLE, WHAT)?));
    }
    Ok(Value::Bool(false))
}

/// Whether `start` (or any outer on its chain) is a class default or archetype template (reads only).
fn is_template_owner(vm: &Vm, start: ObjRef) -> Result<bool, VmError> {
    let mut seen = DetSet::new();
    let mut cursor = Some(start);
    while let Some(o) = cursor.filter(|&o| seen.insert(o)) {
        let obj = vm.space.heap.get(o)?;
        if matches!(obj.origin, Origin::Default { .. }) {
            return Ok(true);
        }
        if obj
            .object_flags
            .is_some_and(|flags| (flags & ow_package::tables::RF_TEMPLATE_MASK) != 0)
        {
            return Ok(true);
        }
        if obj.outer.is_none() && obj.package_outer_template == Some(true) {
            return Ok(true);
        }
        cursor = obj.outer;
    }
    Ok(false)
}

/// Inline deferred-reattach preflight for `Actor.SetOwner`'s owner-visibility refresh (section 3.4 / AT6).
/// Does not inspect `comp.Scene`. Reads only.
fn set_owner_reattach_check(vm: &Vm, component: ObjRef, what: &str) -> Result<(), VmError> {
    let _ = decl_bool_scalar(vm, component, "bNeedsReattach", what)?;
    let Some(comp_owner) = object_scalar(vm, component, "Owner", what)? else {
        if super::component_setters::deferred_reattach_enabled(vm)? {
            return Ok(());
        }
        return Err(NotYet::not_ported(DEFERRED_REATTACH_QUEUE, GAPS_RECORD).into());
    };
    resident(vm, comp_owner, REATTACH_OWNER_NOT_LOADED)?;
    let b_static = bool_scalar(vm, comp_owner, "bStatic", what)?;
    let b_tick_disabled = bool_scalar(vm, comp_owner, "bTickIsDisabled", what)?;
    let b_delete_me = bool_scalar(vm, comp_owner, "bDeleteMe", what)?;
    let is_pending_kill = vm.space.heap.get(comp_owner)?.destroyed;
    let is_template = is_template_owner(vm, comp_owner)?;
    if (b_static || b_tick_disabled) && !b_delete_me && !is_pending_kill && !is_template {
        if super::component_setters::deferred_reattach_enabled(vm)? {
            return Ok(());
        }
        return Err(NotYet::not_ported(REATTACH_OWNER, GAPS_RECORD).into());
    }
    Ok(())
}

/// Whether `target` has (or, with unloaded class code, may have) a runnable `name` event callback. Reads only.
fn may_run_owner_event(vm: &Vm, target: Option<ObjRef>, name: &str) -> Result<bool, VmError> {
    let Some(o) = target else {
        return Ok(false);
    };
    let x = vm.space.heap.get(o)?;
    Ok(!matches!(vm.find_loaded_method(x.class, name, x.state), Some(None)))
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
    let callback_may_run =
        may_run_owner_event(c.vm, old, "LostChild")? || may_run_owner_event(c.vm, owner, "GainedChild")?;
    if !callback_may_run {
        // No `LostChild`/`GainedChild` callback can intervene: run the refresh preflight write-free before mutating
        // `Owner`.
        let _pre_refresh = refresh_plan(c.vm, actor)?;
    }
    let before = crate::pools::Counters::read(c.vm);
    let done = (|| -> Result<(), VmError> {
        if !crate::actors::set_owner_completed(c.vm, actor, owner)? {
            return Ok(());
        }
        // Live post-event refresh on the state `LostChild`/`GainedChild` left (section 3.4 / AT5).
        let post_refresh = refresh_plan(c.vm, actor)?;
        for component in post_refresh {
            write_bool_scalar(c.vm, component, "bNeedsReattach", true, WHAT)?;
            super::component_setters::maybe_record_reattach(c.vm, component, WHAT)?;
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
