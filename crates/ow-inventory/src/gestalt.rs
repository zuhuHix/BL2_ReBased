//! Owner: lane IMPL-GESTALT-MESH-LAYER; gap closure by lane IMPL-GESTALT-GAPS (decision 2026-12-05-91). AI-assisted
//! (Claude Code, Opus 5.5, Antigravity). `WillowWeapon.BuildCompositeMesh` and
//! `SkeletalMeshComponent.InitGestaltMeshDataFromOther` in Off, coded from the analyst notes alone:
//! NATIVE_BUILD_COMPOSITE_MESH.md (#588, at ce0ec917), NATIVE_INIT_GESTALT_MESH_DATA.md (#591, at 67170f22), and
//! NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md section 2 (decision 2026-12-05-89). This lane read neither native (clean
//! room). Every rule is the notes' reading of the executable, **UNVERIFIED** in the running game.
//!
//! **`BuildCompositeMesh(C, D)`** (NATIVE_BUILD_COMPOSITE_MESH.md section 4; NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md
//! section 2.2 confirms zero lazy `LoadObject` calls). The preflight runs in the note's order, and the first failure
//! is the answer:
//! 1. `D.WeaponTypeDefinition` (an object field, else a data error, `VmError::Script`, as every field of `D` read here). None answers None, and nothing else is checked,
//!    the component included.
//! 2. The type must be resident (not unloaded or failed), else [`NOT_LOADED`] (`NotPorted`, host residency boundary).
//!    Resident here also means filled: a slotless stand-in type, gestalt definition or part is [`STAND_IN`] (`NotPorted`,
//!    host stand-in boundary), never a heap error. Its `GestaltMesh` must be a scalar object field.
//! 3. The path choice. When `GestaltMesh` is set, that definition must be resident ([`NOT_LOADED`], `NotPorted`) and its
//!    `GestaltSkeletalMesh` a scalar object field. Both set: the gestalt path. Otherwise: the non-gestalt path.
//! 4. The part walk: `D`'s slots in `AllParts` order ([`WEAPON_ALL_PARTS`] without the two name parts), empty slots
//!    skipped. Each part must be resident ([`NOT_LOADED`], `NotPorted`). Then `bIsGestaltMode` (a scalar bool) is read,
//!    followed lazily by only the branch-used fields: `GestaltModeSkeletalMeshName` (a scalar name) on the gestalt path
//!    when `bIsGestaltMode` is true, `NongestaltSkeletalMesh` (a scalar object) when `bIsGestaltMode` is false, and
//!    `AdditionalGestaltModeSkeletalMeshNames` (a static array of names) on the gestalt path when the resolved primary
//!    name is not `None`. A part not in gestalt mode is named by its `NongestaltSkeletalMesh` handle's object name. The
//!    heap holds that name for an unloaded handle too, so it is read without loading the mesh.
//! 5. The component `C`, on the gestalt path only:
//!    - None is a data error;
//!    - so is a class that is not `Engine.SkeletalMeshComponent`, or that declares no scalar struct `GestaltData`;
//!    - an unloaded or failed handle is [`COMPONENT_NOT_LOADED`] (`NotPorted`, host residency boundary).
//!
//! **Its answers:**
//! - the gestalt path fills the component's `GestaltData` (lane IMPL-GESTALT-DATA-LAYER, `crate::gestalt_data`, from
//!   NATIVE_GESTALT_DATA_LAYER.md): its preflight, then one whole-slot write, then the shared mesh is the answer;
//! - the non-gestalt path answers None for zero meshes and that mesh for one. Two or more refuse
//!   `LayerAbsent(`[`MERGE_LAYER`]`)` ([`MERGE`]).
//!
//! **`InitGestaltMeshDataFromOther(From)`** (NATIVE_INIT_GESTALT_MESH_DATA.md section 5;
//! NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md section 2.2). The preflight, in order. Checks 1 and 2 apply one order to each
//! operand ([`operand`], lane FOLLOWUP-GESTALT-OPERAND-ORDER), the receiver first, then the argument:
//! 1. and 2.:
//!    - None is a data error ([`RECEIVER_NONE`], or "ComponentToCopyFrom is None");
//!    - an unloaded or failed handle is `NotPorted` ([`RECEIVER_NOT_LOADED`], [`ARGUMENT_NOT_LOADED`]), decided before
//!      any class or field is read, so a handle is never misclassified;
//!    - a resident object that is not a `SkeletalMeshComponent`, or whose class declares no scalar struct `GestaltData`,
//!      is a data error naming the class or the field. The receiver's class check is the port's (**UNVERIFIED**): the note
//!      names it for the argument only;
//!
//! 3. the receiver being the argument is a self-assignment: confirmed exact no-op by binary inspection
//!    (NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md section 2.2, UNVERIFIED in the running game), succeeding with nothing
//!    written;
//! 4. both components' `GestaltData` slots must be held whole (`crate::gestalt_data::held_whole`, F1 of
//!    NATIVE_GESTALT_DATA_LAYER.md): a store definition whose slots were never filled is [`NOT_DECODED`] (`NotPorted`),
//!    a slotless stand-in is `crate::gestalt_data::INIT_STAND_IN` (`NotPorted`, the hub's ruling on #603), and a slot
//!    that does not match its declaration is a data error.
//!
//! Then the argument's value is copied into the receiver: one whole-slot heap write (lane IMPL-GESTALT-DATA-LAYER).
//!
//! **Write-free preflights.** [`plan_build`] and [`plan_init`] take `&Vm`: they cannot write, load (a lazy load is a
//! write) or draw. Each native then makes at most one write, its whole-slot write, so no refusal carries the "stopped
//! after partial writes: " prefix inside the native. The caller's write tracking marks it when earlier steps wrote.
//!
//! **Only in `ParityMode::Off`.** The C++ reference binds neither native, so Reference keeps the VM's stub policy.
//! `WillowItem`'s twin of `BuildCompositeMesh` is not bound here.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{NameId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::equip::natives::WEAPON_ALL_PARTS;
use crate::equip::{bad, field, object_of};
use crate::gestalt_data::{Native, SlotWrite};

