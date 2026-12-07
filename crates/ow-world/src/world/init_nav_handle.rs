//! Owner: lane H-WORLD-TICK2. `Controller.InitNavigationHandle()` and `WillowMind.InitNavigationHandle()` in
//! `ParityMode::Off`, coded clean-room from `docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` section 1
//! alone. AI-assisted (Antigravity / Gemini 4 Neon). **Every rule is UNVERIFIED in the running game.**
//!
//! **Behavior (`ParityMode::Off` only; `ParityMode::Reference` leaves both unbound and refuses write-free):**
//! 1. `Controller.InitNavigationHandle`:
//!    - Reads `self.NavigationHandleClass`.
//!    - If `None`: returns without modifying `self.NavigationHandle` (preserving any existing handle).
//!    - Otherwise: verifies `NavigationHandleClass` is resident (no lazy package load; an unloaded class package is a
//!      host residency boundary `NotYet::not_ported`), constructs a new object of `NavigationHandleClass` initialized
//!      from its CDO with `Outer = self` and an auto-numbered runtime name, casts it to `Engine.NavigationHandle`
//!      (yielding `None` if it does not derive from `Engine.NavigationHandle`, while still constructing the object),
//!      and writes the cast result to `self.NavigationHandle`.
//! 2. `WillowMind.InitNavigationHandle` (dispatched virtually for any `WillowGame.WillowMind` or subclass):
//!    - Executes `Controller.InitNavigationHandle` above,
//!    - Reads `self.NavigationHandle`, casts it to `WillowGame.WillowNavigationHandle`, and writes the cast result to
//!      `self.WillowNav` (`None` if `NavigationHandle` is `None` or not a `WillowNavigationHandle`).

use std::rc::Rc;

use ow_core::{NotYet, PackageName, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::world::mapload::game_info::WriteMark;

/// Clean-room record for `InitNavigationHandle`.
pub const RECORD: &str = "docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md (section 1)";
/// Native key of `Engine.Controller.InitNavigationHandle()`.
pub const CONTROLLER_KEY: &str = "Controller.InitNavigationHandle()";
/// Native key of `WillowGame.WillowMind.InitNavigationHandle()` (when declared directly).
pub const WILLOW_MIND_KEY: &str = "WillowMind.InitNavigationHandle()";
/// Package declaring `Controller.InitNavigationHandle`.
pub const ENGINE_PACKAGE: &str = "Engine";
/// Package declaring `WillowMind`.
pub const WILLOW_GAME_PACKAGE: &str = "WillowGame";

const WHAT: &str = "Controller.InitNavigationHandle";

/// Registers `Controller.InitNavigationHandle` and `WillowMind.InitNavigationHandle` in `ParityMode::Off`
/// (keep-existing per package-qualified key). No-op in `ParityMode::Reference`.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if !vm.is_bound_in(ENGINE_PACKAGE, CONTROLLER_KEY) {
        vm.register_native_in(ENGINE_PACKAGE, CONTROLLER_KEY, Rc::new(init_navigation_handle))?;
    }
    if !vm.is_bound_in(WILLOW_GAME_PACKAGE, WILLOW_MIND_KEY) {
        vm.register_native_in(WILLOW_GAME_PACKAGE, WILLOW_MIND_KEY, Rc::new(init_navigation_handle))?;
    }
    Ok(())
}

