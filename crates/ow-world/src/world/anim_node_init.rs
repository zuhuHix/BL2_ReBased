//! Owner: lane IMPL-ANIM-NODE-INIT (decision 2026-11-19-193), extended by lane IMPL-ANIM-NODE-INIT-GAPS
//! (`docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md`, PR #908 / decision 2026-12-05-35). The animation tree's
//! per-node initialisation (the copy's initialisation, section 2 step 4 of NATIVE_COPY_ANIM_TREE.md), in
//! `ParityMode::Off`. AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented strictly from `docs/verification/NATIVE_ANIM_NODE_INIT.md` and
//! `docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md` (and their cited records `NATIVE_PER_BONE_WEIGHTS.md`,
//! `NATIVE_UPDATEANIMATIONS_TREE_TICKS.md`, `NATIVE_SPECIALMOVE_OWNER.md`); this lane did not read the executable.
//! **Every rule is UNVERIFIED in the running game.** Off only; Reference binds nothing.
//!
//! **The class table** ([`kind_of`]): covers all 59 `Engine.AnimNode` subclasses across the nine cooked code packages
//! (46 classes across implementations A through H and Slot, including `WillowAnimNode_AddCameraBone`'s builder
//! override, plus 13 classes across 12 dedicated `InitAnim` overrides, where `AnimNodeCrossfader` reduces to B). Any
//! class outside the 59-class table is `NotYet { NotRead }` ([`unknown_class`]).
//!
//! **The preflight** ([`plan`]) reads only, writes, loads and draws nothing. Over every node in tick order (the
//! children H initialises again are among them), it validates declared fields, loader preconditions
//! (`ADDITIVE_NOT_LOADED`, `OWNER_RECORD`), skeleton layers, and the `AnimNodeRandom` RNG repick boundary
//! (`NotYet::NotPorted`).
//!
//! **The writes** ([`write_head`], [`write_tail`]) replay the planned [`Step`]s iteratively: per node in tick order,
//! the copy's two writes (`SkelComponent`, `NodeTickTag`), base A writes + optional `OnInit` event dispatch, B, and
//! each class's implementation; a slot's children past the first are initialised again between its head and its tail.

use ow_core::{DetMap, DetSet, NotYet};
use ow_object::ids::{ClassId, NameId, ObjRef, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::additive_override::{self, Reads, resident};
use super::anim_tree_copy::{class_of, class_path, elements, object_of, truth, write, write_fixup};
use super::body_composition::{field, set_field};
use super::per_bone_weights::{self, Build, MAX_BONES, too_many_bones};
use super::skeletal::{self, ReferenceSkeleton};
use crate::pools::{Counters, after_counted_writes};

/// The original analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_ANIM_NODE_INIT.md";
/// The gaps analyst note (PR #908 / decision 2026-12-05-35).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_ANIM_NODE_INIT_GAPS.md";
const UNIT: &str = "the per-node initialisation";

/// Historical refusal texts kept as public constants for reference/tests.
pub const ON_INIT: &str = "the node's OnInit script event (the event's name was not read)";
pub const SEQUENCE_CHANGE: &str = "AnimNodeSequence: the steps after its sequence changes";
pub const CAMERA: &str = "AnimNodeSequence: stopping its camera animation";
pub const ADDITIVE_LINKUP: &str = "WillowAnimNodeSequenceAdditiveBlend: an additive sequence's mesh link-up";
pub const ADDITIVE_AUTO_NAME_ISSUING: &str =
    "WillowAnimNodeSequenceAdditiveBlend: the additive auto-name while issuing notifies";
pub const ADDITIVE_NOT_LOADED: &str =
    "WillowAnimNodeSequenceAdditiveBlend: an anim set or sequence not loaded at initialisation (a load is a write)";
/// The additive class, and the name its auto-name builds from the asked name None.
const ADDITIVE: &str = "WillowGame.WillowAnimNodeSequenceAdditiveBlend";
const WILLOW_SEQUENCE: &str = "WillowGame.WillowAnimNodeSequence";
const AUTO_NAME: &str = "Add_None";
pub const ENTRY_WEIGHTS: &str = "AnimNodeSpecialMoveBlend: the per-bone weight build of an entry";
/// `AnimNodeRandom` RNG repick boundary (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 7.3 item 5).
pub const RANDOM_REPICK: &str = "AnimNodeRandom: random child and play-rate draw during initialisation";
/// Matinee camera-track teardown layer (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 3).
pub const MATINEE_CAMERA_TEARDOWN: &str = "Matinee camera-track teardown";
/// The interface H's owner test names.
pub const SPECIAL_MOVE_INTERFACE: &str = "GearboxFramework.SpecialMoveInterface";
/// The interface `WillowAnimNode_Simple` checks on `SkelComponent.Owner`.
pub const SIMPLE_ANIM_PLAYER_INTERFACE: &str = "WillowGame.ISimpleAnimPlayer";

/// `"the per-node initialisation of <class>"`.
pub fn unknown_class(class: &str) -> String {
    format!("the per-node initialisation of {class}")
}

/// `"<class>: set active child during initialisation"`.
pub fn set_active_child(class: &str) -> String {
    format!("{class}: set active child during initialisation")
}

/// VM service caching `(AnimSet, mesh_key) -> LinkupCache index` (stands in for native `MapProperty`
/// `AnimSet.SkelMesh2LinkupCache`, which `ow-object` represents as `Value::None` on the heap).
#[derive(Default)]
struct AnimSetLinkupIndexCache {
    entries: DetMap<(ObjRef, String), i32>,
}

/// The note's eight base implementations, Slot, and the dedicated overrides covering all 59 cooked `AnimNode` classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    Slot,
    H,
    AddCameraBone,
    SequenceBlendBase,
    BlendByProperty,
    BlendMultiBone,
    Random,
    Synch,
    MultiBlendPerBone,
    BlendByAimState,
    BlendSwitch,
    BlendTurning,
    Simple,
    StaggerBlend,
}

/// The exact-class table across all 59 `Engine.AnimNode` subclasses in the nine cooked code packages
/// (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 7).
pub fn kind_of(path: &str) -> Option<Kind> {
    Some(match path {
        // A (1)
        "Engine.AnimNode" => Kind::A,
        // B (17 + AnimNodeCrossfader whose extra virtual is an empty no-op in BL2 = 18)
        "Engine.AnimNodeAimOffset"
        | "Engine.AnimNodeBlend"
        | "Engine.AnimNodeBlendBase"
        | "Engine.AnimNodeBlendDirectional"
        | "Engine.AnimNodeCrossfader"
        | "Engine.AnimNodeMirror"
        | "Engine.AnimNodePlayCustomAnim"
        | "Engine.AnimNodeScalePlayRate"
        | "Engine.AnimNodeScaleRateBySpeed"
        | "WillowGame.WillowAnimNodeAimOffset"
        | "WillowGame.WillowAnimNodeAimOffset_BoundaryTurret"
        | "WillowGame.WillowAnimNodeBlendDirectional"
        | "WillowGame.WillowAnimNodeBlendVehicleDirectional"
        | "WillowGame.WillowAnimNodeBlendWheeledPawn"
        | "WillowGame.WillowAnimNode_Audio"
        | "WillowGame.WillowAnimNode_ClimbLadder"
        | "WillowGame.WillowAnimNode_Condition"
        | "WillowGame.WillowAnimNode_Prism" => Kind::B,
        // C (15)
        "Engine.AnimNodeBlendByBase"
        | "Engine.AnimNodeBlendByPhysics"
        | "Engine.AnimNodeBlendByPosture"
        | "Engine.AnimNodeBlendBySpeed"
        | "Engine.AnimNodeBlendList"
        | "WillowGame.WillowAnimBlendByPosture"
        | "WillowGame.WillowAnimNodeBlendByRotationSpeed"
        | "WillowGame.WillowAnimNodeBlendByStance"
        | "WillowGame.WillowAnimNodeBlendInjured"
        | "WillowGame.WillowAnimNodeBlendList"
        | "WillowGame.WillowAnimNodeBlendThirdPersonMenu"
        | "WillowGame.WillowAnimNode_AimState"
        | "WillowGame.WillowAnimNode_Falling"
        | "WillowGame.WillowAnimNode_MovementTransition"
        | "WillowGame.WillowAnimNode_WeaponHold" => Kind::C,
        // D (3)
        "Engine.AnimNodeSequence"
        | "WillowGame.WillowAnimNodeSequence"
        | "WillowGame.WillowAnimNodeSequenceAdditiveBlend" => Kind::D,
        // E (2)
        "Engine.AnimTree" | "WillowGame.WillowAnimTree" => Kind::E,
        // F (2; WillowAnimNode_AddCameraBone has its own builder override below)
        "Engine.AnimNodeBlendPerBone" | "WillowGame.WillowAnimNodeFeatherBlend" => Kind::F,
        // G (1)
        "Engine.AnimNodeAdditiveBlending" => Kind::G,
        // Slot (2)
        "Engine.AnimNodeSlot" | "WillowGame.WillowAnimNodeSlot" => Kind::Slot,
        // H (2)
        "GearboxFramework.AnimNodeSpecialMoveBlend" | "WillowGame.WillowAnimNode_WeaponRecoil" => Kind::H,
        // Dedicated overrides (12 classes; Crossfader above makes 13 total dedicated overrides)
        "WillowGame.WillowAnimNode_AddCameraBone" => Kind::AddCameraBone,
        "Engine.AnimNodeSequenceBlendBase" | "Engine.AnimNodeSequenceBlendByAim" => Kind::SequenceBlendBase,
        "Engine.AnimNodeBlendByProperty" => Kind::BlendByProperty,
        "Engine.AnimNodeBlendMultiBone" => Kind::BlendMultiBone,
        "Engine.AnimNodeRandom" => Kind::Random,
        "Engine.AnimNodeSynch" => Kind::Synch,
        "Engine.AnimNode_MultiBlendPerBone" => Kind::MultiBlendPerBone,
        "WillowGame.WillowAnimNodeBlendByAimState" => Kind::BlendByAimState,
        "WillowGame.WillowAnimNodeBlendSwitch" => Kind::BlendSwitch,
        "WillowGame.WillowAnimNodeBlendTurning" => Kind::BlendTurning,
        "WillowGame.WillowAnimNode_Simple" => Kind::Simple,
        "WillowGame.WillowStaggerAnimNodeBlend" => Kind::StaggerBlend,
        _ => return None,
    })
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message }
}

fn not_read(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), RECORD).into()
}

fn float(v: &Value) -> f32 {
    match v {
        Value::Float(f) => *f,
        _ => 0.0,
    }
}

fn int_of(v: &Value) -> i32 {
    match v {
        Value::Int(i) => *i,
        Value::Byte(b) => i32::from(*b),
        _ => 0,
    }
}

fn byte_of(v: &Value) -> u8 {
    match v {
        Value::Byte(b) => *b,
        Value::Int(i) => u8::try_from(*i).unwrap_or(0),
        _ => 0,
    }
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str) -> Result<(), VmError> {
    let mut cur = Some(o);
    let mut hops = 0usize;
    while let Some(at) = cur {
        if vm.defs.is_skipped_or_inherited(&vm.space, at, prop) {
            let class = class_of(vm, o).map(|c| class_path(vm, c)).unwrap_or_default();
            return Err(NotYet::not_read(
                format!("{UNIT}: {class}.{name} was skipped when decoded"),
                RECORD_GAPS,
            )
            .into());
        }
        hops += 1;
        if hops >= 64 {
            break;
        }
        cur = vm.space.heap.get(at).ok().and_then(|x| x.archetype);
    }
    Ok(())
}

fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    let class = class_of(vm, o)?;
    if let Some(p) = vm.space.prop(class, name) {
        check_not_skipped(vm, o, p, name)?;
    }
    super::anim_tree_copy::read(vm, o, name)
}

fn is_a(vm: &Vm, class: ClassId, path: &str) -> Result<bool, VmError> {
    let mut cur = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cur.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(NotYet::not_read(
                format!("{UNIT}: class {} is not defined (ancestry cannot be resolved)", l.path().as_str()),
                RECORD_GAPS,
            )
            .into());
        }
        cur = l.super_class();
    }
    Ok(false)
}

fn has_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = class_of(vm, o)?;
    Ok(vm.space.prop(class, name).is_some())
}

fn opt_read(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<Value>, VmError> {
    if has_prop(vm, o, name)? {
        read(vm, o, name).map(Some)
    } else {
        Ok(None)
    }
}

fn opt_bool(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    Ok(opt_read(vm, o, name)?.is_some_and(|v| truth(&v)))
}

fn opt_float(vm: &Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    Ok(opt_read(vm, o, name)?.map(|v| float(&v)).unwrap_or(0.0))
}

fn opt_int(vm: &Vm, o: ObjRef, name: &str) -> Result<i32, VmError> {
    Ok(opt_read(vm, o, name)?.map(|v| int_of(&v)).unwrap_or(0))
}

fn opt_write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    if has_prop(vm, o, name)? {
        write(vm, o, name, v)?;
    }
    Ok(())
}

/// `node`'s implementation, by its exact class.
fn kind(vm: &Vm, node: ObjRef) -> Result<(Kind, String), VmError> {
    let path = class_path(vm, class_of(vm, node)?);
    kind_of(&path).map(|k| (k, path.clone())).ok_or_else(|| not_read(unknown_class(&path)))
}

/// Whether the implementation runs B (every one except A, D, and SequenceBlendBase).
fn runs_b(k: Kind) -> bool {
    !matches!(k, Kind::A | Kind::D | Kind::SequenceBlendBase)
}

