//! Owner: lane IMPL-INITIALIZE-BEHAVIOR-PROVIDERS, extended by lane IMPL-MATERIAL-INSTANCES-GAPS. The material
//! natives in `ParityMode::Off`: `MeshComponent.GetMaterial`, `MaterialInstance.SetParent`,
//! `MaterialInstance.SetVectorParameterValue` and `MeshComponent.GetInstancedMaterialInstanceConstant`. AI-assisted
//! (Claude Code / Antigravity). `MaterialInstanceConstant`'s and `MaterialInstanceTimeVarying`'s own `SetParent` and
//! `SetVectorParameterValue` keys share `MaterialInstance`'s exec and are bound to the same rules
//! ([`MIC_SET_PARENT`], [`MIC_SET_VECTOR_PARAMETER_VALUE`], [`MITV_SET_PARENT`], [`MITV_SET_VECTOR_PARAMETER_VALUE`]).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 3 (#740 with
//! its review r1, decision `2026-11-25-75`) and `docs/verification/NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md`
//! section 3 (decision `2026-12-05-83`, implemented in decision `2026-12-05-85`); this lane did not read the
//! executable. **Every rule is UNVERIFIED in the running game.** Reference binds nothing (the stub policy answers).
//! "First native class" uses the fitted native-bit walk (`first_native_class`); the class tests below are by name up
//! the loaded class chain, so none loads class code. Every preflight reads only: no write, no store load, no
//! class-code load, nothing interned. An object a rule must read that the store has not loaded (unloaded, failed, or
//! slotless/no-layout) is a `NotPorted` host residency boundary ([`not_loaded`]); a field missing, fixed-array
//! (`array_dim != 1`), or of the wrong kind is a `VmError::Script` naming it.
//!
//! **`GetMaterial(ElementIndex)`** ([`get_material`]), exhaustive 4-family dispatch across all 20 cooked
//! `MeshComponent` classes (and any script subclass of them) by nearest native ancestor:
//! - **`SkeletalMeshComponent` family** (8 classes inheriting `Engine.SkeletalMeshComponent`): with scalar `Materials`
//!   (array of objects) and `SkeletalMesh` (object) declared: negative index is None after the declarations; else the
//!   component's own `Materials[ElementIndex]` when non-None; else, with a resident `SkeletalMesh`, its
//!   `Materials[ElementIndex]` when non-None; else None.
//! - **`StaticMeshComponent` family** (7 classes inheriting `Engine.StaticMeshComponent`): with scalar `Materials`
//!   (array of objects) and `StaticMesh` (object) declared: non-negative index with non-None own `Materials[ElementIndex]`
//!   returns it; else if `StaticMesh` is None, returns None; else (resident `StaticMesh`) stops with `NotPorted`
//!   ([`STATIC_MESH_LOD_MATERIALS`], native LOD 0 `Elements` material table decoding boundary).
//! - **`ApexComponentBase` family** (4 classes inheriting `Engine.ApexComponentBase`): with scalar `Materials` (array of
//!   objects) and `Asset` (object) declared: negative index stops with `NotPorted` ([`NEGATIVE_INDEX_ASSERT`], native
//!   bounds-assertion trap); else non-None own `Materials[ElementIndex]` returns it; else if `Asset` is None, returns
//!   None; else (resident `Asset`) stops with `NotPorted` ([`APEX_ASSET_MATERIALS`], native `ApexAsset` material lookup
//!   boundary).
//! - **Base `Engine.MeshComponent`** (1 class, nearest native ancestor `Engine.MeshComponent`): with scalar `Materials`
//!   (array of objects) declared: negative index stops with `NotPorted` ([`NEGATIVE_INDEX_ASSERT`]); else
//!   `Materials[ElementIndex]` if in bounds and non-None, else None.
//! - Any unlisted native class outside these four families stops with `NotPorted` ([`get_material_for`]). Nothing is
//!   written.
//!
//! **`SetParent(NewParent)`** ([`set_parent`]), exhaustive 3-class dispatch across all cooked `MaterialInstance`
//! classes by nearest native ancestor (`Parent` declared as a scalar object that can hold the argument):
//! - `Engine.MaterialInstance`: unconditionally writes `Parent = NewParent` (even when equal).
//! - `Engine.MaterialInstanceConstant` and `Engine.MaterialInstanceTimeVarying`: writes `Parent = NewParent` only when
//!   it differs (render-resource refreshes have no counterpart here).
//! - Any other native class stops with `NotPorted` ([`set_parent_for`]).
//!
//! **`SetVectorParameterValue(ParameterName, Value)`** ([`set_vector_parameter_value`]), exhaustive 3-class dispatch
//! across all cooked `MaterialInstance` classes by nearest native ancestor:
//! - `Engine.MaterialInstance`: exact no-op (zero property reads, zero writes).
//! - `Engine.MaterialInstanceConstant`: `VectorParameterValues` must be a scalar array of structs with scalar
//!   `ParameterName` (name), `ParameterValue` (struct with scalar float `R`, `G`, `B`, `A`), and `ExpressionGUID`
//!   (struct). First entry whose `ParameterName` equals the argument (exact Name comparison) gets the four floats when
//!   any differs by IEEE float inequality (`!=`, so NaN always writes); otherwise appends a new zero-initialized entry
//!   (zero `ExpressionGUID`) with `ParameterName` and `ParameterValue`.
//! - `Engine.MaterialInstanceTimeVarying`: `VectorParameterValues` must be a scalar array of
//!   `VectorParameterValueOverTime` structs (inheriting `ParameterValueOverTime`) with scalar `ExpressionGUID`,
//!   `StartTime`, `ParameterName`, `bLoop`, `bAutoActivate`, `CycleTime`, `bNormalizeTime`, `OffsetTime`,
//!   `bOffsetFromEnd`, `ParameterValue` (`LinearColor`), and `ParameterValueCurve` (`InterpCurveVector` with scalar
//!   `Points` array and `InterpMethod` byte). Matching entry updates `ParameterValue` when any component differs by IEEE
//!   `!=`; missing entry appends with zero `ExpressionGUID`, `StartTime = -1.0`, `ParameterName`, `bLoop = false`,
//!   `bAutoActivate = true`, `CycleTime = 1.0`, `bNormalizeTime = false`, `OffsetTime = 0.0`, `bOffsetFromEnd = false`,
//!   `ParameterValue = Value`, and empty `ParameterValueCurve` (`Points = []`, `InterpMethod = 0`).
//! - Any other native class stops with `NotPorted` ([`set_vector_for`]). One write of the array, or none.
//!
//! **`GetInstancedMaterialInstanceConstant(ElementIndex)`** ([`get_instanced`]):
//! - **preflight:** [`get_material`]'s rule and refusals; a material that is a `MaterialInstanceConstant` (or a
//!   subclass) whose `Outer` is the component is the answer, with nothing written. Otherwise the creation branch:
//!   `Engine.MaterialInstanceConstant` ready with no load (`globals::ready_class`, and its default object built),
//!   else [`instance_class_not_ready`] (`NotPorted`); that class's first native class `Engine.MaterialInstanceConstant`,
//!   else `SetParent`'s receiver refusal ([`set_parent_for`], `NotPorted`), so it comes before the write (queue 0r,
//!   review of #744); `SetParent`'s declarations on that class; then `SetMaterial`'s preflight for the index (its
//!   reattach refusals, `REATTACH_OWNER` and `REATTACH_SCENE`), before anything is made;
//! - **commit:** one object of that class as the VM's script `new` makes it (the class default's values, the
//!   component as `Outer`, the VM's generated name: the object and the name it interns count as writes; **its flags
//!   were not decoded**); `SetParent` with the material asked again; `SetMaterial`'s commit; the answer is the new
//!   instance. A negative index on `SkeletalMeshComponent` (or `StaticMeshComponent` with no `StaticMesh`) still makes
//!   it, and `SetMaterial` does nothing. A refusal after the object is made is marked "stopped after partial writes" by
//!   #518's counters and the class-code loads (none is expected).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::bad;
use super::material_natives::{MaterialPlan, Setting, class_path, commit_set_material, plan_set_material};

