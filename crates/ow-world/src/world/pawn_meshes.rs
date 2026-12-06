//! Owner: lane IMPL-INIT-PAWN-MESHES (decision 2026-11-19-134; updated by lane
//! IMPL-WORLD-PAWN-MESHES-ONLINE-MISSION-NUMBERS-GAPS, decision 2026-12-05-100). `WillowPawn.InitializePawnMeshes()`
//! and `WillowPlayerPawn.InitializePawnMeshes()`, slice link 1's stop in `maya:8` (`ApplyBodyClassStartingValues`).
//! AI-assisted (Claude Code / Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_INIT_PAWN_MESHES.md` and
//! `docs/verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` §2 alone; this lane did not read the
//! executable. **Every rule is UNVERIFIED in the running game.** Off only: `World::new` binds both keys outside
//! Reference, first-wins, and Reference keeps the VM's stub policy.
//!
//! **One rule under both keys** (the note's section 1: the player pawn's override only forwards). Preflight, in order,
//! writing nothing and loading nothing (class lookups read the class table alone):
//! 1. **The receiver:** no receiver, or a class that is not `WillowGame.WillowPawn` or a subclass, is a
//!    `VmError::Script` ([`UNIT`], "called with no pawn" / "<class path> is not a WillowPawn"). A receiver no longer in
//!    the heap is the heap's own error.
//! 2. **The helper class** `Engine.InstanceDataHelper` not in the class table: `NotYet { NotPorted }`, [`NO_HELPER`]
//!    (host state; `Engine.InstanceDataHelper` is always compiled into `Engine` in the real game).
//! 3. **The body class:** the class must declare scalar (`array_dim == 1`) object `BodyClass` ([`no_body_class`]),
//!    holding an object reference ([`body_class_kind`]). None: nothing. An unloaded or failed definition handle:
//!    `NotYet { NotPorted }`, [`lazy_body_class`], and nothing is loaded (the native performs zero lazy loads).
//! 4. **The attachments:** `BodyComposition` must be a scalar struct holding a scalar `Attachments` array
//!    ([`no_attachments`]). Empty: nothing, which also covers the root-motion writes inside the gate.
//! 5. **A non-empty list:** runs `crate::world::body_composition` (`NATIVE_INITIALIZE_BODY_COMPOSITION.md`) on the
//!    pawn's `InstanceDataState` and `ReplicatedInstanceDataState`, mode 0. After the build's preflight succeeds and
//!    before its first write, if `BodyClass.UseRootMotion` or `BodyClass.UseRootRotation` is true, preflights
//!    `Pawn.Mesh` (declared scalar object, non-None, resident, declaring scalar byte `RootMotionMode` and/or
//!    `RootMotionRotationMode` with dry-run `check_write_in`). After the build commits, writes
//!    `Mesh.RootMotionMode = 3` (`RMM_Accel`) when `UseRootMotion` and `Mesh.RootMotionRotationMode = 1`
//!    (`RMRM_RotateActor`) when `UseRootRotation`.
//!
//! **Writes:** the build's writes in order, followed by the root-motion byte writes when requested, all under the write
//! tracker; steps 1 to 4 and the root-motion preflight write and load nothing, so a refusal there carries no
//! "stopped after partial writes" prefix.

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::pools::{Counters, after_counted_writes, object_path};

/// The two native keys, as the installed declarations carry them.
pub const KEYS: [&str; 2] = ["WillowPawn.InitializePawnMeshes()", "WillowPlayerPawn.InitializePawnMeshes()"];
/// The analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_INIT_PAWN_MESHES.md";
/// The gaps note settling `NO_HELPER`, unloaded `BodyClass`, and root-motion writes.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md";
/// The receiver's class.
pub const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
/// The helper class the native checks first.
pub const HELPER: &str = "Engine.InstanceDataHelper";
/// The function named in the `VmError::Script` errors.
pub const UNIT: &str = "WillowPawn.InitializePawnMeshes";
/// Step 2's `NotYet { NotPorted }`.
pub const NO_HELPER: &str = "WillowPawn.InitializePawnMeshes: the Engine.InstanceDataHelper class is not loaded";
/// Step 5's `NotYet { LayerAbsent }` text (retained for reference).
pub const BUILD: &str = "WillowPawn.InitializePawnMeshes: the body composition build (InstanceDataHelper.InitializeBodyComposition: \
                         component instancing and attachment to the pawn's mesh)";