/// The records the two natives follow.
pub const BUILD_RECORD: &str = "docs/verification/NATIVE_BUILD_COMPOSITE_MESH.md";
pub const INIT_RECORD: &str = "docs/verification/NATIVE_INIT_GESTALT_MESH_DATA.md";
/// The gap-closure record confirming zero lazy loads in `BuildCompositeMesh`, exact self-copy no-op in
/// `InitGestaltMeshDataFromOther`, and `NotPorted` reclassifications for host residency/stand-in/decode boundaries.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_GESTALT_AND_ACTOR_TAKE_GAPS.md";

/// The native keys [`register`] binds in Off.
pub const BUILD_COMPOSITE_MESH: &str = "WillowWeapon.BuildCompositeMesh(object,weapondefinitiondata)";
pub const INIT_GESTALT_MESH_DATA: &str = "SkeletalMeshComponent.InitGestaltMeshDataFromOther(object)";

/// Opt-in `ParityMode::Off` policy enabling clean, deterministic First-Hour fallbacks for unloaded/stand-in
/// gestalt definitions, undecoded arrays/slots, unloaded component classes, and multi-mesh non-gestalt merges.
/// Every fallback rule is **UNVERIFIED** in the running game. Default `Off` and `Reference` remain strict.
#[derive(Debug, Clone, Copy, Default)]
pub struct GestaltFallbackPolicy;

/// Installs [`GestaltFallbackPolicy`] on `vm` (idempotent; strictly no-op outside `ParityMode::Off`).
pub fn enable_gestalt_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<GestaltFallbackPolicy>().is_none() {
        vm.add_service(GestaltFallbackPolicy)?;
    }
    Ok(())
}