/// The original record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md (section 3)";
/// The gaps record closing all 6 `NotRead` stops in this module.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md (section 3)";
/// The natives' keys.
pub const GET_MATERIAL: &str = "MeshComponent.GetMaterial(int)";
pub const SET_PARENT: &str = "MaterialInstance.SetParent(object)";
pub const SET_VECTOR_PARAMETER_VALUE: &str = "MaterialInstance.SetVectorParameterValue(name,linearcolor)";
/// `MaterialInstanceConstant`'s own declarations of the two (lane FIX-IS-PLAYER-PAWN-AND-UNBOUND-KEYS): separate native
/// keys whose exec is `MaterialInstance`'s (one body for the three classes' keys in the game's native table), so they
/// are bound to the same rules.
pub const MIC_SET_PARENT: &str = "MaterialInstanceConstant.SetParent(object)";
pub const MIC_SET_VECTOR_PARAMETER_VALUE: &str = "MaterialInstanceConstant.SetVectorParameterValue(name,linearcolor)";
/// `MaterialInstanceTimeVarying`'s own declarations of the two: separate native keys sharing the same exec.
pub const MITV_SET_PARENT: &str = "MaterialInstanceTimeVarying.SetParent(object)";
pub const MITV_SET_VECTOR_PARAMETER_VALUE: &str = "MaterialInstanceTimeVarying.SetVectorParameterValue(name,linearcolor)";
pub const GET_INSTANCED: &str = "MeshComponent.GetInstancedMaterialInstanceConstant(int)";

const GET_WHAT: &str = "MeshComponent.GetMaterial";
const PARENT_WHAT: &str = "MaterialInstance.SetParent";
const VECTOR_WHAT: &str = "MaterialInstance.SetVectorParameterValue";
const INSTANCED_WHAT: &str = "MeshComponent.GetInstancedMaterialInstanceConstant";

/// The 8 cooked classes in the `SkeletalMeshComponent` `GetMaterial` family (all inherit `Engine.SkeletalMeshComponent`).
pub const SKELETAL_COMPONENTS: [&str; 8] = [
    "Engine.SkeletalMeshComponent",
    "GearboxFramework.GearboxSkeletalMeshComponent",
    "WillowGame.CustomSkeletalMeshComponent",
    "WillowGame.GearLikenessMeshComponent",
    "WillowGame.WillowPreviewComponent",
    "WillowGame.PerchPreviewComponent",
    "WillowGame.PhysicsJumpPreviewComponent",
    "WillowGame.WillowPopulationPointPreviewComponent",
];
/// The 7 cooked classes in the `StaticMeshComponent` `GetMaterial` family (all inherit `Engine.StaticMeshComponent`).
pub const STATIC_COMPONENTS: [&str; 7] = [
    "Engine.StaticMeshComponent",
    "Engine.BlockingMeshComponent",
    "Engine.CoverMeshComponent",
    "Engine.InstancedStaticMeshComponent",
    "Engine.InteractiveFoliageComponent",
    "Engine.SplineMeshComponent",
    "GearboxFramework.GearboxStaticMeshComponent",
];
/// The 4 cooked classes in the `ApexComponentBase` `GetMaterial` family (all inherit `Engine.ApexComponentBase`).
pub const APEX_COMPONENTS: [&str; 4] = [
    "Engine.ApexComponentBase",
    "Engine.ApexDynamicComponent",
    "Engine.ApexStaticComponent",
    "Engine.ApexStaticDestructibleComponent",
];

