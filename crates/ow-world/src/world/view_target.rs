//! Owner: lane U3-SANCTUARY-VM-BRINGUP. `Engine.PlayerController.SetViewTarget` in `ParityMode::Off`.
//! AI-assisted (Antigravity / Gemini 4 Neon). **Every rule here is UNVERIFIED in the running game.**
//!
//! **Behavior (`ParityMode::Off` only; `ParityMode::Reference` leaves it unbound and refuses write-free):**
//! - Public UE3 `APlayerController::SetViewTarget(Actor NewViewTarget, optional ViewTargetTransitionParams TransitionParams)`
//!   semantics (UNVERIFIED in BL2):
//!   1. Validates the receiver is a live, resident `Engine.PlayerController` (or subclass) declaring scalar object
//!      property `ViewTarget` (and optional scalar object property `RealViewTarget`).
//!   2. Validates `NewViewTarget` (arg 0) is an object reference (`Value::Object(opt)`). When `Some(target)`, requires
//!      `target` to be resident and derive from `Engine.Actor` (when `Engine.Actor` is loaded in the class table).
//!      If `NewViewTarget` is `None` or points to a destroyed actor (`destroyed` / `bDeleteMe`), falls back to the
//!      receiver `self` (`me`), matching stock UE3's `NewViewTarget = this` fallback (UNVERIFIED).
//!   3. Accepts optional `TransitionParams` (arg 1, `Engine.Camera.ViewTargetTransitionParams` struct); camera blend
//!      transitions are rendering presentation and are not simulated in the headless VM (UNVERIFIED).
//!   4. Writes `self.ViewTarget = Some(resolved)` (and, when `RealViewTarget` is declared as a non-skipped scalar
//!      object property, `self.RealViewTarget = None` when viewing `self` or `resolved.PlayerReplicationInfo` when
//!      viewing another actor carrying a live `Engine.PlayerReplicationInfo`).
//!   5. When `self.PlayerCamera` is set to a live, resident actor declaring `ViewTarget` as a struct with scalar
//!      object field `Target` (and optional `PRI`), updates `PlayerCamera.ViewTarget.{Target, PRI}` as well (UNVERIFIED).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// Clean-room decision record for `PlayerController.SetViewTarget`.
pub const RECORD: &str = "docs/decisions/2026-12/2026-12-08-04-sanctuary-vm-bringup.md";
/// Native key of `Engine.PlayerController.SetViewTarget(Actor, optional ViewTargetTransitionParams)`.
pub const SET_VIEW_TARGET_KEY: &str = "PlayerController.SetViewTarget(object,viewtargettransitionparams)";
/// Native key of `WillowGame.WillowPlayerController.SetViewTarget(Actor, optional ViewTargetTransitionParams)`.
pub const WILLOW_SET_VIEW_TARGET_KEY: &str = "WillowPlayerController.SetViewTarget(object,viewtargettransitionparams)";
/// Native key of `Engine.PlayerController.GetViewTarget()`.
pub const GET_VIEW_TARGET_KEY: &str = "PlayerController.GetViewTarget()";
/// Native key of `Engine.Camera.SetViewTarget(Actor, optional ViewTargetTransitionParams)`.
pub const CAMERA_SET_VIEW_TARGET_KEY: &str = "Camera.SetViewTarget(object,viewtargettransitionparams)";
/// Package declaring `PlayerController.SetViewTarget`, `PlayerController.GetViewTarget`, and `Camera.SetViewTarget`.
pub const ENGINE_PACKAGE: &str = "Engine";
/// Package declaring `WillowPlayerController.SetViewTarget`.
pub const WILLOW_PACKAGE: &str = "WillowGame";

const WHAT: &str = "PlayerController.SetViewTarget";
const WHAT_GET: &str = "PlayerController.GetViewTarget";
const WHAT_CAMERA: &str = "Camera.SetViewTarget";