/// Returns true only in `ParityMode::Off` when [`GestaltFallbackPolicy`] is installed.
pub(crate) fn fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<GestaltFallbackPolicy>().is_some()
}

/// Whether `e` is a `NotYet { NotPorted }` refusal eligible for [`GestaltFallbackPolicy`] fallback.
pub(crate) fn is_not_ported(e: &VmError) -> bool {
    matches!(e, VmError::NotYet(n) if n.missing == ow_core::Missing::NotPorted)
}

/// The absent layer of the non-gestalt path with two or more meshes.
pub const MERGE_LAYER: &str = "a skeletal mesh merge";

/// The named `NotYet`s.
pub const MERGE: &str = "BuildCompositeMesh: merging the parts' meshes";
pub const NOT_LOADED: &str = "BuildCompositeMesh: a definition it reads is not loaded (a load is a write)";
pub const COMPONENT_NOT_LOADED: &str = "BuildCompositeMesh: the component is an unloaded handle (a load is a write)";
/// The receiver None (lane FOLLOWUP-GESTALT-OPERAND-ORDER; the note does not read it: a script call always has one).
pub const RECEIVER_NONE: &str = "InitGestaltMeshDataFromOther: the receiver component is None";
pub const RECEIVER_NOT_LOADED: &str =
    "InitGestaltMeshDataFromOther: the component is an unloaded handle (a load is a write)";
pub const ARGUMENT_NOT_LOADED: &str =
    "InitGestaltMeshDataFromOther: ComponentToCopyFrom is an unloaded handle (a load is a write)";
pub const STAND_IN: &str =
    "BuildCompositeMesh: a definition that is a stand-in with no properties (an object the store cannot load)";
pub const NOT_DECODED: &str =
    "InitGestaltMeshDataFromOther: a component whose properties the store has not decoded (a decode is a write)";

/// The component class both natives require.
pub const COMPONENT_CLASS: &str = "Engine.SkeletalMeshComponent";

const BUILD: &str = "WillowWeapon.BuildCompositeMesh";
const INIT: &str = "SkeletalMeshComponent.InitGestaltMeshDataFromOther";

/// The path `BuildCompositeMesh` takes for definition data whose type is set (the note's section 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompositePlan {
    /// The gestalt path: the gestalt definition, its shared mesh, and the part names it would apply, in walk order.
    Gestalt { definition: ObjRef, mesh: ObjRef, names: Vec<NameId> },
    /// The non-gestalt path: the parts' non-gestalt meshes, in walk order.
    Meshes(Vec<ObjRef>),
}

/// The declared kind and dimension of `o`'s property `name`, else a data error naming the field.
fn declared(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(ow_object::ids::PropId, PropKind, i32), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let d = vm.space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    Ok((p, d.kind.clone(), d.array_dim))
}

fn require_not_skipped(
    vm: &Vm,
    o: ObjRef,
    p: ow_object::ids::PropId,
    name: &str,
    what: &str,
    record: &'static str,
) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped on decode (tainted default)"),
            record,
        )
        .into());
    }
    Ok(())
}

/// `o`'s scalar property `name` (`array_dim == 1`) with a declared kind accepted by `ok`.
fn scalar_of(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    want: &str,
    ok: impl Fn(&PropKind) -> bool,
    what: &str,
) -> Result<Value, VmError> {
    let (p, kind, dim) = declared(vm, o, name, what)?;
    require_not_skipped(vm, o, p, name, what, BUILD_RECORD)?;
    if dim != 1 {
        return Err(bad(what, format!("{name} is a static array (dimension {dim}), not {want}")));
    }
    if !ok(&kind) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not {want}")));
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn object_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let v = scalar_of(vm, o, name, "an object", |k| matches!(k, PropKind::Object { .. }), what)?;
    object_of(&v, &format!("{what}: {name}"))
}

