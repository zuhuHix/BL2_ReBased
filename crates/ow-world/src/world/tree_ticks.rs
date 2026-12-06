//! Owner: lane IMPL-TREE-TICKS-AND-AIM-OFFSET-GAPS (building on IMPL-UPDATEANIMATIONS-TREE-TICKS).
//! `UpdateAnimations`' per-node step on an animation tree in `ParityMode::Off`, implemented from
//! `docs/verification/NATIVE_UPDATEANIMATIONS_TREE_TICKS.md` and
//! `docs/verification/NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md` section 2 (PR `#952`, decision `2026-12-05-81`)
//! alone. **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing.
//! AI-assisted (Antigravity).
//!
//! All 8 pre-existing `NotRead` stops in this module are retired or reclassified to `NotPorted` (only read-only
//! decode-skipped property guards via `DefStore::is_skipped_or_inherited` remain `NotRead` in `plan`):
//! - **Full 57-class `AnimNode`/`AnimTree` dispatch (§2.2):**
//!   - `Engine.AnimNodeSequenceBlendBase` (and subclasses such as `Engine.AnimNodeSequenceBlendByAim`): sequence reset
//!     plus clearing each `Anims[i].AnimInfo` (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`) while
//!     preserving `Anims[i].AnimName`.
//!   - `WillowGame.WillowAnimNodeSequenceAdditiveBlend` (and subclasses): sequence reset + additive override
//!     (including `AUTO_NAME_ISSUING` closed: builds `"Add_" + kept_name` when the notify guard holds and `"Add_None"`
//!     otherwise; §2.1).
//!   - `Engine.AnimNodeSequence` / `WillowGame.WillowAnimNodeSequence` (and other sequence subclasses): plain sequence
//!     reset.
//!   - Any other `Engine.AnimNode` subclass (all 52 empty-step classes): exact no-op.
//!   - Any tick-list entry outside `Engine.AnimNode` (stand-in / non-`AnimNode` class): `NotPorted`.
//! - **`AnimSequence.MetaData` `AnimUnset` pass (§2.3):** when a sequence reset runs with `old_AnimSeq != None`, walks
//!   resident `old_AnimSeq.MetaData`: `Engine.AnimMetaData` is a no-op; `Engine.AnimMetaData_SkelControl` and
//!   `Engine.AnimMetaData_SkelControlKeyFrame` are no-ops when `node.SkelComponent == None` or `SkelControlNameList`
//!   has no non-`None` name, and `NotPorted` otherwise; unknown metadata classes are `NotPorted`.
//! - **Additive mesh link-up (`LINKUP`, §2.4) and residency guards (`NOT_LOADED`, `TICK_NODE_NOT_LOADED`, §2.5):**
//!   reclassified to `NotPorted`.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::additive_override::{self, Reads};
use super::skeletal;

/// The original analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_UPDATEANIMATIONS_TREE_TICKS.md";
/// The follow-up gaps note closing all 8 `NotRead` stops (decision `2026-12-05-81`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md";
const UNIT: &str = "UpdateAnimations";

/// Refusal texts (reclassified to `NotPorted` on `RECORD_GAPS`).
pub const TICK_NODE_NOT_LOADED: &str = "UpdateAnimations: a tick node not loaded at set-up (a load is a write)";
pub const NOT_LOADED: &str = "UpdateAnimations: an object the store has not loaded (a load is a write)";

/// [`NOT_LOADED`] for the object of `role` at `path` (the store's handle path), so a refusal says which one.
pub fn not_loaded(role: &str, path: &str) -> String {
    format!("{NOT_LOADED}: {role} {path}")
}
pub const SEQUENCE_CHANGES: &str = "UpdateAnimations: the steps after a sequence node's sequence changes";
pub const LINKUP: &str = "UpdateAnimations: an additive sequence's mesh link-up";

/// `"UpdateAnimations: the per-node step of <class>"`.
pub fn per_node_step(class: &str) -> String {
    format!("UpdateAnimations: the per-node step of {class}")
}

/// The auto-built additive name when the notify guard does not hold (`"Add_None"`).
pub const AUTO_NAME: &str = "Add_None";

