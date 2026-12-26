//! Owner: lane IMPL-WEAPON-MATERIAL-GAPS (building on IMPL-BUILDWEAPONMATERIAL).
//! `WillowWeapon.BuildWeaponMaterial(Weapon, Mesh, WeaponData)` in `ParityMode::Off`.
//! AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_WEAPON_VISUALS.md` section 1.1 and
//! `docs/verification/NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` sections 3–4 (PR `#943`, decision
//! `2026-12-05-70`) alone; this lane did not read `local/analysis/`, Ghidra, or disassembly output.
//! **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing.
//!
//! Residency/readiness and behavioral stops in this module:
//! - Lazy/failed/short residency guards and unloaded/undefined class/CDO readiness guards are typed `NotPorted`.
//! - Direct or inherited skipped decode properties (`DefStore::is_skipped_or_inherited`) refuse write-free with
//!   `NotYet { LayerAbsent("ow-defs") }`.
//! - Zero `NotRead` stops remain in this module.
//! - `Weapon == None` and abstract `MaterialInstance` classes return `None` write-free (object allocation refuses a
//!   null outer for any non-`Package` class and refuses abstract classes in a non-editor game session).
//! - `MaterialClass == None` and classes outside `Engine.MaterialInstance` are `VmError::Script`.
//! - `FallbackMeshComp` resolves slot 0 via `SkeletalMeshComponent.GetMaterial(0)` (`Materials[0]` else
//!   `SkeletalMesh.Materials[0]` else `None`; non-skeletal `MeshComponent` is `NotPorted`, non-`MeshComponent` is
//!   `VmError::Script`).
//! - Part `MaterialVectorParameterValues` are applied across all 9 non-name part slots (`WEAPON_PART_FIELDS`) for
//!   `MaterialInstanceConstant`, `MaterialInstanceTimeVarying` (`StartTime = -1.0`, `bAutoActivate = true`,
//!   `CycleTime = 1.0`), and base `MaterialInstance` (no-op).
//!
//! **Preflight & commit:** every validation and vector-parameter fold runs write-free and load-free before any heap
//! allocation or write. Any error after `marks(vm)` changes during commit is wrapped with
//! `ow_world::pools::after_partial_writes`.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::bad;

/// The original rule record.
pub const RECORD: &str = "docs/verification/NATIVE_WEAPON_VISUALS.md";
/// The follow-up gaps record closing all 8 `NotRead` stops (decision `2026-12-05-70`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md";
/// The native's key.
pub const KEY: &str = "WillowWeapon.BuildWeaponMaterial(object,object,weapondefinitiondata)";
/// Base material instance class (abstract).
pub const MATERIAL_INSTANCE: &str = "Engine.MaterialInstance";
/// Constant material instance subclass (also imported by `ow-cli` equip harness preload).
pub const MATERIAL_INSTANCE_CONSTANT: &str = "Engine.MaterialInstanceConstant";
/// Time-varying material instance subclass.
pub const MATERIAL_INSTANCE_TIME_VARYING: &str = "Engine.MaterialInstanceTimeVarying";
/// Skeletal mesh component class supported by `GetMaterial(0)` fallback.
pub const SKELETAL_MESH_COMPONENT: &str = "Engine.SkeletalMeshComponent";
/// Base mesh component class (non-skeletal subclasses refuse with `NotPorted`).
pub const MESH_COMPONENT: &str = "Engine.MeshComponent";

const WHAT: &str = "WillowWeapon.BuildWeaponMaterial";
const COLOR_FIELDS: [&str; 4] = ["R", "G", "B", "A"];
/// UE3 `CLASS_Abstract` flag bit in `ClassBody.class_flags` (bit 0; fitted, UNVERIFIED).
const CLASS_ABSTRACT: u32 = 0x0000_0001;

/// A read on an object the store has not loaded (`NotPorted`: native performs no lazy disk loads).
pub const NOT_LOADED: &str = "BuildWeaponMaterial: an object the store has not loaded (a load is a write)";
/// A non-skeletal `MeshComponent` passed as `FallbackMeshComp` (`GetMaterial(0)` only ported for skeletal meshes).
pub const NON_SKELETAL_MESH: &str =
    "BuildWeaponMaterial: non-SkeletalMeshComponent fallback (GetMaterial(0) is only ported for SkeletalMeshComponent)";

