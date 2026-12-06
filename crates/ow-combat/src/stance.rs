//! Owner: lane IMPL-MAYA9-NATIVES (decision 2026-11-26-39), extended by lane
//! IMPL-AI-DEFAULT-STANCE-AND-SHADOW-CASTING (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, decision `2026-12-04-19`) and
//! lane IMPL-STANCE-AND-DEATH-TOSS-GAPS (`NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2, decision `2026-12-05-94`).
//! `WillowPawn.SetDefaultStance()`, `WillowPlayerPawn.SetDefaultStance()`, and `WillowAIPawn.SetDefaultStance()` in
//! `ParityMode::Off`. AI-assisted (Claude Code; Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_MAYA9_AND_AFTER.md` section 3.1 (#776),
//! `docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 5 (#841),
//! `docs/verification/NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` section 2 (decision `2026-12-05-90`), and hub rulings; this
//! lane did not read the executable. **Every rule is UNVERIFIED in the running game.** Reference binds nothing (the
//! stub policy answers).
//!
//! **`WillowPawn`'s body**, dispatched on the receiver (the hub's ruling on review of #781): a `WillowPlayerPawn` gets
//! the player body's rule below, a `WillowAIPawn` (including `WillowAICranePawn` and `DeployableTurretActor`) gets the
//! AI body's rule below, any other pawn nothing.
//!
//! **`WillowAIPawn`'s body** (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2.3;
//! `UNVERIFIED`):
//! 1. the stance source: `BodyClass`, then `AnimationParentBody` while `bUseParentStances` is set (cycle/depth guarded);
//!    no `BodyClass` is a no-op;
//! 2. the 5-way AI pick (`bIsCharging`, `bInjured`, and `bIsPatrolling` sit past a `MapProperty` and are `UNVERIFIED (fitted)`):
//!    `bIsCrouched` -> `CrouchStance`; else `bIsCharging` -> `SprintStance`; else `bInjured != 0` -> `InjuredStance`;
//!    else `bIsPatrolling` -> `PatrolStance`; else `RunStance`;
//! 3. `WillowAIPawn`'s `SetStance` early-exit gates (§5.2): when `Mesh` or the picked stance is None, `Role` is not
//!    `ROLE_Authority`, `CurrentStance == stance`, or a non-override stance is blocked by `OverrideStance`,
//!    `WillowPawn::SetStance` returns false and `WillowAIPawn::SetStance` exits immediately with zero writes;
//! 4. otherwise, runs the full base `WillowPawn.SetStance` transition (including the ST2 rotation step) followed by the
//!    four ordered post-base AI hooks (§2.3):
//!    - Hook 1 (movement-dodge timer): exact no-op (0 RNG draws) when `!CurrentStance.bAllowMovementDodges` or
//!      parent-walked `BodyClass.MovementDodgeTime` fails `Min > 0 && Max > 0 && Min <= Max`; `NotPorted` only when a
//!      valid range would arm `Actor.SetTimer(..., 'DoMovementDodge')`;
//!    - Hook 2 (`MyWillowMind.SetFacingPolicy(1, None, (0,0,0))`): writes `MyWillowMind.FacingPolicy = 1` when
//!      `MyWillowMind != None` (exact no-op when `None`);
//!    - Hook 3 (`SMComponent.IsPlayingClass(SpecialMove_Turn)` -> `StopAny()`): exact no-op when `SMComponent == None`
//!      or `CurrentSMData.SMD` is None / not `WillowGame.SpecialMove_Turn`; `NotPorted` only when an active
//!      `SpecialMove_Turn` needs `StopAny()`;
//!    - Hook 4 (`GetNavigationHandle()` refresh): exact no-op on standalone/server when `Controller == None` or
//!      `Controller.NavigationHandle == None`; `NotPorted` only when `WorldInfo.NetMode == 3` (`NM_Client`) or
//!      `Controller.NavigationHandle != None`.
//!
//! **`WillowPlayerPawn`'s** (the note's section 3.1 + `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2.2):
//! 1. the stance source: `BodyClass`, then `AnimationParentBody` while the source has `bUseParentStances` and a parent.
//!    No `BodyClass`: nothing;
//! 2. the pick: `bIsInjured` the `InjuredStance`; else `bIsCrouched` the `CrouchStance`; else `bIsSprinting` not 0 the
//!    `SprintStance`; else the `RunStance`;
//! 3. the set-stance: nothing when `Mesh` or the stance is None, `Role` is not `ROLE_Authority` or the stance is the
//!    `CurrentStance` already. One of the source's five stances (by identity) is not an override; any other is. With
//!    an override held (`OverrideStance` set), one of the five does nothing. The aim test before the change:
//!    `Physics` not `PHYS_Ladder`, `AimOffset` set, and `CurrentStance` None or with `bCanUseAimOffsets`. Then: an
//!    override is held (`OverrideStance` := it); with a current stance, its provider's `OnExitStance`; `bNetDirty`
//!    set, `CurrentStance` := the stance, its provider's `OnEnterStance`; `bCanCrouch` := the pawn archetype's (the
//!    heap's archetype, else the class default) for one of the five, false for an override; the rotation branch (a
//!    `Controller`, the aim test passing before and failing now): copies `Pawn.Rotation` into `Pawn.DesiredRotation`
//!    and sets `Controller.Rotation = Pawn.Rotation` (+ `Controller.bNetDirty = true` when declared and changed) for
//!    non-colliding unattached controllers, refusing colliding or attached controllers with [`ROTATION`] (`NotPorted`);
//!    the aim-offset refresh (the stance's `AimOffsetName`, else the source's `AimOffsetNodeName`; when `AimOffset` is
//!    None or its `NodeName` differs, `Mesh`'s node of that name, kept as a `WillowGame.WillowAnimNodeAimOffset`, else
//!    None); the left-hand IK step (`LeftHandIK` set: wanted is the current stance None or with `bAllowLeftHandIK`, and
//!    `LeftHandIKHolds` empty; active is `StrengthTarget` above 0.5; when they differ, `SetSkelControlActive(wanted)`).
//!
//! **The events** go through the kernel's event rule on the pawn's consumer handle: a kernel-owned handle fires the
//! event on the stance's provider when the consumer registered it, and **nothing when it did not** (the hub's ruling,
//! UNVERIFIED by fit: no consumer to dispatch to); a handle no one owns, nothing; a crate-owned one is [`CRATE_OWNED`]
//! (`NotPorted`). Each event's route (the handle's owner, the provider's path) is worked out in the preflight, so the
//! crate-owned refusal and an undeclared `ConsumerHandle` come before any write (review of #781, item 1). **UNVERIFIED
//! order:** the enter event's route is fixed before `OnExitStance` runs, so a behavior the exit event runs that changes
//! the handle's owner or the new stance's provider is not seen by the enter event (review r2 of #781, item 3).
//!
//! **`SetSkelControlActive(bool)`** (stock engine): `StrengthTarget` := 1 or 0; `BlendTimeToGo` := |`StrengthTarget`
//! − `ControlStrength`| × `BlendInTime` (activating) or `BlendOutTime`; not above 0: `BlendTimeToGo` := 0 and
//! `ControlStrength` := `StrengthTarget`; then the same on `NextControl` while the control just set has
//! `bPropagateSetActive`.
//!
//! **The preflight** reads only: the pawn's, the sources', the stances' and the controls' declarations (else
//! `VmError::Script`), every object read resident (else [`NOT_LOADED`], `NotPorted`), the rotation branch, the node
//! lookup, the controls' plan, and (for AI pawns) Hooks 1–4, all before the first write. A refusal from a behavior an
//! event runs comes after writes and carries the "stopped after partial writes" prefix. **Fitted, UNVERIFIED:** the two
//! stance fields are named by their use.