pub const MESH_COMPONENT: &str = "Engine.MeshComponent";
pub const SKELETAL_MESH_COMPONENT: &str = "Engine.SkeletalMeshComponent";
pub const STATIC_MESH_COMPONENT: &str = "Engine.StaticMeshComponent";
pub const APEX_COMPONENT_BASE: &str = "Engine.ApexComponentBase";

pub const MATERIAL_INSTANCE: &str = "Engine.MaterialInstance";
pub const MATERIAL_INSTANCE_CONSTANT: &str = "Engine.MaterialInstanceConstant";
pub const MATERIAL_INSTANCE_TIME_VARYING: &str = "Engine.MaterialInstanceTimeVarying";

/// `StaticMeshComponent.GetMaterial` fallback into native serialized `StaticMesh` LOD 0 `Elements` material table.
pub const STATIC_MESH_LOD_MATERIALS: &str =
    "MeshComponent.GetMaterial: StaticMesh LOD 0 Elements material lookup (native mesh asset not decoded here)";
/// `ApexComponentBase.GetMaterial` fallback into native `ApexAsset` material lookup.
pub const APEX_ASSET_MATERIALS: &str =
    "MeshComponent.GetMaterial: ApexAsset material lookup (native Apex asset not ported)";
/// Negative `ElementIndex` on `MeshComponent` or `ApexComponentBase` (triggers signed array bounds assertion in binary).
pub const NEGATIVE_INDEX_ASSERT: &str =
    "MeshComponent.GetMaterial: negative ElementIndex triggers native array bounds assertion";

/// A read on an object the store has not loaded, by native.
pub fn not_loaded(what: &str) -> String {
    format!("{what}: an object the store has not loaded (a load is a write)")
}

/// `GetMaterial` on a receiver of an unlisted native class.
pub fn get_material_for(class: &str) -> String {
    format!("MeshComponent.GetMaterial for {class}")
}

/// `SetParent` on a receiver of an unlisted native class.
pub fn set_parent_for(class: &str) -> String {
    format!("MaterialInstance.SetParent for {class}")
}

/// `SetVectorParameterValue` on a receiver of an unlisted native class.
pub fn set_vector_for(class: &str) -> String {
    format!("MaterialInstance.SetVectorParameterValue for {class}")
}

/// The instance class not ready with no load.
pub fn instance_class_not_ready() -> String {
    format!("GetInstancedMaterialInstanceConstant: the class {MATERIAL_INSTANCE_CONSTANT}, not loaded (a class load is a write)")
}

/// `o` resident: not a store handle still unloaded or failed, and its class layout and slots are built.
fn resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).map_or(true, |l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless {
        return Err(NotYet::not_ported(not_loaded(what), GAPS_RECORD).into());
    }
    Ok(())
}

/// Whether `class` or a loaded super class has the path `path` (case-insensitive). Loads nothing.
fn is_named(vm: &Vm, class: ClassId, path: &str) -> bool {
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

/// The first native class of `class` (from `class` up): its id and path. Same fitted native-bit walk as
/// `material_natives::first_native`, returning the `ClassId` too so callers can walk its loaded super chain.
fn first_native_class(vm: &Vm, class: ClassId) -> Option<(ClassId, String)> {
    let code = vm.defs.code();
    let mut cursor = Some(class);
    while let Some(c) = cursor {
        let layout = vm.space.classes.get_layout(c)?;
        let native = match code.key_of(c) {
            Some(k) => code.class(k).body.as_ref().map_or(true, |b| b.is_native()),
            None => vm.space.classes.is_native(c),
        };
        if native {
            return Some((c, layout.path().as_str().to_string()));
        }
        cursor = layout.super_class();
    }
    None
}

/// The resident `o`'s first native class `(id, path)`, plus the display name for a refusal.
fn native_of(vm: &Vm, o: ObjRef) -> Result<(Option<(ClassId, String)>, String), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let native = first_native_class(vm, class);
    let named = native.as_ref().map(|(_, p)| p.clone()).unwrap_or_else(|| class_path(vm, class));
    Ok((native, named))
}

