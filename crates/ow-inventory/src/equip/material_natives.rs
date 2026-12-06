//! Owner: lane IMPL-SETMATERIAL-AND-GLOW, extended by lane IMPL-MISSION-AND-EQUIP-GAPS (decision `2026-12-05-108`).
//! `MeshComponent.SetMaterial(ElementIndex, Material)` and
//! `MaterialInterface.GetScalarParameterValue(ParameterName, out OutValue)` in `ParityMode::Off`, link 8's next stops
//! after `BuildWeaponMaterial`. AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_INITMESHES_MATERIAL_GLOW.md` (section 4) and
//! `docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md` (section 3) alone; this lane did not read the executable.
//! **Every rule is UNVERIFIED in the running game.** Reference binds nothing (the stub policy answers).
//!
//! **`SetMaterial`** ([`set_material`]). The preflight comes before any write, in this order:
//! 1. the declarations, as `plan_flag` checks them: `component_setters::schemas` on `REATTACH_FIELDS`, and `Materials`
//!    declared as a scalar (`array_dim == 1`) array of objects (else `VmError::Script` naming the field). So the
//!    negative-index shortcut comes after the declarations;
//! 2. a negative index: nothing;
//! 3. an index within `Materials` whose entry is already the material: nothing;
//! 4. otherwise the deferred reattach's preflight, `component_setters::reattach_check`. With an `Owner`, that is
//!    #714's owner rule (`REATTACH_OWNER` for a static or tick-disabled owner that is not deleted; an owner the store
//!    has not loaded is its not-loaded refusal). With no `Owner`, a `Scene` set is `REATTACH_SCENE`.
//!
//! The commit grows `Materials` to reach the index (binary-confirmed grown entries zeroed to `None`; UNVERIFIED in the
//! running game), sets the entry, then `bNeedsReattach` = true. Every write after the first goes through
//! `component_setters::after_writes`. A receiver the store has not loaded is [`SET_MATERIAL_NOT_LOADED`] (`NotPorted`,
//! zero lazy loads in native).
//!
//! **`GetScalarParameterValue`** ([`get_scalar_parameter_value`]), complete 6-class `MaterialInterface` census by the
//! receiver's first native class (`NATIVE_MISSION_AND_EQUIP_GAPS.md` section 3.1, UNVERIFIED):
//! - `Engine.MaterialInterface` or `Engine.MaterialInstance`: false;
//! - `Engine.Material` or `Engine.DecalMaterial`: the first `Expressions` entry that `IsA(MaterialExpressionScalarParameter)`
//!   with that `ParameterName` gives its `DefaultValue` and true; else false. A None entry is skipped. Each other entry
//!   must be resident, and the class test needs `Engine.MaterialExpressionScalarParameter` ready
//!   (`globals::ready_class`), checked only when a non-None entry is tested (`NotPorted` if unready);
//! - `Engine.MaterialInstanceConstant`: false when its `ReentrantFlag` is set; else the first `ScalarParameterValues`
//!   entry whose `ParameterName` equals the name (names compared as names, number included) gives its `ParameterValue`
//!   and true; else its `Parent` is asked; else false. The game's set-and-clear of `ReentrantFlag` around the parent
//!   call is kept **without writing**: the walk carries the instances it is asking, and one met again answers false,
//!   as the flag would;
//! - `Engine.MaterialInstanceTimeVarying`: false when `ReentrantFlag` is set; scans `ScalarParameterValues` for the
//!   first matching `ParameterName` — returns constant `ParameterValue` if `ParameterValueCurve.Points` is empty,
//!   evaluates the `InterpCurveFloat` at world `TimeSeconds - StartTime` (with `CycleTime`, `bLoop`, `bNormalizeTime`)
//!   when active (`bAutoActivate || bAutoActivateAll || StartTime >= 0.0`), else falls through to `Parent`;
//! - any synthetic unknown native material subclass: [`scalar_lookup_of`] (`NotPorted`).
//!
//! The walk is decided read-only. Then, on true only, `OutValue` is written through the out argument; on false nothing
//! is written. A non-resident object the walk must read is [`SCALAR_NOT_LOADED`] (`NotPorted`). A field missing or of
//! the wrong kind is a `VmError::Script` naming it.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::world::component_setters::{self, Slots};

