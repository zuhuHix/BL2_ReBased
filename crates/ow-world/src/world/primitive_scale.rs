//! Owner: lane IMPL-SETSCALE (updated by IMPL-ATTR-BALANCED-AND-WORLD-MISC-GAPS, decision 2026-12-05-110).
//! `PrimitiveComponent.SetScale(NewScale)` in `ParityMode::Off`, from docs/verification/NATIVE_PRIMITIVE_SETSCALE.md
//! section 3 and docs/verification/NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 5 (clean room). AI-assisted
//! (Claude Code / Antigravity). **Every rule here is UNVERIFIED in the running game.** Reference binds nothing, so the
//! VM's stub policy answers there.
//!
//! Neither `PrimitiveComponent.SetScale` nor `ActorComponent.BeginDeferredUpdateTransform` performs any lazy package
//! loads; all 6 `PrimitiveComponent.UpdateTransform` overrides and all 23 `Actor.ForceUpdateComponents(false)` overrides
//! are read (`NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md` section 5, UNVERIFIED in game).
//!
//! The preflight writes, loads and draws nothing, and each refusal comes before any write:
//! 1. no receiver, or an argument that is not a float: `VmError::Script`;
//! 2. an unloaded/failed receiver: `NotYet { LayerAbsent("ow-defs") }` (host residency boundary);
//! 3. the declarations: the component's scalar (`array_dim == 1`) `Scale` (float), `bNeedsUpdateTransform` and
//!    `bAttached` (bools) and `Owner` (an object reference), and with a resident owner its scalar `bStatic`,
//!    `bTickIsDisabled` and `bDeleteMe` (bools). Anything else is `VmError::Script`;
//! 4. `NewScale` equal to `Scale` (a float inequality: a NaN counts as a change): nothing at all;
//! 5. the deferred transform update:
//!    - [`OWN_UPDATE`] (`NotPorted`): no `Owner` and `bAttached` (render/physics/bounds `UpdateTransform` not ported);
//!    - [`UNLOADED_OWNER`] (`LayerAbsent("ow-defs")`): an owner the store has not loaded;
//!    - [`OWNER_UPDATE`] (`NotPorted`): an owner where `(bStatic || bTickIsDisabled) && !bDeleteMe &&
//!      !HasAnyFlags(RF_PendingKill | RF_ClassDefaultObject | RF_ArchetypeObject)`, unless the owner is a plain
//!      `Engine.Actor` (not one of the specialized `ForceUpdateComponents` overrides) whose declared `Components` array
//!      has no non-`None` entries;
//! 6. the writes: `Scale` := `NewScale`, then `bNeedsUpdateTransform` := true.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The native's registry key.
pub const SET_SCALE: &str = "PrimitiveComponent.SetScale(float)";
/// The original record of the rule.
pub const RECORD: &str = "NATIVE_PRIMITIVE_SETSCALE.md";
/// The follow-up analysis record closing the 4 `NotRead`s and `Owner` object-flag predicate (decision 2026-12-05-110).
pub const RECORD_GAPS: &str = "NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md";
/// The host residency layer named by unloaded component/owner refusals.
pub const RESIDENCY_LAYER: &str = "ow-defs";
/// The two unported deferred-transform updates, and an unloaded owner.
pub const OWN_UPDATE: &str = "SetScale: the deferred transform update: the component's own transform update";
pub const OWNER_UPDATE: &str = "SetScale: the deferred transform update: the owner's component update";
pub const UNLOADED_OWNER: &str =
    "SetScale: the deferred transform update: an owner the store has not loaded (a load is a write)";
const UNIT: &str = "SetScale";