/// Whether the implementation runs C (`AnimNodeBlendList` init).
fn runs_c(k: Kind) -> bool {
    matches!(
        k,
        Kind::C | Kind::BlendByProperty | Kind::Random | Kind::BlendByAimState | Kind::BlendSwitch | Kind::BlendTurning
    )
}

/// Whether the implementation runs D (`AnimNodeSequence` init).
fn runs_d(k: Kind) -> bool {
    matches!(k, Kind::D | Kind::SequenceBlendBase)
}

/// The child slots of `node` (its `Children`). Uses `anim_tree_copy::read` directly so inherited skipped-decode taint
/// on untouched `AnimBlendChild` fields (e.g. `Name`, preserved via `write_fixup` in `anim_tree_copy`) does not abort
/// partial child-slot fix-ups during tree instancing.
fn slots(vm: &Vm, node: ObjRef) -> Result<Vec<Value>, VmError> {
    elements(&super::anim_tree_copy::read(vm, node, "Children")?, "Children")
}

/// The sum of the child weights of the slots not marked `bIsAdditive`, over `slots`.
fn non_additive_sum(vm: &Vm, slots: &[Value]) -> Result<f32, VmError> {
    let mut sum = 0.0;
    for s in slots {
        if !truth(&field(vm, s, "bIsAdditive", "AnimBlendChild")?) {
            sum += float(&field(vm, s, "Weight", "AnimBlendChild")?);
        }
    }
    Ok(sum)
}

/// H's step 4: `1 − clamp(sum of the other slots' non-additive weights, 0, 1)`.
fn first_weight(vm: &Vm, slots: &[Value]) -> Result<f32, VmError> {
    let others = non_additive_sum(vm, slots.get(1..).unwrap_or(&[]))?;
    Ok(1.0 - others.clamp(0.0, 1.0))
}

/// The record of the owner test's cases (lane IMPL-SPECIALMOVE-OWNER).
pub const OWNER_RECORD: &str = "docs/verification/NATIVE_SPECIALMOVE_OWNER.md";

/// O1's text.
pub const OWNER_INTERFACE_NOT_LOADED: &str = "AnimNodeSpecialMoveBlend: the interface class \
    GearboxFramework.SpecialMoveInterface is not loaded (a load is a write)";
/// O3''s text.
pub const OWNER_INTERFACE_NO_KEY: &str = "AnimNodeSpecialMoveBlend: the interface \
    GearboxFramework.SpecialMoveInterface has no code key (its table cannot be read)";

/// O4's text.
pub fn owner_not_decoded(class: &str) -> String {
    format!(
        "AnimNodeSpecialMoveBlend: the class chain of {class} did not decode (the structural fallback is not \
         taken)"
    )
}

/// O5's text.
pub fn owner_not_resolved(class: &str) -> String {
    format!(
        "AnimNodeSpecialMoveBlend: the interface table of {class} has an entry not resolved at set-up (resolving it is \
         a load)"
    )
}

fn owner_not_read(what: String) -> VmError {
    NotYet::not_read(what, OWNER_RECORD).into()
}

/// The failed-target refusal's text (review r1 of #667, item 3; a port policy, UNVERIFIED).
pub fn owner_target_missing(class: &str) -> String {
    format!(
        "AnimNodeSpecialMoveBlend: the interface table of {class} has an entry whose class lookup found nothing (its \
         target was never read, so it is not taken as a no)"
    )
}

/// Rule 7's owner test, read-only (NATIVE_SPECIALMOVE_OWNER.md section 4.1; lane IMPL-SPECIALMOVE-OWNER): whether the
/// owner's class implements [`SPECIAL_MOVE_INTERFACE`], one outcome per case, in the note's order. Nothing is
/// written, loaded, drawn or interned, and no interface entry is resolved.
pub fn owner_implements(vm: &Vm, owner: ObjRef) -> Result<bool, VmError> {
    #[cfg(test)]
    if REFUSE_OWNER.with(std::cell::Cell::get) == Some(owner) {
        return Err(owner_not_read(REFUSED_FOR_TESTS.to_string()));
    }
    #[cfg(test)]
    if let Some(answer) = OWNER_ANSWER.with(std::cell::Cell::get) {
        return Ok(answer);
    }
    let class = class_of(vm, owner)?;
    let Some(iface) = vm.space.classes.by_path(SPECIAL_MOVE_INTERFACE) else {
        return Err(owner_not_read(OWNER_INTERFACE_NOT_LOADED.to_string()));
    };
    let code = vm.defs.code();
    if code.classes().next().is_none() {
        return Err(NotYet::layer_absent(
            format!(
                "the interface table of {}: the world has no code layer (no class export is loaded)",
                class_path(vm, class)
            ),
            "the code layer (package class exports)",
            ow_vm::api::DISPATCH_RECORD,
        )
        .into());
    }
    let Some(c) = code.key_of(class) else {
        if vm.space.classes.is_child_of(class, iface) {
            return Ok(true);
        }
        vm.is_child_checked(class, iface)?;
        return Ok(false);
    };
    let Some(i) = code.key_of(iface) else {
        return Err(owner_not_read(OWNER_INTERFACE_NO_KEY.to_string()));
    };
    let decoded = code.class(i).body_decoded() && code.super_chain(c).all(|k| code.class(k).body_decoded());
    if !decoded {
        return Err(owner_not_read(owner_not_decoded(&class_path(vm, class))));
    }
    match code.implements_resolved_chain(c, i) {
        Ok(true) => Ok(true),
        Ok(false) => {
            if let Some(at) = code.interface_target_missing(c) {
                return Err(owner_not_read(owner_target_missing(code.class(at).path.as_str())));
            }
            vm.is_child_checked(class, iface)?;
            Ok(false)
        }
        Err(at) => Err(owner_not_read(owner_not_resolved(code.class(at).path.as_str()))),
    }
}

/// Checks whether `owner` implements `iface_path` (used by `WillowAnimNode_Simple` for `ISimpleAnimPlayer`).
fn owner_implements_simple_anim_player(vm: &Vm, owner: ObjRef) -> Result<bool, VmError> {
    let class = class_of(vm, owner)?;
    let Some(iface) = vm.space.classes.by_path(SIMPLE_ANIM_PLAYER_INTERFACE) else {
        return Ok(false);
    };
    if vm.is_child_checked(class, iface)? {
        return Ok(true);
    }
    let code = vm.defs.code();
    if let (Some(c), Some(i)) = (code.key_of(class), code.key_of(iface))
        && code.class(i).body_decoded()
        && code.super_chain(c).all(|k| code.class(k).body_decoded())
        && let Ok(yes) = code.implements_resolved_chain(c, i)
    {
        return Ok(yes);
    }
    Ok(false)
}

#[cfg(test)]
thread_local! {
    static OWNER_ANSWER: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    static REFUSE_OWNER: std::cell::Cell<Option<ObjRef>> = const { std::cell::Cell::new(None) };
}

/// The test-only refusal [`refuse_owner_for_tests`] gives.
#[cfg(test)]
pub(crate) const REFUSED_FOR_TESTS: &str = "AnimNodeSpecialMoveBlend: the test's refusing owner";

#[cfg(test)]
pub(crate) fn refuse_owner_for_tests(owner: Option<ObjRef>) {
    REFUSE_OWNER.with(|c| c.set(owner));
}

#[cfg(test)]
pub(crate) fn answer_owner_for_tests(answer: Option<bool>) {
    OWNER_ANSWER.with(|c| c.set(answer));
}

/// Whether D's "set animation" with None runs its reset on `node`: unless `bIsIssuingNotifies` is set and
/// `AnimSeqName` is not None (D's corrections).
fn resets(vm: &Vm, node: ObjRef) -> Result<bool, VmError> {
    let issuing = truth(&read(vm, node, "bIsIssuingNotifies")?);
    let named = match read(vm, node, "AnimSeqName")? {
        Value::Name(n) => n != NameId::NONE,
        other => return Err(script(format!("AnimSeqName holds {}, not a name", other.kind_name()))),
    };
    Ok(!(issuing && named))
}

/// The text of the name the additive override looks up on `node`, or `None` for no lookup (the name None).
fn additive_name(vm: &Vm, node: ObjRef) -> Result<Option<String>, VmError> {
    let own = match read(vm, node, "AddAnimSeqName")? {
        Value::Name(n) => n,
        other => return Err(script(format!("AddAnimSeqName holds {}, not a name", other.kind_name()))),
    };
    if truth(&read(vm, node, "bAutoGenerateAdditiveSeqName")?) {
        return Ok(Some(AUTO_NAME.to_string()));
    }
    if own == NameId::NONE {
        return Ok(None);
    }
    Ok(Some(vm.space.names.text(own).into_owned()))
}

/// [`ADDITIVE_NOT_LOADED`] naming the object (its store path, nothing loaded).
pub fn not_loaded(vm: &Vm, o: ObjRef) -> String {
    format!("{ADDITIVE_NOT_LOADED}: {}", super::pawn_meshes::handle_path(vm, o))
}

/// Searches `component.AnimSets` for `target` (respecting `node.bReverseAnimSeqSearchOrder`), returning
/// `(matched_sequence, owning_anim_set)`. Reads only; refuses unloaded sets/sequences with `ADDITIVE_NOT_LOADED`.
fn find_additive_sequence(
    vm: &Vm,
    component: ObjRef,
    node: ObjRef,
    target: &str,
) -> Result<Option<(ObjRef, ObjRef)>, VmError> {
    if object_of(&read(vm, component, "SkeletalMesh")?).is_none() {
        return Ok(None);
    }
    let sets = elements(&read(vm, component, "AnimSets")?, "AnimSets")?;
    if sets.is_empty() {
        return Ok(None);
    }
    let in_order = truth(&read(vm, node, "bReverseAnimSeqSearchOrder")?);
    let reads = Reads {
        resident: &resident,
        array: &|vm, o, name| elements(&read(vm, o, name)?, name),
        name: &|vm, o, name| match read(vm, o, name)? {
            Value::Name(n) => Ok(n),
            other => Err(script(format!("{name} holds {}, not a name", other.kind_name()))),
        },
        not_loaded: &|vm, o, _role| not_read(not_loaded(vm, o)),
    };
    let ordered: Vec<Value> = if in_order { sets } else { sets.into_iter().rev().collect() };
    for set_val in ordered {
        let Some(anim_set) = object_of(&set_val) else {
            continue;
        };
        if let Some(seq) = additive_override::find_sequence(vm, &reads, vec![set_val], true, target)? {
            let owner_set = vm
                .space
                .heap
                .get(seq)?
                .outer
                .filter(|&o| has_prop(vm, o, "TrackBoneNames").unwrap_or(false))
                .unwrap_or(anim_set);
            return Ok(Some((seq, owner_set)));
        }
    }
    Ok(None)
}

fn declares_bool(vm: &Vm, class: ClassId, name: &str) -> bool {
    vm.space
        .prop(class, name)
        .and_then(|p| vm.space.classes.decl(p))
        .is_some_and(|d| matches!(d.kind, PropKind::Bool) && d.array_dim == 1)
}

/// Element struct layout of an array-of-structs property on `o`.
fn array_struct_layout(vm: &Vm, o: ObjRef, prop: &str) -> Result<Value, VmError> {
    let class = class_of(vm, o)?;
    let element = vm
        .space
        .prop(class, prop)
        .and_then(|p| vm.space.classes.decl(p))
        .filter(|d| d.array_dim == 1)
        .and_then(|d| match &d.kind {
            PropKind::Array(inner) => match **inner {
                PropKind::Struct(s) => Some(s),
                _ => None,
            },
            _ => None,
        })
        .ok_or_else(|| script(format!("{}.{prop} is not an array of structs", class_path(vm, class))))?;
    vm.space
        .classes
        .struct_layout(element)
        .map(|l| l.zero().clone())
        .ok_or_else(|| script(format!("{}.{prop}: its element struct is not defined", class_path(vm, class))))
}

/// Element struct defaults of an array-of-structs property on `o`.
fn array_struct_defaults(vm: &Vm, o: ObjRef, prop: &str) -> Result<Value, VmError> {
    let class = class_of(vm, o)?;
    let element = vm
        .space
        .prop(class, prop)
        .and_then(|p| vm.space.classes.decl(p))
        .filter(|d| d.array_dim == 1)
        .and_then(|d| match &d.kind {
            PropKind::Array(inner) => match **inner {
                PropKind::Struct(s) => Some(s),
                _ => None,
            },
            _ => None,
        })
        .ok_or_else(|| script(format!("{}.{prop} is not an array of structs", class_path(vm, class))))?;
    vm.space
        .classes
        .struct_defaults(element)
        .map_err(|_| script(format!("{}.{prop}: its element struct is not defined", class_path(vm, class))))
}

/// Direct skeletal-control lookup by name on `component.Animations.SkelControlLists`.
fn find_skel_control_local(vm: &Vm, component: ObjRef, name: NameId) -> Result<Option<ObjRef>, VmError> {
    if name == NameId::NONE {
        return Ok(None);
    }
    let Some(root) = opt_read(vm, component, "Animations")?.and_then(|v| object_of(&v)) else {
        return Ok(None);
    };
    if !resident(vm, root)? {
        return Err(not_read(not_loaded(vm, root)));
    }
    if !has_prop(vm, root, "SkelControlLists")? {
        return Ok(None);
    }
    for list in elements(&read(vm, root, "SkelControlLists")?, "SkelControlLists")? {
        let mut seen = DetSet::new();
        let mut next = object_of(&field(vm, &list, "ControlHead", "SkelControlListHead")?);
        while let Some(c) = next {
            if !seen.insert(c) {
                break;
            }
            if !resident(vm, c)? {
                break;
            }
            if let Some(Value::Name(cn)) = opt_read(vm, c, "ControlName")?
                && cn == name
            {
                return Ok(Some(c));
            }
            next = opt_read(vm, c, "NextControl")?.and_then(|v| object_of(&v));
        }
    }
    Ok(None)
}

