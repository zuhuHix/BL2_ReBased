//! Owner: lane IMPL-MAYA9-NATIVES (decision 2026-11-26-39), extended by lane
//! IMPL-AI-DEFAULT-STANCE-AND-SHADOW-CASTING (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, decision `2026-12-04-19`).
//! `WillowPawn.SetDefaultStance()`, `WillowPlayerPawn.SetDefaultStance()`, and `WillowAIPawn.SetDefaultStance()` in
//! `ParityMode::Off`. AI-assisted (Claude Code; Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_MAYA9_AND_AFTER.md` section 3.1 (#776),
//! `docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 5 (#841), and hub rulings; this lane did not read
//! the executable. **Every rule is UNVERIFIED in the running game.** Reference binds nothing (the stub policy answers).
//!
//! **`WillowPawn`'s body**, dispatched on the receiver (the hub's ruling on review of #781): a `WillowPlayerPawn` gets
//! the player body's rule below, a `WillowAIPawn` gets the AI body's rule below, any other pawn nothing.
//!
//! **`WillowAIPawn`'s body** (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5; `UNVERIFIED`):
//! 1. the stance source: `BodyClass`, then `AnimationParentBody` while `bUseParentStances` is set (cycle/depth guarded);
//!    no `BodyClass` is a no-op;
//! 2. the 5-way AI pick (`bIsCharging`, `bInjured`, and `bIsPatrolling` sit past a `MapProperty` and are `UNVERIFIED (fitted)`):
//!    `bIsCrouched` -> `CrouchStance`; else `bIsCharging` -> `SprintStance`; else `bInjured != 0` -> `InjuredStance`;
//!    else `bIsPatrolling` -> `PatrolStance`; else `RunStance`;
//! 3. `WillowAIPawn`'s `SetStance` early-exit gates (§5.2): when `Mesh` or the picked stance is None, `Role` is not
//!    `ROLE_Authority`, `CurrentStance == stance`, or a non-override stance is blocked by `OverrideStance`,
//!    `WillowPawn::SetStance` returns false and `WillowAIPawn::SetStance` exits immediately with zero writes;
//! 4. otherwise (a `WillowAIPawn` with a non-None `Mesh` that would transition stance), refuses typed `NotRead`
//!    ([`AI_STANCE_POST_BASE_HOOKS`]) before any write because the four post-base AI hooks in §5.2 were not read.
//!
//! **`WillowPlayerPawn`'s** (the note's section 3.1):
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
//!    `Controller`, the aim test passing before and failing now) is [`ROTATION`] (`NotRead`); the aim-offset refresh
//!    (the stance's `AimOffsetName`, else the source's `AimOffsetNodeName`; when `AimOffset` is None or its `NodeName`
//!    differs, `Mesh`'s node of that name, kept as a `WillowGame.WillowAnimNodeAimOffset`, else None); the left-hand
//!    IK step (`LeftHandIK` set: wanted is the current stance None or with `bAllowLeftHandIK`, and `LeftHandIKHolds`
//!    empty; active is `StrengthTarget` above 0.5; when they differ, `SetSkelControlActive(wanted)`).
//!
//! **The events** go through the kernel's event rule on the pawn's consumer handle: a kernel-owned handle fires the
//! event on the stance's provider when the consumer registered it, and **nothing when it did not** (the hub's ruling,
//! UNVERIFIED by fit: no consumer to dispatch to); a handle no one owns, nothing; a crate-owned one is [`CRATE_OWNED`]
//! (`NotRead`). Each event's route (the handle's owner, the provider's path) is worked out in the preflight, so the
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
//! `VmError::Script`), every object read resident (else [`NOT_LOADED`]), the rotation branch, the node lookup and the
//! controls' plan, all before the first write. A refusal from a behavior an event runs comes after writes and carries
//! the "stopped after partial writes" prefix. **Fitted, UNVERIFIED:** the two stance fields are named by their use.

use std::collections::BTreeSet;

use ow_core::{DetMap, NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The record of the player stance rule.
pub const RECORD: &str = "docs/verification/NATIVE_MAYA9_AND_AFTER.md (section 3.1)";
/// The record of the `WillowAIPawn` stance rule (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, decision `2026-12-04-19`).
pub const RECORD_STAGE15: &str = "docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md (section 5)";
/// The natives bound here.
pub const PAWN_SET_DEFAULT_STANCE: &str = "WillowGame.WillowPawn.SetDefaultStance";
pub const PLAYER_SET_DEFAULT_STANCE: &str = "WillowGame.WillowPlayerPawn.SetDefaultStance";
pub const AI_SET_DEFAULT_STANCE: &str = "WillowGame.WillowAIPawn.SetDefaultStance";
pub const ROTATION: &str = "WillowPlayerPawn.SetDefaultStance: the controller's rotation set";
pub const NOT_LOADED: &str = "WillowPlayerPawn.SetDefaultStance: an object the store has not loaded (a load is a write)";
/// Refusal text when a `WillowAIPawn` with a non-None `Mesh` would transition stance, reaching the four unread
/// post-base AI hooks in `WillowAIPawn::SetStance` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5.2; `UNVERIFIED`).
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
    NotYet::not_read(NOT_LOADED, RECORD).into()
}

