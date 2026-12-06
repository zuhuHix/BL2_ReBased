//! Strict read-only, load-free preflight and scalar property helpers shared by `actions` and `movement`
//! in `ParityMode::Off` (decision `2026-12-04-39`, clean room from
//! `docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md`).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use ow_core::NotYet;
use ow_core::units::Rotator;
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::Vec3;

/// The analyst note closing the Off AI-holds, action-sequence, and scripted-movement rules.
pub const RECORD_HOLDS_AND_MOVEMENT: &str = "docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md";

pub(crate) fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

pub(crate) fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

/// Write/draw/load/code-load watermark for deciding whether a later `NotYet` requires the
/// `"stopped after partial writes: "` prefix.
pub(crate) fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

/// Prefixes `NotYet` errors with `"stopped after partial writes: "` when `marks(vm) != entry`.
pub(crate) fn map_partial_writes(vm: &Vm, entry: (u64, u64, u64, u64), err: VmError) -> VmError {
    match err {
        VmError::NotYet(n) if marks(vm) != entry => VmError::NotYet(n.after_partial_writes()),
        other => other,
    }
}

/// Refuses with write-free `NotYet { NotRead }` in `ParityMode::Off` when `p` on `o` (or its
/// archetype/template chain) was skipped during tag decoding (`DefStore::is_skipped_or_inherited`).
pub(crate) fn check_skipped_prop(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<(), VmError> {
    if vm.parity == ow_core::ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("skipped property {name} on {}", path_of(vm, o)),
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }
    Ok(())
}

/// Verifies `o` is resident on the heap (neither unloaded nor failed nor short-slotted) without loading.
pub(crate) fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }
    Ok(())
}

/// Load-free `IsA` check walking `super_class()` by path (case-insensitive).
pub(crate) fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(NotYet::not_read(
                format!("{} is not defined (checking IsA {wanted})", l.path().as_str()),
                RECORD_HOLDS_AND_MOVEMENT,
            )
            .into());
        }
        cursor = l.super_class();
    }
    Ok(false)
}

/// Looks up a method on `o` without triggering any lazy class-code load.
/// Checks loaded package methods (`Vm::find_loaded_method`) first, then manually declared
/// functions along `o`'s class chain (for synthetic fixtures without package exports).
pub(crate) fn find_loaded_method_ro(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<FuncId>, VmError> {
    let obj = vm.space.heap.get(o)?;
    let class = obj.class;
    let state = obj.state;
    match vm.find_loaded_method(class, name, state) {
        Some(Some(f)) => return Ok(Some(f)),
        None => {
            return Err(NotYet::not_read(
                format!("class code for {} is not loaded (a load is a write)", path_of(vm, o)),
                RECORD_HOLDS_AND_MOVEMENT,
            )
            .into());
        }
        Some(None) => {}
    }
    // Check manually declared functions along the class chain (read-only, zero loads; only reached
    // when all package-backed classes in the chain are already loaded and did not declare `name`).
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        let mut idx = 0u32;
        while let Some(decl) = vm.function(FuncId::new(idx)) {
            if decl.owner == Some(c)
                && decl
                    .path
                    .as_str()
                    .rsplit('.')
                    .next()
                    .is_some_and(|leaf| leaf.eq_ignore_ascii_case(name))
            {
                return Ok(Some(FuncId::new(idx)));
            }
            idx += 1;
        }
        cursor = layout.super_class();
    }
    Ok(None)
}

pub(crate) fn prop_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{} is not defined (reading {name})", path_of(vm, o)),
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", path_of(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .cloned()
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    Ok((p, decl))
}

pub(crate) fn has_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{} is not defined (checking {name})", path_of(vm, o)),
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }
    Ok(vm.space.prop(class, name).is_some())
}

pub(crate) fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

pub(crate) fn read_opt_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, bool)>, VmError> {
    if !has_prop(vm, o, name)? {
        return Ok(None);
    }
    read_bool(vm, o, name, what).map(Some)
}

pub(crate) fn read_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    if !matches!(d.kind, PropKind::Int) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar int")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok((p, *i)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