/// Refusal for a class whose layout, code, or default object is not ready without loading (`NotPorted`).
pub fn class_not_ready(class: &str) -> String {
    format!("BuildWeaponMaterial: the class {class}, not loaded (a class load is a write)")
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_ported(NOT_LOADED, RECORD_GAPS).into());
    }
    Ok(())
}

fn class_path(vm: &Vm, c: ClassId) -> String {
    vm.space
        .classes
        .get_layout(c)
        .map(|l| l.path().to_string())
        .unwrap_or_else(|| format!("{c:?}"))
}

/// Whether `class` or a loaded ancestor has `path` (case-insensitive). Loads nothing.
fn derives_from_path(vm: &Vm, class: ClassId, path: &str) -> bool {
    let mut cursor = Some(class);
    while let Some(c) = cursor {
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

/// `ClassBody.class_flags` for `class`: hand-defined classes without a code index entry return `Some(0)`;
/// undecoded bodies return `None`.
fn class_flags(vm: &Vm, class: ClassId) -> Option<u32> {
    let code = vm.defs.code();
    match code.key_of(class) {
        None => Some(0),
        Some(k) => code.class(k).body.as_ref().ok().map(|b| b.class_flags),
    }
}

/// Struct field `name` of `data` as an object reference; a missing or non-object field is a data error.
fn data_object(vm: &Vm, data: &Value, name: &str) -> Result<Option<ObjRef>, VmError> {
    match super::field(vm, data, name)? {
        Value::Object(o) => Ok(o),
        other => Err(bad(WHAT, format!("WeaponData.{name} holds {}, not an object", other.kind_name()))),
    }
}

/// Scalar property `name` on `class` (enforcing `array_dim == 1`).
fn scalar_prop(vm: &Vm, class: ClassId, name: &str) -> Result<(PropId, PropKind), VmError> {
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(WHAT, format!("{} declares no {name}", class_path(vm, class))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(WHAT, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(WHAT, format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    Ok((p, decl.kind.clone()))
}

/// Refuses write-free with `NotYet { LayerAbsent("ow-defs") }` when property `p` on `o` was skipped during package
/// decode (directly or via archetype/CDO inheritance).
fn checked_skip(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        let class = vm.space.heap.get(o).map(|x| class_path(vm, x.class)).unwrap_or_default();
        return Err(NotYet::layer_absent(
            format!("BuildWeaponMaterial: {class}.{name} was skipped during decode"),
            "ow-defs",
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// Scalar field `name` of the resident `o`, by name, with its declared kind.
fn object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropKind, Value), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let (p, kind) = scalar_prop(vm, class, name)?;
    checked_skip(vm, o, p, name)?;
    Ok((kind, vm.space.read(o, PropAddr::scalar(p))?.clone()))
}

fn object_of(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match object_field(vm, o, name)? {
        (PropKind::Object { .. }, Value::Object(x)) => Ok(x),
        (k, _) => Err(bad(WHAT, format!("{name} is declared as {}, not an object", k.kind_name()))),
    }
}

/// Scalar object-array field `name` on resident `o` (validating declaration and element values).
fn object_array_of(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let (kind, val) = object_field(vm, o, name)?;
    if !matches!(kind, PropKind::Array(ref inner) if matches!(**inner, PropKind::Object { .. })) {
        return Err(bad(WHAT, format!("{name} is declared as {}, not an array of objects", kind.kind_name())));
    }
    let items = val
        .elements()
        .ok_or_else(|| bad(WHAT, format!("{name} holds {}, not an array", val.kind_name())))?;
    items
        .iter()
        .map(|entry| match entry {
            Value::Object(x) => Ok(*x),
            Value::None => Ok(None),
            other => Err(bad(WHAT, format!("a {name} entry holds {}, not an object", other.kind_name()))),
        })
        .collect()
}

/// Scalar struct field `name` on `ty` (enforcing `array_dim == 1`).
fn struct_field(vm: &Vm, ty: StructId, name: &str) -> Option<(usize, PropKind)> {
    let id = vm.space.names.find(name)?;
    let (entry, decl) = vm.space.classes.struct_layout(ty)?.field(id)?;
    (decl.array_dim == 1).then_some((entry as usize, decl.kind.clone()))
}

/// Whether `c` is ready with no load: defined layout, loaded code, and (when `needs_default` is true) its
/// default object already built in the heap (`NotPorted` if not ready).
fn ready(vm: &Vm, c: ClassId, needs_default: bool) -> Result<(), VmError> {
    let defined = vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined());
    let built = !needs_default || default_built(vm, c);
    if defined && vm.class_code_loaded(c) && built {
        return Ok(());
    }
    Err(NotYet::not_ported(class_not_ready(&class_path(vm, c)), RECORD_GAPS).into())
}

/// Resident `Origin::Default` handle for exact class `c`, if built in the heap.
fn default_object(vm: &Vm, c: ClassId) -> Option<ObjRef> {
    vm.space
        .heap
        .handles()
        .into_iter()
        .find(|&o| vm.space.heap.get(o).is_ok_and(|x| x.class == c && matches!(x.origin, Origin::Default { .. })))
}

/// Whether the default object of exactly `c` is already built in the heap (an object of `Origin::Default`), by a
/// load-free scan ([`ready`]). `super::material_instances` asks it too.
pub(super) fn default_built(vm: &Vm, c: ClassId) -> bool {
    default_object(vm, c).is_some()
}

/// `SkeletalMeshComponent.GetMaterial(0)` fallback (`NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` §4.1 step 4).
fn fallback_mesh_material(vm: &Vm, mesh_comp: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let mesh_class = vm.space.heap.get(mesh_comp)?.class;
    if !vm.space.classes.get_layout(mesh_class).is_some_and(|l| l.is_defined()) {
        return Err(NotYet::not_ported(class_not_ready(&class_path(vm, mesh_class)), RECORD_GAPS).into());
    }
    if !derives_from_path(vm, mesh_class, SKELETAL_MESH_COMPONENT) {
        if derives_from_path(vm, mesh_class, MESH_COMPONENT) {
            return Err(NotYet::not_ported(NON_SKELETAL_MESH, RECORD_GAPS).into());
        }
        return Err(bad(WHAT, format!("Mesh is {}, not a MeshComponent", class_path(vm, mesh_class))));
    }
    resident(vm, mesh_comp)?;
    let own = object_array_of(vm, mesh_comp, "Materials")?;
    if let Some(Some(m)) = own.first() {
        resident(vm, *m)?;
        return Ok(Some(*m));
    }
    let Some(skel_mesh) = object_of(vm, mesh_comp, "SkeletalMesh")? else {
        return Ok(None);
    };
    resident(vm, skel_mesh)?;
    let mesh_mats = object_array_of(vm, skel_mesh, "Materials")?;
    if let Some(Some(m)) = mesh_mats.first() {
        resident(vm, *m)?;
        return Ok(Some(*m));
    }
    Ok(None)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InstanceKind {
    Constant,
    TimeVarying,
    Base,
}

/// Layout of a `VectorParameterValue` or `VectorParameterValueOverTime` struct.
struct TargetVectorLayout {
    entry: StructId,
    name: usize,
    value: usize,
    color: [usize; 4],
    time_varying: Option<TimeVaryingSlots>,
}

struct TimeVaryingSlots {
    start_time: usize,
    auto_activate: usize,
    cycle_time: usize,
}

/// Validates a `LinearColor` struct layout (`R`, `G`, `B`, `A` as scalar floats) and returns their field indices.
fn color_slots(vm: &Vm, ty: StructId, label: &str) -> Result<[usize; 4], VmError> {
    let mut out = [0; 4];
    for (slot, c) in out.iter_mut().zip(COLOR_FIELDS) {
        *slot = match struct_field(vm, ty, c) {
            Some((i, PropKind::Float)) => i,
            _ => return Err(bad(WHAT, format!("{label} has no scalar float {c}"))),
        };
    }
    Ok(out)
}

/// Extracts `(ParameterName, [R, G, B, A])` entries from one resident part's `MaterialVectorParameterValues`.
fn collect_part_vector_params(vm: &Vm, part: ObjRef, out: &mut Vec<(Value, [f32; 4])>) -> Result<(), VmError> {
    let (kind, value) = object_field(vm, part, "MaterialVectorParameterValues")?;
    let entry_ty = match &kind {
        PropKind::Array(inner) => match **inner {
            PropKind::Struct(ty) => ty,
            _ => {
                return Err(bad(
                    WHAT,
                    "MaterialVectorParameterValues is not declared as an array of VectorParameterValue",
                ));
            }
        },
        _ => {
            return Err(bad(
                WHAT,
                "MaterialVectorParameterValues is not declared as an array of VectorParameterValue",
            ));
        }
    };
    let (name_idx, color_ty, value_idx) = match (
        struct_field(vm, entry_ty, "ParameterName"),
        struct_field(vm, entry_ty, "ParameterValue"),
    ) {
        (Some((ni, PropKind::Name)), Some((vi, PropKind::Struct(cty)))) => (ni, cty, vi),
        _ => {
            return Err(bad(
                WHAT,
                "MaterialVectorParameterValues is not declared as an array of VectorParameterValue",
            ));
        }
    };
    let color_idx = color_slots(vm, color_ty, "MaterialVectorParameterValues.ParameterValue")?;
    let items = value
        .elements()
        .ok_or_else(|| bad(WHAT, format!("MaterialVectorParameterValues holds {}, not an array", value.kind_name())))?;
    for entry in items {
        let fields = entry
            .as_struct()
            .ok_or_else(|| bad(WHAT, "MaterialVectorParameterValues entry is not a struct"))?;
        let param_name = match fields.fields.get(name_idx) {
            Some(v @ Value::Name(_)) => v.clone(),
            _ => return Err(bad(WHAT, "MaterialVectorParameterValues entry has no Name ParameterName")),
        };
        let color_val = fields
            .fields
            .get(value_idx)
            .and_then(Value::as_struct)
            .ok_or_else(|| bad(WHAT, "MaterialVectorParameterValues entry has no LinearColor ParameterValue"))?;
        let mut rgba = [0.0; 4];
        for (dst, &idx) in rgba.iter_mut().zip(&color_idx) {
            *dst = match color_val.fields.get(idx) {
                Some(Value::Float(f)) => *f,
                _ => return Err(bad(WHAT, "MaterialVectorParameterValues.ParameterValue has a non-float channel")),
            };
        }
        out.push((param_name, rgba));
    }
    Ok(())
}

/// Validates `VectorParameterValues` and its entry struct layout on `class` for `Constant` or `TimeVarying`.
fn target_vector_layout(
    vm: &Vm,
    class: ClassId,
    kind: InstanceKind,
) -> Result<(PropId, PropKind, TargetVectorLayout), VmError> {
    let (prop, prop_kind) = scalar_prop(vm, class, "VectorParameterValues")?;
    let entry = match &prop_kind {
        PropKind::Array(inner) => match **inner {
            PropKind::Struct(ty) => ty,
            ref other => {
                return Err(bad(
                    WHAT,
                    format!("VectorParameterValues holds {} entries, not structs", other.kind_name()),
                ));
            }
        },
        other => {
            return Err(bad(
                WHAT,
                format!("VectorParameterValues is declared as {}, not an array", other.kind_name()),
            ));
        }
    };
    let req = |name: &str, fits: &dyn Fn(&PropKind) -> bool| -> Result<(usize, PropKind), VmError> {
        match struct_field(vm, entry, name) {
            Some((i, k)) if fits(&k) => Ok((i, k)),
            Some((_, k)) => Err(bad(WHAT, format!("VectorParameterValues entry.{name} is declared as {}", k.kind_name()))),
            None => Err(bad(WHAT, format!("VectorParameterValues entry declares no scalar {name}"))),
        }
    };
    let (name, _) = req("ParameterName", &|k| matches!(k, PropKind::Name))?;
    let (value, color_kind) = req("ParameterValue", &|k| matches!(k, PropKind::Struct(_)))?;
    req("ExpressionGUID", &|k| matches!(k, PropKind::Struct(_)))?;
    let PropKind::Struct(color_ty) = color_kind else {
        return Err(bad(WHAT, "VectorParameterValues entry.ParameterValue is not a struct"));
    };
    let color = color_slots(vm, color_ty, "VectorParameterValues entry.ParameterValue")?;
    let time_varying = if kind == InstanceKind::TimeVarying {
        let (start_time, _) = req("StartTime", &|k| matches!(k, PropKind::Float))?;
        req("bLoop", &|k| matches!(k, PropKind::Bool))?;
        let (auto_activate, _) = req("bAutoActivate", &|k| matches!(k, PropKind::Bool))?;
        let (cycle_time, _) = req("CycleTime", &|k| matches!(k, PropKind::Float))?;
        req("bNormalizeTime", &|k| matches!(k, PropKind::Bool))?;
        req("OffsetTime", &|k| matches!(k, PropKind::Float))?;
        req("bOffsetFromEnd", &|k| matches!(k, PropKind::Bool))?;
        req("ParameterValueCurve", &|k| matches!(k, PropKind::Struct(_)))?;
        Some(TimeVaryingSlots { start_time, auto_activate, cycle_time })
    } else {
        None
    };
    Ok((prop, prop_kind, TargetVectorLayout { entry, name, value, color, time_varying }))
}

/// Folds `collected` vector parameters onto `default_obj`'s `VectorParameterValues` array (write-free preflight).
/// Returns `Ok(Some((prop, planned_array)))` when at least one parameter mutates the CDO array, or `Ok(None)` when
/// every parameter matches the existing CDO entry unchanged.
fn plan_vector_params(
    vm: &Vm,
    class: ClassId,
    default_obj: ObjRef,
    kind: InstanceKind,
    collected: &[(Value, [f32; 4])],
) -> Result<Option<(PropId, Value)>, VmError> {
    let (prop, prop_kind, layout) = target_vector_layout(vm, class, kind)?;
    checked_skip(vm, default_obj, prop, "VectorParameterValues")?;
    let list = vm.space.read(default_obj, PropAddr::scalar(prop))?;
    let mut entries = list
        .elements()
        .map(<[Value]>::to_vec)
        .ok_or_else(|| bad(WHAT, format!("VectorParameterValues holds {}, not an array", list.kind_name())))?;
    let mut any_changed = false;

    for (param_name, color) in collected {
        let found = entries
            .iter()
            .position(|e| e.as_struct().and_then(|s| s.fields.get(layout.name)) == Some(param_name));
        match found {
            Some(idx) => {
                let value = entries[idx]
                    .struct_mut()
                    .and_then(|s| s.fields.get_mut(layout.value))
                    .and_then(Value::struct_mut)
                    .ok_or_else(|| bad(WHAT, "VectorParameterValues entry holds no ParameterValue struct"))?;
                let mut differs = false;
                for (&at, &want) in layout.color.iter().zip(color) {
                    match value.fields.get(at) {
                        Some(Value::Float(cur)) => {
                            // Exact single-precision float compare (NaN != NaN is true, matching native).
                            if *cur != want {
                                differs = true;
                            }
                        }
                        _ => return Err(bad(WHAT, "VectorParameterValues entry.ParameterValue is malformed")),
                    }
                }
                if differs {
                    for (&at, &want) in layout.color.iter().zip(color) {
                        value.fields[at] = Value::Float(want);
                    }
                    any_changed = true;
                }
            }
            None => {
                let mut fresh = vm
                    .space
                    .classes
                    .struct_layout(layout.entry)
                    .map(|l| l.zero().clone())
                    .ok_or_else(|| bad(WHAT, "VectorParameterValues entry struct has no layout"))?;
                {
                    let s = fresh
                        .struct_mut()
                        .ok_or_else(|| bad(WHAT, "VectorParameterValues entry zero is not a struct"))?;
                    *s.fields
                        .get_mut(layout.name)
                        .ok_or_else(|| bad(WHAT, "VectorParameterValues entry missing ParameterName slot"))? =
                        param_name.clone();
                    if let Some(tv) = &layout.time_varying {
                        *s.fields
                            .get_mut(tv.start_time)
                            .ok_or_else(|| bad(WHAT, "VectorParameterValueOverTime missing StartTime slot"))? =
                            Value::Float(-1.0);
                        *s.fields
                            .get_mut(tv.auto_activate)
                            .ok_or_else(|| bad(WHAT, "VectorParameterValueOverTime missing bAutoActivate slot"))? =
                            Value::Bool(true);
                        *s.fields
                            .get_mut(tv.cycle_time)
                            .ok_or_else(|| bad(WHAT, "VectorParameterValueOverTime missing CycleTime slot"))? =
                            Value::Float(1.0);
                    }
                    let color_val = s
                        .fields
                        .get_mut(layout.value)
                        .and_then(Value::struct_mut)
                        .ok_or_else(|| bad(WHAT, "VectorParameterValues entry missing ParameterValue struct"))?;
                    for (&at, &want) in layout.color.iter().zip(color) {
                        *color_val
                            .fields
                            .get_mut(at)
                            .ok_or_else(|| bad(WHAT, "VectorParameterValues entry.ParameterValue is short"))? =
                            Value::Float(want);
                    }
                }
                entries.push(fresh);
                any_changed = true;
            }
        }
    }

    if !any_changed {
        return Ok(None);
    }
    let planned = Value::array(entries);
    vm.space
        .heap
        .check_value(&vm.space.classes, &prop_kind, &planned)
        .map_err(|e| bad(WHAT, format!("VectorParameterValues cannot hold the planned entries: {e}")))?;
    Ok(Some((prop, planned)))
}

/// What the commit does once every preflight check passed.
struct Plan {
    class: ClassId,
    weapon: ObjRef,
    parent: Option<ObjRef>,
    parent_prop: PropId,
    write_parent: bool,
    vector_params: Option<(PropId, Value)>,
}

/// Write-free, load-free preflight (`NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` §4.1).
/// Returns `Ok(None)` when `BuildWeaponMaterial` returns `None` without allocating.
fn preflight(vm: &Vm, weapon: Option<ObjRef>, mesh: Option<ObjRef>, data: &Value) -> Result<Option<Plan>, VmError> {
    // 2. WeaponTypeDefinition == None -> return None immediately.
    let Some(weapon_type) = data_object(vm, data, "WeaponTypeDefinition")? else {
        return Ok(None);
    };
    // 3. Weapon-type residency.
    resident(vm, weapon_type)?;
    // 4. Parent material (MaterialPartDefinition.Material else FallbackMeshComp.GetMaterial(0) else None).
    let material = match data_object(vm, data, "MaterialPartDefinition")? {
        Some(part) => {
            resident(vm, part)?;
            object_of(vm, part, "Material")?
        }
        None => None,
    };
    let parent = match (material, mesh) {
        (Some(m), _) => {
            resident(vm, m)?;
            Some(m)
        }
        (None, Some(mesh_comp)) => match fallback_mesh_material(vm, mesh_comp) {
            Ok(m) => m,
            Err(VmError::NotYet(_)) if super::fallback_enabled(vm) => {
                // UNVERIFIED Off-mode First-Hour fallback: non-skeletal/unloaded fallback mesh yields no parent.
                None
            }
            Err(e) => return Err(e),
        },
        (None, None) => None,
    };
    // 5. MaterialClass validation, abstract / null-weapon checks, CDO readiness, instance kind, Parent check.
    let class = match object_field(vm, weapon_type, "MaterialClass")? {
        (PropKind::Class { .. }, Value::Class(c)) => c,
        (k, _) => return Err(bad(WHAT, format!("MaterialClass is declared as {}, not a class", k.kind_name()))),
    };
    let Some(class) = class else {
        return Err(bad(WHAT, "WeaponTypeDefinition.MaterialClass is None"));
    };
    ready(vm, class, false)?;
    let material_instance = crate::globals::ready_class(vm, MATERIAL_INSTANCE)
        .map_err(|_| VmError::from(NotYet::not_ported(class_not_ready(MATERIAL_INSTANCE), RECORD_GAPS)))?;
    if !vm.space.classes.is_child_of(class, material_instance) {
        return Err(bad(
            WHAT,
            format!("MaterialClass {} does not derive from {MATERIAL_INSTANCE}", class_path(vm, class)),
        ));
    }
    if class == material_instance || class_flags(vm, class).is_some_and(|f| f & CLASS_ABSTRACT != 0) {
        return Ok(None);
    }
    let Some(weapon) = weapon else {
        return Ok(None);
    };
    vm.space.heap.get(weapon)?;
    ready(vm, class, true)?;
    let default_obj = default_object(vm, class)
        .ok_or_else(|| VmError::from(NotYet::not_ported(class_not_ready(&class_path(vm, class)), RECORD_GAPS)))?;
    resident(vm, default_obj)?;
    let kind = if derives_from_path(vm, class, MATERIAL_INSTANCE_CONSTANT) {
        InstanceKind::Constant
    } else if derives_from_path(vm, class, MATERIAL_INSTANCE_TIME_VARYING) {
        InstanceKind::TimeVarying
    } else {
        InstanceKind::Base
    };
    let (parent_prop, parent_kind) = scalar_prop(vm, class, "Parent")?;
    if !matches!(parent_kind, PropKind::Object { .. }) {
        return Err(bad(WHAT, format!("Parent is declared as {}, not an object", parent_kind.kind_name())));
    }
    vm.space
        .heap
        .check_value(&vm.space.classes, &parent_kind, &Value::Object(parent))
        .map_err(|e| bad(WHAT, format!("Parent cannot hold the parent material: {e}")))?;
    checked_skip(vm, default_obj, parent_prop, "Parent")?;
    let cdo_parent = vm.space.read(default_obj, PropAddr::scalar(parent_prop))?;
    let write_parent = match kind {
        InstanceKind::Constant | InstanceKind::TimeVarying => *cdo_parent != Value::Object(parent),
        InstanceKind::Base => true,
    };
    // 6. Part vector parameters across the 9 non-name part slots.
    let mut collected = Vec::new();
    for slot in crate::equip::WEAPON_PART_FIELDS {
        let Some(part) = data_object(vm, data, slot)? else {
            continue;
        };
        if let Err(e) = resident(vm, part) {
            if matches!(e, VmError::NotYet(_)) && super::fallback_enabled(vm) {
                continue;
            }
            return Err(e);
        }
        if let Err(e) = collect_part_vector_params(vm, part, &mut collected) {
            if matches!(e, VmError::NotYet(_)) && super::fallback_enabled(vm) {
                continue;
            }
            return Err(e);
        }
    }
    let vector_params = if !collected.is_empty() && matches!(kind, InstanceKind::Constant | InstanceKind::TimeVarying) {
        plan_vector_params(vm, class, default_obj, kind, &collected)?
    } else {
        None
    };
    Ok(Some(Plan { class, weapon, parent, parent_prop, write_parent, vector_params }))
}

/// #518's counters and the class-code loads (#685).
fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let object = |v: &Value, name: &str| -> Result<Option<ObjRef>, VmError> {
        match v {
            Value::Object(o) => Ok(*o),
            Value::None => Ok(None),
            other => Err(bad(WHAT, format!("{name} is {}, not an object", other.kind_name()))),
        }
    };
    let weapon = object(c.arg(0)?, "Weapon")?;
    let mesh = object(c.arg(1)?, "Mesh")?;
    let data = c.arg(2)?.clone();
    let Some(plan) = (match preflight(c.vm, weapon, mesh, &data) {
        Ok(p) => p,
        Err(VmError::NotYet(_)) if super::fallback_enabled(c.vm) => {
            // UNVERIFIED Off-mode First-Hour fallback: return None write-free when material/class/CDO is unready.
            return Ok(Value::Object(None));
        }
        Err(e) => return Err(e),
    }) else {
        return Ok(Value::Object(None));
    };
    let entry = marks(c.vm);
    match commit(c.vm, &plan) {
        Err(e) if marks(c.vm) != entry => Err(ow_world::pools::after_partial_writes(e)),
        other => other,
    }
}

fn commit(vm: &mut Vm, plan: &Plan) -> Result<Value, VmError> {
    let instance = ow_vm::interp::instantiate_from_defaults(vm, plan.class)?;
    vm.space.heap.get_mut(instance)?.outer = Some(plan.weapon);
    vm.space.heap.note_write();
    if plan.write_parent {
        vm.space.write(instance, PropAddr::scalar(plan.parent_prop), Value::Object(plan.parent))?;
    }
    if let Some((prop, val)) = &plan.vector_params {
        vm.space.write(instance, PropAddr::scalar(*prop), val.clone())?;
    }
    Ok(Value::Object(Some(instance)))
}

/// Binds the rule in Off, keep-existing; Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off || vm.has_native(KEY) {
        return Ok(());
    }
    vm.register_native(KEY, Rc::new(native))
}

#[cfg(test)]
#[path = "weapon_material_tests.rs"]
mod tests;