/// Direct anim-node lookup by `NodeName` on `component.AnimTickArray` (used by `AnimNode_MultiBlendPerBone`).
fn find_anim_node_local(vm: &Vm, component: ObjRef, name: NameId) -> Result<Option<ObjRef>, VmError> {
    if name == NameId::NONE {
        return Ok(None);
    }
    let Some(ticks_val) = opt_read(vm, component, "AnimTickArray")? else {
        return Ok(None);
    };
    for t in elements(&ticks_val, "AnimTickArray")? {
        let Some(node) = object_of(&t) else { continue };
        if !resident(vm, node)? {
            continue;
        }
        if let Some(Value::Name(nn)) = opt_read(vm, node, "NodeName")?
            && nn == name
        {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

/// Whether `target` is reachable from `root` through `Children[*].Anim` (inclusive of `root`).
fn is_reachable(vm: &Vm, root: ObjRef, target: ObjRef) -> Result<bool, VmError> {
    let mut stack = vec![root];
    let mut seen = DetSet::new();
    while let Some(cur) = stack.pop() {
        if cur == target {
            return Ok(true);
        }
        if !seen.insert(cur) || !resident(vm, cur)? {
            continue;
        }
        if let Some(ch_val) = opt_read(vm, cur, "Children")? {
            for s in elements(&ch_val, "Children")? {
                if let Ok(v) = field(vm, &s, "Anim", "AnimBlendChild")
                    && let Some(c) = object_of(&v)
                {
                    stack.push(c);
                }
            }
        }
    }
    Ok(false)
}

/// Collects all `Engine.AnimNodeSequence` descendants under `root` in DFS pre-order (used by `AnimNodeSynch`).
fn collect_sequences(vm: &Vm, root: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    let mut seen = DetSet::new();
    while let Some(cur) = stack.pop() {
        if !seen.insert(cur) || !resident(vm, cur)? {
            continue;
        }
        let c = class_of(vm, cur)?;
        if is_a(vm, c, "Engine.AnimNodeSequence")? {
            out.push(cur);
        }
        if let Some(ch_val) = opt_read(vm, cur, "Children")? {
            let list = elements(&ch_val, "Children")?;
            for s in list.into_iter().rev() {
                if let Ok(v) = field(vm, &s, "Anim", "AnimBlendChild")
                    && let Some(child) = object_of(&v)
                {
                    stack.push(child);
                }
            }
        }
    }
    Ok(out)
}

/// Hamilton product `a * b` of `(x, y, z, w)` quaternions (matching `skeletal.rs`).
fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// Rotates `v` by unit quaternion `q` (`q * v * q*`).
fn quat_rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [x, y, z, _] = quat_mul(quat_mul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    [x, y, z]
}

/// Composes the reference-pose transforms along `req` (which has parents before children) and returns the inverse
/// component-space `(rotation, translation)` of `bone_idx`. Returns `Ok(None)` if any bone along `req` has no bind
/// pose.
fn inverse_ref_bone_comp_space(skel: &ReferenceSkeleton, req: &[u8], bone_idx: usize) -> Option<([f32; 4], [f32; 3])> {
    let mut comp: DetMap<usize, ([f32; 4], [f32; 3])> = DetMap::new();
    for &raw in req {
        let b = usize::from(raw);
        let bone = skel.bones.get(b)?;
        let bind = bone.bind?;
        let atom = match bone.parent {
            None => (bind.rotation, bind.translation),
            Some(p) => {
                let &(pr, pt) = comp.get(&p)?;
                let rt = quat_rotate(pr, bind.translation);
                (quat_mul(pr, bind.rotation), [pt[0] + rt[0], pt[1] + rt[1], pt[2] + rt[2]])
            }
        };
        comp.insert(b, atom);
    }
    let &(r, t) = comp.get(&bone_idx)?;
    let inv_r = [-r[0], -r[1], -r[2], r[3]];
    let inv_t = quat_rotate(inv_r, [-t[0], -t[1], -t[2]]);
    Some((inv_r, inv_t))
}

/// Writes an inverse `BoneAtom` into `node.CachedRefBoneCompSpaceTransform` if the struct declares `Rotation`,
/// `Translation`, and `Scale`.
fn write_bone_atom(vm: &mut Vm, node: ObjRef, prop: &str, rot: [f32; 4], trans: [f32; 3]) -> Result<(), VmError> {
    let mut atom = read(vm, node, prop)?;
    let mut r = field(vm, &atom, "Rotation", "BoneAtom")?;
    for (axis, val) in [("X", rot[0]), ("Y", rot[1]), ("Z", rot[2]), ("W", rot[3])] {
        set_field(vm, &mut r, axis, Value::Float(val), "Quat")?;
    }
    set_field(vm, &mut atom, "Rotation", r, "BoneAtom")?;
    let mut t = field(vm, &atom, "Translation", "BoneAtom")?;
    for (axis, val) in [("X", trans[0]), ("Y", trans[1]), ("Z", trans[2])] {
        set_field(vm, &mut t, axis, Value::Float(val), "Vector")?;
    }
    set_field(vm, &mut atom, "Translation", t, "BoneAtom")?;
    set_field(vm, &mut atom, "Scale", Value::Float(1.0), "BoneAtom")?;
    write(vm, node, prop, atom)
}

/// Checks whether a mesh is set on `component`, returning its `ReferenceSkeleton` (validating `<= MAX_BONES`).
fn preflight_mesh_skeleton(
    vm: &Vm,
    component: ObjRef,
    class: &str,
) -> Result<Option<(ObjRef, std::rc::Rc<ReferenceSkeleton>)>, VmError> {
    let Some(mesh) = opt_read(vm, component, "SkeletalMesh")?.and_then(|v| object_of(&v)) else {
        return Ok(None);
    };
    let skel = per_bone_weights::skeleton(vm, mesh)?;
    if skel.len() > MAX_BONES {
        return Err(NotYet::not_read(too_many_bones(class), per_bone_weights::RECORD).into());
    }
    Ok(Some((mesh, skel)))
}

/// Preflights `ENTRY_WEIGHTS` (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 6) for H node `node`.
fn check_entry_weights(vm: &Vm, component: ObjRef, node: ObjRef, path: &str, params: &[Value]) -> Result<(), VmError> {
    if opt_read(vm, component, "SkeletalMesh")?.and_then(|v| object_of(&v)).is_none() {
        return Ok(());
    }
    let mut active: Vec<(&Value, ObjRef, Option<bool>)> = Vec::new();
    let mut need_skel = false;
    for p in params.iter().skip(1) {
        let Some(def) = object_of(&field(vm, p, "CustomAnimDef", "SlotAnimParameters")?) else {
            continue;
        };
        if !resident(vm, def)? {
            return Err(not_read(not_loaded(vm, def)));
        }
        let blend_per_bone = match opt_read(vm, def, "BlendPerBone")? {
            Some(v) => Some(truth(&v)),
            None => None,
        };
        if blend_per_bone != Some(false) {
            need_skel = true;
        }
        active.push((p, def, blend_per_bone));
    }
    if active.is_empty() {
        return Ok(());
    }
    if need_skel {
        let _ = preflight_mesh_skeleton(vm, component, path)?;
    }
    for (p, def, _) in active {
        field(vm, p, "PerBoneWeights", "SlotAnimParameters")?;
        field(vm, p, "TransformReqBone", "SlotAnimParameters")?;
        if truth(&read(vm, def, "BlendPerBone")?) {
            if let Some(bbd) = opt_read(vm, def, "BoneBlendDef")?.and_then(|v| object_of(&v)) {
                if !resident(vm, bbd)? {
                    return Err(not_read(not_loaded(vm, bbd)));
                }
                for entry in elements(&read(vm, bbd, "BoneBlends")?, "BoneBlends")? {
                    field(vm, &entry, "StartBoneName", "FeatherBoneBlendData")?;
                    field(vm, &entry, "BlendWeight", "FeatherBoneBlendData")?;
                }
            } else {
                elements(&read(vm, def, "BoneNames")?, "BoneNames")?;
            }
        }
    }
    let _ = node;
    Ok(())
}

/// Dispatches an event through `ow_vm::states::find_event` (matching `find_loaded_event` in preflight: active state,
/// parent states, then class chain) with zero-padded optional arguments.
fn dispatch_state_event(vm: &mut Vm, o: ObjRef, name: &str, args: Vec<Value>) -> Result<bool, VmError> {
    let Some(f) = ow_vm::states::find_event(vm, o, name)? else {
        return Ok(false);
    };
    crate::actors::call_with_zeros(vm, f, Some(o), args)?;
    Ok(true)
}

/// Read-only, load-free event/method preflight (`NATIVE_ANIM_NODE_INIT_GAPS.md` sections 1 & 5):
/// refuses write-free if `o`'s class code is unloaded or if the resolved method is an unbound native.
fn preflight_event_lookup(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let f = match ow_vm::states::find_loaded_event(vm, o, name)? {
        None => {
            let class = class_path(vm, class_of(vm, o)?);
            return Err(not_read(format!("{class}.{name}: class code is not loaded (a load is a write)")));
        }
        Some(None) => return Ok(false),
        Some(Some(f)) => f,
    };
    if let Some(decl) = vm.function(f)
        && decl.is_native()
        && !vm.is_bound(f)
    {
        let key = decl.native_key.as_deref().unwrap_or(decl.path.as_str());
        return Err(NotYet::not_ported(format!("{key} (unbound native in AnimNode init)"), RECORD_GAPS).into());
    }
    Ok(true)
}

/// Preflights `bPlayActiveChild` child residency and `ReplayAnim`/`PlayAnim` lookup for `AnimNodeBlendList.SetActiveChild`.
fn preflight_blend_list_replay(vm: &Vm, node: ObjRef, children: &[Value], child_index: i32) -> Result<(), VmError> {
    if !opt_bool(vm, node, "bPlayActiveChild")? || children.is_empty() {
        return Ok(());
    }
    let ci = usize::try_from(child_index).ok().filter(|&i| i < children.len()).unwrap_or(0);
    if let Some(child_anim) = object_of(&field(vm, &children[ci], "Anim", "AnimBlendChild")?)
        && is_a(vm, class_of(vm, child_anim)?, "Engine.AnimNodeSequence")?
    {
        if !resident(vm, child_anim)? {
            return Err(not_read(not_loaded(vm, child_anim)));
        }
        if !preflight_event_lookup(vm, child_anim, "ReplayAnim")? {
            preflight_event_lookup(vm, child_anim, "PlayAnim")?;
        }
    }
    Ok(())
}

/// Preflights `ActiveCameraAnimInstance` residency, Matinee `InterpGroupInst.Group` teardown boundary, and field schema.
fn preflight_camera_stop(vm: &Vm, cam: ObjRef, path: &str) -> Result<(), VmError> {
    if !resident(vm, cam)? {
        return Err(not_read(not_loaded(vm, cam)));
    }
    if let Some(igi) = opt_read(vm, cam, "InterpGroupInst")?.and_then(|v| object_of(&v)) {
        if !resident(vm, igi)? {
            return Err(not_read(not_loaded(vm, igi)));
        }
        if opt_read(vm, igi, "Group")?.and_then(|v| object_of(&v)).is_some() {
            return Err(NotYet::layer_absent(
                "AnimNodeSequence.StopCameraAnim: InterpGroupInst.TermGroupInst",
                MATINEE_CAMERA_TEARDOWN,
                RECORD_GAPS,
            )
            .into());
        }
    }
    for f in ["bFinished", "MoveTrack", "MoveInst", "SourceAnimNode"] {
        read(vm, cam, f)?;
    }
    if path != WILLOW_SEQUENCE {
        read(vm, cam, "bAutoReleaseWhenFinished")?;
    }
    Ok(())
}

/// The preflight's check of one node (module documentation), reading `node` (a template node) and `component`.
fn check_node(vm: &Vm, component: ObjRef, node: ObjRef, owner: Option<ObjRef>) -> Result<(), VmError> {
    if !resident(vm, component)? {
        return Err(not_read(not_loaded(vm, component)));
    }
    if !resident(vm, node)? {
        return Err(not_read(not_loaded(vm, node)));
    }
    let (k, path) = kind(vm, node)?;
    // A, the base every implementation runs first.
    for name in ["bRelevant", "bJustBecameRelevant", "NodeTotalWeight", "NodeTickTag", "bCallScriptEventOnInit"] {
        read(vm, node, name)?;
    }
    if truth(&read(vm, node, "bCallScriptEventOnInit")?) {
        preflight_event_lookup(vm, node, "OnInit")?;
    }
    read(vm, component, "TickTag")?;
    let children = if runs_b(k) { slots(vm, node)? } else { Vec::new() };
    if runs_b(k) {
        for s in &children {
            for f in ["AdditiveWeightScale", "Weight", "bIsAdditive"] {
                field(vm, s, f, "AnimBlendChild")?;
            }
        }
    }
    if runs_c(k) {
        read(vm, node, "TargetWeight")?;
        let active = int_of(&read(vm, node, "ActiveChildIndex")?);
        if non_additive_sum(vm, &children)? <= 1e-5 {
            preflight_blend_list_replay(vm, node, &children, active)?;
        }
    }
    if runs_d(k) {
        for name in ["AnimSeqName", "AnimLinkupIndex", "CachedNumDesiredBones"] {
            read(vm, node, name)?;
        }
        let seq = object_of(&read(vm, node, "AnimSeq")?);
        let does_reset = resets(vm, node)?;
        // Section 2 (`SEQUENCE_CHANGE`): validate metadata objects if old AnimSeq is non-None.
        if let Some(old_seq) = seq
            && does_reset
        {
            if !resident(vm, old_seq)? {
                return Err(not_read(not_loaded(vm, old_seq)));
            }
            if let Some(meta_val) = opt_read(vm, old_seq, "MetaData")? {
                let mut has_skel_ctrl_name = false;
                for m in elements(&meta_val, "MetaData")? {
                    let Some(md) = object_of(&m) else { continue };
                    if is_a(vm, class_of(vm, md)?, "Engine.AnimMetaData_SkelControl")? {
                        if !resident(vm, md)? {
                            return Err(not_read(not_loaded(vm, md)));
                        }
                        for n_val in elements(&read(vm, md, "SkelControlNameList")?, "SkelControlNameList")? {
                            if let Value::Name(n) = n_val
                                && n != NameId::NONE
                            {
                                has_skel_ctrl_name = true;
                            }
                        }
                    }
                }
                if has_skel_ctrl_name {
                    if let Some(root) = opt_read(vm, component, "Animations")?.and_then(|v| object_of(&v)) {
                        if !resident(vm, root)? {
                            return Err(not_read(not_loaded(vm, root)));
                        }
                        if has_prop(vm, root, "SkelControlLists")? {
                            for list in elements(&read(vm, root, "SkelControlLists")?, "SkelControlLists")? {
                                field(vm, &list, "ControlHead", "SkelControlListHead")?;
                            }
                        }
                    }
                    if let Some(cur) = opt_read(vm, node, "MetaDataSkelControlList")? {
                        elements(&cur, "MetaDataSkelControlList")?;
                    }
                }
            }
        }
        // Section 4 (`WillowAnimNodeSequenceAdditiveBlend`): auto-name while issuing is allowed; link-up validated.
        if path == ADDITIVE {
            for name in ["AddAnimSeq", "AddAnimLinkupIndex"] {
                read(vm, node, name)?;
            }
            let target = additive_name(vm, node)?;
            if let Some(target) = target
                && let Some((_, anim_set)) = find_additive_sequence(vm, component, node, &target)?
            {
                if !resident(vm, anim_set)? {
                    return Err(not_read(not_loaded(vm, anim_set)));
                }
                if let Some(mesh) = object_of(&read(vm, component, "SkeletalMesh")?) {
                    let _ = per_bone_weights::skeleton(vm, mesh)?;
                }
                let tracks = elements(&read(vm, anim_set, "TrackBoneNames")?, "TrackBoneNames")?;
                elements(&read(vm, anim_set, "LinkupCache")?, "LinkupCache")?;
                let linkup = array_struct_layout(vm, anim_set, "LinkupCache")?;
                field(vm, &linkup, "BoneToTrackTable", "AnimSetMeshLinkup")?;
                if has_prop(vm, anim_set, "BoneUseAnimTranslation")?
                    && elements(&read(vm, anim_set, "BoneUseAnimTranslation")?, "BoneUseAnimTranslation")?.len()
                        != tracks.len()
                {
                    if let Some(v) = opt_read(vm, anim_set, "UseTranslationBoneNames")? {
                        elements(&v, "UseTranslationBoneNames")?;
                    }
                    if let Some(v) = opt_read(vm, anim_set, "ForceUseMeshTranslation")? {
                        elements(&v, "ForceUseMeshTranslation")?;
                    }
                    if let Some(v) = opt_read(vm, anim_set, "ForceMeshTranslationBoneNames")? {
                        elements(&v, "ForceMeshTranslationBoneNames")?;
                    }
                }
            }
        }
        // Section 3 (`CAMERA`): validate ActiveCameraAnimInstance fields and Matinee InterpGroupInst boundary.
        if let Some(cam) = object_of(&read(vm, node, "ActiveCameraAnimInstance")?) {
            preflight_camera_stop(vm, cam, &path)?;
        }
    }
    match k {
        Kind::A | Kind::B | Kind::C | Kind::D | Kind::F | Kind::G => {}
        Kind::E => {
            let class = class_of(vm, component)?;
            if !declares_bool(vm, class, "bUpdateComposeSkeletonPasses") {
                return Err(script(format!(
                    "{} does not declare bUpdateComposeSkeletonPasses as a bool",
                    class_path(vm, class)
                )));
            }
        }
        Kind::Slot | Kind::H => {
            read(vm, node, "TargetWeight")?;
            read(vm, node, "SynchNode")?;
            // Section 5.2: simulate step 4's `Children[0].Weight = first_weight` before testing `<= 1e-5` and
            // preflighting child/owner residency + `OnAnimEnd` lookup for `SetTargetAnim`.
            let mut after = children.clone();
            if let Some(first) = after.first_mut() {
                let w = first_weight(vm, &children)?;
                set_field(vm, first, "Weight", Value::Float(w), "AnimBlendChild")?;
            }
            if non_additive_sum(vm, &after)? <= 1e-5 {
                let target = opt_int(vm, node, "TargetChildIndex")?;
                let ci = usize::try_from(target).ok().filter(|&i| i < after.len()).unwrap_or(0);
                let mut need_on_anim_end = false;
                for (i, slot) in after.iter().enumerate() {
                    if i == ci {
                        continue;
                    }
                    let cur_w = float(&field(vm, slot, "Weight", "AnimBlendChild")?);
                    if cur_w > 1e-5 || i32::try_from(i).ok() == Some(target) {
                        if let Some(child) = object_of(&field(vm, slot, "Anim", "AnimBlendChild")?)
                            && is_a(vm, class_of(vm, child)?, "Engine.AnimNodeSequence")?
                        {
                            if !resident(vm, child)? {
                                return Err(not_read(not_loaded(vm, child)));
                            }
                            if opt_bool(vm, child, "bCauseActorAnimEnd")? {
                                need_on_anim_end = true;
                            }
                        }
                    }
                }
                if need_on_anim_end
                    && let Some(o) = opt_read(vm, component, "Owner")?.and_then(|v| object_of(&v))
                {
                    if !resident(vm, o)? {
                        return Err(not_read(not_loaded(vm, o)));
                    }
                    preflight_event_lookup(vm, o, "OnAnimEnd")?;
                }
            }
            if k == Kind::H {
                parameters_element(vm, node)?;
                let params = elements(&read(vm, node, "AnimParameters")?, "AnimParameters")?;
                read(vm, node, "SMI")?;
                if params.len() == children.len() {
                    check_entry_weights(vm, component, node, &path, &params)?;
                }
                read(vm, component, "Owner")?;
                if let Some(owner) = owner {
                    owner_implements(vm, owner)?;
                }
            }
        }
        Kind::AddCameraBone => {
            read(vm, node, "BoneName")?;
            elements(&read(vm, node, "LocalToCompReqBones")?, "LocalToCompReqBones")?;
            if let Some((_, skel)) = preflight_mesh_skeleton(vm, component, &path)? {
                if let Value::Name(bn) = read(vm, node, "BoneName")?
                    && bn != NameId::NONE
                    && let Some(idx) = skel.bone_index(&vm.space.names.text(bn))
                {
                    let mut req = vec![idx as u8];
                    per_bone_weights::parents_pass(&skel, &mut req);
                    if has_prop(vm, node, "CachedRefBoneCompSpaceTransform")? {
                        let atom = read(vm, node, "CachedRefBoneCompSpaceTransform")?;
                        let r = field(vm, &atom, "Rotation", "BoneAtom")?;
                        for axis in ["X", "Y", "Z", "W"] {
                            field(vm, &r, axis, "Quat")?;
                        }
                        let t = field(vm, &atom, "Translation", "BoneAtom")?;
                        for axis in ["X", "Y", "Z"] {
                            field(vm, &t, axis, "Vector")?;
                        }
                        field(vm, &atom, "Scale", "BoneAtom")?;
                        if inverse_ref_bone_comp_space(&skel, &req, idx).is_none() {
                            return Err(NotYet::layer_absent(skeletal::NO_BIND_POSE, skeletal::LAYER, skeletal::BONE_RECORD).into());
                        }
                    }
                }
            }
        }
        Kind::SequenceBlendBase => {
            for entry in elements(&read(vm, node, "Anims")?, "Anims")? {
                field(vm, &entry, "AnimName", "AnimBlendInfo")?;
                field(vm, &entry, "Weight", "AnimBlendInfo")?;
                let info = field(vm, &entry, "AnimInfo", "AnimBlendInfo")?;
                for f in ["AnimSeqName", "AnimSeq", "AnimLinkupIndex"] {
                    field(vm, &info, f, "AnimInfo")?;
                }
            }
        }
        Kind::BlendByProperty => {
            for f in ["PropertyName", "bUseOwnersBase", "CachedOwner", "bForceUpdate"] {
                read(vm, node, f)?;
            }
            if let Some(a) = object_of(&read(vm, component, "Owner")?) {
                if !resident(vm, a)? {
                    return Err(not_read(not_loaded(vm, a)));
                }
                if truth(&read(vm, node, "bUseOwnersBase")?)
                    && let Some(base) = opt_read(vm, a, "Base")?.and_then(|v| object_of(&v))
                    && !resident(vm, base)?
                {
                    return Err(not_read(not_loaded(vm, base)));
                }
            }
        }
        Kind::BlendMultiBone => {
            let src_req = elements(&read(vm, node, "SourceRequiredBones")?, "SourceRequiredBones")?;
            let list = elements(&read(vm, node, "BlendTargetList")?, "BlendTargetList")?;
            let mut need_skel = false;
            for entry in &list {
                for f in [
                    "InitTargetStartBone",
                    "InitPerBoneIncrease",
                    "OldStartBone",
                    "OldBoneIncrease",
                    "TargetRequiredBones",
                    "TargetPerBoneWeight",
                ] {
                    field(vm, entry, f, "ChildBoneBlendInfo")?;
                }
                if let Value::Name(start_bone) = field(vm, entry, "InitTargetStartBone", "ChildBoneBlendInfo")?
                    && start_bone != NameId::NONE
                {
                    let increase = float(&field(vm, entry, "InitPerBoneIncrease", "ChildBoneBlendInfo")?);
                    let old_bone = match field(vm, entry, "OldStartBone", "ChildBoneBlendInfo")? {
                        Value::Name(n) => n,
                        _ => NameId::NONE,
                    };
                    let old_inc = float(&field(vm, entry, "OldBoneIncrease", "ChildBoneBlendInfo")?);
                    let tgt_req_empty =
                        elements(&field(vm, entry, "TargetRequiredBones", "ChildBoneBlendInfo")?, "TargetRequiredBones")?
                            .is_empty();
                    if !(old_bone == start_bone && old_inc == increase && !tgt_req_empty && !src_req.is_empty()) {
                        if !increase.is_finite() {
                            return Err(script(format!(
                                "AnimNodeBlendMultiBone: InitPerBoneIncrease is not finite ({increase})"
                            )));
                        }
                        need_skel = true;
                    }
                }
            }
            if need_skel {
                let _ = preflight_mesh_skeleton(vm, component, &path)?;
            }
        }
        Kind::Random => {
            array_struct_defaults(vm, node, "RandomInfo")?;
            let mut info = elements(&read(vm, node, "RandomInfo")?, "RandomInfo")?;
            let default_entry = array_struct_defaults(vm, node, "RandomInfo")?;
            info.resize(children.len(), default_entry);
            // Predict ActiveChildIndex after C's SetActiveChild clamp when sum <= 1e-5.
            let mut active = int_of(&read(vm, node, "ActiveChildIndex")?);
            if non_additive_sum(vm, &children)? <= 1e-5
                && (active < 0 || usize::try_from(active).is_ok_and(|u| u >= children.len()))
            {
                active = 0;
            }
            let playing = object_of(&read(vm, node, "PlayingSeqNode")?);
            let early_return = if let Some(i) = usize::try_from(active).ok().filter(|&i| i < children.len() && i < info.len()) {
                match (object_of(&field(vm, &children[i], "Anim", "AnimBlendChild")?), playing) {
                    (Some(root), Some(play)) if is_reachable(vm, root, play)? => {
                        if !resident(vm, play)? {
                            return Err(not_read(not_loaded(vm, play)));
                        }
                        let is_playing = opt_bool(vm, play, "bPlaying")?;
                        let still = truth(&field(vm, &info[i], "bStillFrame", "RandomAnimInfo")?);
                        is_playing || still
                    }
                    _ => false,
                }
            } else {
                false
            };
            if !early_return {
                return Err(NotYet::not_ported(RANDOM_REPICK, RECORD_GAPS).into());
            }
        }
        Kind::Synch => {
            for g in elements(&read(vm, node, "Groups")?, "Groups")? {
                for f in ["GroupName", "SeqNodes", "MasterNode"] {
                    field(vm, &g, f, "SynchGroup")?;
                }
            }
        }
        Kind::MultiBlendPerBone => {
            read(vm, node, "PawnOwner")?;
            read(vm, node, "RotationBlendType")?;
            let def = array_struct_defaults(vm, node, "MaskList")?;
            let masks = elements(&read(vm, node, "MaskList")?, "MaskList")?;
            let active_masks: Vec<Value> = if masks.len() + 1 == children.len() {
                masks
            } else {
                vec![def; children.len().saturating_sub(1)]
            };
            if !active_masks.is_empty() {
                let _ = preflight_mesh_skeleton(vm, component, &path)?;
            }
            for m in &active_masks {
                for f in ["BranchList", "PerBoneWeights", "TransformReqBone", "WeightRuleList"] {
                    field(vm, m, f, "PerBoneMaskInfo")?;
                }
                for br in elements(&field(vm, m, "BranchList", "PerBoneMaskInfo")?, "BranchList")? {
                    field(vm, &br, "BoneName", "BranchInfo")?;
                    let inc = float(&field(vm, &br, "PerBoneWeightIncrease", "BranchInfo")?);
                    if !inc.is_finite() {
                        return Err(script(format!(
                            "AnimNode_MultiBlendPerBone: PerBoneWeightIncrease is not finite ({inc})"
                        )));
                    }
                }
                for rule in elements(&field(vm, m, "WeightRuleList", "PerBoneMaskInfo")?, "WeightRuleList")? {
                    for side in ["FirstNode", "SecondNode"] {
                        let nr = field(vm, &rule, side, "WeightRule")?;
                        for nf in ["NodeName", "CachedNode", "CachedSlotNode"] {
                            field(vm, &nr, nf, "WeightNodeRule")?;
                        }
                    }
                }
            }
        }
        Kind::BlendByAimState => {
            read(vm, node, "bCurrentAimAtTarget")?;
            let blend_time = float(&read(vm, node, "BlendTime")?);
            preflight_blend_time_finite(vm, &children, blend_time)?;
            let aim = match object_of(&read(vm, component, "Owner")?) {
                Some(o) if is_a(vm, class_of(vm, o)?, super::pawn_meshes::WILLOW_PAWN)? => {
                    if !resident(vm, o)? {
                        return Err(not_read(not_loaded(vm, o)));
                    }
                    opt_bool(vm, o, "bShouldUseAimAtActor")?
                }
                _ => false,
            };
            preflight_blend_list_replay(vm, node, &children, i32::from(aim))?;
        }
        Kind::BlendSwitch => {
            let def_sw = read(vm, node, "DefaultSwitch")?;
            let switches = elements(&read(vm, node, "ChildSwitches")?, "ChildSwitches")?;
            read(vm, node, "CurrentSwitch")?;
            let blend_time = float(&read(vm, node, "BlendTime")?);
            if let Value::Name(def_sw) = def_sw
                && def_sw != NameId::NONE
                && let Some(idx) = switches.iter().position(|v| matches!(v, Value::Name(n) if *n == def_sw))
            {
                preflight_blend_time_finite(vm, &children, blend_time)?;
                preflight_blend_list_replay(vm, node, &children, i32::try_from(idx).unwrap_or(0))?;
            }
        }
        Kind::BlendTurning => {
            read(vm, node, "PrevAngle")?;
            if let Some(o) = object_of(&read(vm, component, "Owner")?)
                && !resident(vm, o)?
            {
                return Err(not_read(not_loaded(vm, o)));
            }
        }
        Kind::Simple => {
            for f in ["bAdditive", "bMirror", "SeqNode", "CachedAnimPlayer"] {
                read(vm, node, f)?;
            }
            if let Some(o) = opt_read(vm, component, "Owner")?.and_then(|v| object_of(&v))
                && !resident(vm, o)?
            {
                return Err(not_read(not_loaded(vm, o)));
            }
            let mut cur = node;
            let mut seen = DetSet::new();
            while seen.insert(cur) {
                let ch = slots(vm, cur)?;
                let Some(last) = ch.last() else { break };
                let Some(child) = object_of(&field(vm, last, "Anim", "AnimBlendChild")?) else { break };
                if !resident(vm, child)? {
                    break;
                }
                let child_class = class_of(vm, child)?;
                if is_a(vm, child_class, "Engine.AnimNodeSequence")? {
                    field(vm, last, "bIsAdditive", "AnimBlendChild")?;
                    break;
                } else if is_a(vm, child_class, "Engine.AnimNodeBlendBase")? {
                    cur = child;
                } else {
                    break;
                }
            }
        }
        Kind::StaggerBlend => {
            read(vm, node, "bMirrorStaggerDef")?;
            read(vm, node, "bMirrorStaggerAlt")?;
            if children.len() >= 3 {
                field(vm, &children[1], "bMirrorSkeleton", "AnimBlendChild")?;
                field(vm, &children[2], "bMirrorSkeleton", "AnimBlendChild")?;
            }
        }
    }
    Ok(())
}

/// The zero `AnimParameters` entry of H node `node`.
fn parameters_element(vm: &Vm, node: ObjRef) -> Result<Value, VmError> {
    array_struct_layout(vm, node, "AnimParameters")
}

/// One call of the initialisation, on a **template** node (the writes map it to its copy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The copy's two writes on a node of the tick list (`SkelComponent`, `NodeTickTag`).
    Tick(ObjRef),
    /// H's step 2 on a child past the first: its `SkelComponent`.
    Child(ObjRef),
    /// A node's initialisation up to a slot's children (A, B, and the whole of every other implementation).
    Head(ObjRef, Option<usize>),
    /// A slot's steps after its children (H's steps 3 to 9).
    Tail(ObjRef),
}

const MAX_STEPS: usize = 1 << 16;

/// The steps of `node`'s initialisation (after its tick-list writes, or after H's child step), iteratively: a slot's
/// children past the first are initialised again, in slot order, between its head and its tail. A child already on
/// the active slot call path is a loop the writes would never leave: a `VmError::Script` (review r1 of #575, item 3).
fn expand(vm: &Vm, node: ObjRef, skip_slot_extra_children: bool, out: &mut Vec<Step>) -> Result<(), VmError> {
    enum Frame {
        Enter(ObjRef),
        Child(ObjRef),
        Leave(ObjRef),
    }
    let mut stack = vec![Frame::Enter(node)];
    let mut path: Vec<ObjRef> = Vec::new();
    while let Some(frame) = stack.pop() {
        if out.len() > MAX_STEPS {
            return Err(script(format!("the initialisation plans more than {MAX_STEPS} steps")));
        }
        match frame {
            Frame::Child(c) => {
                out.push(Step::Child(c));
                stack.push(Frame::Enter(c));
            }
            Frame::Enter(n) => {
                out.push(Step::Head(n, None));
                let (k, path_text) = kind(vm, n)?;
                if matches!(k, Kind::Slot | Kind::H) {
                    if path.contains(&n) {
                        return Err(script(format!(
                            "{path_text}: a slot's children lead back to it (its initialisation would not end)"
                        )));
                    }
                    path.push(n);
                    stack.push(Frame::Leave(n));
                    if !skip_slot_extra_children {
                        let again: Vec<ObjRef> = slots(vm, n)?
                            .iter()
                            .skip(1)
                            .map(|s| field(vm, s, "Anim", "AnimBlendChild").map(|v| object_of(&v)))
                            .collect::<Result<Vec<_>, _>>()?
                            .into_iter()
                            .flatten()
                            .collect();
                        for c in again.into_iter().rev() {
                            stack.push(Frame::Child(c));
                        }
                    }
                }
            }
            Frame::Leave(n) => {
                path.pop();
                out.push(Step::Tail(n));
            }
        }
    }
    Ok(())
}

/// The preflight (module documentation): the steps for `order` (every node of the tick list, in order) and their
/// checks.
pub fn plan(vm: &Vm, component: ObjRef, order: &[ObjRef], owner: Option<ObjRef>) -> Result<(Vec<Step>, Vec<Build>), VmError> {
    plan_with_rebuild(vm, component, order, owner, false)
}

/// Like [`plan`], but when `skip_slot_extra_children` is true (`REBUILD` clears `AnimNodeSlot.Children[1..].Anim` to
/// `None` before `InitAnim` runs), slot nodes do not expand or check their cleared `Children[1..]` slots.
pub fn plan_with_rebuild(
    vm: &Vm,
    component: ObjRef,
    order: &[ObjRef],
    owner: Option<ObjRef>,
    skip_slot_extra_children: bool,
) -> Result<(Vec<Step>, Vec<Build>), VmError> {
    let mut steps = Vec::new();
    for &n in order {
        steps.push(Step::Tick(n));
        expand(vm, n, skip_slot_extra_children, &mut steps)?;
    }
    let mut checked = DetSet::new();
    let mut builds = Vec::new();
    for step in &mut steps {
        if let Step::Head(n, slot) = step {
            if checked.insert(*n) {
                check_node(vm, component, *n, owner)?;
            }
            if kind(vm, *n)?.0 == Kind::F {
                builds.push(per_bone_weights::plan(vm, component, *n)?);
                *slot = Some(builds.len() - 1);
            }
        }
    }
    Ok((steps, builds))
}

/// Writes `v` into the integer property `name` of `o` by its declared kind (an int, or a byte).
fn write_int(vm: &mut Vm, o: ObjRef, name: &str, v: i32) -> Result<(), VmError> {
    let class = class_of(vm, o)?;
    let kind = vm
        .space
        .prop(class, name)
        .and_then(|p| vm.space.classes.decl(p))
        .filter(|d| d.array_dim == 1)
        .map(|d| d.kind.clone());
    let value = match kind {
        Some(PropKind::Byte { .. }) => Value::Byte(u8::try_from(v).unwrap_or(0)),
        _ => Value::Int(v),
    };
    write(vm, o, name, value)
}

/// A `TargetWeight` with one entry per child, the first 1.0 (C's and H's step), unless it already matches.
fn fix_target_weight(vm: &mut Vm, node: ObjRef, children: usize) -> Result<(), VmError> {
    let current = elements(&read(vm, node, "TargetWeight")?, "TargetWeight")?;
    if current.len() == children {
        return Ok(());
    }
    let mut fresh = vec![Value::Float(0.0); children];
    if let Some(first) = fresh.first_mut() {
        *first = Value::Float(1.0);
    }
    write(vm, node, "TargetWeight", Value::array(fresh))
}

/// Invokes `ReplayAnim()` (or `PlayAnim(bLooping, Rate, 0.0)`) on an `AnimNodeSequence` if declared.
fn invoke_replay_anim(vm: &mut Vm, seq: ObjRef) -> Result<(), VmError> {
    if let Some(f) = ow_vm::states::find_event(vm, seq, "ReplayAnim")? {
        vm.call(f, Some(seq), vec![])?;
        return Ok(());
    }
    if let Some(f) = ow_vm::states::find_event(vm, seq, "PlayAnim")? {
        let looping = opt_bool(vm, seq, "bLooping")?;
        let rate = opt_float(vm, seq, "Rate")?;
        vm.call(f, Some(seq), vec![Value::Bool(looping), Value::Float(rate), Value::Float(0.0)])?;
    }
    Ok(())
}

/// Write-free numeric guard for `SetActiveChild` blend-time arithmetic (`(1.0 - w) * blend_time`).
fn preflight_blend_time_finite(vm: &Vm, children: &[Value], blend_time: f32) -> Result<(), VmError> {
    if !blend_time.is_finite() {
        return Err(script(format!("SetActiveChild: BlendTime is not finite ({blend_time})")));
    }
    if blend_time > 0.0 {
        for slot in children {
            let w = float(&field(vm, slot, "Weight", "AnimBlendChild")?);
            if !w.is_finite() || !((1.0 - w) * blend_time).is_finite() {
                return Err(script(format!(
                    "SetActiveChild: non-finite blend weight ({w}) or BlendTimeToGo for BlendTime {blend_time}"
                )));
            }
        }
    }
    Ok(())
}

/// `AnimNodeBlendList.SetActiveChild(ChildIndex, BlendTime)` (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 5.1).
fn set_active_child_blend_list(
    vm: &mut Vm,
    component: ObjRef,
    node: ObjRef,
    child_index: i32,
    blend_time: f32,
) -> Result<(), VmError> {
    if !blend_time.is_finite() {
        return Err(script(format!("SetActiveChild: BlendTime is not finite ({blend_time})")));
    }
    let mut list = slots(vm, node)?;
    let n = list.len();
    let ci = usize::try_from(child_index).ok().filter(|&i| i < n).unwrap_or(0);
    let eff = if blend_time <= 0.0 {
        blend_time
    } else {
        let cur = usize::try_from(int_of(&read(vm, node, "ActiveChildIndex")?))
            .ok()
            .map(|i| if n == 0 { 0 } else { i.min(n - 1) })
            .unwrap_or(0);
        let force_full = opt_bool(vm, node, "bForceChildFullWeightWhenBecomingRelevant")?
            && opt_bool(vm, node, "bJustBecameRelevant")?;
        let skip_unrendered =
            opt_bool(vm, node, "bSkipBlendWhenNotRendered")? && !opt_bool(vm, component, "bRecentlyRendered")?;
        if force_full || skip_unrendered {
            0.0
        } else if n > 0 {
            let cur_anim = object_of(&field(vm, &list[cur], "Anim", "AnimBlendChild")?);
            let new_anim = object_of(&field(vm, &list[ci], "Anim", "AnimBlendChild")?);
            let w = if cur_anim == new_anim {
                float(&field(vm, &list[cur], "Weight", "AnimBlendChild")?)
            } else {
                float(&field(vm, &list[ci], "Weight", "AnimBlendChild")?)
            };
            if !w.is_finite() {
                return Err(script(format!("SetActiveChild: child Weight is not finite ({w})")));
            }
            (1.0 - w) * blend_time
        } else {
            blend_time
        }
    };
    if !eff.is_finite() {
        return Err(script(format!("SetActiveChild: BlendTimeToGo is not finite ({eff})")));
    }
    let mut tw = vec![Value::Float(0.0); n];
    if n > 0 {
        tw[ci] = Value::Float(1.0);
    }
    write(vm, node, "TargetWeight", Value::array(tw))?;
    if eff == 0.0 && n > 0 {
        for (i, slot) in list.iter_mut().enumerate() {
            set_field(vm, slot, "Weight", Value::Float(if i == ci { 1.0 } else { 0.0 }), "AnimBlendChild")?;
        }
        write(vm, node, "Children", Value::array(list.clone()))?;
    }
    opt_write(vm, node, "BlendTimeToGo", Value::Float(eff))?;
    write_int(vm, node, "ActiveChildIndex", i32::try_from(ci).unwrap_or(0))?;
    if opt_bool(vm, node, "bPlayActiveChild")?
        && n > 0
        && let Some(child_anim) = object_of(&field(vm, &list[ci], "Anim", "AnimBlendChild")?)
        && is_a(vm, class_of(vm, child_anim)?, "Engine.AnimNodeSequence")?
    {
        invoke_replay_anim(vm, child_anim)?;
    }
    Ok(())
}

/// `AnimNodeSlot.SetTargetAnim(ChildIndex, BlendTime)` (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 5.2).
fn set_target_anim_slot(
    vm: &mut Vm,
    component: ObjRef,
    node: ObjRef,
    child_index: i32,
    blend_time: f32,
) -> Result<(), VmError> {
    if !blend_time.is_finite() {
        return Err(script(format!("SetTargetAnim: BlendTime is not finite ({blend_time})")));
    }
    let mut list = slots(vm, node)?;
    let n = list.len();
    let ci = usize::try_from(child_index).ok().filter(|&i| i < n).unwrap_or(0);
    let old_target = opt_int(vm, node, "TargetChildIndex")?;
    let eff = if blend_time <= 0.0 {
        0.0
    } else if opt_bool(vm, node, "bSkipBlendWhenNotRendered")? && !opt_bool(vm, component, "bRecentlyRendered")? {
        0.0
    } else if n > 0 {
        let w_ci = float(&field(vm, &list[ci], "Weight", "AnimBlendChild")?);
        if !w_ci.is_finite() {
            return Err(script(format!("SetTargetAnim: child Weight is not finite ({w_ci})")));
        }
        let scale = match usize::try_from(old_target).ok().filter(|&i| i < n) {
            None => 1.0 - w_ci,
            Some(old_i) => {
                let w_old = float(&field(vm, &list[old_i], "Weight", "AnimBlendChild")?);
                if !w_old.is_finite() {
                    return Err(script(format!("SetTargetAnim: old child Weight is not finite ({w_old})")));
                }
                (1.0 - w_ci).max(w_old)
            }
        };
        let raw = scale * blend_time;
        if !raw.is_finite() {
            return Err(script(format!("SetTargetAnim: BlendTimeToGo is not finite ({raw})")));
        }
        if raw < 1e-5 { 0.0 } else { raw }
    } else {
        0.0
    };
    let mut tw = vec![Value::Float(0.0); n];
    let mut ended_children: Vec<ObjRef> = Vec::new();
    for (i, slot) in list.iter_mut().enumerate() {
        let cur_w = float(&field(vm, slot, "Weight", "AnimBlendChild")?);
        if i == ci {
            tw[i] = Value::Float(1.0);
            if eff == 0.0 || cur_w == 1.0 {
                set_field(vm, slot, "Weight", Value::Float(1.0), "AnimBlendChild")?;
                if ci == 0 {
                    opt_write(vm, node, "bIsPlayingCustomAnim", Value::Bool(false))?;
                }
            }
        } else {
            tw[i] = Value::Float(0.0);
            if (eff == 0.0 || cur_w == 0.0) && (cur_w > 1e-5 || i32::try_from(i).ok() == Some(old_target)) {
                set_field(vm, slot, "Weight", Value::Float(0.0), "AnimBlendChild")?;
                if let Some(child) = object_of(&field(vm, slot, "Anim", "AnimBlendChild")?)
                    && is_a(vm, class_of(vm, child)?, "Engine.AnimNodeSequence")?
                    && opt_bool(vm, child, "bCauseActorAnimEnd")?
                {
                    write(vm, child, "bCauseActorAnimEnd", Value::Bool(false))?;
                    ended_children.push(child);
                }
            }
        }
    }
    if n > 0 {
        let w0 = first_weight(vm, &list)?;
        set_field(vm, &mut list[0], "Weight", Value::Float(w0), "AnimBlendChild")?;
    }
    write(vm, node, "TargetWeight", Value::array(tw))?;
    write(vm, node, "Children", Value::array(list))?;
    if has_prop(vm, node, "TargetChildIndex")? {
        write_int(vm, node, "TargetChildIndex", i32::try_from(ci).unwrap_or(0))?;
    }
    opt_write(vm, node, "BlendTimeToGo", Value::Float(eff))?;
    if !ended_children.is_empty()
        && let Some(owner) = opt_read(vm, component, "Owner")?.and_then(|v| object_of(&v))
    {
        for child in ended_children {
            dispatch_state_event(
                vm,
                owner,
                "OnAnimEnd",
                vec![Value::Object(Some(child)), Value::Float(0.0), Value::Float(0.0)],
            )?;
        }
    }
    Ok(())
}

/// Computes `AnimSet.GetMeshLinkupIndex(SkeletalMesh)` (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 4.2), updating
/// `LinkupCache`, `BoneUseAnimTranslation`, `ForceUseMeshTranslation`, and the VM's link-up index cache.
fn get_mesh_linkup_index(vm: &mut Vm, anim_set: ObjRef, mesh: ObjRef) -> Result<i32, VmError> {
    let mesh_key = super::pawn_meshes::handle_path(vm, mesh);
    let mut cache_list = elements(&read(vm, anim_set, "LinkupCache")?, "LinkupCache")?;
    if let Some(svc) = vm.service::<AnimSetLinkupIndexCache>() {
        if let Some(&idx) = svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("AnimSetLinkupIndexCache"))?
            .entries
            .get(&(anim_set, mesh_key.clone()))
            && usize::try_from(idx).is_ok_and(|u| u < cache_list.len())
        {
            return Ok(idx);
        }
    }
    let skel = per_bone_weights::skeleton(vm, mesh)?;
    let track_names: Vec<String> = elements(&read(vm, anim_set, "TrackBoneNames")?, "TrackBoneNames")?
        .into_iter()
        .map(|v| match v {
            Value::Name(n) => vm.space.names.text(n).into_owned(),
            _ => String::new(),
        })
        .collect();
    let bone_to_track: Vec<Value> = skel
        .bones
        .iter()
        .map(|bone| {
            let found = track_names
                .iter()
                .position(|tn| tn.eq_ignore_ascii_case(&bone.name))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1);
            Value::Int(found)
        })
        .collect();
    let mut linkup = array_struct_layout(vm, anim_set, "LinkupCache")?;
    set_field(vm, &mut linkup, "BoneToTrackTable", Value::array(bone_to_track), "AnimSetMeshLinkup")?;
    let new_idx = i32::try_from(cache_list.len()).unwrap_or(0);
    cache_list.push(linkup);
    write(vm, anim_set, "LinkupCache", Value::array(cache_list))?;

    // Resize BoneUseAnimTranslation and ForceUseMeshTranslation when out of sync with TrackBoneNames.
    let write_flag_array = |vm: &mut Vm, prop: &str, name_list_prop: &str| -> Result<(), VmError> {
        if !has_prop(vm, anim_set, prop)? {
            return Ok(());
        }
        let wanted: Vec<String> = opt_read(vm, anim_set, name_list_prop)?
            .map(|v| elements(&v, name_list_prop))
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| match v {
                Value::Name(n) if n != NameId::NONE => Some(vm.space.names.text(n).into_owned()),
                _ => None,
            })
            .collect();
        let class = class_of(vm, anim_set)?;
        let is_bool = vm.space.prop(class, prop).and_then(|p| vm.space.classes.decl(p)).is_some_and(|d| {
            matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Bool))
        });
        let flags: Vec<Value> = track_names
            .iter()
            .map(|tn| {
                let hit = wanted.iter().any(|w| w.eq_ignore_ascii_case(tn));
                if is_bool { Value::Bool(hit) } else { Value::Byte(u8::from(hit)) }
            })
            .collect();
        write(vm, anim_set, prop, Value::array(flags))
    };
    if has_prop(vm, anim_set, "BoneUseAnimTranslation")?
        && elements(&read(vm, anim_set, "BoneUseAnimTranslation")?, "BoneUseAnimTranslation")?.len() != track_names.len()
    {
        write_flag_array(vm, "BoneUseAnimTranslation", "UseTranslationBoneNames")?;
        write_flag_array(vm, "ForceUseMeshTranslation", "ForceMeshTranslationBoneNames")?;
    }

    if vm.service::<AnimSetLinkupIndexCache>().is_none() {
        let _ = vm.add_service(AnimSetLinkupIndexCache::default());
    }
    if let Some(svc) = vm.service::<AnimSetLinkupIndexCache>() {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("AnimSetLinkupIndexCache"))?
            .entries
            .insert((anim_set, mesh_key), new_idx);
    }
    Ok(new_idx)
}