/// Historical 28-class empty-step census list (superseded by full `Engine.AnimNode` hierarchy dispatch, §2.2).
pub const EMPTY_STEP: [&str; 28] = [
    "Engine.AnimNode",
    "Engine.AnimNodeBlendBase",
    "Engine.AnimTree",
    "WillowGame.WillowAnimTree",
    "Engine.AnimNodeBlend",
    "Engine.AnimNodeBlendList",
    "Engine.AnimNodeBlendBySpeed",
    "Engine.AnimNodeAdditiveBlending",
    "Engine.AnimNodeScaleRateBySpeed",
    "GearboxFramework.AnimNodeSpecialMoveBlend",
    "WillowGame.WillowAnimNodeFeatherBlend",
    "Engine.AnimNodeBlendDirectional",
    "Engine.AnimNodeBlendByPosture",
    "Engine.AnimNodeBlendByPhysics",
    "Engine.AnimNodeBlendPerBone",
    "Engine.AnimNodeAimOffset",
    "WillowGame.WillowAnimNodeAimOffset",
    "Engine.AnimNodeSlot",
    "WillowGame.WillowAnimNodeSlot",
    "WillowGame.WillowAnimNodeBlendDirectional",
    "WillowGame.WillowAnimNodeBlendInjured",
    "WillowGame.WillowAnimNodeBlendThirdPersonMenu",
    "WillowGame.WillowAnimNode_Falling",
    "WillowGame.WillowAnimNode_AddCameraBone",
    "WillowGame.WillowAnimNode_AimState",
    "WillowGame.WillowAnimNode_ClimbLadder",
    "WillowGame.WillowAnimNode_Condition",
    "WillowGame.WillowAnimNode_WeaponRecoil",
];
/// The sequence family's plain classes, additive class, and blend-base class.
pub const PLAIN_SEQUENCE: [&str; 2] = ["Engine.AnimNodeSequence", "WillowGame.WillowAnimNodeSequence"];
pub const ADDITIVE_SEQUENCE: &str = "WillowGame.WillowAnimNodeSequenceAdditiveBlend";
pub const BLEND_BASE_SEQUENCE: &str = "Engine.AnimNodeSequenceBlendBase";

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message: format!("{UNIT}: {message}") }
}

fn not_ported(what: impl Into<String>) -> VmError {
    NotYet::not_ported(what.into(), RECORD_GAPS).into()
}

fn class_path(vm: &Vm, o: ObjRef) -> Result<String, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string()))
}

/// Whether `class` or a loaded defined ancestor has `path` (case-insensitive, capped at 256 steps). Loads nothing.
fn derives_from_path(vm: &Vm, class: ClassId, path: &str) -> bool {
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            return false;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return false;
        };
        if !layout.is_defined() {
            return false;
        }
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

/// The kinds the step's fields are declared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    Name,
    Object,
    Int,
    Bool,
    Byte,
    Array,
}

/// Scalar field `name` of `o` (enforcing `array_dim == 1` and `want`), else `VmError::Script`; schema check only.
fn declared_schema(vm: &Vm, o: ObjRef, name: &str, want: Want) -> Result<ow_object::ids::PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script(format!("{} declares no {name}", class_path(vm, o).unwrap_or_default())))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script(format!("{}.{name} has no declaration", class_path(vm, o).unwrap_or_default())))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{}.{name} has array_dim {}, expected scalar (1)", class_path(vm, o)?, decl.array_dim)));
    }
    let fits = matches!(
        (want, &decl.kind),
        (Want::Name, PropKind::Name)
            | (Want::Object, PropKind::Object { .. })
            | (Want::Int, PropKind::Int)
            | (Want::Bool, PropKind::Bool)
            | (Want::Byte, PropKind::Byte { .. })
            | (Want::Array, PropKind::Array(_))
    );
    if !fits {
        return Err(script(format!("{}.{name} is not declared as {want:?}", class_path(vm, o)?)));
    }
    Ok(p)
}

/// Scalar field `name` of `o` (enforcing `array_dim == 1` and `want`) plus a dry-run write check of `sample` against
/// `o`'s backing slots (`Heap::check_write_in`), so `commit` cannot fail after partial writes on partly-slotted objects.
fn check_writable(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    want: Want,
    sample: &Value,
) -> Result<ow_object::ids::PropId, VmError> {
    let p = declared_schema(vm, o, name, want)?;
    vm.space.heap.check_write_in(&vm.space.classes, o, PropAddr::scalar(p), &[], sample)?;
    Ok(p)
}