/// Registers `PlayerController.SetViewTarget`, `WillowPlayerController.SetViewTarget`, `PlayerController.GetViewTarget`,
/// and `Camera.SetViewTarget` in `ParityMode::Off` (keep-existing per package-qualified key). No-op in `ParityMode::Reference`.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if !vm.is_bound_in(ENGINE_PACKAGE, SET_VIEW_TARGET_KEY) {
        vm.register_native_in(ENGINE_PACKAGE, SET_VIEW_TARGET_KEY, Rc::new(set_view_target))?;
    }
    if !vm.is_bound_in(WILLOW_PACKAGE, WILLOW_SET_VIEW_TARGET_KEY) {
        vm.register_native_in(WILLOW_PACKAGE, WILLOW_SET_VIEW_TARGET_KEY, Rc::new(set_view_target))?;
    }
    if !vm.is_bound_in(ENGINE_PACKAGE, GET_VIEW_TARGET_KEY) {
        vm.register_native_in(ENGINE_PACKAGE, GET_VIEW_TARGET_KEY, Rc::new(get_view_target))?;
    }
    if !vm.is_bound_in(ENGINE_PACKAGE, CAMERA_SET_VIEW_TARGET_KEY) {
        vm.register_native_in(ENGINE_PACKAGE, CAMERA_SET_VIEW_TARGET_KEY, Rc::new(camera_set_view_target))?;
    }
    Ok(())
}