/// Scalar (`array_dim == 1`) property `name` on `o`'s class: its `PropId` and declared `PropKind`.
fn declared_scalar(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", class_path(vm, class))))?;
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

/// Refuses in `ParityMode::Off` when `o`'s slot `p` was skipped (directly, nested, or inherited) when decoded.
fn check_not_skipped(vm: &Vm, o: ObjRef, p: PropId, name: &str, what: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        let class = vm.space.heap.get(o)?.class;
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped when decoded", class_path(vm, class)),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

/// The resident `o`'s scalar array of objects `name` (declared so, else a data error).
fn objects(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let (p, kind) = declared_scalar(vm, o, name, what)?;
    match kind {
        PropKind::Array(inner) if matches!(*inner, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {}, not an array of objects", other.kind_name()))),
    }
    check_not_skipped(vm, o, p, name, what)?;
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    let items = v.elements().ok_or_else(|| bad(what, format!("{name} holds {}, not an array", v.kind_name())))?;
    items
        .iter()
        .map(|i| match i {
            Value::Object(x) => Ok(*x),
            other => Err(bad(what, format!("a {name} entry holds {}, not an object", other.kind_name()))),
        })
        .collect()
}

/// The resident `o`'s scalar object `name` (declared so, else a data error).
fn object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let (p, kind) = declared_scalar(vm, o, name, what)?;
    match kind {
        PropKind::Object { .. } => {}
        other => return Err(bad(what, format!("{name} is declared as {}, not an object", other.kind_name()))),
    }
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(x) => Ok(*x),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

// ---- GetMaterial ---------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeshFamily {
    Skeletal,
    Static,
    Apex,
    Base,
}

fn mesh_family(vm: &Vm, component: ObjRef) -> Result<MeshFamily, VmError> {
    let (native, named) = native_of(vm, component)?;
    if let Some((native_id, native_path)) = native {
        if is_named(vm, native_id, SKELETAL_MESH_COMPONENT) {
            return Ok(MeshFamily::Skeletal);
        }
        if is_named(vm, native_id, STATIC_MESH_COMPONENT) {
            return Ok(MeshFamily::Static);
        }
        if is_named(vm, native_id, APEX_COMPONENT_BASE) {
            return Ok(MeshFamily::Apex);
        }
        if native_path.eq_ignore_ascii_case(MESH_COMPONENT) {
            return Ok(MeshFamily::Base);
        }
    }
    Err(NotYet::not_ported(get_material_for(&named), GAPS_RECORD).into())
}

/// `GetMaterial`'s rule (module documentation), read only.
pub fn get_material(vm: &Vm, component: ObjRef, index: i32) -> Result<Option<ObjRef>, VmError> {
    let fallback = super::fallback_enabled(vm);
    let family = match mesh_family(vm, component) {
        Ok(f) => f,
        Err(VmError::NotYet(_)) if fallback => return Ok(None),
        Err(e) => return Err(e),
    };
    if let Err(e) = resident(vm, component, GET_WHAT) {
        if matches!(e, VmError::NotYet(_)) && fallback {
            return Ok(None);
        }
        return Err(e);
    }
    match family {
        MeshFamily::Skeletal => {
            let own = objects(vm, component, "Materials", GET_WHAT)?;
            let mesh = object(vm, component, "SkeletalMesh", GET_WHAT)?;
            let Ok(i) = usize::try_from(index) else {
                return Ok(None);
            };
            if let Some(Some(m)) = own.get(i) {
                return Ok(Some(*m));
            }
            let Some(mesh) = mesh else {
                return Ok(None);
            };
            if let Err(e) = resident(vm, mesh, GET_WHAT) {
                if matches!(e, VmError::NotYet(_)) && fallback {
                    return Ok(None);
                }
                return Err(e);
            }
            Ok(objects(vm, mesh, "Materials", GET_WHAT)?.get(i).copied().flatten())
        }
        MeshFamily::Static => {
            let own = objects(vm, component, "Materials", GET_WHAT)?;
            let mesh = object(vm, component, "StaticMesh", GET_WHAT)?;
            if let Ok(i) = usize::try_from(index) {
                if let Some(Some(m)) = own.get(i) {
                    return Ok(Some(*m));
                }
            }
            let Some(mesh) = mesh else {
                return Ok(None);
            };
            if let Err(e) = resident(vm, mesh, GET_WHAT) {
                if matches!(e, VmError::NotYet(_)) && fallback {
                    return Ok(None);
                }
                return Err(e);
            }
            if fallback {
                // UNVERIFIED Off-mode First-Hour fallback: StaticMesh LOD 0 material table not decoded.
                return Ok(None);
            }
            Err(NotYet::not_ported(STATIC_MESH_LOD_MATERIALS, GAPS_RECORD).into())
        }
        MeshFamily::Apex => {
            let own = objects(vm, component, "Materials", GET_WHAT)?;
            let asset = object(vm, component, "Asset", GET_WHAT)?;
            let Ok(i) = usize::try_from(index) else {
                if fallback {
                    return Ok(None);
                }
                return Err(NotYet::not_ported(NEGATIVE_INDEX_ASSERT, GAPS_RECORD).into());
            };
            if let Some(Some(m)) = own.get(i) {
                return Ok(Some(*m));
            }
            let Some(asset) = asset else {
                return Ok(None);
            };
            if let Err(e) = resident(vm, asset, GET_WHAT) {
                if matches!(e, VmError::NotYet(_)) && fallback {
                    return Ok(None);
                }
                return Err(e);
            }
            if fallback {
                // UNVERIFIED Off-mode First-Hour fallback: ApexAsset material lookup not ported.
                return Ok(None);
            }
            Err(NotYet::not_ported(APEX_ASSET_MATERIALS, GAPS_RECORD).into())
        }
        MeshFamily::Base => {
            let own = objects(vm, component, "Materials", GET_WHAT)?;
            let Ok(i) = usize::try_from(index) else {
                if fallback {
                    return Ok(None);
                }
                return Err(NotYet::not_ported(NEGATIVE_INDEX_ASSERT, GAPS_RECORD).into());
            };
            Ok(own.get(i).copied().flatten())
        }
    }
}

fn get_material_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = c.this.ok_or_else(|| bad(GET_WHAT, "called without a component"))?;
    let index = int_arg(c, GET_WHAT)?;
    Ok(Value::Object(get_material(c.vm, component, index)?))
}

fn int_arg(c: &NativeCall<'_>, what: &str) -> Result<i32, VmError> {
    match c.arg(0)? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("ElementIndex holds {}, not an int", other.kind_name()))),
    }
}