/// Runs D's `AnimNodeSequence` initialisation steps (including `SEQUENCE_CHANGE`, additive override + link-up, and
/// `CAMERA` stop).
fn write_d(vm: &mut Vm, component: ObjRef, node: ObjRef, path: &str) -> Result<(), VmError> {
    let kept = read(vm, node, "AnimSeqName")?;
    if resets(vm, node)? {
        let old_seq = object_of(&read(vm, node, "AnimSeq")?);
        write(vm, node, "AnimSeqName", Value::Name(NameId::NONE))?;
        write(vm, node, "AnimSeq", Value::Object(None))?;
        write_int(vm, node, "AnimLinkupIndex", -1)?;
        // Section 2 (`SEQUENCE_CHANGE`): clear CachedBoneAtoms and notify old AnimSeq.MetaData.
        if let Some(old) = old_seq {
            if has_prop(vm, node, "CachedBoneAtoms")? {
                write(vm, node, "CachedBoneAtoms", Value::array(Vec::new()))?;
            }
            if let Some(meta_val) = opt_read(vm, old, "MetaData")? {
                let mut to_remove: Vec<ObjRef> = Vec::new();
                for m in elements(&meta_val, "MetaData")? {
                    let Some(md) = object_of(&m) else { continue };
                    if is_a(vm, class_of(vm, md)?, "Engine.AnimMetaData_SkelControl")? {
                        if !resident(vm, md)? {
                            continue;
                        }
                        for n_val in elements(&read(vm, md, "SkelControlNameList")?, "SkelControlNameList")? {
                            if let Value::Name(name) = n_val
                                && name != NameId::NONE
                                && let Some(ctrl) = find_skel_control_local(vm, component, name)?
                            {
                                to_remove.push(ctrl);
                            }
                        }
                    }
                }
                if !to_remove.is_empty() && has_prop(vm, node, "MetaDataSkelControlList")? {
                    let cur = elements(&read(vm, node, "MetaDataSkelControlList")?, "MetaDataSkelControlList")?;
                    let filtered: Vec<Value> =
                        cur.into_iter().filter(|v| object_of(v).is_none_or(|c| !to_remove.contains(&c))).collect();
                    write(vm, node, "MetaDataSkelControlList", Value::array(filtered))?;
                }
            }
        }
    }
    // Section 4 (`WillowAnimNodeSequenceAdditiveBlend`): runs unconditionally after base SetAnim.
    if path == ADDITIVE {
        let auto = truth(&read(vm, node, "bAutoGenerateAdditiveSeqName")?);
        let put = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| match v {
            Value::Int(i) => write_int(vm, o, name, i),
            v => write(vm, o, name, v),
        };
        additive_override::write_override(vm, node, auto, AUTO_NAME, &read, &put)?;
        if let Some(target) = additive_name(vm, node)?
            && let Some((seq, anim_set)) = find_additive_sequence(vm, component, node, &target)?
        {
            write(vm, node, "AddAnimSeq", Value::Object(Some(seq)))?;
            if let Some(mesh) = object_of(&read(vm, component, "SkeletalMesh")?) {
                let idx = get_mesh_linkup_index(vm, anim_set, mesh)?;
                write_int(vm, node, "AddAnimLinkupIndex", idx)?;
            }
        }
    }
    write_int(vm, node, "CachedNumDesiredBones", 0)?;
    write(vm, node, "AnimSeqName", kept)?;
    // Section 3 (`CAMERA`): stop ActiveCameraAnimInstance (refusing Matinee InterpGroupInst.Group teardown).
    if let Some(cam) = object_of(&read(vm, node, "ActiveCameraAnimInstance")?) {
        preflight_camera_stop(vm, cam, path)?;
        write(vm, cam, "bFinished", Value::Bool(true))?;
        write(vm, cam, "MoveTrack", Value::Object(None))?;
        write(vm, cam, "MoveInst", Value::Object(None))?;
        write(vm, cam, "SourceAnimNode", Value::Object(None))?;
        if path != WILLOW_SEQUENCE {
            write(vm, cam, "bAutoReleaseWhenFinished", Value::Bool(true))?;
        }
        write(vm, node, "ActiveCameraAnimInstance", Value::Object(None))?;
    }
    Ok(())
}