fn script(message: impl Into<String>) -> VmError {
    VmError::Script {
        function: WHAT.to_string(),
        message: format!("{WHAT}: {}", message.into()),
    }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn is_resident(vm: &Vm, o: ObjRef) -> bool {
    let Ok(x) = vm.space.heap.get(o) else {
        return false;
    };
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    !(undefined || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short)
}

fn require_resident(vm: &Vm, o: ObjRef, label: &str) -> Result<(), VmError> {
    let _ = vm.space.heap.get(o)?;
    if !is_resident(vm, o) {
        return Err(NotYet::not_ported(
            format!("{WHAT}: {label} is not resident (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn require_scalar_object_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<PropId, VmError> {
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
    if !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(script(format!("{name} is declared as {}, expected an object property", decl.kind.kind_name())));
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

fn optional_scalar_object_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<PropId>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Ok(None);
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
        return Ok(None);
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Ok(None);
    }
    Ok(Some(prop))
}

fn is_actor_destroyed(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let obj = vm.space.heap.get(o)?;
    if obj.destroyed {
        return Ok(true);
    }
    if let Some(prop) = vm.space.prop(obj.class, "bDeleteMe")
        && let Some(decl) = vm.space.classes.decl(prop)
        && decl.array_dim == 1
        && matches!(decl.kind, PropKind::Bool)
        && let Ok(Value::Bool(true)) = vm.space.read(o, PropAddr::scalar(prop))
    {
        return Ok(true);
    }
    Ok(false)
}

/// Native thunk for `Engine.PlayerController.SetViewTarget(Actor, optional ViewTargetTransitionParams)`.
pub fn set_view_target(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "PlayerController.SetViewTarget under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    let target = match c.arg(0)? {
        Value::Object(opt) => *opt,
        Value::None => None,
        other => {
            return Err(script(format!(
                "NewViewTarget argument holds {}, expected an object reference",
                other.kind_name()
            )));
        }
    };
    exec_set_view_target(c.vm, c.this, target)?;
    Ok(Value::None)
}

/// Executes `Engine.PlayerController.SetViewTarget` in `ParityMode::Off`.
/// Refuses write-free in `ParityMode::Reference`.
pub fn exec_set_view_target(vm: &mut Vm, this: Option<ObjRef>, new_view_target: Option<ObjRef>) -> Result<ObjRef, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "PlayerController.SetViewTarget under ParityMode::Reference",
            RECORD,
        )
        .into());
    }

    // Write-free and load-free preflight.
    let me = this.ok_or_else(|| script("called without a PlayerController receiver"))?;
    let me_obj = vm.space.heap.get(me)?;
    if me_obj.destroyed || is_actor_destroyed(vm, me)? {
        return Err(script("receiver PlayerController is destroyed"));
    }
    require_resident(vm, me, "PlayerController receiver")?;

    let self_class = vm.space.heap.get(me)?.class;
    let is_pc = vm
        .space
        .classes
        .by_path("Engine.PlayerController")
        .is_some_and(|pc| vm.space.classes.is_child_of(self_class, pc));
    if !is_pc {
        return Err(script(format!(
            "receiver {} does not derive from Engine.PlayerController",
            class_path(vm, me)
        )));
    }

    let view_target_prop = require_scalar_object_prop(vm, me, "ViewTarget")?;
    let real_view_target_prop = optional_scalar_object_prop(vm, me, "RealViewTarget")?;
    let player_camera_prop = optional_scalar_object_prop(vm, me, "PlayerCamera")?;

    let resolved = match new_view_target {
        None => me,
        Some(target) => {
            let target_obj = vm.space.heap.get(target)?;
            if target_obj.destroyed {
                me
            } else {
                require_resident(vm, target, "NewViewTarget")?;
                let target_class = vm.space.heap.get(target)?.class;
                if let Some(actor_cls) = vm.space.classes.by_path("Engine.Actor")
                    && !vm.space.classes.is_child_of(target_class, actor_cls)
                {
                    return Err(script(format!(
                        "NewViewTarget {} does not derive from Engine.Actor",
                        class_path(vm, target)
                    )));
                }
                if is_actor_destroyed(vm, target)? { me } else { target }
            }
        }
    };

    // Compute optional RealViewTarget (`Engine.PlayerReplicationInfo`, UNVERIFIED stock UE3 rule):
    // when viewing a Pawn (or Actor with a PlayerReplicationInfo), carry its PRI; when viewing self, None.
    let real_view_target_val: Option<ObjRef> = if resolved == me {
        None
    } else if let Some(pri_cls) = vm.space.classes.by_path("Engine.PlayerReplicationInfo")
        && let Some(pri_prop) = optional_scalar_object_prop(vm, resolved, "PlayerReplicationInfo")?
        && let Value::Object(Some(pri)) = vm.space.read(resolved, PropAddr::scalar(pri_prop))?
        && vm
            .space
            .heap
            .get(*pri)
            .is_ok_and(|o| !o.destroyed && vm.space.classes.is_child_of(o.class, pri_cls))
    {
        Some(*pri)
    } else {
        None
    };

    // Inspect optional PlayerCamera and build its updated ViewTarget struct in preflight
    // before mutating `me`, so a read/residency failure on `cam` can never leave `me`
    // partially updated.
    let camera_target_write = if let Some(cam_prop) = player_camera_prop {
        if let Value::Object(Some(cam)) = vm.space.read(me, PropAddr::scalar(cam_prop))? {
            let cam = *cam;
            if vm.space.heap.get(cam).is_ok_and(|o| !o.destroyed)
                && is_resident(vm, cam)
                && !is_actor_destroyed(vm, cam)?
            {
                let cam_class = vm.space.heap.get(cam)?.class;
                if let Some(cam_vt_prop) = vm.space.prop(cam_class, "ViewTarget")
                    && !vm.defs.is_skipped_or_inherited(&vm.space, cam, cam_vt_prop)
                    && let Some(decl) = vm.space.classes.decl(cam_vt_prop)
                    && decl.array_dim == 1
                    && let PropKind::Struct(vt_struct) = decl.kind
                    && let Some(layout) = vm.space.classes.struct_layout(vt_struct)
                    && let Some((slot, field_decl)) = layout
                        .fields()
                        .find(|(_, d)| vm.space.names.text(d.name).eq_ignore_ascii_case("Target"))
                    && field_decl.array_dim == 1
                    && matches!(field_decl.kind, PropKind::Object { .. })
                {
                    let slot = slot as usize;
                    let pri_slot = layout
                        .fields()
                        .find(|(_, d)| vm.space.names.text(d.name).eq_ignore_ascii_case("PRI"))
                        .and_then(|(s, d)| {
                            (d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. })).then_some(s as usize)
                        });
                    let mut vt_val = vm.space.read(cam, PropAddr::scalar(cam_vt_prop))?.clone();
                    if let Value::Struct(s) = &mut vt_val
                        && s.ty == vt_struct
                        && slot < s.fields.len()
                    {
                        let fields = &mut Rc::make_mut(s).fields;
                        fields[slot] = Value::Object(Some(resolved));
                        if let Some(ps) = pri_slot
                            && ps < fields.len()
                        {
                            fields[ps] = Value::Object(real_view_target_val);
                        }
                        Some((cam, cam_vt_prop, vt_val))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    // Apply writes (all pre-validated and pre-built).
    vm.space.write(me, PropAddr::scalar(view_target_prop), Value::Object(Some(resolved)))?;
    if let Some(rvt_prop) = real_view_target_prop {
        vm.space.write(me, PropAddr::scalar(rvt_prop), Value::Object(real_view_target_val))?;
    }
    if let Some((cam, cam_vt_prop, vt_val)) = camera_target_write {
        vm.space.write(cam, PropAddr::scalar(cam_vt_prop), vt_val)?;
    }

    Ok(resolved)
}

/// Native thunk for `Engine.PlayerController.GetViewTarget()`.
pub fn get_view_target(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let vt = exec_get_view_target(c.vm, c.this)?;
    Ok(Value::Object(Some(vt)))
}

/// Executes `Engine.PlayerController.GetViewTarget()` in `ParityMode::Off` (UNVERIFIED stock UE3 rule:
/// returns `self.ViewTarget` if non-None and not destroyed, else `self`). Refuses write-free in `ParityMode::Reference`.
pub fn exec_get_view_target(vm: &Vm, this: Option<ObjRef>) -> Result<ObjRef, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "PlayerController.GetViewTarget under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    let me = this.ok_or_else(|| VmError::Script {
        function: WHAT_GET.to_string(),
        message: format!("{WHAT_GET}: called without a PlayerController receiver"),
    })?;
    let me_obj = vm.space.heap.get(me)?;
    if me_obj.destroyed || is_actor_destroyed(vm, me)? {
        return Err(VmError::Script {
            function: WHAT_GET.to_string(),
            message: format!("{WHAT_GET}: receiver PlayerController is destroyed"),
        });
    }
    require_resident(vm, me, "PlayerController receiver")?;
    let self_class = vm.space.heap.get(me)?.class;
    let is_pc = vm
        .space
        .classes
        .by_path("Engine.PlayerController")
        .is_some_and(|pc| vm.space.classes.is_child_of(self_class, pc));
    if !is_pc {
        return Err(VmError::Script {
            function: WHAT_GET.to_string(),
            message: format!("{WHAT_GET}: receiver {} does not derive from Engine.PlayerController", class_path(vm, me)),
        });
    }
    let view_target_prop = require_scalar_object_prop(vm, me, "ViewTarget")?;
    if let Value::Object(Some(vt)) = vm.space.read(me, PropAddr::scalar(view_target_prop))?
        && vm.space.heap.get(*vt).is_ok_and(|o| !o.destroyed)
        && !is_actor_destroyed(vm, *vt)?
    {
        return Ok(*vt);
    }
    Ok(me)
}