/// `ERootMotionMode.RMM_Accel` written to `Pawn.Mesh.RootMotionMode` when `BodyClass.UseRootMotion` is set
/// (`NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` §2.2; UNVERIFIED in game).
pub const RMM_ACCEL: u8 = 3;
/// `ERootMotionRotationMode.RMRM_RotateActor` written to `Pawn.Mesh.RootMotionRotationMode` when
/// `BodyClass.UseRootRotation` is set (`NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` §2.2; UNVERIFIED in game).
pub const RMRM_ROTATE_ACTOR: u8 = 1;
/// Its layer.
pub const LAYER: &str = "a component and mesh layer (instancing components from templates, socket attachment)";

/// Step 1's message for a receiver of another class.
pub fn not_a_pawn(class_path: &str) -> String {
    format!("{class_path} is not a WillowPawn")
}

/// Step 3's message for a class with no `BodyClass`.
pub fn no_body_class(class_path: &str) -> String {
    format!("{class_path} declares no BodyClass")
}

/// Step 3's message for a `BodyClass` that holds no object reference.
pub fn body_class_kind(kind: &str) -> String {
    format!("BodyClass holds {kind}, not an object")
}

/// Step 3's `NotYet { NotPorted }` text for an unloaded or failed body class.
pub fn lazy_body_class(object_path: &str) -> String {
    format!("WillowPawn.InitializePawnMeshes: the attachment list of the unloaded body class {object_path}")
}

/// Step 4's message.
pub fn no_attachments(class_path: &str) -> String {
    format!("{class_path} has no BodyComposition.Attachments array")
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message }
}

fn class_path_of(vm: &Vm, o: ObjRef) -> Result<String, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string()))
}

fn is_non_resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(undefined || short || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o))
}

fn require_not_skipped(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.{name} was skipped on decode (tainted default)", class_path_of(vm, o).unwrap_or_default()),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} declares no {name}", class_path_of(vm, o).unwrap_or_default())))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected 1", decl.array_dim)));
    }
    Ok((p, decl.kind.clone()))
}

fn optional_body_flag(vm: &Vm, body: ObjRef, name: &str) -> Result<bool, VmError> {
    let body_class = vm.space.heap.get(body)?.class;
    let Some(p) = vm.space.prop(body_class, name) else {
        return Ok(false);
    };
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Err(script(format!("{name} is not declared as a scalar bool")));
    }
    require_not_skipped(vm, body, p, name)?;
    match vm.space.read(body, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(script(format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_prop_on_class(vm: &Vm, class: ClassId, name: &str) -> Result<(PropId, PropKind), VmError> {
    let cpath = vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string());
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{cpath} declares no {name}")))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected 1", decl.array_dim)));
    }
    Ok((p, decl.kind.clone()))
}

struct RootMotionPlan {
    mesh_prop: PropId,
    rmm: Option<PropId>,
    rmrm: Option<PropId>,
}