use super::bad;

/// The record of both rules.
pub const RECORD: &str = "docs/verification/NATIVE_INITMESHES_MATERIAL_GLOW.md";
/// The follow-up analyst record closing all `NotRead` stops in this module (UNVERIFIED in the running game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md";
/// `SetMaterial`'s native key.
pub const SET_MATERIAL: &str = "MeshComponent.SetMaterial(int,object)";
/// `GetScalarParameterValue`'s native key.
pub const GET_SCALAR_PARAMETER_VALUE: &str = "MaterialInterface.GetScalarParameterValue(name,float)";
/// A `SetMaterial` receiver the store has not loaded.
pub const SET_MATERIAL_NOT_LOADED: &str = "SetMaterial: an object the store has not loaded (a load is a write)";
/// An object the scalar walk must read that the store has not loaded.
pub const SCALAR_NOT_LOADED: &str = "GetScalarParameterValue: an object the store has not loaded (a load is a write)";
/// Refusal when a `MaterialInstanceTimeVarying` active curve needs world `TimeSeconds` with no `WorldInfo` present.
pub const MITV_TIME_REQUIRED: &str =
    "GetScalarParameterValue: MaterialInstanceTimeVarying curve evaluation requires world TimeSeconds";
/// The scalar-parameter expression class `Material` / `DecalMaterial`'s walk tests against.
pub const SCALAR_EXPRESSION: &str = "Engine.MaterialExpressionScalarParameter";

const SET_WHAT: &str = "MeshComponent.SetMaterial";
const GET_WHAT: &str = "MaterialInterface.GetScalarParameterValue";

/// The refusal of a receiver of a first native class whose scalar lookup was not read.
pub fn scalar_lookup_of(class: &str) -> String {
    format!("GetScalarParameterValue: the scalar lookup of {class}")
}

/// The refusal when [`SCALAR_EXPRESSION`] is not ready with no load.
pub fn expression_class_not_ready() -> String {
    format!("GetScalarParameterValue: the class {SCALAR_EXPRESSION}, not loaded (a class load is a write)")
}

pub(super) fn class_path(vm: &Vm, c: ClassId) -> String {
    vm.space.classes.get_layout(c).map(|l| l.path().to_string()).unwrap_or_else(|| format!("{c:?}"))
}

/// `o` resident: not a store handle still unloaded or failed, and not a slotless/short `Origin::Resource` stand-in.
fn resident(vm: &Vm, o: ObjRef, refusal: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short_resource = matches!(x.origin, ow_object::heap::Origin::Resource { .. })
        && vm
            .space
            .classes
            .get_layout(x.class)
            .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short_resource {
        return Err(NotYet::not_ported(refusal, RECORD_GAPS).into());
    }
    Ok(())
}

/// The path of `class`'s first native class, from `class` up: the class body's fitted native bit where the code index
/// holds the class (a body that did not decode counts as native), else the class table's mark. Reads only.
pub(super) fn first_native(vm: &Vm, class: ClassId) -> Option<String> {
    let code = vm.defs.code();
    let mut cursor = Some(class);
    while let Some(c) = cursor {
        let layout = vm.space.classes.get_layout(c)?;
        let native = match code.key_of(c) {
            Some(k) => code.class(k).body.as_ref().map_or(true, |b| b.is_native()),
            None => vm.space.classes.is_native(c),
        };
        if native {
            return Some(layout.path().as_str().to_string());
        }
        cursor = layout.super_class();
    }
    None
}

// ---- SetMaterial --------------------------------------------------------------------------------------------------

/// What `SetMaterial` will do, decided before any write.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum MaterialPlan {
    Nothing,
    /// The new `Materials` array (the material at `index`), then `bNeedsReattach` = true.
    Write { entries: Vec<Value>, index: usize },
}