fn bool_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    match scalar_of(vm, o, name, "a bool", |k| matches!(k, PropKind::Bool), what)? {
        Value::Bool(b) => Ok(b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn name_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<NameId, VmError> {
    let v = scalar_of(vm, o, name, "a name", |k| matches!(k, PropKind::Name), what)?;
    name_value(&v, name, what)
}

fn name_value(v: &Value, name: &str, what: &str) -> Result<NameId, VmError> {
    match v {
        Value::Name(n) => Ok(*n),
        other => Err(bad(what, format!("{name} holds {}, not a name", other.kind_name()))),
    }
}

/// Every element of `o`'s static name array `name` (declared as names, else a data error).
fn names_field(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<NameId>, VmError> {
    let (p, kind, dim) = declared(vm, o, name, what)?;
    require_not_skipped(vm, o, p, name, what, BUILD_RECORD)?;
    if kind != PropKind::Name {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not names")));
    }
    let dim = u32::try_from(dim).map_err(|_| bad(what, format!("{name} has a negative dimension")))?;
    (0..dim).map(|i| name_value(vm.space.read(o, PropAddr::element(p, i))?, name, what)).collect()
}

/// The part slots of `D` the walk visits: [`WEAPON_ALL_PARTS`] without its last two, the name parts.
const WALKED_PARTS: usize = WEAPON_ALL_PARTS.len() - 2;

/// Field `name` of the definition data `data`; a bad field is a data error (`VmError::Script`, the note's check 1).
fn data_field(vm: &Vm, data: &Value, name: &str) -> Result<Value, VmError> {
    field(vm, data, name).map_err(|e| bad(BUILD, format!("WeaponDefinitionData.{name}: {e}")))
}

/// Whether `o` lacks the slots its class lays out.
fn slotless(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    Ok(u32::try_from(x.slots.len()).ok() != vm.space.classes.get_layout(x.class).map(|l| l.slot_count()))
}

/// [`resident`], and filled: a slotless stand-in definition is [`STAND_IN`] (`NotPorted`, review r1 of #596).
fn resident_definition(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    resident(vm, o, NOT_LOADED, BUILD_RECORD)?;
    if slotless(vm, o)? {
        return Err(NotYet::not_ported(STAND_IN, BUILD_RECORD).into());
    }
    Ok(())
}

/// `o` must be resident (neither unloaded nor failed), else `NotYet { NotPorted }` with `text` and `record`.
fn resident(vm: &Vm, o: ObjRef, text: &'static str, record: &'static str) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return Err(NotYet::not_ported(text, record).into());
    }
    Ok(())
}

/// `o`'s class is a `SkeletalMeshComponent`, else a data error (refuses unloaded/undefined class stubs with
/// `NotPorted` so an unloaded subclass is never misclassified).
fn is_component(vm: &Vm, o: ObjRef, role: &str, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let mut cur = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cur {
        steps += 1;
        if steps > 256 {
            return Err(bad(what, format!("{role} has a cyclic class inheritance chain")));
        }
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_ported(
                format!("{what}: {role}'s class {c:?} is not loaded (a load is a write)"),
                GAPS_RECORD,
            )
            .into());
        };
        if layout.path().as_str().eq_ignore_ascii_case(COMPONENT_CLASS) {
            return Ok(());
        }
        if !layout.is_defined() {
            return Err(NotYet::not_ported(
                format!("{what}: {role}'s class {} is not loaded (a load is a write)", layout.path().as_str()),
                GAPS_RECORD,
            )
            .into());
        }
        cur = layout.super_class();
    }
    Err(bad(what, format!("{role} is a {}, not a {COMPONENT_CLASS}", ow_attr::eval::class_path(&vm.space, o))))
}

/// `o`'s class declares `GestaltData` as a struct, else a data error.
fn has_gestalt_data(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    match declared(vm, o, "GestaltData", what)? {
        (_, PropKind::Struct(_), 1) => Ok(()),
        (_, kind, dim) => Err(bad(what, format!("GestaltData is declared as {kind:?} (dimension {dim}), not a struct"))),
    }
}