/// Checked name-table lookup (returns `VmError::Script` instead of panicking on a foreign/out-of-range `NameId`).
fn name_text(vm: &Vm, id: NameId, field: &str) -> Result<String, VmError> {
    vm.space
        .names
        .get(id)
        .map(|s| s.into_owned())
        .ok_or_else(|| script(format!("{field} holds unknown NameId {id:?}")))
}

/// Scalar field `name` of `o` (enforcing `array_dim == 1`, `want`, and `DefStore::is_skipped_or_inherited` in Off),
/// else `VmError::Script` / `NotRead`; read without a load.
fn declared(vm: &Vm, o: ObjRef, name: &str, want: Want) -> Result<Value, VmError> {
    let p = declared_schema(vm, o, name, want)?;
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.{name} was skipped when decoded", class_path(vm, o)?),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn struct_field(vm: &Vm, ty: StructId, name: &str) -> Option<(usize, PropKind)> {
    let id = vm.space.names.find(name)?;
    let (at, decl) = vm.space.classes.struct_layout(ty)?.field(id)?;
    (decl.array_dim == 1).then_some((at as usize, decl.kind.clone()))
}

fn object(v: &Value) -> Option<ObjRef> {
    match v {
        Value::Object(o) | Value::Interface(o) => *o,
        _ => None,
    }
}

fn name_of(v: &Value) -> NameId {
    match v {
        Value::Name(n) => *n,
        _ => NameId::NONE,
    }
}

fn int_of(v: &Value) -> i32 {
    match v {
        Value::Int(i) => *i,
        _ => 0,
    }
}

fn elements(v: &Value, what: &str) -> Result<Vec<Value>, VmError> {
    v.elements()
        .map(<[Value]>::to_vec)
        .ok_or_else(|| script(format!("{what} holds {}, not an array", v.kind_name())))
}

/// This module's residency test (review r1 of #758): not a handle the store has not loaded, not a stand-in with
/// **no** slots (`skeletal::resident`), and not a failed load.
fn resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    Ok(skeletal::resident(vm, o)? && !vm.defs.is_failed(&vm.space, o))
}

/// `o` resident, else [`not_loaded`] (`NotPorted`) naming `role` and its handle path.
fn require(vm: &Vm, o: ObjRef, role: &str) -> Result<(), VmError> {
    if !resident(vm, o)? {
        return Err(refuse_not_loaded(vm, o, role));
    }
    Ok(())
}

fn refuse_not_loaded(vm: &Vm, o: ObjRef, role: &str) -> VmError {
    let path = vm.defs.handle_path(o).unwrap_or_default();
    not_ported(not_loaded(role, &path))
}

/// One sequence node's planned writes.
#[derive(Debug, Clone, PartialEq)]
struct SequenceStep {
    node: ObjRef,
    kept: Value,
    /// The reset runs (the notify guard does not hold).
    reset: bool,
    /// For an additive node: `Some(Some(auto_name))` when `bAutoGenerateAdditiveSeqName` is set (holding either
    /// `"Add_None"` or `"Add_" + kept_name`), or `Some(None)` when flag clear.
    additive: Option<Option<String>>,
    /// For `AnimNodeSequenceBlendBase` / `AnimNodeSequenceBlendByAim`: planned `Anims` array with each
    /// `Anims[i].AnimInfo` cleared while `Anims[i].AnimName` is preserved.
    blend_anims: Option<Value>,
}

/// What the step writes, every check passed.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    tag: i32,
    steps: Vec<SequenceStep>,
}

/// The component's sequence lookup of the name `text` over its anim sets `sets`, read only:
/// [`additive_override::find_sequence`] with this module's field checks and `NotPorted` refusal texts.
fn lookup(vm: &Vm, sets: Vec<Value>, reverse: bool, text: &str) -> Result<Option<ObjRef>, VmError> {
    let reads = Reads {
        resident: &resident,
        array: &|vm, o, name| elements(&declared(vm, o, name, Want::Array)?, name),
        name: &|vm, o, name| Ok(name_of(&declared(vm, o, name, Want::Name)?)),
        not_loaded: &refuse_not_loaded,
    };
    additive_override::find_sequence(vm, &reads, sets, reverse, text)
}