/// Runs C's `AnimNodeBlendList` initialisation steps (including `SetActiveChild(ActiveChildIndex, 0.0)` when weight
/// sum <= 1e-5).
fn write_c(vm: &mut Vm, component: ObjRef, node: ObjRef) -> Result<(), VmError> {
    let list = slots(vm, node)?;
    fix_target_weight(vm, node, list.len())?;
    if non_additive_sum(vm, &list)? <= 1e-5 {
        let active = int_of(&read(vm, node, "ActiveChildIndex")?);
        set_active_child_blend_list(vm, component, node, active, 0.0)?;
    }
    Ok(())
}

/// Runs `ENTRY_WEIGHTS` (`NATIVE_ANIM_NODE_INIT_GAPS.md` section 6) for H node `node`.
fn write_entry_weights(vm: &mut Vm, component: ObjRef, node: ObjRef) -> Result<(), VmError> {
    let Some(mesh) = opt_read(vm, component, "SkeletalMesh")?.and_then(|v| object_of(&v)) else {
        return Ok(());
    };
    let mut params = elements(&read(vm, node, "AnimParameters")?, "AnimParameters")?;
    let mut changed = false;
    let force_local = opt_bool(vm, node, "bForceLocalSpaceBlend")?;
    for p in params.iter_mut().skip(1) {
        let Some(def) = object_of(&field(vm, p, "CustomAnimDef", "SlotAnimParameters")?) else {
            continue;
        };
        if !truth(&read(vm, def, "BlendPerBone")?) {
            set_field(vm, p, "PerBoneWeights", Value::array(Vec::new()), "SlotAnimParameters")?;
            set_field(vm, p, "TransformReqBone", Value::array(Vec::new()), "SlotAnimParameters")?;
            changed = true;
            continue;
        }
        let skel = per_bone_weights::skeleton(vm, mesh)?;
        let mut targets: Vec<(usize, f32)> = Vec::new();
        if let Some(bbd) = opt_read(vm, def, "BoneBlendDef")?.and_then(|v| object_of(&v)) {
            for entry in elements(&read(vm, bbd, "BoneBlends")?, "BoneBlends")? {
                if let Value::Name(n) = field(vm, &entry, "StartBoneName", "FeatherBoneBlendData")?
                    && n != NameId::NONE
                    && let Some(b) = skel.bone_index(&vm.space.names.text(n))
                {
                    let w = per_bone_weights::clamp(float(&field(vm, &entry, "BlendWeight", "FeatherBoneBlendData")?));
                    targets.push((b, w));
                }
            }
        } else {
            for entry in elements(&read(vm, def, "BoneNames")?, "BoneNames")? {
                if let Value::Name(n) = entry
                    && n != NameId::NONE
                    && let Some(b) = skel.bone_index(&vm.space.names.text(n))
                {
                    targets.push((b, 1.0));
                }
            }
        }
        let w = per_bone_weights::weights(&skel, &targets);
        let mut req = if force_local { Vec::new() } else { per_bone_weights::listed(&skel, &w, true) };
        if !force_local {
            per_bone_weights::parents_pass(&skel, &mut req);
        }
        set_field(
            vm,
            p,
            "PerBoneWeights",
            Value::array(w.into_iter().map(Value::Float).collect()),
            "SlotAnimParameters",
        )?;
        set_field(
            vm,
            p,
            "TransformReqBone",
            Value::array(req.into_iter().map(Value::Byte).collect()),
            "SlotAnimParameters",
        )?;
        changed = true;
    }
    if changed {
        write(vm, node, "AnimParameters", Value::array(params))?;
    }
    Ok(())
}