pub(crate) fn read_finite_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    if !matches!(d.kind, PropKind::Float) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) if f.is_finite() => Ok((p, *f)),
        Value::Float(f) => Err(bad(what, format!("{name} holds non-finite float {f}"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

pub(crate) fn read_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    if !matches!(d.kind, PropKind::Object { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok((p, *r)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

pub(crate) fn read_opt_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, Option<ObjRef>)>, VmError> {
    if !has_prop(vm, o, name)? {
        return Ok(None);
    }
    read_obj(vm, o, name, what).map(Some)
}

/// Reads a scalar `Interface` or `Object` property (used for `AI` fields that may be declared as either).
pub(crate) fn read_obj_or_iface(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<(PropId, bool, Option<ObjRef>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    let is_iface = match d.kind {
        PropKind::Interface { .. } => true,
        PropKind::Object { .. } => false,
        _ => return Err(bad(what, format!("{name} is not declared as a scalar object or interface"))),
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object or interface")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Interface(r) if is_iface => Ok((p, true, *r)),
        Value::Object(r) if !is_iface => Ok((p, false, *r)),
        other => Err(bad(
            what,
            format!("{name} holds {}, not an object/interface", other.kind_name()),
        )),
    }
}

pub(crate) fn read_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Value), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    let PropKind::Struct(sid) = d.kind else {
        return Err(bad(what, format!("{name} is not declared as a struct")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar struct")));
    }
    let val = vm.space.read(o, PropAddr::scalar(p))?.clone();
    if val.as_struct().is_none_or(|s| s.ty != sid) {
        return Err(bad(what, format!("{name} does not hold its declared struct")));
    }
    Ok((p, sid, val))
}

pub(crate) fn read_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind, Vec<Value>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    check_skipped_prop(vm, o, p, name)?;
    let PropKind::Array(inner) = d.kind else {
        return Err(bad(what, format!("{name} is not declared as a dynamic array")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar dynamic array")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => Ok((p, (*inner).clone(), items.as_ref().clone())),
        other => Err(bad(what, format!("{name} holds {}, not an array", other.kind_name()))),
    }
}

/// Reads a declared scalar field from a struct value, checking `array_dim == 1`.
pub(crate) fn struct_field_decl<'a>(
    vm: &'a Vm,
    v: &'a Value,
    name: &str,
    what: &str,
) -> Result<(&'a PropertyDecl, &'a Value), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected struct for field {name}")))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct layout missing for {name}")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("struct field {name} is not scalar (array_dim != 1)")));
    }
    let val = s
        .fields
        .get(usize::try_from(idx).map_err(|_| bad(what, format!("bad field index for {name}")))?)
        .ok_or_else(|| bad(what, format!("struct field {name} missing in value")))?;
    Ok((decl, val))
}

pub(crate) fn struct_finite_float(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<f32, VmError> {
    let (decl, val) = struct_field_decl(vm, v, name, what)?;
    if !matches!(decl.kind, PropKind::Float) {
        return Err(bad(what, format!("struct field {name} is not declared as float")));
    }
    match val {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(bad(what, format!("struct field {name} holds non-finite float {f}"))),
        other => Err(bad(what, format!("struct field {name} holds {}, not a float", other.kind_name()))),
    }
}

pub(crate) fn struct_int(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<i32, VmError> {
    let (decl, val) = struct_field_decl(vm, v, name, what)?;
    if !matches!(decl.kind, PropKind::Int) {
        return Err(bad(what, format!("struct field {name} is not declared as int")));
    }
    match val {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("struct field {name} holds {}, not an int", other.kind_name()))),
    }
}

pub(crate) fn struct_obj(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let (decl, val) = struct_field_decl(vm, v, name, what)?;
    if !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("struct field {name} is not declared as object")));
    }
    match val {
        Value::Object(o) => Ok(*o),
        other => Err(bad(what, format!("struct field {name} holds {}, not an object", other.kind_name()))),
    }
}

pub(crate) fn read_vec3(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec3, VmError> {
    let (_, _, v) = read_struct(vm, o, name, what)?;
    let x = struct_finite_float(vm, &v, "X", what)?;
    let y = struct_finite_float(vm, &v, "Y", what)?;
    let z = struct_finite_float(vm, &v, "Z", what)?;
    Ok([x, y, z])
}

pub(crate) fn read_rotator(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Rotator, VmError> {
    let (_, _, v) = read_struct(vm, o, name, what)?;
    let pitch = struct_int(vm, &v, "Pitch", what)?;
    let yaw = struct_int(vm, &v, "Yaw", what)?;
    let roll = struct_int(vm, &v, "Roll", what)?;
    Ok(Rotator::new(pitch, yaw, roll))
}

/// Checks whether a world exists and returns its current time (`WorldInfo.TimeSeconds`, or `vm.clock.time_seconds()`
/// if `WorldInfo` declares no `TimeSeconds`). Returns `Ok(None)` when no world (`WorldInfo`) exists.
pub(crate) fn world_now(vm: &Vm, actor: ObjRef, what: &str) -> Result<Option<f32>, VmError> {
    let from_actors = match vm.service::<ow_world::actors::Actors>() {
        Some(a) => a
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_world::actors::Actors"))?
            .world_info(),
        None => None,
    };
    let wi = match from_actors {
        Some(wi) => Some(wi),
        None => read_opt_obj(vm, actor, "WorldInfo", what)?.and_then(|(_, o)| o),
    };
    let Some(wi) = wi else {
        return Ok(None);
    };
    resident(vm, wi)?;
    if has_prop(vm, wi, "TimeSeconds")? {
        let (_, t) = read_finite_float(vm, wi, "TimeSeconds", what)?;
        Ok(Some(t))
    } else {
        let t = vm.clock.time_seconds();
        if !t.is_finite() {
            return Err(bad(what, format!("world clock time is non-finite: {t}")));
        }
        Ok(Some(t))
    }
}