/// The material `SetMaterial` is given: an object (or None), or one not made yet, which no entry can hold
/// (`GetInstancedMaterialInstanceConstant`'s, `super::material_instances`). For that one the plan's entry at the index
/// is a None placeholder the caller replaces with the made object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Setting {
    Material(Option<ObjRef>),
    NotMadeYet,
}

/// `SetMaterial`'s preflight (module documentation), read only.
pub(super) fn plan_set_material(vm: &Vm, component: ObjRef, index: i32, material: Setting) -> Result<MaterialPlan, VmError> {
    resident(vm, component, SET_MATERIAL_NOT_LOADED)?;
    // 1. The declarations first.
    component_setters::schemas(vm, component, &component_setters::REATTACH_FIELDS, SET_WHAT)?;
    let comp_class = vm.space.heap.get(component)?.class;
    let mat_prop = vm
        .space
        .prop(comp_class, "Materials")
        .ok_or_else(|| bad(SET_WHAT, format!("{} declares no Materials", class_path(vm, comp_class))))?;
    match vm.space.classes.decl(mat_prop) {
        Some(d) if d.array_dim == 1 && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) => {}
        Some(d) => {
            return Err(bad(
                SET_WHAT,
                format!("Materials is declared as {:?}[{}], not a scalar array of objects", d.kind, d.array_dim),
            ));
        }
        None => return Err(bad(SET_WHAT, "Materials has no declaration")),
    }
    super::check_not_skipped(vm, component, mat_prop, "Materials", SET_WHAT, RECORD_GAPS)?;
    // 2. A negative index.
    let Ok(index) = usize::try_from(index) else {
        return Ok(MaterialPlan::Nothing);
    };
    let list = Slots::of(component).required(vm, "Materials", SET_WHAT)?;
    let Some(entries) = list.elements() else {
        return Err(bad(SET_WHAT, format!("Materials holds {}, not an array", list.kind_name())));
    };
    // 3. The entry already holds the material (never for one not made yet).
    let want = match material {
        Setting::Material(m) => Value::Object(m),
        Setting::NotMadeYet => Value::Object(None),
    };
    if material != Setting::NotMadeYet && entries.get(index) == Some(&want) {
        return Ok(MaterialPlan::Nothing);
    }
    // 4. The deferred reattach's refusals (today's reattach_check; PR #709 amends its owner branch).
    component_setters::reattach_check(vm, Slots::of(component), SET_WHAT)?;
    let mut next = entries.to_vec();
    if next.len() <= index {
        // Binary-confirmed grown entries zeroed to None (NATIVE_MISSION_AND_EQUIP_GAPS.md section 3.2; UNVERIFIED in game).
        next.resize(index + 1, Value::Object(None));
    }
    next[index] = want;
    Ok(MaterialPlan::Write { entries: next, index })
}

/// `SetMaterial`'s commit: `Materials`, then `bNeedsReattach` = true, every write after the first marked by
/// `component_setters::after_writes`.
pub(super) fn commit_set_material(vm: &mut Vm, component: ObjRef, entries: Vec<Value>) -> Result<(), VmError> {
    component_setters::write(vm, component, "Materials", Value::array(entries), SET_WHAT)?;
    component_setters::write(vm, component, "bNeedsReattach", Value::Bool(true), SET_WHAT)
        .map_err(component_setters::after_writes)
}

/// `MeshComponent.SetMaterial(int ElementIndex, MaterialInterface Material)` in Off (module documentation).
pub fn set_material(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = c.this.ok_or_else(|| bad(SET_WHAT, "called without a component"))?;
    let index = match c.arg(0)? {
        Value::Int(i) => *i,
        other => return Err(bad(SET_WHAT, format!("ElementIndex holds {}, not an int", other.kind_name()))),
    };
    let material = match c.arg(1)? {
        Value::Object(o) | Value::Interface(o) => *o,
        other => return Err(bad(SET_WHAT, format!("Material holds {}, not an object", other.kind_name()))),
    };
    match plan_set_material(c.vm, component, index, Setting::Material(material))? {
        MaterialPlan::Nothing => {}
        MaterialPlan::Write { entries, .. } => commit_set_material(c.vm, component, entries)?,
    }
    Ok(Value::None)
}