/// `o`'s scalar (`array_dim == 1`) `name` with its declared kind, else a script error naming it.
fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", class_path(vm, o))))?;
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
        let Some(l) = vm.space.classes.get_layout(c) else { return Ok(false) };
        if l.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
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

/// The plan of a set-stance that changes something.
struct Plan {
    stance: ObjRef,
    is_override: bool,
    /// `OnExitStance` on the current stance's provider, and `OnEnterStance` on the new one's.
    exit: Option<Route>,
    enter: Option<Route>,
    can_crouch: bool,
    aim_offset: Option<Option<ObjRef>>,
    controls: Vec<ControlWrite>,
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
    // 9. The rotation branch, decided here.
    let after = aim_test(vm, pawn, Some(stance), aim_offset)?;
    if object(vm, pawn, "Controller")?.is_some() && before && !after {
        return Err(NotYet::not_read(ROTATION, RECORD).into());
    }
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
    Ok(Some(Plan { stance, is_override, exit, enter, can_crouch, aim_offset: aim, controls }))
}

/// Where a stance event on `stance`'s provider goes through the pawn's consumer (module documentation), read only:
/// no provider, a handle no one owns or a released one, nowhere; a kernel process, its provider path (a provider it
/// never registered then answers nothing, the hub's ruling); a crate-owned handle, [`CRATE_OWNED`].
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
        Some(ow_behavior::kernel::natives::Owner::Crate(_)) => Err(NotYet::not_read(CRATE_OWNED, RECORD).into()),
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

/// The marks of #518's counters.
fn marks(vm: &Vm) -> (u64, u64, u64) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions())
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
        Ok(())
    })();
    match result {
        Ok(()) => Ok(()),
        Err(VmError::NotYet(n)) if marks(vm) != before => Err(n.after_partial_writes().into()),
        Err(e) => Err(e),
    }
}

/// `WillowAIPawn.SetDefaultStance()` (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` §5, decision `2026-12-04-19`;
/// `ParityMode::Off` only, `UNVERIFIED` in game):
///
/// 1. Validates receiver residency (`NotRead`), `WillowAIPawn` class (`VmError::Script`), and scalar (`array_dim == 1`)
///    declarations of `BodyClass`, `Mesh`, `CurrentStance`, `OverrideStance`, `Role`, `bIsCrouched`, and the three
///    layout-fitted `WillowAIPawn` fields past `MapProperty` (`bIsCharging` bool, `bInjured` byte, `bIsPatrolling` bool;
///    all three `UNVERIFIED (fitted)`).
/// 2. Resolves `BodyClass` via `bUseParentStances` / `AnimationParentBody`; returns cleanly when `BodyClass == None`.
/// 3. Picks stance in exact §5.1 5-way AI priority order:
///    `bIsCrouched` -> `CrouchStance`, else `bIsCharging` (`UNVERIFIED (fitted)`) -> `SprintStance`,
///    else `bInjured != 0` (`UNVERIFIED (fitted)`) -> `InjuredStance`,
///    else `bIsPatrolling` (`UNVERIFIED (fitted)`) -> `PatrolStance`, else `RunStance`.
/// 4. Runs `WillowPawn::SetStance` early-exit gates (§5.2): `Mesh == None`, picked stance `None`, `Role != ROLE_Authority`,
///    `CurrentStance == stance`, or non-override stance with `OverrideStance != None` return cleanly with zero writes.
/// 5. Otherwise (would transition stance on a non-None `Mesh`), refuses typed `NotRead` ([`AI_STANCE_POST_BASE_HOOKS`])
///    before any write because the four post-base AI hooks in `WillowAIPawn::SetStance` were not read.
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
    //    `WillowAIPawn::SetStance` returns false immediately without touching the unread post-base AI hooks.
    let (Some(mesh), Some(stance)) = (mesh, stance) else {
        return Ok(Value::None);
    };
    if !is_authority || Some(stance) == current {
        return Ok(Value::None);
    }
    let mut five = Vec::with_capacity(FIVE.len());
    for f in FIVE {
        if let Some(s) = object(c.vm, source, f)? {
            five.push(s);
        }
    }
    let is_override = !five.contains(&stance);
    if !is_override && override_stance.is_some() {
        return Ok(Value::None);
    }

    // 4. Transition on non-None Mesh would reach the four unread post-base AI hooks (§5.2 step 3): check residency
    //    first, then refuse typed `NotRead` with zero writes.
    resident(c.vm, mesh)?;
    resident(c.vm, stance)?;
    if let Some(cur) = current {
        resident(c.vm, cur)?;
    }
    Err(NotYet::not_read(AI_STANCE_POST_BASE_HOOKS, RECORD_STAGE15).into())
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