// ---- MaterialInstance dispatch -------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaterialInstanceKind {
    Base,
    Constant,
    TimeVarying,
}

fn material_instance_kind(
    vm: &Vm,
    instance: ObjRef,
    refusal: fn(&str) -> String,
) -> Result<MaterialInstanceKind, VmError> {
    let (native, named) = native_of(vm, instance)?;
    if let Some((_, native_path)) = native {
        if native_path.eq_ignore_ascii_case(MATERIAL_INSTANCE) {
            return Ok(MaterialInstanceKind::Base);
        }
        if native_path.eq_ignore_ascii_case(MATERIAL_INSTANCE_CONSTANT) {
            return Ok(MaterialInstanceKind::Constant);
        }
        if native_path.eq_ignore_ascii_case(MATERIAL_INSTANCE_TIME_VARYING) {
            return Ok(MaterialInstanceKind::TimeVarying);
        }
    }
    Err(NotYet::not_ported(refusal(&named), GAPS_RECORD).into())
}

// ---- SetParent -----------------------------------------------------------------------------------------------------

/// Scalar `Parent` of `class`, declared an object that can hold `parent`; else a data error.
fn parent_prop(vm: &Vm, class: ClassId, parent: Option<ObjRef>) -> Result<PropId, VmError> {
    let p = vm
        .space
        .prop(class, "Parent")
        .ok_or_else(|| bad(PARENT_WHAT, format!("{} declares no Parent", class_path(vm, class))))?;
    let d = vm.space.classes.decl(p).ok_or_else(|| bad(PARENT_WHAT, "Parent has no declaration"))?;
    if d.array_dim != 1 {
        return Err(bad(PARENT_WHAT, format!("Parent is a fixed array of {}, not a scalar object", d.array_dim)));
    }
    if !matches!(d.kind, PropKind::Object { .. }) {
        return Err(bad(PARENT_WHAT, format!("Parent is declared as {}, not an object", d.kind.kind_name())));
    }
    vm.space
        .heap
        .check_value(&vm.space.classes, &d.kind, &Value::Object(parent))
        .map_err(|e| bad(PARENT_WHAT, format!("Parent cannot hold the new parent: {e}")))?;
    Ok(p)
}

/// `SetParent`'s preflight: the prop to write, or `None` when `Parent` already holds `parent` (on `Constant` and
/// `TimeVarying`; base `MaterialInstance` always writes unconditionally).
fn plan_set_parent(vm: &Vm, instance: ObjRef, parent: Option<ObjRef>) -> Result<Option<PropId>, VmError> {
    let kind = material_instance_kind(vm, instance, set_parent_for)?;
    resident(vm, instance, PARENT_WHAT)?;
    let class = vm.space.heap.get(instance)?.class;
    let p = parent_prop(vm, class, parent)?;
    match kind {
        MaterialInstanceKind::Base => Ok(Some(p)),
        MaterialInstanceKind::Constant | MaterialInstanceKind::TimeVarying => {
            check_not_skipped(vm, instance, p, "Parent", PARENT_WHAT)?;
            Ok((*vm.space.read(instance, PropAddr::scalar(p))? != Value::Object(parent)).then_some(p))
        }
    }
}