/// Native thunk for `Engine.Camera.SetViewTarget(Actor, optional ViewTargetTransitionParams)`.
pub fn camera_set_view_target(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported("Camera.SetViewTarget under ParityMode::Reference", RECORD).into());
    }
    let cam = c.this.ok_or_else(|| VmError::Script {
        function: WHAT_CAMERA.to_string(),
        message: format!("{WHAT_CAMERA}: called without a Camera receiver"),
    })?;
    let cam_obj = c.vm.space.heap.get(cam)?;
    if cam_obj.destroyed || is_actor_destroyed(c.vm, cam)? {
        return Err(VmError::Script {
            function: WHAT_CAMERA.to_string(),
            message: format!("{WHAT_CAMERA}: receiver Camera is destroyed"),
        });
    }
    require_resident(c.vm, cam, "Camera receiver")?;
    let cam_class = c.vm.space.heap.get(cam)?.class;
    let is_camera = c
        .vm
        .space
        .classes
        .by_path("Engine.Camera")
        .is_some_and(|cls| c.vm.space.classes.is_child_of(cam_class, cls));
    if !is_camera {
        return Err(VmError::Script {
            function: WHAT_CAMERA.to_string(),
            message: format!(
                "{WHAT_CAMERA}: receiver {} does not derive from Engine.Camera",
                class_path(c.vm, cam)
            ),
        });
    }
    let target = match c.arg(0)? {
        Value::Object(opt) => *opt,
        Value::None => None,
        other => {
            return Err(VmError::Script {
                function: WHAT_CAMERA.to_string(),
                message: format!(
                    "{WHAT_CAMERA}: NewViewTarget holds {}, expected an object",
                    other.kind_name()
                ),
            });
        }
    };
    let pc_owner = optional_scalar_object_prop(c.vm, cam, "PCOwner")?
        .and_then(|p| match c.vm.space.read(cam, PropAddr::scalar(p)).ok()? {
            Value::Object(opt) => *opt,
            _ => None,
        });
    let resolved = match target {
        Some(t) if c.vm.space.heap.get(t).is_ok_and(|o| !o.destroyed) && !is_actor_destroyed(c.vm, t)? => {
            require_resident(c.vm, t, "NewViewTarget")?;
            let tc = c.vm.space.heap.get(t)?.class;
            if let Some(actor_cls) = c.vm.space.classes.by_path("Engine.Actor")
                && !c.vm.space.classes.is_child_of(tc, actor_cls)
            {
                return Err(VmError::Script {
                    function: WHAT_CAMERA.to_string(),
                    message: format!(
                        "{WHAT_CAMERA}: NewViewTarget {} does not derive from Engine.Actor",
                        class_path(c.vm, t)
                    ),
                });
            }
            Some(t)
        }
        _ => pc_owner.or(Some(cam)),
    };
    let pri_val = resolved.and_then(|r| {
        if Some(r) == pc_owner {
            return None;
        }
        let pri_cls = c.vm.space.classes.by_path("Engine.PlayerReplicationInfo")?;
        let pri_prop = optional_scalar_object_prop(c.vm, r, "PlayerReplicationInfo").ok()??;
        let Value::Object(Some(pri)) = c.vm.space.read(r, PropAddr::scalar(pri_prop)).ok()? else {
            return None;
        };
        c.vm.space
            .heap
            .get(*pri)
            .is_ok_and(|o| !o.destroyed && c.vm.space.classes.is_child_of(o.class, pri_cls))
            .then_some(*pri)
    });
    let cam_write = if let Some(cam_vt_prop) = c.vm.space.prop(cam_class, "ViewTarget")
        && !c.vm.defs.is_skipped_or_inherited(&c.vm.space, cam, cam_vt_prop)
        && let Some(decl) = c.vm.space.classes.decl(cam_vt_prop)
        && decl.array_dim == 1
        && let PropKind::Struct(vt_struct) = decl.kind
        && let Some(layout) = c.vm.space.classes.struct_layout(vt_struct)
        && let Some((target_slot, field_decl)) = layout
            .fields()
            .find(|(_, d)| c.vm.space.names.text(d.name).eq_ignore_ascii_case("Target"))
        && field_decl.array_dim == 1
        && matches!(field_decl.kind, PropKind::Object { .. })
    {
        let pri_slot = layout
            .fields()
            .find(|(_, d)| c.vm.space.names.text(d.name).eq_ignore_ascii_case("PRI"))
            .and_then(|(s, d)| {
                (d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. })).then_some(s as usize)
            });
        Some((cam_vt_prop, vt_struct, target_slot as usize, pri_slot))
    } else {
        None
    };
    if let Some((cam_vt_prop, vt_struct, target_slot, pri_slot)) = cam_write {
        let mut vt_val = c.vm.space.read(cam, PropAddr::scalar(cam_vt_prop))?.clone();
        if let Value::Struct(s) = &mut vt_val
            && s.ty == vt_struct
            && target_slot < s.fields.len()
        {
            let fields = &mut Rc::make_mut(s).fields;
            fields[target_slot] = Value::Object(resolved);
            if let Some(ps) = pri_slot
                && ps < fields.len()
            {
                fields[ps] = Value::Object(pri_val);
            }
            c.vm.space.write(cam, PropAddr::scalar(cam_vt_prop), vt_val)?;
        }
    }
    Ok(Value::None)
}

#[cfg(test)]
#[path = "view_target_tests.rs"]
mod tests;