/// Specialized `ForceUpdateComponents(false)` override subtrees (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md §5.3).
/// Only classes outside these subtrees may skip `ForceUpdateComponents` on an empty `Components` array.
const SPECIALIZED_FORCE_UPDATE_CLASSES: [&str; 10] = [
    "Engine.NavigationPoint",
    "Engine.Terrain",
    "Engine.StaticMeshCollectionActor",
    "Engine.BlockingMeshCollectionActor",
    "WillowGame.WorldSoundManager",
    "AkAudio.AkAmbientSound",
    "Engine.SplineLoftActor",
    "Engine.AmbientSound",
    "Engine.Vehicle",
    "Engine.Volume",
];

/// Binds the native (module documentation); the caller binds it in Off only.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    vm.register_native(SET_SCALE, Rc::new(set_scale))
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message: format!("{UNIT}: {message}") }
}

fn unloaded(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = !matches!(x.origin, Origin::Runtime)
        && vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless)
}

/// Whether `owner` carries `RF_PendingKill` (`destroyed`) or `RF_ClassDefaultObject` (`Origin::Default` / `Default__`),
/// matching `BeginDeferredUpdateTransform`'s `HasAnyFlags(RF_PendingKill | RF_ClassDefaultObject | RF_ArchetypeObject)`
/// skip predicate (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 5.1, UNVERIFIED in game).
fn owner_has_skip_flags(vm: &Vm, owner: ObjRef) -> Result<bool, VmError> {
    let obj = vm.space.heap.get(owner)?;
    if obj.destroyed || matches!(obj.origin, Origin::Default { .. }) {
        return Ok(true);
    }
    Ok(vm.space.names.text(obj.name).starts_with("Default__"))
}

fn is_specialized_force_update(vm: &Vm, owner: ObjRef) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(owner)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else { break };
        let path = l.path().as_str();
        if SPECIALIZED_FORCE_UPDATE_CLASSES.iter().any(|s| s.eq_ignore_ascii_case(path)) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

/// Whether `owner` inherits plain `Actor.ForceUpdateComponents` and declares a scalar `Components` array containing
/// zero non-`None` entries (so `Actor.ForceUpdateComponents(false)` is an exact no-op; §5.3).
fn owner_has_empty_components(vm: &Vm, owner: ObjRef) -> Result<bool, VmError> {
    if is_specialized_force_update(vm, owner)? {
        return Ok(false);
    }
    let class = vm.space.heap.get(owner)?.class;
    let Some(p) = vm.space.prop(class, "Components") else {
        return Ok(false);
    };
    let ok = vm.space.classes.decl(p).is_some_and(|d| {
        d.array_dim == 1 && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
    });
    if !ok {
        return Ok(false);
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, owner, p) {
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.Components was skipped when decoded", vm.space.classes.layout(class).path()),
            RECORD_GAPS,
        )
        .into());
    }
    match vm.space.read(owner, PropAddr::scalar(p))? {
        Value::Array(items) => Ok(items.iter().all(|v| matches!(v, Value::Object(None) | Value::None))),
        _ => Ok(false),
    }
}

/// The declared scalar (`array_dim == 1`) kind of `name` on `o`'s class, which must be `want` (by its variant).
fn declared(vm: &Vm, o: ObjRef, name: &str, want: fn(&PropKind) -> bool) -> Result<PropAddr, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let path = || vm.space.classes.layout(class).path().to_string();
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} declares no {name}", path())))?;
    if !vm.space.classes.decl(p).is_some_and(|d| d.array_dim == 1 && want(&d.kind)) {
        return Err(script(format!("{}.{name} is not declared as the native reads it", path())));
    }
    // The slot must be there, so the commit's write cannot fail.
    let a = PropAddr::scalar(p);
    vm.space.read(o, a)?;
    Ok(a)
}

fn is_float(k: &PropKind) -> bool {
    matches!(k, PropKind::Float)
}
fn is_bool(k: &PropKind) -> bool {
    matches!(k, PropKind::Bool)
}
fn is_object(k: &PropKind) -> bool {
    matches!(k, PropKind::Object { .. })
}