/// Whether `v` is a complete scalar value (`dim == 1`) of `kind`, nested structs and arrays included (the same variant,
/// a struct value of the declared struct with every entry of its layout).
pub(crate) fn complete(vm: &Vm, v: &Value, kind: &PropKind, dim: i32) -> bool {
    if dim != 1 {
        return false;
    }
    match (kind, v) {
        (PropKind::Struct(ty), Value::Struct(sv)) => {
            let Some(layout) = vm.space.classes.struct_layout(*ty) else { return false };
            sv.ty == *ty
                && u32::try_from(sv.fields.len()).ok() == Some(layout.slot_count())
                && layout.fields().all(|(at, d)| {
                    (0..d.array_dim.max(1)).all(|i| {
                        let Some(idx) = usize::try_from(at)
                            .ok()
                            .and_then(|base| usize::try_from(i).ok().and_then(|off| base.checked_add(off)))
                        else {
                            return false;
                        };
                        sv.fields.get(idx).is_some_and(|f| complete(vm, f, &d.kind, 1))
                    })
                })
        }
        (PropKind::Array(inner), Value::Array(items)) => items.iter().all(|x| complete(vm, x, inner, 1)),
        (PropKind::Int, Value::Int(_))
        | (PropKind::Float, Value::Float(_))
        | (PropKind::Bool, Value::Bool(_))
        | (PropKind::Byte { .. }, Value::Byte(_))
        | (PropKind::Str, Value::Str(_))
        | (PropKind::Name, Value::Name(_))
        | (PropKind::Object { .. }, Value::Object(_))
        | (PropKind::Interface { .. }, Value::Interface(_) | Value::Object(_))
        | (PropKind::Class { .. }, Value::Class(_)) => true,
        _ => false,
    }
}

/// The plan of `BuildCompositeMesh` for definition data `data`: steps 1 to 4 of the module documentation. `None` when
/// `D.WeaponTypeDefinition` is None. It reads only resident objects and writes nothing.
pub fn composite_plan(vm: &Vm, data: &Value) -> Result<Option<CompositePlan>, VmError> {
    let fallback = fallback_enabled(vm);
    let Some(ty) = object_of(&data_field(vm, data, "WeaponTypeDefinition")?, "WeaponTypeDefinition")? else {
        return Ok(None);
    };
    if let Err(e) = resident_definition(vm, ty) {
        if fallback && is_not_ported(&e) {
            // UNVERIFIED Off-mode First-Hour fallback: unloaded/stand-in WeaponTypeDefinition -> no mesh.
            return Ok(None);
        }
        return Err(e);
    }
    let gestalt = match object_field(vm, ty, "GestaltMesh", BUILD)? {
        Some(g) => match resident_definition(vm, g) {
            Ok(()) => object_field(vm, g, "GestaltSkeletalMesh", BUILD)?.map(|mesh| (g, mesh)),
            Err(e) if fallback && is_not_ported(&e) => {
                // UNVERIFIED Off-mode First-Hour fallback: unloaded/stand-in GestaltMesh -> non-gestalt path.
                None
            }
            Err(e) => return Err(e),
        },
        None => None,
    };
    let mut names = Vec::new();
    let mut meshes = Vec::new();
    for slot in &WEAPON_ALL_PARTS[..WALKED_PARTS] {
        let Some(part) = object_of(&data_field(vm, data, slot)?, slot)? else {
            continue;
        };
        if let Err(e) = resident_definition(vm, part) {
            if fallback && is_not_ported(&e) {
                // UNVERIFIED Off-mode First-Hour fallback: skip unloaded/stand-in part.
                continue;
            }
            return Err(e);
        }
        let gestalt_mode = bool_field(vm, part, "bIsGestaltMode", BUILD)?;
        if gestalt.is_some() {
            let name = if gestalt_mode {
                name_field(vm, part, "GestaltModeSkeletalMeshName", BUILD)?
            } else {
                match object_field(vm, part, "NongestaltSkeletalMesh", BUILD)? {
                    // The handle's own name: held by the heap for an unloaded handle too (no load).
                    Some(m) => vm.space.heap.get(m)?.name,
                    None => NameId::NONE,
                }
            };
            if name != NameId::NONE {
                let extra = names_field(vm, part, "AdditionalGestaltModeSkeletalMeshNames", BUILD)?;
                names.push(name);
                names.extend(extra.into_iter().filter(|n| *n != NameId::NONE));
            }
        } else if !gestalt_mode
            && let Some(m) = object_field(vm, part, "NongestaltSkeletalMesh", BUILD)?
        {
            meshes.push(m);
        }
    }
    Ok(Some(match gestalt {
        Some((definition, mesh)) => CompositePlan::Gestalt { definition, mesh, names },
        None => CompositePlan::Meshes(meshes),
    }))
}