/// `SetParent`'s rule (module documentation).
pub fn set_parent(vm: &mut Vm, instance: ObjRef, parent: Option<ObjRef>) -> Result<(), VmError> {
    let prop = match plan_set_parent(vm, instance, parent) {
        Ok(p) => p,
        Err(VmError::NotYet(_)) if super::fallback_enabled(vm) => {
            // UNVERIFIED Off-mode First-Hour fallback: skip unported/unloaded MaterialInstance.SetParent.
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if let Some(p) = prop {
        vm.space.write(instance, PropAddr::scalar(p), Value::Object(parent))?;
    }
    Ok(())
}

fn set_parent_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let instance = c.this.ok_or_else(|| bad(PARENT_WHAT, "called without a material instance"))?;
    let parent = match c.arg(0)? {
        Value::Object(o) | Value::Interface(o) => *o,
        Value::None => None,
        other => return Err(bad(PARENT_WHAT, format!("NewParent holds {}, not an object", other.kind_name()))),
    };
    set_parent(c.vm, instance, parent)?;
    Ok(Value::None)
}

// ---- SetVectorParameterValue ---------------------------------------------------------------------------------------

const COLOR: [&str; 4] = ["R", "G", "B", "A"];

/// The entry index of scalar (`array_dim == 1`) field `name` of struct `ty`, with its declared kind.
fn struct_field(vm: &Vm, ty: StructId, owner: &str, name: &str, what: &str) -> Result<(usize, PropKind), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(what, format!("{owner} has no layout")))?;
    let Some(id) = vm.space.names.find(name) else {
        return Err(bad(what, format!("{owner} declares no {name}")));
    };
    let Some((entry, d)) = layout.field(id) else {
        return Err(bad(what, format!("{owner} declares no {name}")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{owner}.{name} is a fixed array of {}, not a scalar field", d.array_dim)));
    }
    Ok((entry as usize, d.kind.clone()))
}

fn expect_struct_field(
    vm: &Vm,
    ty: StructId,
    owner: &str,
    name: &str,
    fits: impl FnOnce(&PropKind) -> bool,
) -> Result<(usize, PropKind), VmError> {
    let (i, k) = struct_field(vm, ty, owner, name, VECTOR_WHAT)?;
    if !fits(&k) {
        return Err(bad(VECTOR_WHAT, format!("{owner}.{name} is declared as {}", k.kind_name())));
    }
    Ok((i, k))
}

/// Additional `VectorParameterValueOverTime` fields (for `MaterialInstanceTimeVarying`).
struct OverTimeLayout {
    start_time: usize,
    b_loop: usize,
    b_auto_activate: usize,
    cycle_time: usize,
    b_normalize_time: usize,
    offset_time: usize,
    b_offset_from_end: usize,
    curve: usize,
    curve_points: usize,
    curve_interp_method: usize,
}

/// The entry struct's layout: array property, struct type, `ParameterName`, `ParameterValue`, colour channel slots,
/// and (for `MaterialInstanceTimeVarying`) the `ParameterValueOverTime` + `ParameterValueCurve` slots.
struct VectorLayout {
    prop: PropId,
    entry: StructId,
    name: usize,
    value: usize,
    color: [usize; 4],
    over_time: Option<OverTimeLayout>,
}

fn vector_layout(vm: &Vm, instance: ObjRef, time_varying: bool) -> Result<VectorLayout, VmError> {
    let (prop, kind) = declared_scalar(vm, instance, "VectorParameterValues", VECTOR_WHAT)?;
    let entry = match kind {
        PropKind::Array(inner) => match *inner {
            PropKind::Struct(ty) => ty,
            other => {
                return Err(bad(VECTOR_WHAT, format!("VectorParameterValues holds {} entries, not structs", other.kind_name())));
            }
        },
        other => {
            return Err(bad(VECTOR_WHAT, format!("VectorParameterValues is declared as {}, not an array", other.kind_name())));
        }
    };
    let owner = if time_varying { "VectorParameterValueOverTime" } else { "VectorParameterValue" };
    let (name, _) = expect_struct_field(vm, entry, owner, "ParameterName", |k| matches!(k, PropKind::Name))?;
    let (value, color_kind) =
        expect_struct_field(vm, entry, owner, "ParameterValue", |k| matches!(k, PropKind::Struct(_)))?;
    expect_struct_field(vm, entry, owner, "ExpressionGUID", |k| matches!(k, PropKind::Struct(_)))?;
    let PropKind::Struct(color_ty) = color_kind else {
        return Err(bad(VECTOR_WHAT, "ParameterValue is declared as a non-struct"));
    };
    let mut color = [0; 4];
    for (slot, c) in color.iter_mut().zip(COLOR) {
        let (i, _) = expect_struct_field(vm, color_ty, "ParameterValue", c, |k| matches!(k, PropKind::Float))?;
        *slot = i;
    }
    let over_time = if time_varying {
        let (start_time, _) = expect_struct_field(vm, entry, owner, "StartTime", |k| matches!(k, PropKind::Float))?;
        let (b_loop, _) = expect_struct_field(vm, entry, owner, "bLoop", |k| matches!(k, PropKind::Bool))?;
        let (b_auto_activate, _) =
            expect_struct_field(vm, entry, owner, "bAutoActivate", |k| matches!(k, PropKind::Bool))?;
        let (cycle_time, _) = expect_struct_field(vm, entry, owner, "CycleTime", |k| matches!(k, PropKind::Float))?;
        let (b_normalize_time, _) =
            expect_struct_field(vm, entry, owner, "bNormalizeTime", |k| matches!(k, PropKind::Bool))?;
        let (offset_time, _) = expect_struct_field(vm, entry, owner, "OffsetTime", |k| matches!(k, PropKind::Float))?;
        let (b_offset_from_end, _) =
            expect_struct_field(vm, entry, owner, "bOffsetFromEnd", |k| matches!(k, PropKind::Bool))?;
        let (curve, curve_kind) =
            expect_struct_field(vm, entry, owner, "ParameterValueCurve", |k| matches!(k, PropKind::Struct(_)))?;
        let PropKind::Struct(curve_ty) = curve_kind else {
            return Err(bad(VECTOR_WHAT, "ParameterValueCurve is declared as a non-struct"));
        };
        let (curve_points, _) =
            expect_struct_field(vm, curve_ty, "ParameterValueCurve", "Points", |k| matches!(k, PropKind::Array(_)))?;
        let (curve_interp_method, _) = expect_struct_field(
            vm,
            curve_ty,
            "ParameterValueCurve",
            "InterpMethod",
            |k| matches!(k, PropKind::Byte { .. }),
        )?;
        Some(OverTimeLayout {
            start_time,
            b_loop,
            b_auto_activate,
            cycle_time,
            b_normalize_time,
            offset_time,
            b_offset_from_end,
            curve,
            curve_points,
            curve_interp_method,
        })
    } else {
        None
    };
    Ok(VectorLayout { prop, entry, name, value, color, over_time })
}

/// The four floats of a `LinearColor` argument.
fn color_arg(vm: &Vm, v: &Value) -> Result<[f32; 4], VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| bad(VECTOR_WHAT, format!("Value holds {}, not a LinearColor struct", v.kind_name())))?;
    let mut out = [0.0; 4];
    for (slot, c) in out.iter_mut().zip(COLOR) {
        let (at, _) = expect_struct_field(vm, s.ty, "Value", c, |k| matches!(k, PropKind::Float))?;
        *slot = match s.fields.get(at) {
            Some(Value::Float(f)) => *f,
            _ => return Err(bad(VECTOR_WHAT, format!("Value holds no float {c}"))),
        };
    }
    Ok(out)
}