use std::collections::BTreeSet;
use std::rc::Rc;

use ow_core::{DetMap, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The record of the player stance rule.
pub const RECORD: &str = "docs/verification/NATIVE_MAYA9_AND_AFTER.md (section 3.1)";
/// The record of the `WillowAIPawn` stance rule (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, decision `2026-12-04-19`).
pub const RECORD_STAGE15: &str = "docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md (section 5)";
/// The gap-closure record (`NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2, decision `2026-12-05-90`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md (section 2)";
/// The natives bound here.
pub const PAWN_SET_DEFAULT_STANCE: &str = "WillowGame.WillowPawn.SetDefaultStance";
pub const PLAYER_SET_DEFAULT_STANCE: &str = "WillowGame.WillowPlayerPawn.SetDefaultStance";
pub const AI_SET_DEFAULT_STANCE: &str = "WillowGame.WillowAIPawn.SetDefaultStance";
pub const ROTATION: &str = "WillowPlayerPawn.SetDefaultStance: the controller's rotation set";
pub const NOT_LOADED: &str = "WillowPlayerPawn.SetDefaultStance: an object the store has not loaded (a load is a write)";
/// Refusal prefix when an unwired `WillowAIPawn::SetStance` post-base AI hook fires
/// (`NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2.3; `UNVERIFIED`).
pub const AI_STANCE_POST_BASE_HOOKS: &str =
    "WillowAIPawn.SetDefaultStance: WillowAIPawn::SetStance post-base AI hooks";
pub const CRATE_OWNED: &str = "WillowPlayerPawn.SetDefaultStance: a stance event on a consumer another crate owns";
/// The stance events.
pub const ENTER: &str = "OnEnterStance";
pub const EXIT: &str = "OnExitStance";
const WHAT: &str = "WillowPlayerPawn.SetDefaultStance";
const WHAT_AI: &str = "WillowAIPawn.SetDefaultStance";
const FIVE: [&str; 5] = ["RunStance", "PatrolStance", "SprintStance", "InjuredStance", "CrouchStance"];
const MAX_BODY_PARENT_DEPTH: usize = 64;

fn bad(message: impl Into<String>) -> VmError {
    VmError::Script { function: WHAT.to_string(), message: message.into() }
}

fn bad_ai(message: impl Into<String>) -> VmError {
    VmError::Script { function: WHAT_AI.to_string(), message: message.into() }
}

fn not_loaded() -> VmError {
    NotYet::not_ported(NOT_LOADED, RECORD).into()
}

/// `o`'s scalar (`array_dim == 1`) `name` with its declared kind, else a script error naming it.
/// Refuses skipped-on-decode properties (direct, nested-struct, or inherited CDO/archetype via
/// `DefStore::is_skipped_or_inherited`) with `NotYet { NotRead }`.
fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", class_path(vm, o))))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD_GAPS,
        )
        .into());
    }
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(format!("{name} is not declared as a scalar (array_dim={})", decl.array_dim)));
    }
    Ok((vm.space.read(o, PropAddr::scalar(p))?.clone(), decl.kind.clone()))
}

fn byte(vm: &Vm, o: ObjRef, name: &str) -> Result<u8, VmError> {
    match read(vm, o, name)? {
        (Value::Byte(b), PropKind::Byte { .. }) => Ok(b),
        _ => Err(bad(format!("{name} is not declared as a byte"))),
    }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space.heap.get(o).ok().and_then(|x| vm.space.classes.get_layout(x.class)).map_or_else(String::new, |l| l.path().to_string())
}

fn object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, name)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(format!("{name} is not declared as an object"))),
    }
}

fn boolean(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match read(vm, o, name)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(bad(format!("{name} is not declared as a bool"))),
    }
}

fn float(vm: &Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    match read(vm, o, name)? {
        (Value::Float(f), PropKind::Float) => Ok(f),
        _ => Err(bad(format!("{name} is not declared as a float"))),
    }
}