/// Checks `old_AnimSeq.MetaData` `AnimUnset(node)` (`NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md` §2.3, UNVERIFIED):
/// - `Engine.AnimMetaData`: exact no-op;
/// - `Engine.AnimMetaData_SkelControl` / `Engine.AnimMetaData_SkelControlKeyFrame`: no-op when
///   `node.SkelComponent == None` or `SkelControlNameList` has no non-`None` name; `NotPorted` otherwise;
/// - any other / stand-in metadata class: `NotPorted`.
fn check_sequence_metadata(vm: &Vm, node: ObjRef, seq: ObjRef) -> Result<(), VmError> {
    require(vm, seq, "the sequence node's AnimSeq")?;
    let meta_list = elements(&declared(vm, seq, "MetaData", Want::Array)?, "MetaData")?;
    for entry in meta_list {
        let meta = match entry {
            Value::Object(None) | Value::Interface(None) => continue,
            Value::Object(Some(m)) | Value::Interface(Some(m)) => m,
            other => {
                return Err(script(format!(
                    "MetaData entry holds {}, expected Object",
                    other.kind_name()
                )));
            }
        };
        require(vm, meta, "an AnimSequence MetaData entry")?;
        let path = class_path(vm, meta)?;
        if path.eq_ignore_ascii_case("Engine.AnimMetaData") {
            continue;
        }
        if path.eq_ignore_ascii_case("Engine.AnimMetaData_SkelControl")
            || path.eq_ignore_ascii_case("Engine.AnimMetaData_SkelControlKeyFrame")
        {
            let skel_comp = object(&declared(vm, node, "SkelComponent", Want::Object)?);
            let names = elements(&declared(vm, meta, "SkelControlNameList", Want::Array)?, "SkelControlNameList")?;
            let mut has_active_name = false;
            for item in &names {
                match item {
                    Value::Name(n) => {
                        if *n != NameId::NONE {
                            has_active_name = true;
                        }
                    }
                    other => {
                        return Err(script(format!(
                            "SkelControlNameList entry holds {}, expected Name",
                            other.kind_name()
                        )));
                    }
                }
            }
            if skel_comp.is_none() || !has_active_name {
                continue;
            }
            return Err(not_ported(SEQUENCE_CHANGES));
        }
        return Err(not_ported(SEQUENCE_CHANGES));
    }
    Ok(())
}

/// Validates and plans `Anims[i].AnimInfo` clearing for `Engine.AnimNodeSequenceBlendBase` /
/// `Engine.AnimNodeSequenceBlendByAim` (`NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md` §2.2, UNVERIFIED).
/// Preserves `Anims[i].AnimName` (and all other `AnimBlendInfo` fields) while resetting `AnimInfo.AnimSeqName = None`,
/// `AnimInfo.AnimSeq = None`, and `AnimInfo.AnimLinkupIndex = -1`.
fn plan_blend_anims(vm: &Vm, node: ObjRef) -> Result<Value, VmError> {
    let class = vm.space.heap.get(node)?.class;
    let p = vm
        .space
        .prop(class, "Anims")
        .ok_or_else(|| script(format!("{} declares no Anims", class_path(vm, node).unwrap_or_default())))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script(format!("{}.Anims has no declaration", class_path(vm, node).unwrap_or_default())))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{}.Anims has array_dim {}, expected scalar (1)", class_path(vm, node)?, decl.array_dim)));
    }
    let blend_ty = match &decl.kind {
        PropKind::Array(inner) => match **inner {
            PropKind::Struct(ty) => ty,
            _ => return Err(script(format!("{}.Anims is not an array of structs", class_path(vm, node)?))),
        },
        _ => return Err(script(format!("{}.Anims is not declared as Array", class_path(vm, node)?))),
    };
    let Some((_, PropKind::Name)) = struct_field(vm, blend_ty, "AnimName") else {
        return Err(script("AnimBlendInfo has no scalar Name AnimName".to_string()));
    };
    let Some((info_at, PropKind::Struct(info_ty))) = struct_field(vm, blend_ty, "AnimInfo") else {
        return Err(script("AnimBlendInfo has no scalar Struct AnimInfo".to_string()));
    };
    let Some((seq_name_at, PropKind::Name)) = struct_field(vm, info_ty, "AnimSeqName") else {
        return Err(script("AnimInfo has no scalar Name AnimSeqName".to_string()));
    };
    let Some((seq_at, PropKind::Object { .. })) = struct_field(vm, info_ty, "AnimSeq") else {
        return Err(script("AnimInfo has no scalar Object AnimSeq".to_string()));
    };
    let Some((linkup_at, PropKind::Int)) = struct_field(vm, info_ty, "AnimLinkupIndex") else {
        return Err(script("AnimInfo has no scalar Int AnimLinkupIndex".to_string()));
    };
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, node, p) {
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.Anims was skipped when decoded", class_path(vm, node)?),
            RECORD_GAPS,
        )
        .into());
    }

    let mut entries = elements(vm.space.read(node, PropAddr::scalar(p))?, "Anims")?;
    for entry in &mut entries {
        let info = entry
            .struct_mut()
            .and_then(|s| s.fields.get_mut(info_at))
            .and_then(Value::struct_mut)
            .ok_or_else(|| script("Anims entry holds no AnimInfo struct".to_string()))?;
        *info
            .fields
            .get_mut(seq_name_at)
            .ok_or_else(|| script("AnimInfo missing AnimSeqName slot".to_string()))? = Value::Name(NameId::NONE);
        *info
            .fields
            .get_mut(seq_at)
            .ok_or_else(|| script("AnimInfo missing AnimSeq slot".to_string()))? = Value::Object(None);
        *info
            .fields
            .get_mut(linkup_at)
            .ok_or_else(|| script("AnimInfo missing AnimLinkupIndex slot".to_string()))? = Value::Int(-1);
    }
    let planned = Value::array(entries);
    vm.space
        .heap
        .check_write_in(&vm.space.classes, node, PropAddr::scalar(p), &[], &planned)
        .map_err(|e| script(format!("Anims cannot hold the planned values: {e}")))?;
    Ok(planned)
}