fn write_struct_slot(s: &mut Value, at: usize, v: Value, field: &str) -> Result<(), VmError> {
    let slot = s
        .struct_mut()
        .and_then(|st| st.fields.get_mut(at))
        .ok_or_else(|| bad(VECTOR_WHAT, format!("VectorParameterValues entry is short at {field}")))?;
    *slot = v;
    Ok(())
}

/// The array to write (with its `PropId`), or `None` for no write (module documentation). Reads only.
fn plan_set_vector(
    vm: &Vm,
    instance: ObjRef,
    name: &Value,
    color: [f32; 4],
) -> Result<Option<(PropId, Vec<Value>)>, VmError> {
    let kind = material_instance_kind(vm, instance, set_vector_for)?;
    resident(vm, instance, VECTOR_WHAT)?;
    let time_varying = match kind {
        MaterialInstanceKind::Base => return Ok(None),
        MaterialInstanceKind::Constant => false,
        MaterialInstanceKind::TimeVarying => true,
    };
    let l = vector_layout(vm, instance, time_varying)?;
    check_not_skipped(vm, instance, l.prop, "VectorParameterValues", VECTOR_WHAT)?;
    let list = vm.space.read(instance, PropAddr::scalar(l.prop))?;
    let mut entries =
        list.elements().map(<[Value]>::to_vec).ok_or_else(|| bad(VECTOR_WHAT, "VectorParameterValues holds no array"))?;
    let mut found = None;
    for (i, e) in entries.iter().enumerate() {
        let field = e
            .as_struct()
            .and_then(|s| s.fields.get(l.name))
            .ok_or_else(|| bad(VECTOR_WHAT, "a VectorParameterValues entry holds no ParameterName"))?;
        if !matches!(field, Value::Name(_)) {
            return Err(bad(VECTOR_WHAT, format!("ParameterName holds {}, not a name", field.kind_name())));
        }
        if field == name {
            found = Some(i);
            break;
        }
    }
    match found {
        Some(i) => {
            let value = entries[i]
                .struct_mut()
                .and_then(|s| s.fields.get_mut(l.value))
                .and_then(Value::struct_mut)
                .ok_or_else(|| bad(VECTOR_WHAT, "a VectorParameterValues entry holds no ParameterValue struct"))?;
            let mut changed = false;
            for (&at, &want) in l.color.iter().zip(&color) {
                let cur = match value.fields.get(at) {
                    Some(Value::Float(f)) => *f,
                    Some(other) => {
                        return Err(bad(VECTOR_WHAT, format!("ParameterValue holds {}, not a float", other.kind_name())));
                    }
                    None => return Err(bad(VECTOR_WHAT, "ParameterValue is short")),
                };
                // IEEE float inequality: NaN never compares equal, so NaN always writes.
                if cur != want {
                    changed = true;
                }
            }
            if !changed {
                return Ok(None);
            }
            for (&at, &want) in l.color.iter().zip(&color) {
                value.fields[at] = Value::Float(want);
            }
            Ok(Some((l.prop, entries)))
        }
        None => {
            let mut fresh = vm
                .space
                .classes
                .struct_layout(l.entry)
                .map(|layout| layout.zero().clone())
                .ok_or_else(|| bad(VECTOR_WHAT, "VectorParameterValue has no layout"))?;
            write_struct_slot(&mut fresh, l.name, name.clone(), "ParameterName")?;
            {
                let value = fresh
                    .struct_mut()
                    .and_then(|s| s.fields.get_mut(l.value))
                    .and_then(Value::struct_mut)
                    .ok_or_else(|| bad(VECTOR_WHAT, "fresh entry holds no ParameterValue struct"))?;
                for (&at, &want) in l.color.iter().zip(&color) {
                    let slot = value.fields.get_mut(at).ok_or_else(|| bad(VECTOR_WHAT, "ParameterValue is short"))?;
                    *slot = Value::Float(want);
                }
            }
            if let Some(tv) = &l.over_time {
                write_struct_slot(&mut fresh, tv.start_time, Value::Float(-1.0), "StartTime")?;
                write_struct_slot(&mut fresh, tv.b_loop, Value::Bool(false), "bLoop")?;
                write_struct_slot(&mut fresh, tv.b_auto_activate, Value::Bool(true), "bAutoActivate")?;
                write_struct_slot(&mut fresh, tv.cycle_time, Value::Float(1.0), "CycleTime")?;
                write_struct_slot(&mut fresh, tv.b_normalize_time, Value::Bool(false), "bNormalizeTime")?;
                write_struct_slot(&mut fresh, tv.offset_time, Value::Float(0.0), "OffsetTime")?;
                write_struct_slot(&mut fresh, tv.b_offset_from_end, Value::Bool(false), "bOffsetFromEnd")?;
                let curve = fresh
                    .struct_mut()
                    .and_then(|s| s.fields.get_mut(tv.curve))
                    .and_then(Value::struct_mut)
                    .ok_or_else(|| bad(VECTOR_WHAT, "fresh entry holds no ParameterValueCurve struct"))?;
                let points = curve
                    .fields
                    .get_mut(tv.curve_points)
                    .ok_or_else(|| bad(VECTOR_WHAT, "ParameterValueCurve is short at Points"))?;
                *points = Value::array(Vec::new());
                let method = curve
                    .fields
                    .get_mut(tv.curve_interp_method)
                    .ok_or_else(|| bad(VECTOR_WHAT, "ParameterValueCurve is short at InterpMethod"))?;
                *method = Value::Byte(0);
            }
            entries.push(fresh);
            Ok(Some((l.prop, entries)))
        }
    }
}