/// The write-free preflight of `BuildCompositeMesh(component, data)` (module documentation): the answered mesh and,
/// on the gestalt path, the planned whole-slot fill.
pub fn plan_build(
    vm: &Vm,
    component: Option<ObjRef>,
    data: &Value,
) -> Result<(Option<ObjRef>, Option<SlotWrite>), VmError> {
    let fallback = fallback_enabled(vm);
    match composite_plan(vm, data)? {
        None => Ok((None, None)),
        Some(CompositePlan::Gestalt { definition, mesh, names }) => {
            let c = component.ok_or_else(|| bad(BUILD, "BuildCompositeMesh: the component is None"))?;
            if let Err(e) = is_component(vm, c, "the component", BUILD) {
                if fallback && is_not_ported(&e) {
                    // UNVERIFIED Off-mode First-Hour fallback: unloaded component class -> return mesh without write.
                    return Ok((Some(mesh), None));
                }
                return Err(e);
            }
            has_gestalt_data(vm, c, BUILD)?;
            if let Err(e) = resident(vm, c, COMPONENT_NOT_LOADED, BUILD_RECORD) {
                if fallback && is_not_ported(&e) {
                    // UNVERIFIED Off-mode First-Hour fallback: unloaded component -> return mesh without write.
                    return Ok((Some(mesh), None));
                }
                return Err(e);
            }
            let fill = crate::gestalt_data::plan_fill_opt(vm, c, definition, &names)?;
            Ok((Some(mesh), fill))
        }
        Some(CompositePlan::Meshes(m)) => match m.as_slice() {
            [] => Ok((None, None)),
            [one] => Ok((Some(*one), None)),
            [first, ..] if fallback => {
                // UNVERIFIED Off-mode First-Hour fallback: select the first part mesh when merge layer is absent.
                Ok((Some(*first), None))
            }
            _ => Err(NotYet::layer_absent(MERGE, MERGE_LAYER, BUILD_RECORD).into()),
        },
    }
}

/// `BuildCompositeMesh(component, data)` in Off: [`plan_build`], then its one write; the answered mesh.
pub fn build_composite_mesh(vm: &mut Vm, component: Option<ObjRef>, data: &Value) -> Result<Option<ObjRef>, VmError> {
    let (mesh, fill) = plan_build(vm, component, data)?;
    if let Some(w) = fill {
        w.apply(vm)?;
    }
    Ok(mesh)
}