/// The additive override's preflight (§2.1 & §2.4):
/// - `bAutoGenerateAdditiveSeqName`: builds `"Add_" + kept_name` when `guard` holds, or `"Add_None"` otherwise.
/// - Looks up the target text without interning; match -> `NotPorted(LINKUP)`.
fn additive(vm: &Vm, node: ObjRef, kept_name: NameId, guard: bool) -> Result<Option<String>, VmError> {
    let auto = matches!(declared(vm, node, "bAutoGenerateAdditiveSeqName", Want::Bool)?, Value::Bool(true));
    let own_val = declared(vm, node, "AddAnimSeqName", Want::Name)?;
    let own = name_of(&own_val);
    check_writable(
        vm,
        node,
        "AddAnimSeqName",
        Want::Name,
        if auto { &Value::Name(NameId::NONE) } else { &own_val },
    )?;
    check_writable(vm, node, "AddAnimSeq", Want::Object, &Value::Object(None))?;
    check_writable(vm, node, "AddAnimLinkupIndex", Want::Int, &Value::Int(-1))?;
    let reverse = matches!(declared(vm, node, "bReverseAnimSeqSearchOrder", Want::Bool)?, Value::Bool(true));
    let text = if auto {
        if guard {
            format!("Add_{}", name_text(vm, kept_name, "AnimSeqName")?)
        } else {
            AUTO_NAME.to_string()
        }
    } else if own == NameId::NONE {
        return Ok(None);
    } else {
        name_text(vm, own, "AddAnimSeqName")?
    };
    let result = auto.then(|| text.clone());
    // The gate, read without a load.
    let Some(component) = object(&declared(vm, node, "SkelComponent", Want::Object)?) else {
        return Ok(result);
    };
    require(vm, component, "the node's SkelComponent")?;
    if object(&declared(vm, component, "SkeletalMesh", Want::Object)?).is_none() {
        return Ok(result);
    }
    let sets = elements(&declared(vm, component, "AnimSets", Want::Array)?, "AnimSets")?;
    if sets.is_empty() {
        return Ok(result);
    }
    if lookup(vm, sets, reverse, &text)?.is_some() {
        return Err(not_ported(LINKUP));
    }
    Ok(result)
}