/// `SetVectorParameterValue(ParameterName, Value)` in Off (module documentation).
pub fn set_vector_parameter_value(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let instance = c.this.ok_or_else(|| bad(VECTOR_WHAT, "called without a material instance"))?;
    let name = match c.arg(0)? {
        v @ Value::Name(_) => v.clone(),
        other => return Err(bad(VECTOR_WHAT, format!("ParameterName holds {}, not a name", other.kind_name()))),
    };
    let color = color_arg(c.vm, c.arg(1)?)?;
    let planned = match plan_set_vector(c.vm, instance, &name, color) {
        Ok(p) => p,
        Err(VmError::NotYet(_)) if super::fallback_enabled(c.vm) => {
            // UNVERIFIED Off-mode First-Hour fallback: skip unported/unloaded SetVectorParameterValue.
            return Ok(Value::None);
        }
        Err(e) => return Err(e),
    };
    if let Some((prop, entries)) = planned {
        c.vm.space.write(instance, PropAddr::scalar(prop), Value::array(entries))?;
    }
    Ok(Value::None)
}

// ---- GetInstancedMaterialInstanceConstant --------------------------------------------------------------------------

/// What the creation branch does, every check passed.
struct Creation {
    class: ClassId,
    set: MaterialPlan,
}

/// The preflight (module documentation): `Ok(Err(m))` when `m` is the answer with no write.
fn plan_instanced(vm: &Vm, component: ObjRef, index: i32) -> Result<Result<Creation, ObjRef>, VmError> {
    let material = get_material(vm, component, index)?;
    if let Some(m) = material {
        resident(vm, m, INSTANCED_WHAT)?;
        let x = vm.space.heap.get(m)?;
        if is_named(vm, x.class, MATERIAL_INSTANCE_CONSTANT) && x.outer == Some(component) {
            return Ok(Err(m));
        }
    }
    let class = crate::globals::ready_class(vm, MATERIAL_INSTANCE_CONSTANT)
        .ok()
        .filter(|&c| super::weapon_material::default_built(vm, c))
        .ok_or_else(|| VmError::from(NotYet::not_ported(instance_class_not_ready(), GAPS_RECORD)))?;
    // Host stand-in check on the instance class before it is made (queue 0r, review of #744; M6): in the game
    // `Engine.MaterialInstanceConstant` is always native.
    let native = first_native_class(vm, class);
    if !native.as_ref().is_some_and(|(_, p)| p.eq_ignore_ascii_case(MATERIAL_INSTANCE_CONSTANT)) {
        let named = native.map(|(_, p)| p).unwrap_or_else(|| class_path(vm, class));
        return Err(NotYet::not_ported(set_parent_for(&named), GAPS_RECORD).into());
    }
    parent_prop(vm, class, material)?;
    let set = plan_set_material(vm, component, index, Setting::NotMadeYet)?;
    Ok(Ok(Creation { class, set }))
}

/// #518's counters and the class-code loads (#685).
fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
}

fn create(vm: &mut Vm, component: ObjRef, index: i32, plan: Creation) -> Result<ObjRef, VmError> {
    let instance = ow_vm::interp::instantiate_from_defaults(vm, plan.class)?;
    vm.space.heap.get_mut(instance)?.outer = Some(component);
    vm.space.heap.note_write();
    // SetParent(GetMaterial(ElementIndex)): the material asked again.
    let parent = get_material(vm, component, index)?;
    set_parent(vm, instance, parent)?;
    if let MaterialPlan::Write { mut entries, index } = plan.set {
        entries[index] = Value::Object(Some(instance));
        commit_set_material(vm, component, entries)?;
    }
    Ok(instance)
}

/// `GetInstancedMaterialInstanceConstant(ElementIndex)` in Off (module documentation).
pub fn get_instanced(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = c.this.ok_or_else(|| bad(INSTANCED_WHAT, "called without a component"))?;
    let index = int_arg(c, INSTANCED_WHAT)?;
    let plan = match plan_instanced(c.vm, component, index) {
        Ok(Err(owned)) => return Ok(Value::Object(Some(owned))),
        Ok(Ok(plan)) => plan,
        Err(VmError::NotYet(_)) if super::fallback_enabled(c.vm) => {
            // UNVERIFIED Off-mode First-Hour fallback: cannot create MIC while class/layer is unready.
            return Ok(Value::Object(None));
        }
        Err(e) => return Err(e),
    };
    let before = marks(c.vm);
    match create(c.vm, component, index, plan) {
        Ok(instance) => Ok(Value::Object(Some(instance))),
        Err(e) if marks(c.vm) != before => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

/// Binds the material natives in Off, keep-existing: a key already bound is kept. Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let natives: [(&str, fn(&mut NativeCall<'_>) -> Result<Value, VmError>); 8] = [
        (GET_MATERIAL, get_material_native),
        (SET_PARENT, set_parent_native),
        (SET_VECTOR_PARAMETER_VALUE, set_vector_parameter_value),
        (GET_INSTANCED, get_instanced),
        (MIC_SET_PARENT, set_parent_native),
        (MIC_SET_VECTOR_PARAMETER_VALUE, set_vector_parameter_value),
        (MITV_SET_PARENT, set_parent_native),
        (MITV_SET_VECTOR_PARAMETER_VALUE, set_vector_parameter_value),
    ];
    for (key, f) in natives {
        if !vm.has_native(key) {
            vm.register_native(key, Rc::new(f))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "material_instances_tests.rs"]
mod tests;