fn plan_root_motion(
    vm: &Vm,
    me: ObjRef,
    body: ObjRef,
    planned_mesh_class: Option<ClassId>,
) -> Result<Option<RootMotionPlan>, VmError> {
    let use_motion = optional_body_flag(vm, body, "UseRootMotion")?;
    let use_rotation = optional_body_flag(vm, body, "UseRootRotation")?;
    if !use_motion && !use_rotation {
        return Ok(None);
    }
    let (p_mesh, mesh_kind) = scalar_prop(vm, me, "Mesh")?;
    if !matches!(mesh_kind, PropKind::Object { .. }) {
        return Err(script("Mesh is not declared as an object".to_string()));
    }
    let (target_class, existing_mesh) = match planned_mesh_class {
        Some(cls) => (cls, None),
        None => {
            require_not_skipped(vm, me, p_mesh, "Mesh")?;
            let mesh = match vm.space.read(me, PropAddr::scalar(p_mesh))? {
                Value::Object(Some(m)) => *m,
                Value::Object(None) | Value::None => {
                    return Err(script(format!("{} has no Mesh for root-motion setup", class_path_of(vm, me)?)));
                }
                other => return Err(script(format!("Mesh holds {}, not an object", other.kind_name()))),
            };
            if is_non_resident(vm, mesh)? {
                return Err(NotYet::not_ported(
                    format!("WillowPawn.InitializePawnMeshes: unloaded Mesh {} for root-motion setup", handle_path(vm, mesh)),
                    RECORD_GAPS,
                )
                .into());
            }
            (vm.space.heap.get(mesh)?.class, Some(mesh))
        }
    };
    let rmm = if use_motion {
        let (p, kind) = scalar_prop_on_class(vm, target_class, "RootMotionMode")?;
        if !matches!(kind, PropKind::Byte { .. }) {
            return Err(script("Mesh.RootMotionMode is not declared as a byte".to_string()));
        }
        if let Some(mesh) = existing_mesh {
            vm.space.heap.check_write_in(&vm.space.classes, mesh, PropAddr::scalar(p), &[], &Value::Byte(RMM_ACCEL))?;
        }
        Some(p)
    } else {
        None
    };
    let rmrm = if use_rotation {
        let (p, kind) = scalar_prop_on_class(vm, target_class, "RootMotionRotationMode")?;
        if !matches!(kind, PropKind::Byte { .. }) {
            return Err(script("Mesh.RootMotionRotationMode is not declared as a byte".to_string()));
        }
        if let Some(mesh) = existing_mesh {
            vm.space.heap.check_write_in(
                &vm.space.classes,
                mesh,
                PropAddr::scalar(p),
                &[],
                &Value::Byte(RMRM_ROTATE_ACTOR),
            )?;
        }
        Some(p)
    } else {
        None
    };
    Ok(Some(RootMotionPlan { mesh_prop: p_mesh, rmm, rmrm }))
}

/// The full object path of a definition handle, as the definition store names it (`ow_defs::identity::full_path` on
/// its package's export table, so a package cooked into another file is not prefixed with that file's stem), without
/// loading anything (an unloaded handle has no outer in the heap yet). Any other object: its heap outer chain.
pub fn handle_path(vm: &Vm, o: ObjRef) -> String {
    if let Ok(x) = vm.space.heap.get(o)
        && let Origin::Export { package, index } | Origin::Resource { package, index } = x.origin
        && index > 0
    {
        // The game's name for the export (review r2 of #522): a package cooked into another file (`Startup.upk`
        // holding `GD_*`) is named by its path in the file, any other export after the file's stem.
        if let Ok(path) = ow_defs::identity::full_path(vm.defs.packages().get(package), index) {
            return path;
        }
    }
    object_path(&vm.space, o)
}

/// Binds both keys (Off only; the caller checks the mode). A key another pack bound first keeps its binding.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    for key in KEYS {
        if !vm.has_native(key) {
            vm.register_native(key, Rc::new(initialize_pawn_meshes))?;
        }
    }
    Ok(())
}