/// The write-free preflight of `InitGestaltMeshDataFromOther(from)` on `this` (module documentation): `None` for a
/// self-copy (nothing to write), else the planned whole-slot copy.
pub fn plan_init(vm: &Vm, this: Option<ObjRef>, from: Option<ObjRef>) -> Result<Option<SlotWrite>, VmError> {
    let fallback = fallback_enabled(vm);
    let this = match receiver(vm, this) {
        Ok(o) => o,
        Err(e) if fallback && is_not_ported(&e) => {
            // UNVERIFIED Off-mode First-Hour fallback: unloaded receiver or class -> no-op copy.
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let from = match operand(
        vm,
        from,
        "InitGestaltMeshDataFromOther: ComponentToCopyFrom is None",
        "ComponentToCopyFrom",
        ARGUMENT_NOT_LOADED,
    ) {
        Ok(o) => o,
        Err(e) if fallback && is_not_ported(&e) => {
            // UNVERIFIED Off-mode First-Hour fallback: unloaded source or class -> no-op copy.
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if from == this {
        return Ok(None);
    }
    crate::gestalt_data::plan_copy_opt(vm, this, from)
}

/// Checks 1 and 2 for one operand of the copy, in one order (lane FOLLOWUP-GESTALT-OPERAND-ORDER): None is a data error
/// (`none`); an unloaded or failed handle is `NotPorted` (`unloaded`), before any class or field is read; then a class
/// that is not a `SkeletalMeshComponent`, or that declares no scalar struct `GestaltData`, is a data error naming
/// `role`'s class or the field. Every read is the class table's or the heap's own: nothing loads, writes or draws, and
/// no name is interned.
fn operand(vm: &Vm, o: Option<ObjRef>, none: &str, role: &str, unloaded: &'static str) -> Result<ObjRef, VmError> {
    let o = o.ok_or_else(|| bad(INIT, none))?;
    resident(vm, o, unloaded, INIT_RECORD)?;
    is_component(vm, o, role, INIT)?;
    has_gestalt_data(vm, o, INIT)?;
    Ok(o)
}

/// `InitGestaltMeshDataFromOther(from)` on `this` in Off: [`plan_init`], then its one write.
pub fn init_gestalt_mesh_data(vm: &mut Vm, this: Option<ObjRef>, from: Option<ObjRef>) -> Result<(), VmError> {
    if let Some(w) = plan_init(vm, this, from)? {
        w.apply(vm)?;
    }
    Ok(())
}

/// Check 4 of the copy for one component (F1), kept under its #596 name.
pub fn held_whole(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    crate::gestalt_data::held_whole(vm, o, Native::Init)
}

fn build_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = object_of(c.arg(0)?, BUILD)?;
    let data = c.arg(1)?.clone();
    Ok(Value::Object(build_composite_mesh(c.vm, component, &data)?))
}

fn init_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    // The receiver first, whole (review r1 of #634): its None, residency, class and field are answered before argument
    // 0 is read or converted, so a bad argument never hides a receiver's refusal.
    if let Err(e) = receiver(c.vm, c.this) {
        if fallback_enabled(c.vm) && is_not_ported(&e) {
            return Ok(Value::None);
        }
        return Err(e);
    }
    let from = object_of(c.arg(0)?, INIT)?;
    init_gestalt_mesh_data(c.vm, c.this, from)?;
    Ok(Value::None)
}

/// The receiver's checks of [`plan_init`] alone ([`operand`]), for the native's wrapper (review r1 of #634).
fn receiver(vm: &Vm, this: Option<ObjRef>) -> Result<ObjRef, VmError> {
    operand(vm, this, RECEIVER_NONE, "the receiver", RECEIVER_NOT_LOADED)
}

/// Binds both natives in `ParityMode::Off`; Reference binds nothing. Keep-existing per key (review r1 of #634): a key
/// an earlier pack bound keeps its handler, and the other key is still bound when it is absent.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if !vm.has_native(BUILD_COMPOSITE_MESH) {
        vm.register_native(BUILD_COMPOSITE_MESH, Rc::new(build_native))?;
    }
    if !vm.has_native(INIT_GESTALT_MESH_DATA) {
        vm.register_native(INIT_GESTALT_MESH_DATA, Rc::new(init_native))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "gestalt_tests.rs"]
pub(crate) mod tests;