fn check_not_skipped(vm: &Vm, o: ObjRef, a: PropAddr, name: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, a.prop) {
        let class = vm.space.heap.get(o)?.class;
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.{name} was skipped when decoded", vm.space.classes.layout(class).path()),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn read_bool(vm: &Vm, o: ObjRef, a: PropAddr, name: &str) -> Result<bool, VmError> {
    check_not_skipped(vm, o, a, name)?;
    match vm.space.read(o, a)? {
        Value::Bool(b) => Ok(*b),
        other => Err(script(format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

/// The preflight (module documentation, steps 2 to 5): the two writes to make, or none.
pub fn plan(vm: &Vm, component: ObjRef, new_scale: f32) -> Result<Option<[(PropAddr, Value); 2]>, VmError> {
    if unloaded(vm, component)? {
        return Err(NotYet::layer_absent(
            format!("{UNIT}: the component is an unloaded handle (a load is a write)"),
            RESIDENCY_LAYER,
            RECORD_GAPS,
        )
        .into());
    }
    let scale = declared(vm, component, "Scale", is_float)?;
    let needs = declared(vm, component, "bNeedsUpdateTransform", is_bool)?;
    let attached = declared(vm, component, "bAttached", is_bool)?;
    let owner_at = declared(vm, component, "Owner", is_object)?;
    check_not_skipped(vm, component, scale, "Scale")?;
    let current = match vm.space.read(component, scale)? {
        Value::Float(f) => *f,
        other => return Err(script(format!("Scale holds {}, not a float", other.kind_name()))),
    };
    check_not_skipped(vm, component, owner_at, "Owner")?;
    let owner = match vm.space.read(component, owner_at)? {
        Value::Object(o) => *o,
        other => return Err(script(format!("Owner holds {}, not an object reference", other.kind_name()))),
    };
    // The owner's declarations are checked whether or not the scale changes: the path with an owner reads them.
    let owner_flags = match owner {
        Some(o) if unloaded(vm, o)? => None,
        Some(o) => Some((
            o,
            declared(vm, o, "bStatic", is_bool)?,
            declared(vm, o, "bTickIsDisabled", is_bool)?,
            declared(vm, o, "bDeleteMe", is_bool)?,
        )),
        None => None,
    };
    if new_scale == current {
        return Ok(None);
    }
    match (owner, owner_flags) {
        (None, _) => {
            if read_bool(vm, component, attached, "bAttached")? {
                return Err(NotYet::not_ported(OWN_UPDATE, RECORD_GAPS).into());
            }
        }
        (Some(_), None) => return Err(NotYet::layer_absent(UNLOADED_OWNER, RESIDENCY_LAYER, RECORD_GAPS).into()),
        (Some(_), Some((o, stat, tick, delete))) => {
            let fixed = read_bool(vm, o, stat, "bStatic")? || read_bool(vm, o, tick, "bTickIsDisabled")?;
            if fixed
                && !read_bool(vm, o, delete, "bDeleteMe")?
                && !owner_has_skip_flags(vm, o)?
                && !owner_has_empty_components(vm, o)?
            {
                return Err(NotYet::not_ported(OWNER_UPDATE, RECORD_GAPS).into());
            }
        }
    }
    // Both slots were read above with their declared kinds, so neither write can fail after the other.
    Ok(Some([(scale, Value::Float(new_scale)), (needs, Value::Bool(true))]))
}

fn set_scale(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = c.this.ok_or_else(|| script("called with no component".to_string()))?;
    let new_scale = match c.arg(0)? {
        Value::Float(f) => *f,
        other => return Err(script(format!("NewScale holds {}, not a float", other.kind_name()))),
    };
    if let Some(writes) = plan(c.vm, component, new_scale)? {
        for (a, v) in writes {
            c.vm.space.write(component, a, v)?;
        }
    }
    Ok(Value::None)
}

#[cfg(test)]
#[path = "primitive_scale_tests.rs"]
mod tests;