fn name(vm: &Vm, o: ObjRef, field: &str) -> Result<ow_object::ids::NameId, VmError> {
    match read(vm, o, field)? {
        (Value::Name(n), PropKind::Name) => Ok(n),
        _ => Err(bad(format!("{field} is not declared as a name"))),
    }
}

/// Whether the byte `field` of `o` holds its enum's value `wanted` (by its place in the declared enum).
fn is_enum_value(vm: &Vm, o: ObjRef, field: &str, wanted: &str) -> Result<bool, VmError> {
    let (v, kind) = read(vm, o, field)?;
    let PropKind::Byte { enum_: Some(e) } = kind else {
        return Err(bad(format!("{field} is not declared as a byte of an enum")));
    };
    let at = vm
        .space
        .classes
        .enum_layout(e)
        .and_then(|l| l.values().iter().position(|n| vm.space.names.text(*n).eq_ignore_ascii_case(wanted)));
    match (v, at) {
        (Value::Byte(b), Some(at)) => Ok(usize::from(b) == at),
        (Value::Byte(_), None) => Err(bad(format!("{field}'s enum has no {wanted}"))),
        _ => Err(bad(format!("{field} does not hold a byte"))),
    }
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(not_loaded());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Err(not_loaded());
        };
        if l.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(not_loaded());
        }
        cursor = l.super_class();
    }
    Ok(false)
}

/// One control write of `SetSkelControlActive`'s plan.
struct ControlWrite {
    control: ObjRef,
    strength_target: f32,
    blend_time: f32,
    strength: Option<f32>,
}

/// `SetSkelControlActive(active)` on `control` and its propagation, planned (reads only).
fn plan_skel_control_active(vm: &Vm, control: ObjRef, active: bool) -> Result<Vec<ControlWrite>, VmError> {
    let mut out = Vec::new();
    let mut cursor = Some(control);
    let mut seen = Vec::new();
    while let Some(c) = cursor {
        if seen.contains(&c) || seen.len() > 256 {
            break;
        }
        seen.push(c);
        resident(vm, c)?;
        let target = if active { 1.0f32 } else { 0.0 };
        let strength = float(vm, c, "ControlStrength")?;
        let blend = if active { float(vm, c, "BlendInTime")? } else { float(vm, c, "BlendOutTime")? };
        let time = (target - strength).abs() * blend;
        let settled = !(time > 0.0);
        out.push(ControlWrite {
            control: c,
            strength_target: target,
            blend_time: if settled { 0.0 } else { time },
            strength: settled.then_some(target),
        });
        let propagate = boolean(vm, c, "bPropagateSetActive")?;
        let next = object(vm, c, "NextControl")?;
        cursor = if propagate { next } else { None };
    }
    Ok(out)
}

/// The aim test (module documentation) with `current` as the current stance.
fn aim_test(vm: &Vm, pawn: ObjRef, current: Option<ObjRef>, aim_offset: Option<ObjRef>) -> Result<bool, VmError> {
    if is_enum_value(vm, pawn, "Physics", "PHYS_Ladder")? || aim_offset.is_none() {
        return Ok(false);
    }
    match current {
        None => Ok(true),
        Some(s) => boolean(vm, s, "bCanUseAimOffsets"),
    }
}

/// Where one stance event goes, worked out in the preflight (review of #781, item 1): the kernel process `pid` and
/// the provider's stock path, or nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    pid: i32,
    path: String,
}