fn script(message: impl Into<String>) -> VmError {
    VmError::Script { function: WHAT.to_string(), message: format!("{WHAT}: {}", message.into()) }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn require_resident(vm: &Vm, o: ObjRef, label: &str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if undefined || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_ported(
            format!("{WHAT}: {label} is not resident (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn require_scalar_prop(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    check_kind: impl FnOnce(&PropKind) -> bool,
    expected: &str,
) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let prop = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script(format!("{} declares no {name}", class_path(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    if !check_kind(&decl.kind) {
        return Err(script(format!("{name} is declared as {}, expected {expected}", decl.kind.kind_name())));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD,
        )
        .into());
    }
    Ok(prop)
}

/// Native thunk for `Controller.InitNavigationHandle()` and `WillowMind.InitNavigationHandle()`.
pub fn init_navigation_handle(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    exec(c.vm, c.this)?;
    Ok(Value::None)
}

/// Executes `Controller.InitNavigationHandle` (and the `WillowMind` override when `this` derives from
/// `WillowGame.WillowMind`). Refuses write-free in `ParityMode::Reference`.
pub fn exec(vm: &mut Vm, this: Option<ObjRef>) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "Controller.InitNavigationHandle under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    let me = this.ok_or_else(|| script("called without a Controller receiver"))?;
    require_resident(vm, me, "Controller receiver")?;

    let self_class = vm.space.heap.get(me)?.class;
    let is_controller = vm
        .space
        .classes
        .by_path("Engine.Controller")
        .is_some_and(|c| vm.space.classes.is_child_of(self_class, c));
    if !is_controller {
        return Err(script(format!("receiver {} does not derive from Engine.Controller", class_path(vm, me))));
    }
    let is_willow_mind = vm
        .space
        .classes
        .by_path("WillowGame.WillowMind")
        .is_some_and(|w| vm.space.classes.is_child_of(self_class, w));

    // Write-free and load-free preflight: validate all properties and class residency before any allocation or write.
    let nav_class_prop = require_scalar_prop(
        vm,
        me,
        "NavigationHandleClass",
        |k| matches!(k, PropKind::Class { .. }),
        "a class property",
    )?;
    let nav_handle_prop = require_scalar_prop(
        vm,
        me,
        "NavigationHandle",
        |k| matches!(k, PropKind::Object { .. }),
        "an object property",
    )?;
    let willow_nav_prop = if is_willow_mind {
        Some(require_scalar_prop(
            vm,
            me,
            "WillowNav",
            |k| matches!(k, PropKind::Object { .. }),
            "an object property",
        )?)
    } else {
        None
    };

    let nav_class: Option<ClassId> = match vm.space.read(me, PropAddr::scalar(nav_class_prop))? {
        Value::Class(opt) => *opt,
        Value::Object(None) | Value::None => None,
        other => {
            return Err(script(format!(
                "NavigationHandleClass holds {}, expected a class reference",
                other.kind_name()
            )));
        }
    };

    let handle_class_info = if let Some(cid) = nav_class {
        let layout = vm.space.classes.get_layout(cid).ok_or_else(|| {
            NotYet::not_ported(
                format!("{WHAT}: NavigationHandleClass {cid:?} has no class layout (not resident)"),
                RECORD,
            )
        })?;
        let path_str = layout.path().as_str().to_string();
        let pkg_str = layout.path().package().to_string();
        let defined = layout.is_defined();
        if !defined {
            let pkg_loaded = PackageName::parse(&pkg_str)
                .ok()
                .is_some_and(|name| vm.defs.packages().is_loaded(&name));
            if !pkg_loaded {
                return Err(NotYet::not_ported(
                    format!("{WHAT}: NavigationHandleClass {path_str} is not resident (package {pkg_str} not loaded)"),
                    RECORD,
                )
                .into());
            }
        }
        Some((cid, path_str, defined))
    } else {
        if is_willow_mind {
            // WillowMind step 2 reads existing NavigationHandle even when NavigationHandleClass == None.
            let existing = match vm.space.read(me, PropAddr::scalar(nav_handle_prop))? {
                Value::Object(opt) => *opt,
                other => {
                    return Err(script(format!(
                        "NavigationHandle holds {}, expected an object",
                        other.kind_name()
                    )));
                }
            };
            if let Some(h) = existing {
                require_resident(vm, h, "existing NavigationHandle")?;
            }
        }
        None
    };

    // Commit: track writes/loads so any unexpected error after a write carries `stopped after partial writes: `.
    let mark = WriteMark::now(vm);

    if let Some((cid, path_str, was_defined)) = handle_class_info {
        let cdo = vm.defs.class_default(&mut vm.space, &path_str);
        vm.log.extend(vm.defs.take_log());
        let defaults = match cdo {
            Ok(d) => Some(d),
            Err(_) if was_defined && vm.defs.packages().loaded_count() == 0 => None,
            Err(e) => return Err(mark.mark_all(vm, VmError::from(e))),
        };
        let made = vm.instantiate(cid, "").map_err(|e| mark.mark_all(vm, e))?;
        if let Some(d) = defaults {
            let slots = match vm.space.heap.get(d) {
                Ok(o) => o.slots.clone(),
                Err(e) => return Err(mark.mark_all(vm, e.into())),
            };
            match vm.space.heap.get_mut(made) {
                Ok(obj) => {
                    obj.slots = slots;
                    obj.outer = Some(me);
                }
                Err(e) => return Err(mark.mark_all(vm, e.into())),
            }
            vm.defs.inherit_skipped_taints(&vm.space, made, d);
        } else {
            match vm.space.heap.get_mut(made) {
                Ok(obj) => obj.outer = Some(me),
                Err(e) => return Err(mark.mark_all(vm, e.into())),
            }
        }

        // Cast the newly constructed object to Engine.NavigationHandle (if not derived from it, cast yields None).
        let nav_base = vm.space.classes.by_path("Engine.NavigationHandle");
        let cast_nav = nav_base
            .is_some_and(|base| vm.space.classes.is_child_of(cid, base))
            .then_some(made);
        vm.space
            .write(me, PropAddr::scalar(nav_handle_prop), Value::Object(cast_nav))
            .map_err(|e| mark.mark_all(vm, e.into()))?;
    }

    if let Some(wn_prop) = willow_nav_prop {
        let current_nav = match vm
            .space
            .read(me, PropAddr::scalar(nav_handle_prop))
            .map_err(|e| mark.mark_all(vm, e.into()))?
        {
            Value::Object(opt) => *opt,
            other => {
                return Err(mark.mark_all(
                    vm,
                    script(format!("NavigationHandle holds {}, expected an object", other.kind_name())),
                ));
            }
        };
        let willow_nav_base = vm.space.classes.by_path("WillowGame.WillowNavigationHandle");
        let cast_willow_nav = match (current_nav, willow_nav_base) {
            (Some(h), Some(base)) => {
                let hc = vm.space.heap.get(h).map_err(|e| mark.mark_all(vm, e.into()))?.class;
                vm.space.classes.is_child_of(hc, base).then_some(h)
            }
            _ => None,
        };
        vm.space
            .write(me, PropAddr::scalar(wn_prop), Value::Object(cast_willow_nav))
            .map_err(|e| mark.mark_all(vm, e.into()))?;
    }

    Ok(())
}

#[cfg(test)]
#[path = "init_nav_handle_tests.rs"]
mod tests;