/// The head of `node`'s initialisation for `component` ([`Step::Head`]): A (plus `OnInit`), B, and every
/// implementation's steps except a slot's tail ([`write_tail`]).
pub fn write_head(vm: &mut Vm, component: ObjRef, node: ObjRef, build: Option<&Build>) -> Result<(), VmError> {
    let before = Counters::read(vm);
    write_head_inner(vm, component, node, build).map_err(|e| after_counted_writes(vm, before, e))
}

fn write_head_inner(vm: &mut Vm, component: ObjRef, node: ObjRef, build: Option<&Build>) -> Result<(), VmError> {
    let (k, path) = kind(vm, node)?;
    // A.
    write(vm, node, "bRelevant", Value::Bool(false))?;
    write(vm, node, "bJustBecameRelevant", Value::Bool(false))?;
    let tag = match read(vm, component, "TickTag")? {
        Value::Int(i) => i,
        _ => 0,
    };
    write(vm, node, "NodeTickTag", Value::Int(tag))?;
    write(vm, node, "NodeTotalWeight", Value::Float(0.0))?;
    // Section 1 (`ON_INIT`): dispatch zero-arg `OnInit` right after base writes, before B and subclass steps.
    if truth(&read(vm, node, "bCallScriptEventOnInit")?) {
        dispatch_state_event(vm, node, "OnInit", vec![])?;
    }
    // B.
    if runs_b(k) {
        let mut list = slots(vm, node)?;
        let mut changed = false;
        for s in &mut list {
            if float(&field(vm, s, "AdditiveWeightScale", "AnimBlendChild")?) == 0.0 {
                set_field(vm, s, "AdditiveWeightScale", Value::Float(1.0), "AnimBlendChild")?;
                changed = true;
            }
        }
        if changed {
            write_fixup(vm, node, "Children", Value::array(list))?;
        }
    }
    match k {
        Kind::A | Kind::B | Kind::Slot | Kind::H => {}
        Kind::C => write_c(vm, component, node)?,
        Kind::D => write_d(vm, component, node, &path)?,
        Kind::E => write(vm, component, "bUpdateComposeSkeletonPasses", Value::Bool(true))?,
        Kind::F | Kind::G => {
            if k == Kind::F {
                match build {
                    Some(Build::Write(w, l)) => {
                        write(vm, node, "Child2PerBoneWeight", Value::array(w.iter().copied().map(Value::Float).collect()))?;
                        write(vm, node, "LocalToCompReqBones", Value::array(l.iter().copied().map(Value::Byte).collect()))?;
                    }
                    Some(Build::Skip) => {}
                    None => return Err(script("an F head with no planned build".into())),
                }
            }
            let mut list = slots(vm, node)?;
            if let Some(first) = list.first_mut()
                && float(&field(vm, first, "Weight", "AnimBlendChild")?) != 1.0
            {
                set_field(vm, first, "Weight", Value::Float(1.0), "AnimBlendChild")?;
                write_fixup(vm, node, "Children", Value::array(list))?;
            }
        }
        Kind::AddCameraBone => {
            if let Some(mesh) = opt_read(vm, component, "SkeletalMesh")?.and_then(|v| object_of(&v)) {
                let mut req: Vec<u8> = Vec::new();
                let skel = per_bone_weights::skeleton(vm, mesh)?;
                if let Value::Name(bn) = read(vm, node, "BoneName")?
                    && bn != NameId::NONE
                    && let Some(idx) = skel.bone_index(&vm.space.names.text(bn))
                {
                    req.push(u8::try_from(idx).unwrap_or(u8::MAX));
                    per_bone_weights::parents_pass(&skel, &mut req);
                    if has_prop(vm, node, "CachedRefBoneCompSpaceTransform")?
                        && let Some((inv_r, inv_t)) = inverse_ref_bone_comp_space(&skel, &req, idx)
                    {
                        write_bone_atom(vm, node, "CachedRefBoneCompSpaceTransform", inv_r, inv_t)?;
                    }
                }
                write(vm, node, "LocalToCompReqBones", Value::array(req.into_iter().map(Value::Byte).collect()))?;
            }
            let mut list = slots(vm, node)?;
            if let Some(first) = list.first_mut()
                && float(&field(vm, first, "Weight", "AnimBlendChild")?) != 1.0
            {
                set_field(vm, first, "Weight", Value::Float(1.0), "AnimBlendChild")?;
                write(vm, node, "Children", Value::array(list))?;
            }
        }
        Kind::SequenceBlendBase => {
            write_d(vm, component, node, &path)?;
            let mut anims = elements(&read(vm, node, "Anims")?, "Anims")?;
            let mut weight_sum = 0.0f32;
            for entry in &mut anims {
                let kept_name = field(vm, entry, "AnimName", "AnimBlendInfo")?;
                let mut info = field(vm, entry, "AnimInfo", "AnimBlendInfo")?;
                set_field(vm, &mut info, "AnimSeqName", Value::Name(NameId::NONE), "AnimInfo")?;
                set_field(vm, &mut info, "AnimSeq", Value::Object(None), "AnimInfo")?;
                set_field(vm, &mut info, "AnimLinkupIndex", Value::Int(-1), "AnimInfo")?;
                set_field(vm, entry, "AnimInfo", info, "AnimBlendInfo")?;
                set_field(vm, entry, "AnimName", kept_name, "AnimBlendInfo")?;
                weight_sum += float(&field(vm, entry, "Weight", "AnimBlendInfo")?);
            }
            if weight_sum <= 1e-5
                && let Some(first) = anims.first_mut()
            {
                set_field(vm, first, "Weight", Value::Float(1.0), "AnimBlendInfo")?;
            }
            write(vm, node, "Anims", Value::array(anims))?;
        }
        Kind::BlendByProperty => {
            write_c(vm, component, node)?;
            let mut actor = object_of(&read(vm, component, "Owner")?);
            if truth(&read(vm, node, "bUseOwnersBase")?)
                && let Some(a) = actor
            {
                actor = opt_read(vm, a, "Base")?.and_then(|v| object_of(&v));
            }
            if let Some(a) = actor {
                let prop_name = match read(vm, node, "PropertyName")? {
                    Value::Name(n) if n != NameId::NONE => Some(vm.space.names.text(n).into_owned()),
                    _ => None,
                };
                let a_class = class_of(vm, a)?;
                let has_named = prop_name.as_deref().is_some_and(|pn| vm.space.prop(a_class, pn).is_some());
                if !has_named
                    && (is_a(vm, a_class, "Engine.Pawn")? || is_a(vm, a_class, super::pawn_meshes::WILLOW_PAWN)?)
                    && let Some(w) = opt_read(vm, a, "Weapon")?.and_then(|v| object_of(&v))
                {
                    actor = Some(w);
                }
            }
            if object_of(&read(vm, node, "CachedOwner")?) != actor {
                write(vm, node, "bForceUpdate", Value::Bool(true))?;
                write(vm, node, "CachedOwner", Value::Object(actor))?;
            }
        }
        Kind::BlendMultiBone => {
            let mut list = elements(&read(vm, node, "BlendTargetList")?, "BlendTargetList")?;
            let mut src_req = elements(&read(vm, node, "SourceRequiredBones")?, "SourceRequiredBones")?;
            let mut list_changed = false;
            let mut src_changed = false;
            for entry in &mut list {
                let Value::Name(start_bone) = field(vm, entry, "InitTargetStartBone", "ChildBoneBlendInfo")? else {
                    continue;
                };
                if start_bone == NameId::NONE {
                    continue;
                }
                let increase = float(&field(vm, entry, "InitPerBoneIncrease", "ChildBoneBlendInfo")?);
                let old_bone = match field(vm, entry, "OldStartBone", "ChildBoneBlendInfo")? {
                    Value::Name(n) => n,
                    _ => NameId::NONE,
                };
                let old_inc = float(&field(vm, entry, "OldBoneIncrease", "ChildBoneBlendInfo")?);
                let tgt_req_empty =
                    elements(&field(vm, entry, "TargetRequiredBones", "ChildBoneBlendInfo")?, "TargetRequiredBones")?
                        .is_empty();
                if old_bone == start_bone && old_inc == increase && !tgt_req_empty && !src_req.is_empty() {
                    continue;
                }
                set_field(vm, entry, "OldStartBone", Value::Name(start_bone), "ChildBoneBlendInfo")?;
                set_field(vm, entry, "InitTargetStartBone", Value::Name(start_bone), "ChildBoneBlendInfo")?;
                set_field(vm, entry, "OldBoneIncrease", Value::Float(increase), "ChildBoneBlendInfo")?;
                set_field(vm, entry, "InitPerBoneIncrease", Value::Float(increase), "ChildBoneBlendInfo")?;
                list_changed = true;
                if let Some(mesh) = opt_read(vm, component, "SkeletalMesh")?.and_then(|v| object_of(&v)) {
                    let skel = per_bone_weights::skeleton(vm, mesh)?;
                    if let Some(start_idx) = skel.bone_index(&vm.space.names.text(start_bone)) {
                        let n = skel.len();
                        let mut weights = vec![0.0f32; n];
                        weights[start_idx] = increase;
                        for b in 0..n {
                            if b != start_idx {
                                let pw = skel.bones[b].parent.map(|p| weights[p]).unwrap_or(0.0);
                                weights[b] = if pw != 0.0 { (pw + increase).min(1.0) } else { 0.0 };
                            }
                        }
                        let mut tgt_req = Vec::new();
                        let mut new_src_req = Vec::new();
                        for (b, &w) in weights.iter().enumerate() {
                            let byte = Value::Byte(u8::try_from(b).unwrap_or(u8::MAX));
                            if w > 1e-5 {
                                tgt_req.push(byte);
                            } else if w <= per_bone_weights::PARTIAL {
                                new_src_req.push(byte);
                            }
                        }
                        set_field(
                            vm,
                            entry,
                            "TargetPerBoneWeight",
                            Value::array(weights.into_iter().map(Value::Float).collect()),
                            "ChildBoneBlendInfo",
                        )?;
                        set_field(vm, entry, "TargetRequiredBones", Value::array(tgt_req), "ChildBoneBlendInfo")?;
                        src_req = new_src_req;
                        src_changed = true;
                    }
                }
            }
            if list_changed {
                write(vm, node, "BlendTargetList", Value::array(list))?;
            }
            if src_changed {
                write(vm, node, "SourceRequiredBones", Value::array(src_req))?;
            }
        }
        Kind::Random => {
            write_c(vm, component, node)?;
            let n = slots(vm, node)?.len();
            let mut info = elements(&read(vm, node, "RandomInfo")?, "RandomInfo")?;
            if info.len() != n {
                let default_entry = array_struct_defaults(vm, node, "RandomInfo")?;
                info.resize(n, default_entry);
                write(vm, node, "RandomInfo", Value::array(info))?;
            }
            // Preflight verified the early-return condition holds (active child playing or still-frame).
        }
        Kind::Synch => {
            let ch = slots(vm, node)?;
            if let Some(root0) = ch.first().and_then(|s| field(vm, s, "Anim", "AnimBlendChild").ok()).and_then(|v| object_of(&v)) {
                let seqs = collect_sequences(vm, root0)?;
                let mut groups = elements(&read(vm, node, "Groups")?, "Groups")?;
                for g in &mut groups {
                    let gname = match field(vm, g, "GroupName", "SynchGroup")? {
                        Value::Name(n) => n,
                        _ => NameId::NONE,
                    };
                    let mut matched: Vec<ObjRef> = Vec::new();
                    if gname != NameId::NONE {
                        for &s in &seqs {
                            if let Some(Value::Name(sn)) = opt_read(vm, s, "SynchGroupName")?
                                && sn == gname
                            {
                                matched.push(s);
                            }
                        }
                    }
                    let mut best_w = 0.0f32;
                    let mut master: Option<ObjRef> = None;
                    for &s in &matched {
                        if opt_bool(vm, s, "bForceAlwaysSlave")? {
                            continue;
                        }
                        let w = opt_float(vm, s, "NodeTotalWeight")?;
                        if w > 0.0 && w >= best_w {
                            best_w = w;
                            master = Some(s);
                        }
                    }
                    set_field(
                        vm,
                        g,
                        "SeqNodes",
                        Value::array(matched.into_iter().map(|s| Value::Object(Some(s))).collect()),
                        "SynchGroup",
                    )?;
                    set_field(vm, g, "MasterNode", Value::Object(master), "SynchGroup")?;
                }
                write(vm, node, "Groups", Value::array(groups))?;
            }
        }
        Kind::MultiBlendPerBone => {
            let owner = opt_read(vm, component, "Owner")?.and_then(|v| object_of(&v));
            if object_of(&read(vm, node, "PawnOwner")?) != owner {
                let pawn_owner = match owner {
                    Some(o) => {
                        let c = class_of(vm, o)?;
                        if is_a(vm, c, "Engine.Pawn")? || is_a(vm, c, super::pawn_meshes::WILLOW_PAWN)? {
                            Some(o)
                        } else {
                            None
                        }
                    }
                    None => None,
                };
                write(vm, node, "PawnOwner", Value::Object(pawn_owner))?;
            }
            let n = slots(vm, node)?.len();
            let mut masks = elements(&read(vm, node, "MaskList")?, "MaskList")?;
            if masks.len() + 1 != n {
                let def = array_struct_defaults(vm, node, "MaskList")?;
                masks = vec![def; n.saturating_sub(1)];
            }
            let mesh = opt_read(vm, component, "SkeletalMesh")?.and_then(|v| object_of(&v));
            let mesh_space = byte_of(&read(vm, node, "RotationBlendType")?) == 1;
            for mask in &mut masks {
                let mut w_vals: Vec<Value> = Vec::new();
                let mut req_vals: Vec<Value> = Vec::new();
                if let Some(m) = mesh {
                    let skel = per_bone_weights::skeleton(vm, m)?;
                    let bone_count = skel.len();
                    let mut deltas = vec![0.0f32; bone_count];
                    for br in elements(&field(vm, mask, "BranchList", "PerBoneMaskInfo")?, "BranchList")? {
                        if let Value::Name(bn) = field(vm, &br, "BoneName", "BranchInfo")?
                            && bn != NameId::NONE
                            && let Some(idx) = skel.bone_index(&vm.space.names.text(bn))
                        {
                            deltas[idx] += float(&field(vm, &br, "PerBoneWeightIncrease", "BranchInfo")?);
                        }
                    }
                    let mut weights = vec![0.0f32; bone_count];
                    for b in 0..bone_count {
                        let pw = skel.bones[b].parent.map(|p| weights[p]).unwrap_or(0.0);
                        weights[b] = per_bone_weights::clamp(pw + deltas[b]);
                    }
                    if mesh_space {
                        let mut req = per_bone_weights::listed(&skel, &weights, true);
                        per_bone_weights::parents_pass(&skel, &mut req);
                        req_vals = req.into_iter().map(Value::Byte).collect();
                    }
                    w_vals = weights.into_iter().map(Value::Float).collect();
                }
                set_field(vm, mask, "PerBoneWeights", Value::array(w_vals), "PerBoneMaskInfo")?;
                set_field(vm, mask, "TransformReqBone", Value::array(req_vals), "PerBoneMaskInfo")?;
                // Resolve WeightRuleList entries via component's anim node lookup.
                let mut rules = elements(&field(vm, mask, "WeightRuleList", "PerBoneMaskInfo")?, "WeightRuleList")?;
                for rule in &mut rules {
                    for side in ["FirstNode", "SecondNode"] {
                        let mut nr = field(vm, rule, side, "WeightRule")?;
                        let found = match field(vm, &nr, "NodeName", "WeightNodeRule")? {
                            Value::Name(nn) if nn != NameId::NONE => find_anim_node_local(vm, component, nn)?,
                            _ => None,
                        };
                        let slot_found = match found {
                            Some(o) => {
                                let c = class_of(vm, o)?;
                                if is_a(vm, c, "Engine.AnimNodeSlot")? { Some(o) } else { None }
                            }
                            None => None,
                        };
                        set_field(vm, &mut nr, "CachedNode", Value::Object(found), "WeightNodeRule")?;
                        set_field(vm, &mut nr, "CachedSlotNode", Value::Object(slot_found), "WeightNodeRule")?;
                        set_field(vm, rule, side, nr, "WeightRule")?;
                    }
                }
                set_field(vm, mask, "WeightRuleList", Value::array(rules), "PerBoneMaskInfo")?;
            }
            write(vm, node, "MaskList", Value::array(masks))?;
        }
        Kind::BlendByAimState => {
            write_c(vm, component, node)?;
            let blend_time = float(&read(vm, node, "BlendTime")?);
            let aim = match object_of(&read(vm, component, "Owner")?) {
                Some(o) if is_a(vm, class_of(vm, o)?, super::pawn_meshes::WILLOW_PAWN)? => {
                    opt_bool(vm, o, "bShouldUseAimAtActor")?
                }
                _ => false,
            };
            set_active_child_blend_list(vm, component, node, i32::from(aim), blend_time)?;
            write(vm, node, "bCurrentAimAtTarget", Value::Bool(aim))?;
        }
        Kind::BlendSwitch => {
            write_c(vm, component, node)?;
            if let Value::Name(def_sw) = read(vm, node, "DefaultSwitch")?
                && def_sw != NameId::NONE
            {
                let switches = elements(&read(vm, node, "ChildSwitches")?, "ChildSwitches")?;
                let found = switches.iter().position(|v| matches!(v, Value::Name(n) if *n == def_sw));
                if let Some(idx) = found {
                    write(vm, node, "CurrentSwitch", Value::Name(def_sw))?;
                    let blend_time = float(&read(vm, node, "BlendTime")?);
                    set_active_child_blend_list(vm, component, node, i32::try_from(idx).unwrap_or(0), blend_time)?;
                }
            }
        }
        Kind::BlendTurning => {
            write_c(vm, component, node)?;
            if let Some(o) = object_of(&read(vm, component, "Owner")?)
                && let Some(rot) = opt_read(vm, o, "Rotation")?
                && let Ok(yaw) = field(vm, &rot, "Yaw", "Rotator")
            {
                write_int(vm, node, "PrevAngle", int_of(&yaw))?;
            }
        }
        Kind::Simple => {
            let additive = truth(&read(vm, node, "bAdditive")?);
            let mirror = truth(&read(vm, node, "bMirror")?);
            opt_write(vm, node, "Child2WeightTarget", Value::Float(0.0))?;
            opt_write(vm, node, "Child2Weight", Value::Float(0.0))?;
            opt_write(vm, node, "BlendTimeToGo", Value::Float(0.0))?;
            let mut list = slots(vm, node)?;
            if let Some(s0) = list.get_mut(0) {
                set_field(vm, s0, "Weight", Value::Float(1.0), "AnimBlendChild")?;
            }
            if let Some(s1) = list.get_mut(1) {
                set_field(vm, s1, "Weight", Value::Float(0.0), "AnimBlendChild")?;
            }
            if !list.is_empty() {
                write(vm, node, "Children", Value::array(list))?;
            }
            write(vm, node, "SeqNode", Value::Object(None))?;
            let mut cur = node;
            let mut seen = DetSet::new();
            while seen.insert(cur) {
                let mut ch = slots(vm, cur)?;
                let Some(last) = ch.last_mut() else { break };
                let Some(child) = object_of(&field(vm, last, "Anim", "AnimBlendChild")?) else { break };
                if !resident(vm, child)? {
                    break;
                }
                let child_class = class_of(vm, child)?;
                if is_a(vm, child_class, "Engine.AnimNodeSequence")? {
                    write(vm, node, "SeqNode", Value::Object(Some(child)))?;
                    let _ = set_field(vm, last, "bMirrorSkeleton", Value::Bool(mirror), "AnimBlendChild");
                    set_field(vm, last, "bIsAdditive", Value::Bool(additive), "AnimBlendChild")?;
                    write(vm, cur, "Children", Value::array(ch))?;
                    break;
                } else if is_a(vm, child_class, "Engine.AnimNodeBlendBase")? {
                    cur = child;
                } else {
                    break;
                }
            }
            let class = class_of(vm, node)?;
            let is_iface = vm
                .space
                .prop(class, "CachedAnimPlayer")
                .and_then(|p| vm.space.classes.decl(p))
                .is_some_and(|d| matches!(d.kind, PropKind::Interface { .. }) && d.array_dim == 1);
            let player_val = if let Some(owner) = opt_read(vm, component, "Owner")?.and_then(|v| object_of(&v))
                && owner_implements_simple_anim_player(vm, owner)?
            {
                if is_iface { Value::Interface(Some(owner)) } else { Value::Object(Some(owner)) }
            } else {
                if is_iface { Value::Interface(None) } else { Value::Object(None) }
            };
            write(vm, node, "CachedAnimPlayer", player_val)?;
        }
        Kind::StaggerBlend => {
            let mut list = slots(vm, node)?;
            if list.len() >= 3 {
                let m_def = truth(&read(vm, node, "bMirrorStaggerDef")?);
                let m_alt = truth(&read(vm, node, "bMirrorStaggerAlt")?);
                set_field(vm, &mut list[1], "bMirrorSkeleton", Value::Bool(m_def), "AnimBlendChild")?;
                set_field(vm, &mut list[2], "bMirrorSkeleton", Value::Bool(m_alt), "AnimBlendChild")?;
                write(vm, node, "Children", Value::array(list))?;
            }
        }
    }
    Ok(())
}