// ---- GetScalarParameterValue --------------------------------------------------------------------------------------

/// Scalar (`array_dim == 1`) field `name` of the resident `o` with its declared kind; missing or fixed-array
/// declarations are data errors naming it.
fn field_of(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropKind, Value), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(GET_WHAT, format!("{} declares no {name}", class_path(vm, class))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(GET_WHAT, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(GET_WHAT, format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    super::check_not_skipped(vm, o, p, name, GET_WHAT, RECORD_GAPS)?;
    Ok((decl.kind.clone(), Slots::of(o).required(vm, name, GET_WHAT)?))
}

fn bool_of(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match field_of(vm, o, name)? {
        (PropKind::Bool, Value::Bool(b)) => Ok(b),
        (k, _) => Err(bad(GET_WHAT, format!("{name} is declared as {}, not a bool", k.kind_name()))),
    }
}

fn object_of(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match field_of(vm, o, name)? {
        (PropKind::Object { .. }, Value::Object(x)) => Ok(x),
        (k, _) => Err(bad(GET_WHAT, format!("{name} is declared as {}, not an object", k.kind_name()))),
    }
}

/// The array field `name` of `o`, its elements; a field not declared as an array is a data error.
fn array_of(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Value>, VmError> {
    match field_of(vm, o, name)? {
        (PropKind::Array(_), v) => {
            Ok(v.elements().map(<[Value]>::to_vec).ok_or_else(|| bad(GET_WHAT, format!("{name} holds no array")))?)
        }
        (k, _) => Err(bad(GET_WHAT, format!("{name} is declared as {}, not an array", k.kind_name()))),
    }
}

/// `v` as a name, else a data error naming the field (review of #718).
fn name_of(v: Value, field: &str) -> Result<Value, VmError> {
    match v {
        Value::Name(_) => Ok(v),
        other => Err(bad(GET_WHAT, format!("{field} holds {}, not a name", other.kind_name()))),
    }
}

fn struct_field(vm: &Vm, entry: &Value, owner: &str, name: &str) -> Result<Value, VmError> {
    let s = entry
        .as_struct()
        .ok_or_else(|| bad(GET_WHAT, format!("{owner}.{name}: holder is {}, not a struct", entry.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(GET_WHAT, format!("{owner}.{name}: struct {:?} has no layout", s.ty)))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| bad(GET_WHAT, format!("{owner} declares no {name}")))?;
    let (index, decl) = layout
        .field(id)
        .ok_or_else(|| bad(GET_WHAT, format!("{owner} declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            GET_WHAT,
            format!("{owner}.{name} has array_dim {}, expected scalar (1)", decl.array_dim),
        ));
    }
    let idx = usize::try_from(index)
        .map_err(|_| bad(GET_WHAT, format!("{owner}.{name}: field index {index} out of range")))?;
    s.fields
        .get(idx)
        .cloned()
        .ok_or_else(|| bad(GET_WHAT, format!("{owner}.{name}: field index {idx} out of range")))
}

fn struct_bool(vm: &Vm, entry: &Value, owner: &str, name: &str) -> Result<bool, VmError> {
    match struct_field(vm, entry, owner, name)? {
        Value::Bool(b) => Ok(b),
        other => Err(bad(GET_WHAT, format!("{owner}.{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn struct_float(vm: &Vm, entry: &Value, owner: &str, name: &str) -> Result<f32, VmError> {
    match struct_field(vm, entry, owner, name)? {
        Value::Float(f) => Ok(f),
        other => Err(bad(GET_WHAT, format!("{owner}.{name} holds {}, not a float", other.kind_name()))),
    }
}

fn finite_f32(val: f32, what: &str) -> Result<f32, VmError> {
    if !val.is_finite() {
        return Err(bad(GET_WHAT, format!("{what} is not finite ({val})")));
    }
    Ok(val)
}

/// Reads current world `TimeSeconds` from `WorldInfo` (read-only). Refuses with `NotYet { NotPorted }` when no
/// `Actors` service or `WorldInfo` is present in the VM.
fn world_time_seconds(vm: &Vm) -> Result<f32, VmError> {
    let Some(actors) = vm.service::<ow_world::actors::Actors>() else {
        return Err(NotYet::not_ported(MITV_TIME_REQUIRED, RECORD_GAPS).into());
    };
    let actors = actors
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?;
    let Some(wi) = actors.world_info() else {
        return Err(NotYet::not_ported(MITV_TIME_REQUIRED, RECORD_GAPS).into());
    };
    drop(actors);
    resident(vm, wi, SCALAR_NOT_LOADED)?;
    match field_of(vm, wi, "TimeSeconds")? {
        (PropKind::Float, Value::Float(t)) => finite_f32(t, "WorldInfo.TimeSeconds"),
        (k, _) => Err(bad(GET_WHAT, format!("WorldInfo.TimeSeconds is declared as {}, not a float", k.kind_name()))),
    }
}

/// Evaluates a non-empty `Object.InterpCurveFloat` `Points` array at input `t` (`NATIVE_MISSION_AND_EQUIP_GAPS.md`
/// section 3.1, UNVERIFIED). Every point is validated upfront; non-finite inputs/outputs or unknown `InterpMode`
/// values return `VmError::Script`.
fn eval_interp_curve_float(vm: &Vm, raw_points: &[Value], t: f32) -> Result<f32, VmError> {
    struct Point {
        in_val: f32,
        out_val: f32,
        arrive: f32,
        leave: f32,
        mode: u8,
    }
    let mut points = Vec::with_capacity(raw_points.len());
    for p in raw_points {
        let in_val = finite_f32(struct_float(vm, p, "InterpCurvePointFloat", "InVal")?, "InterpCurvePointFloat.InVal")?;
        let out_val = finite_f32(struct_float(vm, p, "InterpCurvePointFloat", "OutVal")?, "InterpCurvePointFloat.OutVal")?;
        let arrive = finite_f32(
            struct_float(vm, p, "InterpCurvePointFloat", "ArriveTangent")?,
            "InterpCurvePointFloat.ArriveTangent",
        )?;
        let leave = finite_f32(
            struct_float(vm, p, "InterpCurvePointFloat", "LeaveTangent")?,
            "InterpCurvePointFloat.LeaveTangent",
        )?;
        let mode = match struct_field(vm, p, "InterpCurvePointFloat", "InterpMode")? {
            Value::Byte(b) if b <= 5 => b,
            Value::Byte(other) => {
                return Err(bad(
                    GET_WHAT,
                    format!("InterpCurvePointFloat.InterpMode {other} is outside EInterpCurveMode (0..=5)"),
                ));
            }
            other => {
                return Err(bad(
                    GET_WHAT,
                    format!("InterpCurvePointFloat.InterpMode holds {}, not a byte", other.kind_name()),
                ));
            }
        };
        points.push(Point { in_val, out_val, arrive, leave, mode });
    }
    let Some(first) = points.first() else {
        return Ok(0.0);
    };
    let Some(last) = points.last() else {
        return Ok(0.0);
    };
    if t <= first.in_val {
        return Ok(first.out_val);
    }
    if t >= last.in_val {
        return Ok(last.out_val);
    }
    for i in 1..points.len() {
        if t < points[i].in_val {
            let a = &points[i - 1];
            let b = &points[i];
            let diff = b.in_val - a.in_val;
            if diff <= 0.0 || !diff.is_finite() {
                return Ok(a.out_val);
            }
            let alpha = ((t - a.in_val) / diff).clamp(0.0, 1.0);
            let out = match a.mode {
                // CIM_Linear
                0 => a.out_val + (b.out_val - a.out_val) * alpha,
                // CIM_Constant
                2 => a.out_val,
                // CIM_CurveAuto (1), CIM_CurveUser (3), CIM_CurveBreak (4), CIM_CurveAutoClamped (5)
                1 | 3 | 4 | 5 => {
                    let a2 = alpha * alpha;
                    let a3 = a2 * alpha;
                    let m0 = a.leave * diff;
                    let m1 = b.arrive * diff;
                    a.out_val * (2.0 * a3 - 3.0 * a2 + 1.0)
                        + m0 * (a3 - 2.0 * a2 + alpha)
                        + b.out_val * (-2.0 * a3 + 3.0 * a2)
                        + m1 * (a3 - a2)
                }
                other => {
                    return Err(bad(
                        GET_WHAT,
                        format!("InterpCurvePointFloat.InterpMode {other} is outside EInterpCurveMode (0..=5)"),
                    ));
                }
            };
            return finite_f32(out, "ParameterValueCurve output");
        }
    }
    Ok(last.out_val)
}

/// The scalar walk's answer for `o` (module documentation), read only: `Some(value)` for true, `None` for false.
/// `asking` holds the instances already being asked on this walk.
fn scalar_of(vm: &Vm, o: ObjRef, name: &Value, asking: &mut Vec<ObjRef>) -> Result<Option<f32>, VmError> {
    resident(vm, o, SCALAR_NOT_LOADED)?;
    let class = vm.space.heap.get(o)?.class;
    let native = first_native(vm, class);
    let is = |p: &str| native.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(p));
    if is("Engine.MaterialInterface") || is("Engine.MaterialInstance") {
        return Ok(None);
    }
    if is("Engine.MaterialInstanceConstant") {
        // The guard, without writing: an instance already being asked answers as its set flag would.
        if asking.contains(&o) || bool_of(vm, o, "ReentrantFlag")? {
            return Ok(None);
        }
        for entry in array_of(vm, o, "ScalarParameterValues")? {
            if name_of(struct_field(vm, &entry, "ScalarParameterValues", "ParameterName")?, "ParameterName")? == *name {
                return match struct_field(vm, &entry, "ScalarParameterValues", "ParameterValue")? {
                    Value::Float(f) => Ok(Some(f)),
                    other => Err(bad(GET_WHAT, format!("ParameterValue holds {}, not a float", other.kind_name()))),
                };
            }
        }
        let Some(parent) = object_of(vm, o, "Parent")? else {
            return Ok(None);
        };
        asking.push(o);
        let answer = scalar_of(vm, parent, name, asking);
        asking.pop();
        return answer;
    }
    if is("Engine.MaterialInstanceTimeVarying") {
        if asking.contains(&o) || bool_of(vm, o, "ReentrantFlag")? {
            return Ok(None);
        }
        for entry in array_of(vm, o, "ScalarParameterValues")? {
            if name_of(struct_field(vm, &entry, "ScalarParameterValues", "ParameterName")?, "ParameterName")? != *name {
                continue;
            }
            let curve = struct_field(vm, &entry, "ScalarParameterValues", "ParameterValueCurve")?;
            let points_val = struct_field(vm, &curve, "ParameterValueCurve", "Points")?;
            let Some(points) = points_val.elements() else {
                return Err(bad(GET_WHAT, "ParameterValueCurve.Points holds no array"));
            };
            if points.is_empty() {
                let constant = finite_f32(
                    struct_float(vm, &entry, "ScalarParameterValues", "ParameterValue")?,
                    "ScalarParameterValues.ParameterValue",
                )?;
                return Ok(Some(constant));
            }
            let start_time = finite_f32(
                struct_float(vm, &entry, "ScalarParameterValues", "StartTime")?,
                "ScalarParameterValues.StartTime",
            )?;
            let auto_entry = struct_bool(vm, &entry, "ScalarParameterValues", "bAutoActivate")?;
            let auto_all = bool_of(vm, o, "bAutoActivateAll")?;
            if auto_entry || auto_all || start_time >= 0.0 {
                let time_seconds = world_time_seconds(vm)?;
                let mut t = finite_f32(time_seconds - start_time, "MaterialInstanceTimeVarying elapsed time")?;
                let cycle_time = finite_f32(
                    struct_float(vm, &entry, "ScalarParameterValues", "CycleTime")?,
                    "ScalarParameterValues.CycleTime",
                )?;
                if cycle_time > 0.0 {
                    let b_loop = struct_bool(vm, &entry, "ScalarParameterValues", "bLoop")?;
                    let b_norm = struct_bool(vm, &entry, "ScalarParameterValues", "bNormalizeTime")?;
                    if b_loop {
                        t %= cycle_time;
                        if t < 0.0 {
                            t += cycle_time;
                        }
                        t = finite_f32(t, "MaterialInstanceTimeVarying looped time")?;
                    }
                    if b_norm {
                        t = finite_f32(t / cycle_time, "MaterialInstanceTimeVarying normalized time")?;
                    }
                }
                let val = eval_interp_curve_float(vm, points, t)?;
                return Ok(Some(val));
            }
            // Inactive curve entry: stop scanning own entries and fall through to Parent (section 3.1 step 3).
            break;
        }
        let Some(parent) = object_of(vm, o, "Parent")? else {
            return Ok(None);
        };
        asking.push(o);
        let answer = scalar_of(vm, parent, name, asking);
        asking.pop();
        return answer;
    }
    if is("Engine.Material") || is("Engine.DecalMaterial") {
        let mut scalar: Option<ClassId> = None;
        for entry in array_of(vm, o, "Expressions")? {
            let e = match entry {
                Value::Object(None) => continue,
                Value::Object(Some(e)) => e,
                other => return Err(bad(GET_WHAT, format!("an Expressions entry holds {}", other.kind_name()))),
            };
            resident(vm, e, SCALAR_NOT_LOADED)?;
            let scalar = match scalar {
                Some(s) => s,
                None => {
                    let s = crate::globals::ready_class(vm, SCALAR_EXPRESSION)
                        .map_err(|_| VmError::from(NotYet::not_ported(expression_class_not_ready(), RECORD_GAPS)))?;
                    *scalar.insert(s)
                }
            };
            let e_class = vm.space.heap.get(e)?.class;
            if !vm.space.classes.is_child_of(e_class, scalar) {
                continue;
            }
            if name_of(field_of(vm, e, "ParameterName")?.1, "ParameterName")? == *name {
                return match field_of(vm, e, "DefaultValue")? {
                    (PropKind::Float, Value::Float(f)) => Ok(Some(f)),
                    (k, _) => Err(bad(GET_WHAT, format!("DefaultValue is declared as {}, not a float", k.kind_name()))),
                };
            }
        }
        return Ok(None);
    }
    let named = native.unwrap_or_else(|| class_path(vm, class));
    Err(NotYet::not_ported(scalar_lookup_of(&named), RECORD_GAPS).into())
}

/// `MaterialInterface.GetScalarParameterValue(name ParameterName, out float OutValue)` in Off (module documentation).
pub fn get_scalar_parameter_value(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let material = c.this.ok_or_else(|| bad(GET_WHAT, "called without a material"))?;
    let name = match c.arg(0)? {
        v @ Value::Name(_) => v.clone(),
        other => return Err(bad(GET_WHAT, format!("ParameterName holds {}, not a name", other.kind_name()))),
    };
    let answer = scalar_of(c.vm, material, &name, &mut Vec::new())?;
    match answer {
        Some(value) => {
            c.set_out(1, Value::Float(value))?;
            Ok(Value::Bool(true))
        }
        None => Ok(Value::Bool(false)),
    }
}

/// Binds both natives in Off, first-wins: a key already bound is kept. Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if !vm.has_native(SET_MATERIAL) {
        vm.register_native(SET_MATERIAL, Rc::new(set_material))?;
    }
    if !vm.has_native(GET_SCALAR_PARAMETER_VALUE) {
        vm.register_native(GET_SCALAR_PARAMETER_VALUE, Rc::new(get_scalar_parameter_value))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "material_natives_tests.rs"]
mod tests;