/// The rule (module documentation, steps 1 to 5). Preflights write-free and load-free before any write.
pub fn initialize_pawn_meshes(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = c.this.ok_or_else(|| script("called with no pawn".to_string()))?;
    let vm: &Vm = c.vm;
    let class = vm.space.heap.get(me)?.class;
    let is_pawn = vm.space.classes.by_path(WILLOW_PAWN).is_some_and(|p| vm.space.classes.is_child_of(class, p));
    if !is_pawn {
        return Err(script(not_a_pawn(&class_path_of(vm, me)?)));
    }
    if vm.space.classes.by_path(HELPER).is_none() {
        return Err(NotYet::not_ported(NO_HELPER, RECORD).into());
    }
    if is_non_resident(vm, me)? {
        return Err(NotYet::not_ported(
            format!("WillowPawn.InitializePawnMeshes: unloaded receiver {}", handle_path(vm, me)),
            RECORD_GAPS,
        )
        .into());
    }
    let Some(prop) = vm.space.prop(class, "BodyClass") else {
        return Err(script(no_body_class(&class_path_of(vm, me)?)));
    };
    let bc_decl = vm.space.classes.decl(prop).ok_or_else(|| script("BodyClass has no declaration".to_string()))?;
    if bc_decl.array_dim != 1 || !matches!(bc_decl.kind, PropKind::Object { .. }) {
        return Err(script("BodyClass is not declared as a scalar object".to_string()));
    }
    require_not_skipped(vm, me, prop, "BodyClass")?;
    let body = match vm.space.read(me, PropAddr::scalar(prop))? {
        Value::Object(o) => *o,
        other => return Err(script(body_class_kind(other.kind_name()))),
    };
    let Some(body) = body else {
        return Ok(Value::None);
    };
    if is_non_resident(vm, body)? {
        return Err(NotYet::not_ported(lazy_body_class(&handle_path(vm, body)), RECORD).into());
    }
    let body_class = vm.space.heap.get(body)?.class;
    let bad = || -> Result<VmError, VmError> { Ok(script(no_attachments(&class_path_of(vm, body)?))) };
    let Some(comp) = vm.space.prop(body_class, "BodyComposition") else {
        return Err(bad()?);
    };
    let Some(comp_decl) = vm.space.classes.decl(comp) else {
        return Err(bad()?);
    };
    let PropKind::Struct(comp_sid) = comp_decl.kind else {
        return Err(bad()?);
    };
    if comp_decl.array_dim != 1 {
        return Err(bad()?);
    }
    require_not_skipped(vm, body, comp, "BodyComposition")?;
    let composition = vm.space.read(body, PropAddr::scalar(comp))?;
    let Some(s) = composition.as_struct() else {
        return Err(bad()?);
    };
    if s.ty != comp_sid {
        return Err(bad()?);
    }
    let field = vm
        .space
        .names
        .find("Attachments")
        .and_then(|n| vm.space.classes.struct_layout(s.ty).and_then(|l| l.field(n)));
    let Some((index, decl)) = field else {
        return Err(bad()?);
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Array(_)) {
        return Err(bad()?);
    }
    let Some(list) = usize::try_from(index).ok().and_then(|i| s.fields.get(i)).and_then(Value::elements) else {
        return Err(bad()?);
    };
    if list.is_empty() {
        return Ok(Value::None);
    }
    let read = |name: &str| -> Result<Value, VmError> {
        let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path_of(vm, me).unwrap_or_default())))?;
        let d = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
        if d.array_dim != 1 {
            return Err(script(format!("{name} has array_dim {}, expected 1", d.array_dim)));
        }
        require_not_skipped(vm, me, p, name)?;
        Ok(vm.space.read(me, PropAddr::scalar(p))?.clone())
    };
    let inputs = crate::world::body_composition::Inputs {
        owner: Some(me),
        composition: composition.clone(),
        set: read(crate::world::body_composition::SET)?,
        replicated: read(crate::world::body_composition::REPLICATED)?,
        mode: 0,
    };
    let before = Counters::read(c.vm);
    let mut root_motion: Option<RootMotionPlan> = None;
    // The root-motion preflight runs after the build's preflight succeeds, still before any write (review r1 of #542,
    // item 7; NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md §2.2).
    crate::world::body_composition::build_with_mesh_check(c.vm, inputs, |vm, planned_mesh_class| {
        root_motion = plan_root_motion(vm, me, body, planned_mesh_class)?;
        Ok(())
    })?;
    if let Some(rm) = root_motion {
        let mesh = match c.vm.space.read(me, PropAddr::scalar(rm.mesh_prop)) {
            Ok(Value::Object(Some(m))) => *m,
            Ok(_) => {
                return Err(after_counted_writes(
                    c.vm,
                    before,
                    script(format!("{} has no Mesh after body composition", class_path_of(c.vm, me)?)),
                ));
            }
            Err(e) => return Err(after_counted_writes(c.vm, before, e.into())),
        };
        if let Some(p) = rm.rmm {
            c.vm.space
                .write(mesh, PropAddr::scalar(p), Value::Byte(RMM_ACCEL))
                .map_err(|e| after_counted_writes(c.vm, before, e.into()))?;
        }
        if let Some(p) = rm.rmrm {
            c.vm.space
                .write(mesh, PropAddr::scalar(p), Value::Byte(RMRM_ROTATE_ACTOR))
                .map_err(|e| after_counted_writes(c.vm, before, e.into()))?;
        }
    }
    Ok(Value::None)
}

#[cfg(test)]
#[path = "pawn_meshes_tests.rs"]
mod tests;