/// Reads a scalar rotator (`Pitch`, `Yaw`, `Roll` scalar ints) from `o.field`, returning the three components and
/// its declared struct id.
fn read_rotator(vm: &Vm, o: ObjRef, field: &str) -> Result<([i32; 3], StructId), VmError> {
    let (v, kind) = read(vm, o, field)?;
    let PropKind::Struct(ty) = kind else {
        return Err(bad(format!("{field} is not declared as a rotator struct")));
    };
    let s = v.as_struct().ok_or_else(|| bad(format!("{field} holds {}, not a struct", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(format!("{field} struct layout missing")))?;
    let mut out = [0i32; 3];
    for (slot, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let id = vm.space.names.find(axis).ok_or_else(|| bad(format!("{field} missing field {axis}")))?;
        let (idx, decl) = layout.field(id).ok_or_else(|| bad(format!("{field} missing field {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Int) {
            return Err(bad(format!("{field}.{axis} is not declared as a scalar int")));
        }
        let i = usize::try_from(idx).map_err(|_| bad(format!("{field}.{axis} bad index")))?;
        match s.fields.get(i) {
            Some(Value::Int(n)) => out[slot] = *n,
            other => return Err(bad(format!("{field}.{axis} holds {other:?}, not an int"))),
        }
    }
    Ok((out, ty))
}

/// Builds a `StructValue` for `o.field` with `[Pitch, Yaw, Roll]` set to `rot`, validating `o.field` is a scalar
/// rotator struct and returning its previous `[Pitch, Yaw, Roll]` too.
fn build_rotator_for(vm: &Vm, o: ObjRef, field: &str, rot: [i32; 3]) -> Result<([i32; 3], Value), VmError> {
    let (prev, ty) = read_rotator(vm, o, field)?;
    let mut val = vm
        .space
        .classes
        .struct_defaults(ty)
        .map_err(|e| bad(format!("{field} defaults: {e}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(format!("{field} struct layout missing")))?;
    let mut indices = [0usize; 3];
    for (slot, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let id = vm.space.names.find(axis).ok_or_else(|| bad(format!("{field} missing field {axis}")))?;
        let (idx, _) = layout.field(id).ok_or_else(|| bad(format!("{field} missing field {axis}")))?;
        indices[slot] = usize::try_from(idx).map_err(|_| bad(format!("{field}.{axis} bad index")))?;
    }
    let sv = val.struct_mut().ok_or_else(|| bad(format!("{field} default is not a struct")))?;
    for slot in 0..3 {
        let entry = sv.fields.get_mut(indices[slot]).ok_or_else(|| bad(format!("{field} index out of range")))?;
        *entry = Value::Int(rot[slot]);
    }
    Ok((prev, Value::Struct(Rc::new(StructValue { ty: sv.ty, fields: sv.fields.clone() }))))
}

/// Reads a scalar `AIRange` struct (`Min`, `Max` scalar floats) from `o.field`.
fn read_ai_range(vm: &Vm, o: ObjRef, field: &str) -> Result<(f32, f32), VmError> {
    let (v, kind) = read(vm, o, field)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad_ai(format!("{field} is not declared as a struct")));
    }
    let s = v.as_struct().ok_or_else(|| bad_ai(format!("{field} holds {}, not a struct", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad_ai(format!("{field} struct layout missing")))?;
    let mut out = [0.0f32; 2];
    for (slot, member) in ["Min", "Max"].iter().enumerate() {
        let id = vm.space.names.find(member).ok_or_else(|| bad_ai(format!("{field} missing field {member}")))?;
        let (idx, decl) = layout.field(id).ok_or_else(|| bad_ai(format!("{field} missing field {member}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(bad_ai(format!("{field}.{member} is not declared as a scalar float")));
        }
        let i = usize::try_from(idx).map_err(|_| bad_ai(format!("{field}.{member} bad index")))?;
        match s.fields.get(i) {
            Some(Value::Float(f)) if f.is_finite() => out[slot] = *f,
            Some(Value::Float(f)) => return Err(bad_ai(format!("{field}.{member} is not finite ({f})"))),
            other => return Err(bad_ai(format!("{field}.{member} holds {other:?}, not a float"))),
        }
    }
    Ok((out[0], out[1]))
}

/// Optional scalar bool property on `o`: returns `Ok(None)` when `o`'s class does not declare `field`, else validates
/// scalar `Bool` and returns `Ok(Some(b))`.
fn optional_bool(vm: &Vm, o: ObjRef, field: &str) -> Result<Option<bool>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, field).is_none() {
        return Ok(None);
    }
    boolean(vm, o, field).map(Some)
}

/// Optional scalar array non-emptiness check on `o`: returns `Ok(false)` when `o`'s class does not declare `field`.
fn optional_array_non_empty(vm: &Vm, o: ObjRef, field: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, field).is_none() {
        return Ok(false);
    }
    match read(vm, o, field)? {
        (v, PropKind::Array(_)) => Ok(v.elements().is_some_and(|e| !e.is_empty())),
        _ => Err(bad(format!("{field} is not declared as an array"))),
    }
}

/// Planned ST2 rotation writes (`Pawn.DesiredRotation = Pawn.Rotation` and `Controller.SetRotation(Pawn.Rotation)`).
struct RotationWrite {
    desired_rot: Value,
    controller: ObjRef,
    controller_rot: Value,
    controller_dirty: bool,
}

/// The plan of a set-stance that changes something.
struct Plan {
    stance: ObjRef,
    is_override: bool,
    /// `OnExitStance` on the current stance's provider, and `OnEnterStance` on the new one's.
    exit: Option<Route>,
    enter: Option<Route>,
    can_crouch: bool,
    rotation: Option<RotationWrite>,
    aim_offset: Option<Option<ObjRef>>,
    controls: Vec<ControlWrite>,
    /// Hook 2 (`WillowAIPawn::SetStance`): `MyWillowMind` whose `FacingPolicy` resets to `1`.
    ai_facing_mind: Option<ObjRef>,
}

/// Resolves `BodyClass` via `bUseParentStances` / `AnimationParentBody` (strictly load-free, cycle- and depth-guarded).
fn resolve_stance_source(vm: &Vm, pawn: ObjRef, check_aim_node_name: bool) -> Result<Option<ObjRef>, VmError> {
    let Some(body) = object(vm, pawn, "BodyClass")? else {
        return Ok(None);
    };
    resident(vm, body)?;
    let mut source = body;
    let mut seen = BTreeSet::new();
    seen.insert(source);
    let mut resolved = false;
    for _ in 0..MAX_BODY_PARENT_DEPTH {
        for f in FIVE.iter().chain(["AnimationParentBody"].iter()) {
            object(vm, source, f)?;
        }
        if check_aim_node_name {
            name(vm, source, "AimOffsetNodeName")?;
        }
        if !boolean(vm, source, "bUseParentStances")? {
            resolved = true;
            break;
        }
        let Some(parent) = object(vm, source, "AnimationParentBody")? else {
            resolved = true;
            break;
        };
        resident(vm, parent)?;
        if !seen.insert(parent) {
            return Err(bad("BodyClass AnimationParentBody cycle"));
        }
        source = parent;
    }
    if !resolved {
        return Err(bad("BodyClass AnimationParentBody chain exceeds depth limit"));
    }
    Ok(Some(source))
}

/// The preflight (module documentation): `None` for nothing to do. Reads only.
fn plan(vm: &Vm, pawn: ObjRef) -> Result<Option<Plan>, VmError> {
    resident(vm, pawn)?;
    // The pawn's declarations.
    for f in ["bIsInjured", "bIsCrouched", "bNetDirty", "bCanCrouch"] {
        boolean(vm, pawn, f)?;
    }
    for f in ["BodyClass", "Mesh", "AimOffset", "LeftHandIK", "Controller", "CurrentStance", "OverrideStance"] {
        object(vm, pawn, f)?;
    }
    let sprinting = match read(vm, pawn, "bIsSprinting")? {
        (Value::Int(i), PropKind::Int | PropKind::IntAttribute) => i,
        (other, _) => return Err(bad(format!("bIsSprinting holds {}, not an int", other.kind_name()))),
    };
    if !matches!(read(vm, pawn, "LeftHandIKHolds")?, (_, PropKind::Array(_))) {
        return Err(bad("LeftHandIKHolds is not declared as an array"));
    }
    // 1. The source.
    let Some(source) = resolve_stance_source(vm, pawn, true)? else {
        return Ok(None);
    };
    // 2. The pick.
    let field = if boolean(vm, pawn, "bIsInjured")? {
        "InjuredStance"
    } else if boolean(vm, pawn, "bIsCrouched")? {
        "CrouchStance"
    } else if sprinting != 0 {
        "SprintStance"
    } else {
        "RunStance"
    };
    let stance = object(vm, source, field)?;
    plan_set(vm, pawn, source, stance)
}

/// The set-stance's plan (the pawn's virtual, module documentation step 3) for `stance` from `source`. Reads only.
fn plan_set(vm: &Vm, pawn: ObjRef, source: ObjRef, stance: Option<ObjRef>) -> Result<Option<Plan>, VmError> {
    for f in ["bNetDirty", "bCanCrouch"] {
        boolean(vm, pawn, f)?;
    }
    let holds_empty = match read(vm, pawn, "LeftHandIKHolds")? {
        (v, PropKind::Array(_)) => v.elements().is_none_or(|e| e.is_empty()),
        _ => return Err(bad("LeftHandIKHolds is not declared as an array")),
    };
    // 3. The set-stance's first test.
    let mesh = object(vm, pawn, "Mesh")?;
    let current = object(vm, pawn, "CurrentStance")?;
    let (Some(mesh), Some(stance)) = (mesh, stance) else {
        return Ok(None);
    };
    if !is_enum_value(vm, pawn, "Role", "ROLE_Authority")? || Some(stance) == current {
        return Ok(None);
    }
    resident(vm, stance)?;
    if let Some(c) = current {
        resident(vm, c)?;
        for f in ["bCanUseAimOffsets", "bAllowLeftHandIK"] {
            boolean(vm, c, f)?;
        }
        object(vm, c, "BehaviorProviderDefinition")?;
    }
    for f in ["bCanUseAimOffsets", "bAllowLeftHandIK"] {
        boolean(vm, stance, f)?;
    }
    name(vm, stance, "AimOffsetName")?;
    object(vm, stance, "BehaviorProviderDefinition")?;
    let mut five = Vec::new();
    for f in FIVE {
        if let Some(s) = object(vm, source, f)? {
            five.push(s);
        }
    }
    let is_override = !five.contains(&stance);
    if !is_override && object(vm, pawn, "OverrideStance")?.is_some() {
        return Ok(None);
    }
    let aim_offset = object(vm, pawn, "AimOffset")?;
    let before = aim_test(vm, pawn, current, aim_offset)?;
    // bCanCrouch: the archetype's for one of the five.
    let can_crouch = if is_override {
        false
    } else {
        let archetype = match vm.space.heap.get(pawn)?.archetype {
            Some(a) => a,
            None => {
                let class = vm.space.heap.get(pawn)?.class;
                vm.space
                    .heap
                    .handles()
                    .into_iter()
                    .find(|&o| {
                        vm.space.heap.get(o).is_ok_and(|x| {
                            x.class == class && matches!(x.origin, ow_object::heap::Origin::Default { .. })
                        })
                    })
                    .ok_or_else(not_loaded)?
            }
        };
        resident(vm, archetype)?;
        boolean(vm, archetype, "bCanCrouch")?
    };
    // 9. The rotation branch (ST2, NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md §2.2):
    //    `Pawn.DesiredRotation = Pawn.Rotation` and `Controller.SetRotation(Pawn.Rotation)` for non-colliding,
    //    unattached controllers; colliding or attached controller sweep stops write-free with `NotPorted`.
    let after = aim_test(vm, pawn, Some(stance), aim_offset)?;
    let rotation = if let Some(ctrl) = object(vm, pawn, "Controller")?
        && before
        && !after
    {
        resident(vm, ctrl)?;
        let (pawn_rot, _) = read_rotator(vm, pawn, "Rotation")?;
        let (_, desired_rot) = build_rotator_for(vm, pawn, "DesiredRotation", pawn_rot)?;
        let (prev_ctrl_rot, controller_rot) = build_rotator_for(vm, ctrl, "Rotation", pawn_rot)?;
        if optional_bool(vm, ctrl, "bCollideActors")?.unwrap_or(false)
            || optional_array_non_empty(vm, ctrl, "Attached")?
        {
            return Err(NotYet::not_ported(ROTATION, RECORD_GAPS).into());
        }
        let has_net_dirty = optional_bool(vm, ctrl, "bNetDirty")?.is_some();
        Some(RotationWrite {
            desired_rot,
            controller: ctrl,
            controller_rot,
            controller_dirty: has_net_dirty && prev_ctrl_rot != pawn_rot,
        })
    } else {
        None
    };
    // 10. The aim-offset refresh.
    let wanted = match name(vm, stance, "AimOffsetName")? {
        n if n == ow_object::ids::NameId::NONE => name(vm, source, "AimOffsetNodeName")?,
        n => n,
    };
    let current_name = match aim_offset {
        Some(a) => {
            resident(vm, a)?;
            Some(name(vm, a, "NodeName")?)
        }
        None => None,
    };
    let aim = if current_name != Some(wanted) {
        resident(vm, mesh)?;
        let found = ow_world::world::tree_lookup::find_anim_node(vm, mesh, wanted)?;
        let kept = match found {
            Some(n) if is_a(vm, n, "WillowGame.WillowAnimNodeAimOffset")? => Some(n),
            _ => None,
        };
        Some(kept)
    } else {
        None
    };
    // 11. The left-hand IK step, with the current stance then the new one.
    let mut controls = Vec::new();
    if let Some(ik) = object(vm, pawn, "LeftHandIK")? {
        resident(vm, ik)?;
        let wanted = boolean(vm, stance, "bAllowLeftHandIK")? && holds_empty;
        let active = float(vm, ik, "StrengthTarget")? > 0.5;
        if wanted != active {
            controls = plan_skel_control_active(vm, ik, wanted)?;
        }
    }
    // The events' routes, last of the preflight: a crate-owned consumer refuses here, before any write.
    let exit = match current {
        Some(c) => route(vm, pawn, c)?,
        None => None,
    };
    let enter = route(vm, pawn, stance)?;
    Ok(Some(Plan {
        stance,
        is_override,
        exit,
        enter,
        can_crouch,
        rotation,
        aim_offset: aim,
        controls,
        ai_facing_mind: None,
    }))
}

/// Where a stance event on `stance`'s provider goes through the pawn's consumer (module documentation), read only:
/// no provider, a handle no one owns or a released one, nowhere; a kernel process, its provider path (a provider it
/// never registered then answers nothing, the hub's ruling); a crate-owned handle, [`CRATE_OWNED`] (`NotPorted`).
fn route(vm: &Vm, pawn: ObjRef, stance: ObjRef) -> Result<Option<Route>, VmError> {
    let Some(provider) = object(vm, stance, "BehaviorProviderDefinition")? else {
        return Ok(None);
    };
    let (handle, _) = read(vm, pawn, "ConsumerHandle")?;
    let Some(pid) = ow_behavior::kernel::natives::consumer_pid(vm, &handle) else {
        return Ok(None);
    };
    match ow_behavior::kernel::natives::owner_of(vm, pid)? {
        Some(ow_behavior::kernel::natives::Owner::Kernel) => {
            let path = ow_behavior::provider::stock_path(vm, provider).map_err(|e| bad(e.to_string()))?;
            Ok(Some(Route { pid, path }))
        }
        Some(ow_behavior::kernel::natives::Owner::Crate(_)) => Err(NotYet::not_ported(CRATE_OWNED, RECORD).into()),
        _ => Ok(None),
    }
}

fn write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("no {name}")))?;
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// `event` along a planned route (module documentation): the provider's `fire_event` on the kernel process, nothing
/// when the process never registered it. Its refusals are the kernel's or a behavior's.
fn fire(vm: &mut Vm, route: &Option<Route>, event: &str) -> Result<(), VmError> {
    let Some(Route { pid, path }) = route else { return Ok(()) };
    #[cfg(test)]
    tests::FIRED.with(|f| f.borrow_mut().push((event.to_string(), path.clone())));
    let fired = ow_behavior::kernel::natives::with_provider(vm, *pid, path, |vm, p| {
        p.fire_event(vm, event, &DetMap::new(), -1, &[])
    })?;
    match fired {
        Some(r) => r.map_err(|e| match e {
            ow_behavior::provider::BehaviorError::Vm(v) => v,
            other => bad(other.to_string()),
        }),
        None => Ok(()),
    }
}

/// The marks of #518's counters plus class-code loads.
fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

/// `WillowPlayerPawn.SetDefaultStance()` (module documentation).
pub fn set_default_stance(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad("called without a pawn"))?;
    let Some(plan) = plan(c.vm, pawn)? else {
        return Ok(Value::None);
    };
    apply(c.vm, pawn, plan)?;
    Ok(Value::None)
}

/// The set-stance on `stance` from `source` directly (the tests' way to reach an override, which the pick never
/// selects).
#[cfg(test)]
fn set_stance(vm: &mut Vm, pawn: ObjRef, source: ObjRef, stance: ObjRef) -> Result<(), VmError> {
    match plan_set(vm, pawn, source, Some(stance))? {
        Some(plan) => apply(vm, pawn, plan),
        None => Ok(()),
    }
}

/// The plan's writes and events, in order. Every refusal of the native's own comes in the plan; one from the kernel or
/// a behavior an event runs comes here, after writes, and carries the partial-writes prefix.
fn apply(vm: &mut Vm, pawn: ObjRef, plan: Plan) -> Result<(), VmError> {
    let before = marks(vm);
    let result = (|| -> Result<(), VmError> {
        if plan.is_override {
            write(vm, pawn, "OverrideStance", Value::Object(Some(plan.stance)))?;
        }
        fire(vm, &plan.exit, EXIT)?;
        write(vm, pawn, "bNetDirty", Value::Bool(true))?;
        write(vm, pawn, "CurrentStance", Value::Object(Some(plan.stance)))?;
        fire(vm, &plan.enter, ENTER)?;
        write(vm, pawn, "bCanCrouch", Value::Bool(plan.can_crouch))?;
        if let Some(rot) = plan.rotation {
            write(vm, pawn, "DesiredRotation", rot.desired_rot)?;
            write(vm, rot.controller, "Rotation", rot.controller_rot)?;
            if rot.controller_dirty {
                write(vm, rot.controller, "bNetDirty", Value::Bool(true))?;
            }
        }
        if let Some(aim) = plan.aim_offset {
            write(vm, pawn, "AimOffset", Value::Object(aim))?;
        }
        for w in &plan.controls {
            write(vm, w.control, "StrengthTarget", Value::Float(w.strength_target))?;
            write(vm, w.control, "BlendTimeToGo", Value::Float(w.blend_time))?;
            if let Some(s) = w.strength {
                write(vm, w.control, "ControlStrength", Value::Float(s))?;
            }
        }
        if let Some(mind) = plan.ai_facing_mind {
            write(vm, mind, "FacingPolicy", Value::Byte(1))?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(()),
        Err(VmError::NotYet(n)) if marks(vm) != before => Err(n.after_partial_writes().into()),
        Err(e) => Err(e),
    }
}

/// Write-free preflight of the four ordered post-base AI hooks in `WillowAIPawn::SetStance`
/// (`NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2.3; `UNVERIFIED` in the running game).
/// Returns the optional `MyWillowMind` whose `FacingPolicy` Hook 2 resets to `1`.
fn plan_ai_hooks(vm: &Vm, pawn: ObjRef, body_class: ObjRef, new_stance: ObjRef) -> Result<Option<ObjRef>, VmError> {
    // Hook 1: Movement-dodge timer arming (`CanMovementDodge` + `MovementDodgeTime`).
    if boolean(vm, new_stance, "bAllowMovementDodges")? {
        let mut dodge_body = body_class;
        let mut seen = BTreeSet::new();
        seen.insert(dodge_body);
        let mut resolved = false;
        for _ in 0..MAX_BODY_PARENT_DEPTH {
            resident(vm, dodge_body)?;
            if !boolean(vm, dodge_body, "bDodgeUseParent")? {
                resolved = true;
                break;
            }
            let Some(parent) = object(vm, dodge_body, "AnimationParentBody")? else {
                resolved = true;
                break;
            };
            resident(vm, parent)?;
            if !seen.insert(parent) {
                return Err(bad_ai("BodyClass AnimationParentBody cycle in dodge parent walk"));
            }
            dodge_body = parent;
        }
        if !resolved {
            return Err(bad_ai("BodyClass AnimationParentBody chain exceeds depth limit in dodge parent walk"));
        }
        let (min, max) = read_ai_range(vm, dodge_body, "MovementDodgeTime")?;
        if min.is_finite() && max.is_finite() && min > 0.0 && max > 0.0 && min <= max {
            return Err(NotYet::not_ported(
                format!("{AI_STANCE_POST_BASE_HOOKS}: DoMovementDodge timer scheduling is not ported"),
                RECORD_GAPS,
            )
            .into());
        }
    }

    // Hook 2: Mind facing policy reset (`MyWillowMind.SetFacingPolicy(1, None, (0, 0, 0))`).
    let facing_mind = if let Some(mind) = object(vm, pawn, "MyWillowMind")? {
        resident(vm, mind)?;
        let _ = byte(vm, mind, "FacingPolicy")?;
        Some(mind)
    } else {
        None
    };

    // Hook 3: Interrupt active `SpecialMove_Turn` (`SMComponent.IsPlayingClass(SpecialMove_Turn)` -> `StopAny`).
    if let Some(sm) = object(vm, pawn, "SMComponent")? {
        resident(vm, sm)?;
        let (data, kind) = read(vm, sm, "CurrentSMData")?;
        if !matches!(kind, PropKind::Struct(_)) {
            return Err(bad_ai("CurrentSMData is not declared as a struct"));
        }
        let sv = data
            .as_struct()
            .ok_or_else(|| bad_ai(format!("CurrentSMData holds {}, not a struct", data.kind_name())))?;
        let layout = vm
            .space
            .classes
            .struct_layout(sv.ty)
            .ok_or_else(|| bad_ai("CurrentSMData struct layout missing"))?;
        let smd_id = vm
            .space
            .names
            .find("SMD")
            .ok_or_else(|| bad_ai("CurrentSMData missing field SMD"))?;
        let (idx, decl) = layout
            .field(smd_id)
            .ok_or_else(|| bad_ai("CurrentSMData missing field SMD"))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
            return Err(bad_ai("CurrentSMData.SMD is not declared as a scalar object"));
        }
        let i = usize::try_from(idx).map_err(|_| bad_ai("CurrentSMData.SMD bad index"))?;
        let active_smd = match sv.fields.get(i) {
            Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            other => return Err(bad_ai(format!("CurrentSMData.SMD holds {other:?}, not an object"))),
        };
        if let Some(smd) = active_smd
            && is_a(vm, smd, "WillowGame.SpecialMove_Turn")?
        {
            return Err(NotYet::not_ported(
                format!("{AI_STANCE_POST_BASE_HOOKS}: SMComponent.StopAny() for active SpecialMove_Turn is not ported"),
                RECORD_GAPS,
            )
            .into());
        }
    }

    // Hook 4: Navigation handle anchor/obstacle refresh (`GetNavigationHandle`).
    let pawn_class = vm.space.heap.get(pawn)?.class;
    let world_info = if vm.space.prop(pawn_class, "WorldInfo").is_some() {
        object(vm, pawn, "WorldInfo")?
    } else {
        None
    };
    let world_info = match world_info {
        Some(wi) => Some(wi),
        None => match vm.service::<ow_world::actors::Actors>() {
            Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
            None => None,
        },
    };
    if let Some(wi) = world_info {
        resident(vm, wi)?;
        let wi_class = vm.space.heap.get(wi)?.class;
        if vm.space.prop(wi_class, "NetMode").is_some() && byte(vm, wi, "NetMode")? == 3 {
            return Err(NotYet::not_ported(
                format!("{AI_STANCE_POST_BASE_HOOKS}: client ClientNavigationHandle refresh is not ported"),
                RECORD_GAPS,
            )
            .into());
        }
    }
    if let Some(ctrl) = object(vm, pawn, "Controller")? {
        resident(vm, ctrl)?;
        if object(vm, ctrl, "NavigationHandle")?.is_some() {
            return Err(NotYet::not_ported(
                format!("{AI_STANCE_POST_BASE_HOOKS}: NavigationHandle anchor/obstacle refresh is not ported"),
                RECORD_GAPS,
            )
            .into());
        }
    }

    Ok(facing_mind)
}

/// `WillowAIPawn.SetDefaultStance()` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, decision `2026-12-04-19`;
/// `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` §2.3, decision `2026-12-05-94`; `ParityMode::Off` only, `UNVERIFIED` in game):
///
/// 1. Validates receiver residency (`NotPorted`), `WillowAIPawn` class (`VmError::Script`; covers `WillowAIPawn`,
///    `WillowAICranePawn`, `DeployableTurretActor`, and script subclasses), and scalar (`array_dim == 1`) declarations
///    of `BodyClass`, `Mesh`, `CurrentStance`, `OverrideStance`, `Role`, `bIsCrouched`, and the three layout-fitted
///    `WillowAIPawn` fields past `MapProperty` (`bIsCharging` bool, `bInjured` byte, `bIsPatrolling` bool; all three
///    `UNVERIFIED (fitted)`).
/// 2. Resolves `BodyClass` via `bUseParentStances` / `AnimationParentBody`; returns cleanly when `BodyClass == None`.
/// 3. Picks stance in exact §5.1 5-way AI priority order:
///    `bIsCrouched` -> `CrouchStance`, else `bIsCharging` (`UNVERIFIED (fitted)`) -> `SprintStance`,
///    else `bInjured != 0` (`UNVERIFIED (fitted)`) -> `InjuredStance`,
///    else `bIsPatrolling` (`UNVERIFIED (fitted)`) -> `PatrolStance`, else `RunStance`.
/// 4. Runs `WillowPawn::SetStance` early-exit gates (§5.2): `Mesh == None`, picked stance `None`, `Role != ROLE_Authority`,
///    `CurrentStance == stance`, or non-override stance with `OverrideStance != None` return cleanly with zero writes.
/// 5. Otherwise runs full base `WillowPawn::SetStance` preflight (including ST2 rotation) + write-free preflight of
///    post-base AI Hooks 1–4 (§2.3), then commits all base stance writes and Hook 2's `MyWillowMind.FacingPolicy = 1`
///    in order.
pub fn ai_set_default_stance(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad_ai("called without a pawn"))?;
    resident(c.vm, pawn)?;
    if !is_a(c.vm, pawn, "WillowGame.WillowAIPawn")? {
        return Err(bad_ai("receiver is not a WillowAIPawn"));
    }

    // Strict scalar (`array_dim == 1`) preflight of all required AI stance fields before any early exit.
    let mesh = object(c.vm, pawn, "Mesh")?;
    let current = object(c.vm, pawn, "CurrentStance")?;
    let override_stance = object(c.vm, pawn, "OverrideStance")?;
    let is_crouched = boolean(c.vm, pawn, "bIsCrouched")?;
    // UNVERIFIED (fitted): `bIsCharging`, `bInjured`, and `bIsPatrolling` sit past a `MapProperty` on `WillowAIPawn`
    // and were fitted by layout order in `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5.1.
    let is_charging = boolean(c.vm, pawn, "bIsCharging")?;
    let injured_byte = byte(c.vm, pawn, "bInjured")?;
    let is_patrolling = boolean(c.vm, pawn, "bIsPatrolling")?;
    let is_authority = is_enum_value(c.vm, pawn, "Role", "ROLE_Authority")?;

    // 1. Resolve stance source BodyClassDefinition.
    let Some(body_class) = object(c.vm, pawn, "BodyClass")? else {
        return Ok(Value::None);
    };
    let Some(source) = resolve_stance_source(c.vm, pawn, false)? else {
        return Ok(Value::None);
    };

    // 2. Exact §5.1 5-way AI stance priority order.
    let picked_field = if is_crouched {
        "CrouchStance"
    } else if is_charging {
        "SprintStance"
    } else if injured_byte != 0 {
        "InjuredStance"
    } else if is_patrolling {
        "PatrolStance"
    } else {
        "RunStance"
    };
    let stance = object(c.vm, source, picked_field)?;

    // 3. `WillowPawn::SetStance` early-exit gates (§5.2 step 2): when `WillowPawn::SetStance` returns false,
    //    `WillowAIPawn::SetStance` returns false immediately with zero writes and without touching post-base AI hooks.
    let (Some(_mesh), Some(stance_obj)) = (mesh, stance) else {
        return Ok(Value::None);
    };
    if !is_authority || Some(stance_obj) == current {
        return Ok(Value::None);
    }
    let mut five = Vec::with_capacity(FIVE.len());
    for f in FIVE {
        if let Some(s) = object(c.vm, source, f)? {
            five.push(s);
        }
    }
    let is_override = !five.contains(&stance_obj);
    if !is_override && override_stance.is_some() {
        return Ok(Value::None);
    }

    // 4. Full base `WillowPawn::SetStance` preflight + post-base AI Hooks 1–4 preflight (all write-free), then commit.
    let Some(mut base_plan) = plan_set(c.vm, pawn, source, Some(stance_obj))? else {
        return Ok(Value::None);
    };
    let facing_mind = plan_ai_hooks(c.vm, pawn, body_class, stance_obj)?;
    base_plan.ai_facing_mind = facing_mind;
    apply(c.vm, pawn, base_plan)?;
    Ok(Value::None)
}

/// `WillowPawn.SetDefaultStance()`, dispatched on the receiver's class metadata (read-only superclass walk;
/// the hub's ruling on review of #781, item 3): a `WillowPlayerPawn` gets the player body's rule (which checks
/// residency), a `WillowAIPawn` gets the AI body's rule (§5, which checks residency), any other pawn nothing.
pub fn pawn_set_default_stance(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad("called without a pawn"))?;
    if is_a(c.vm, pawn, "WillowGame.WillowPlayerPawn")? {
        return set_default_stance(c);
    }
    if is_a(c.vm, pawn, "WillowGame.WillowAIPawn")? {
        return ai_set_default_stance(c);
    }
    Ok(Value::None)
}

/// Binds `WillowPlayerPawn`, `WillowAIPawn`, and `WillowPawn` `SetDefaultStance` in Off (keep-existing).
/// `ParityMode::Reference` binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    crate::hit::bind_fn(vm, PLAYER_SET_DEFAULT_STANCE, set_default_stance)?;
    crate::hit::bind_fn(vm, AI_SET_DEFAULT_STANCE, ai_set_default_stance)?;
    crate::hit::bind_fn(vm, PAWN_SET_DEFAULT_STANCE, pawn_set_default_stance)?;
    Ok(())
}

#[cfg(test)]
#[path = "stance_tests.rs"]
mod tests;