/// The preflight (`NATIVE_TREE_TICKS_AND_AIM_OFFSET_GAPS.md` §2): `Ok(None)` with no tree. Reads only.
pub fn plan(vm: &Vm, component: ObjRef) -> Result<Option<Plan>, VmError> {
    require(vm, component, "the skeletal component")?;
    let Some(root) = object(&declared(vm, component, "Animations", Want::Object)?) else {
        return Ok(None);
    };
    require(vm, root, "the tree root")?;
    let tag = int_of(&declared(vm, root, "NodeInitTag", Want::Int)?);
    check_writable(vm, component, "InitTag", Want::Int, &Value::Int(tag.wrapping_add(1)))?;
    let ticks = elements(&declared(vm, component, "AnimTickArray", Want::Array)?, "AnimTickArray")?;
    let mut steps = Vec::new();
    for node in ticks.iter().filter_map(object) {
        if !resident(vm, node)? {
            return Err(not_ported(TICK_NODE_NOT_LOADED));
        }
        let class = vm.space.heap.get(node)?.class;
        if !derives_from_path(vm, class, "Engine.AnimNode") {
            let path = class_path(vm, node)?;
            return Err(not_ported(per_node_step(&path)));
        }
        let is_blend_base = derives_from_path(vm, class, BLEND_BASE_SEQUENCE);
        let is_additive = derives_from_path(vm, class, ADDITIVE_SEQUENCE);
        let is_sequence = is_blend_base
            || is_additive
            || derives_from_path(vm, class, "Engine.AnimNodeSequence")
            || derives_from_path(vm, class, "WillowGame.WillowAnimNodeSequence");
        if !is_sequence {
            continue;
        }
        let kept = declared(vm, node, "AnimSeqName", Want::Name)?;
        let kept_name = name_of(&kept);
        let issuing = matches!(declared(vm, node, "bIsIssuingNotifies", Want::Bool)?, Value::Bool(true));
        let guard = issuing && kept_name != NameId::NONE;
        check_writable(vm, node, "AnimSeqName", Want::Name, &kept)?;
        if !guard {
            check_writable(vm, node, "AnimSeqName", Want::Name, &Value::Name(NameId::NONE))?;
            let sequence = object(&declared(vm, node, "AnimSeq", Want::Object)?);
            check_writable(vm, node, "AnimSeq", Want::Object, &Value::Object(None))?;
            check_writable(vm, node, "AnimLinkupIndex", Want::Int, &Value::Int(-1))?;
            if let Some(seq) = sequence {
                check_sequence_metadata(vm, node, seq)?;
            }
        }
        check_writable(vm, node, "CachedNumDesiredBones", Want::Byte, &Value::Byte(0))?;
        let additive = if is_additive { Some(additive(vm, node, kept_name, guard)?) } else { None };
        let blend_anims = if is_blend_base { Some(plan_blend_anims(vm, node)?) } else { None };
        steps.push(SequenceStep { node, kept, reset: !guard, additive, blend_anims });
    }
    Ok(Some(Plan { tag, steps }))
}

fn write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let p = prop(vm, o, name)?;
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// The writes of a planned step, on `component`.
pub fn commit(vm: &mut Vm, component: ObjRef, plan: Plan) -> Result<(), VmError> {
    write(vm, component, "InitTag", Value::Int(plan.tag.wrapping_add(1)))?;
    for step in plan.steps {
        let node = step.node;
        if step.reset {
            write(vm, node, "AnimSeqName", Value::Name(NameId::NONE))?;
            write(vm, node, "AnimSeq", Value::Object(None))?;
            write(vm, node, "AnimLinkupIndex", Value::Int(-1))?;
        }
        if let Some(auto_target) = step.additive {
            let read = |vm: &Vm, o: ObjRef, name: &str| -> Result<Value, VmError> {
                Ok(vm.space.read(o, PropAddr::scalar(prop(vm, o, name)?))?.clone())
            };
            let (auto, name_str) = match &auto_target {
                Some(s) => (true, s.as_str()),
                None => (false, ""),
            };
            additive_override::write_override(vm, node, auto, name_str, &read, &write)?;
        }
        write(vm, node, "AnimSeqName", step.kept)?;
        write(vm, node, "CachedNumDesiredBones", Value::Byte(0))?;
        if let Some(anims) = step.blend_anims {
            write(vm, node, "Anims", anims)?;
        }
    }
    Ok(())
}

fn prop(vm: &Vm, o: ObjRef, name: &str) -> Result<ow_object::ids::PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("no {name}")))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script(format!("{}.{name} has no declaration", class_path(vm, o).unwrap_or_default())))?;
    if decl.array_dim != 1 {
        return Err(script(format!(
            "{}.{name} has array_dim {}, expected scalar (1)",
            class_path(vm, o)?,
            decl.array_dim
        )));
    }
    Ok(p)
}

#[cfg(test)]
#[path = "tree_ticks_tests.rs"]
mod tests;