/// The tail of slot node `node`'s initialisation for `component` ([`Step::Tail`]): H's steps 3 to 9, after its
/// children's.
pub fn write_tail(vm: &mut Vm, component: ObjRef, node: ObjRef) -> Result<(), VmError> {
    let before = Counters::read(vm);
    write_tail_inner(vm, component, node).map_err(|e| after_counted_writes(vm, before, e))
}

fn write_tail_inner(vm: &mut Vm, component: ObjRef, node: ObjRef) -> Result<(), VmError> {
    let (k, _) = kind(vm, node)?;
    match k {
        Kind::Slot | Kind::H => {
            let n = slots(vm, node)?.len();
            fix_target_weight(vm, node, n)?;
            let mut list = slots(vm, node)?;
            let w = first_weight(vm, &list)?;
            if let Some(first) = list.first_mut() {
                set_field(vm, first, "Weight", Value::Float(w), "AnimBlendChild")?;
                write_fixup(vm, node, "Children", Value::array(list.clone()))?;
            }
            // Section 5.2 (`set_active_child`): when non-additive weights sum to <= 1e-5, call SetTargetAnim.
            if non_additive_sum(vm, &list)? <= 1e-5 {
                let target = opt_int(vm, node, "TargetChildIndex")?;
                set_target_anim_slot(vm, component, node, target, 0.0)?;
            }
            write(vm, node, "SynchNode", Value::Object(None))?;
            if k == Kind::H {
                let params = elements(&read(vm, node, "AnimParameters")?, "AnimParameters")?;
                if params.len() != n {
                    let zero = parameters_element(vm, node)?;
                    write(vm, node, "AnimParameters", Value::array(vec![zero; n]))?;
                } else {
                    // Section 6 (`ENTRY_WEIGHTS`): rebuild per-bone weights for entries >= 1 with CustomAnimDef.
                    write_entry_weights(vm, component, node)?;
                }
                if let Some(owner) = object_of(&read(vm, component, "Owner")?)
                    && owner_implements(vm, owner)?
                {
                    let class = class_of(vm, node)?;
                    let interface = vm
                        .space
                        .prop(class, "SMI")
                        .and_then(|p| vm.space.classes.decl(p))
                        .is_some_and(|d| matches!(d.kind, PropKind::Interface { .. }) && d.array_dim == 1);
                    let v = if interface { Value::Interface(Some(owner)) } else { Value::Object(Some(owner)) };
                    write(vm, node, "SMI", v)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

// Tested with the copy's fixture (anim_tree_copy_tests.rs, "The per-node initialisation").
