//! Owner: lane W7-AI (part 2). The action tree over the VM: the tree read from the AI definition, one action object
//! per action node with its script events run through the VM, the brain's tick in the recorded order, and the
//! script-facing natives of the actions. AI-assisted (Claude Code). Decision 2026-11-16-66.
//!
//! **The brain** ([`tick_brain`], one AI tick of a mind; NATIVE_AI_MELEE.md "AIComponent: cadence", L8 section 3.1):
//! 1. the first tick builds the tree and the action objects and raises `Init` on each. The mind's pawn, component
//!    and `AIDef` are checked first, on every tick until the build succeeds, and their errors are not kept (a mind
//!    ticked before possession, or before its `AIDef` is bound, builds once they are there). A build that fails
//!    after that is kept with the pawn and `AIDef` it was made for, and its error answered on later ticks without
//!    copying the archetypes or raising `Init` again, until either changes;
//! 2. part 1's tick ([`super::vm::tick_mind`]): the target update when due;
//! 3. on hold: the running action is stopped;
//! 4. the target events: from no target to one, the tree's timed starts are re-armed; `Target_Lost` and
//!    `Target_Acquired` go to the running action first, then every other action in node order (L8 section 3.4);
//! 5. the running action's `Update` (no arguments: the event declares none), then the tree's timed fail;
//! 6. when the state update is due: [`Tree::state_update`].
//!
//! `ActionSequence.Finish` is called from inside an action's own script, while the tree is in use: the native queues
//! the call and the brain applies it ([`Tree::finish`]) after the script calls of a step return: after the events of
//! step 4 (so an action finished by an event handler gets no `Update`), after `Update`, and after the state update.
//! The note reads the re-selection as happening inside `Finish`; here it happens right after the script returns
//! (UNVERIFIED either way). One application runs at most four `Finish` calls per tree node, then stops with an error
//! naming the action: a `Start` that calls `Finish` at once, with no `TimedReset`, would be selected again for ever
//! (a Rust-only bound).
//!
//! **Stopping.** In `ParityMode::Off` (`NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` section 1.3, decision
//! `2026-12-04-39`, **UNVERIFIED**), `StopState` clears `CurrentState` before raising `Stop`, then when `Owner` is
//! live (`!bDeleteMe && !destroyed`) clears `bInAtomicSection` (when `bInitialized`) and calls
//! `GotoState('Auto', '', false, false)`. Under `ParityMode::Reference`, the rest-state `NotYet { NotRead }` check
//! stays unchanged.
//!
//! **Building the actions** (G26; `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` section 1.2, decision `2026-12-04-39`,
//! **UNVERIFIED**). In `ParityMode::Off`, `init_ai` / `read_tree_of` clones `AIDef` per-AI, replaces each node's
//! `Action` with a per-AI copy, sets `bInitialized = true`, `AI`, and `InitSequence` fields (`MyGearboxMind`,
//! `MyGearboxPawn`, `MyWillowMind`, `MyWillowPawn`, `WillowAI`), resets per-node tree indices, and raises `Init()`.
//! Under `ParityMode::Reference`, the earlier archetype-copy behavior (`MyWillowPawn` and `MyWillowMind` only) is
//! unchanged.
//!
//! **What the actions reach** ([`Pack`]):
//! - `ActionSequence.Finish` (G26) and `TriggerBehavior` (G25: the event for the pawn's behavior consumer; sent through
//!   the behavior kernel's consumer routing, `BehaviorKernel.BroadcastBehaviorEventFromScript` with the pawn's
//!   handle, decision 2026-11-16-50);
//! - the AI component's holds (G26: `Hold` / `Release` / `OnHold` on `Holds`, and the same on `TargetHolds`).
//!   `WillowAIComponent` declares its own native `Hold`, `Release` and `OnHold` (other native keys, checked in the
//!   installed packages). In `ParityMode::Off` (decision `2026-12-04-39`, **UNVERIFIED**), `WillowAIComponent.OnHold`
//!   delegates recursively up hard-attached parents via `WillowAIPawn.GetParent` (leaving `DrivenVehicle` live-driver
//!   virtuals `NotRead`), and `Hold`/`Release` dispatch pure-script `WillowPawn.SetLookAtTarget` on the matching
//!   polarity even when step 1 is a no-op. Under `ParityMode::Reference`, they keep the base rule unchanged. Its other
//!   kinds are `AIComponent`'s own (`ow_combat::holds`);
//! - `InitAI` (`AIComponent`, `WillowAIComponent`, `WillowAIDenComponent`) and `InitSequence` (`GearboxMind`,
//!   `WillowMind`), bound in `ParityMode::Off` only (`ParityMode::Reference` leaves them unbound);
//! - movement, through the host ([`Locomotion`]): path creation on the navigation handle, path validity, arrival,
//!   `CanMoveTo`, the movement speed and the nearest nav-mesh point, plus [`super::movement`] in `ParityMode::Off`
//!   (leaving nav-mesh `FollowPath`/`FinishPath` as `NotYet { LayerAbsent }`). Path creation, as the installed
//!   packages declare it: `GearboxNavigationHandle.CreatePathToLocation(out PathData, DestLocation, optional DestPoly,
//!   optional bAdjustStartForMotion)` and `WillowNavigationHandle.CreateConstrainedPath(out PathData, DestLocation,
//!   Constraints)`, both returning whether a path was made; the destination is argument 1 of each.
//!   `WillowActionSequencePawn.CreateVectorPath` (and `CreateActorPath`, `CreateBackupFlyerPath`) are script that
//!   reach `CreatePathToLocation`, so they run in the VM and need no binding. `PathData` is not written: the path is
//!   the host's, and what the engine stores in that struct is not read;
//! - `StartAtomic`, `StopAtomic`, `IsAtomic`, `IsRunning`, `IsActionReadyToFinish`, `RangeIsValid` and
//!   `GetRangeValue`, bound in `ParityMode::Off` only; under `ParityMode::Reference` they stay unbound (the stub
//!   policy: there is no C++ AI). See [`LOCK`] for their rules and the tree's "locked" question.

use std::cell::RefCell;
use std::rc::Rc;

use ow_combat::hit::access::{array, field, get, number, object, set, set_field, truth};
use ow_combat::hit::call_method;
use ow_core::rand::{CrtStream, Rand15};
use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::ids::{NameId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, NativePack, Vm};
use ow_vm::error::VmError;

use super::preflight::{
    RECORD_HOLDS_AND_MOVEMENT, bad, find_loaded_method_ro, has_prop, is_a, map_partial_writes, marks, path_of,
    read_array, read_bool, read_finite_float, read_obj, read_obj_or_iface, read_opt_bool, read_opt_obj, read_struct,
    resident, struct_field_decl, struct_int, struct_obj,
};
use super::targets::Effect;
use super::tick::TickReport;
use super::tree::{Change, Gate, Node, NodeKind, Range, Tree, TreeWorld};
use super::vm::{Host, state, tick_mind};
use super::{DECISION, RECORD_AWARENESS, RECORD_MELEE, Vec3};

#[cfg(test)]
mod tests;

/// The note of the natives this lane read as analyst.
pub const RECORD_ACTIONS: &str = "docs/verification/NATIVE_AI_ACTION_SEQUENCE.md";

/// Re-exported analyst note for Off AI holds, action-sequence lifecycle, and scripted movement.
pub const RECORD_HOLDS_MOVEMENT: &str = RECORD_HOLDS_AND_MOVEMENT;

/// Action-sequence lock/lifecycle natives (`NATIVE_AI_ACTION_SEQUENCE.md`, decision 2026-11-16-72, completed in
/// `ParityMode::Off` by decision `2026-12-04-39` from `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` sections 1.2–1.5;
/// Reference keeps the stub policy and earlier `locked` behavior). Every rule is **UNVERIFIED in the running game**:
///
/// - **`StartAtomic` / `StopAtomic` / `IsAtomic`:** when `bInitialized` is set, start and stop set and clear
///   `bInAtomicSection` (no nesting, no count), and `IsAtomic` returns `bInitialized && bInAtomicSection`. When
///   `bInitialized` is clear, start/stop are no-ops and `IsAtomic` returns `false`.
/// - **`IsRunning`:** true iff `action.AI` is set and that AI's component has `CurrentState.Action == action`
///   (represented by `Brains::running`; a non-zero `CurrentState.Dummy` without a represented `Brain` stays `NotRead`).
/// - **`IsActionReadyToFinish`:** shared identically by all 13 native `ActionSequence` classes (including
///   `WillowActionSequencePawn`): returns `false` while `StateFrame.Code != None`, refuses an uninitialized action
///   with no state frame (`VmError::Script`), and recursively checks `ParentSequence` with cycle/depth bound 32.
/// - **`RangeIsValid` / `GetRangeValue`** on the `Range` struct (`MinVal`, `MaxVal`): valid when both ends are above zero
///   and the minimum is not above the maximum; the value is 0 for an invalid range (no draw), else `min + (max - min) *
///   r / 32767` in single precision, `r` one 15-bit draw of the AI stream (`CrtStream::AiDecision`; which C `rand()`
///   stream the engine's call shares is UNVERIFIED).
/// - **The tree's "locked" check:** in `ParityMode::Off`, returns `bInitialized && bInAtomicSection`; under
///   `ParityMode::Reference`, stays unchanged (`NotYet { NotRead }` when `bInAtomicSection` is set).
pub const LOCK: &str = "W7-AI-LOCK, decision 2026-11-16-72";

/// The class whose override of `IsActionReadyToFinish` was not read (the note).
pub const ACTION_SEQUENCE_PAWN: &str = "WillowGame.WillowActionSequencePawn";

/// The deepest `ParentSequence` chain followed (a Rust-only bound against a cycle in data).
const PARENT_DEPTH: usize = 32;

/// What a mind's tree is running, as the natives see it ([`LOCK`], `IsRunning`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Running {
    /// The action, its `Start` or `Stop` event in progress.
    Changing(ObjRef),
    Action(ObjRef),
}

/// What the host answers about movement (module documentation). The handle is the mind's navigation handle object;
/// the pawn is the action's pawn.
pub trait Locomotion {
    /// A path from the handle's pawn to `dest` (`CreatePathToLocation`, `CreateConstrainedPath`; module documentation):
    /// whether one was made. The natives' `out PathData` is left as the caller passed it.
    fn create_path(&mut self, vm: &mut Vm, handle: ObjRef, dest: Vec3) -> Result<bool, VmError>;
    /// `ClearPath(bStopMovement, ...)`.
    fn clear_path(&mut self, vm: &mut Vm, handle: ObjRef, stop: bool) -> Result<bool, VmError>;
    fn path_is_valid(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<bool, VmError>;
    fn invalidate_path(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError>;
    fn reached_destination(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<bool, VmError>;
    fn can_move_to(&mut self, vm: &mut Vm, pawn: ObjRef, goal: Vec3) -> Result<bool, VmError>;
    /// `SetPawnMovementSpeed(stance)`, the stance byte as given.
    fn set_movement_speed(&mut self, vm: &mut Vm, pawn: ObjRef, speed: u8) -> Result<(), VmError>;
    /// The nearest point on the nav mesh to the pawn, if any.
    fn nearest_on_navmesh(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<Option<Vec3>, VmError>;
}

/// One mind's tree and its action objects.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct Brain {
    pub tree: Tree,
    /// Per node: the action object (action nodes only).
    pub actions: Vec<Option<ObjRef>>,
    can_run_if: Vec<Option<ObjRef>>,
    conditions: Vec<Vec<Option<ObjRef>>>,
    /// Per node: the action object's state once built and initialised, the state `Stop` must leave it in (module
    /// documentation, "Stopping", Reference mode).
    rest_states: Vec<Option<NameId>>,
    /// World time of the previous tick (for raw `DeltaTime` in Off's tree-action state step).
    last_tick_time: Option<f32>,
    pub pawn: ObjRef,
    pub mind: ObjRef,
}

/// The brains of every mind, the queued `Finish` calls, and the movement host (a VM service).
#[derive(Default)]
pub struct Brains {
    brains: DetMap<ObjRef, Brain>,
    /// `(action, bFailed)`, in call order.
    finishes: Vec<(ObjRef, bool)>,
    /// Minds whose brain failed to build, with the pawn and `AIDef` it was built for and the error: answered again
    /// without building again while both are the same.
    failed_builds: DetMap<ObjRef, (ObjRef, ObjRef, VmError)>,
    locomotion: Option<Rc<RefCell<dyn Locomotion>>>,
    /// Action object -> the mind whose brain made it.
    owners: DetMap<ObjRef, ObjRef>,
    /// Mind -> what its tree runs (absent: nothing).
    running: DetMap<ObjRef, Running>,
    /// Minds whose brain [`tick_brain`] is building or has taken out of `brains` while it runs script, so a callback
    /// still sees that the mind has a brain (review r3 of #429).
    in_flight: DetSet<ObjRef>,
    /// `WillowAIDenComponent.InitAI` den-group bindings (component -> group root component).
    den_groups: DetMap<ObjRef, ObjRef>,
}

impl std::fmt::Debug for Brains {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Brains")
            .field("brains", &self.brains.keys().collect::<Vec<_>>())
            .field("finishes", &self.finishes)
            .field("failed_builds", &self.failed_builds)
            .field("locomotion", &self.locomotion.is_some())
            .field("owners", &self.owners)
            .field("running", &self.running)
            .field("in_flight", &self.in_flight)
            .field("den_groups", &self.den_groups)
            .finish()
    }
}

/// The den-group root bound by `WillowAIDenComponent.InitAI` for `component`, if any.
pub fn den_group(vm: &Vm, component: ObjRef) -> Option<ObjRef> {
    vm.service::<Brains>()?.try_borrow().ok()?.den_groups.get(&component).copied()
}

fn brains(vm: &mut Vm) -> Result<Rc<RefCell<Brains>>, VmError> {
    match vm.service::<Brains>() {
        Some(b) => Ok(b),
        None => vm.add_service(Brains::default()),
    }
}

fn borrow(b: &Rc<RefCell<Brains>>) -> Result<std::cell::RefMut<'_, Brains>, VmError> {
    b.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("ow_ai::awareness::actions::Brains"))
}

/// Sets the movement host the natives ask.
pub fn install_locomotion(vm: &mut Vm, host: Rc<RefCell<dyn Locomotion>>) -> Result<(), VmError> {
    let b = brains(vm)?;
    borrow(&b)?.locomotion = Some(host);
    Ok(())
}

/// `mind`'s brain, if built (a copy). `None` also while [`tick_brain`] holds it.
pub fn brain(vm: &Vm, mind: ObjRef) -> Option<Brain> {
    vm.service::<Brains>()?.try_borrow().ok()?.brains.get(&mind).cloned()
}

fn error(message: String) -> VmError {
    VmError::Script { function: "ai actions".to_string(), message }
}

fn object_of(v: Option<Value>) -> Option<ObjRef> {
    match v {
        Some(Value::Object(o)) => o,
        _ => None,
    }
}

fn range(vm: &Vm, node: &Value, name: &str) -> Range {
    let Some(r) = field(vm, node, name) else {
        return Range::default();
    };
    let at = |n: &str| field(vm, &r, n).map_or(0.0, |v| number(&v) as f32);
    Range::new(at("MinVal"), at("MaxVal"))
}

fn ints(v: Option<Value>) -> Vec<i64> {
    v.and_then(|v| v.elements().map(<[Value]>::to_vec))
        .unwrap_or_default()
        .iter()
        .map(ow_combat::hit::access::integer)
        .collect()
}

/// The tree of `mind`'s component, read from its `AIDef.NodeList` (`NotYet` while `AIDef` is unbound, as part 1).
pub fn read_tree(vm: &mut Vm, mind: ObjRef) -> Result<Brain, VmError> {
    let (pawn, aidef) = setup(vm, mind)?;
    read_tree_of(vm, mind, pawn, aidef)
}

/// What a brain is built from: the mind's pawn and its component's `AIDef`. These can stop being missing (a mind
/// before possession, an `AIDef` bound later), so [`tick_brain`] asks again each tick and keeps none of their errors.
fn setup(vm: &mut Vm, mind: ObjRef) -> Result<(ObjRef, ObjRef), VmError> {
    let pawn = object(vm, mind, "Pawn")?.ok_or_else(|| error("the mind has no Pawn".to_string()))?;
    let component = object(vm, mind, "AIComponent")?.ok_or_else(|| error("the mind has no AIComponent".to_string()))?;
    let aidef = object(vm, component, "AIDef")?.ok_or_else(|| -> VmError {
        NotYet::not_read("AIComponent.AIDef unset: the native that binds it when the AI starts is not read", DECISION)
            .into()
    })?;
    Ok((pawn, aidef))
}

/// Sets `action.AI` (preserving `Interface` vs `Object`) when declared as scalar.
fn set_ai_field(vm: &mut Vm, target: ObjRef, name: &str, ai: Option<ObjRef>) -> Result<(), VmError> {
    if !has_prop(vm, target, name)? {
        return Ok(());
    }
    let (p, is_iface, _) = read_obj_or_iface(vm, target, name, "InitAI")?;
    let val = if is_iface { Value::Interface(ai) } else { Value::Object(ai) };
    vm.space.write(target, PropAddr::scalar(p), val)?;
    Ok(())
}

/// Resolves the pawn for `WillowMind.InitSequence`: `vehicle.Driver` when `mind.IsUsingVehicleEx(false, out vehicle)`
/// is true (or `mind.Pawn` is an `Engine.Vehicle`), otherwise `mind.Pawn`. UNVERIFIED in game.
fn resolve_init_sequence_pawn(vm: &mut Vm, mind: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some((_, pawn)) = read_opt_obj(vm, mind, "Pawn", what)? else {
        return Ok(None);
    };
    let Some(pawn) = pawn else {
        return Ok(None);
    };
    resident(vm, pawn)?;
    if is_a(vm, pawn, "Engine.Vehicle")? {
        if let Some((_, driver)) = read_opt_obj(vm, pawn, "Driver", what)? {
            if let Some(d) = driver {
                resident(vm, d)?;
            }
            return Ok(driver);
        }
        return Ok(None);
    }
    Ok(Some(pawn))
}

/// `GearboxMind.InitSequence(ActionSequence)` and `WillowMind.InitSequence(ActionSequence)` in `ParityMode::Off`
/// (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md section 1.2, UNVERIFIED in game).
///
/// - `GearboxMind.InitSequence`: if `seq` is an `ActionSequencePawn` (or declares `MyGearboxMind` / `MyGearboxPawn`),
///   sets `seq.MyGearboxMind = mind` and `seq.MyGearboxPawn = GearboxPawn(mind.Pawn)`.
/// - `WillowMind.InitSequence`: runs `GearboxMind.InitSequence` first; then if `seq` is a `WillowActionSequencePawn`
///   (or declares `MyWillowMind` / `MyWillowPawn` / `WillowAI`), resolves the pawn (driven vehicle's `Driver` when
///   `mind.Pawn` is a vehicle, else `mind.Pawn`) and sets `seq.MyWillowMind`, `seq.MyWillowPawn`, and `seq.WillowAI`.
pub fn init_sequence(vm: &mut Vm, mind: ObjRef, seq: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "InitSequence";
    if vm.parity != ParityMode::Off {
        return Err(bad(WHAT, "init_sequence is Off-only"));
    }
    resident(vm, mind)?;
    resident(vm, seq)?;

    let is_gbx_mind = is_a(vm, mind, "GearboxFramework.GearboxMind")?;
    let is_willow_mind = is_a(vm, mind, "WillowGame.WillowMind")?;

    // Preflight all target fields before any write.
    let gbx_pawn_action = is_a(vm, seq, "GearboxFramework.ActionSequencePawn")?
        || has_prop(vm, seq, "MyGearboxMind")?
        || has_prop(vm, seq, "MyGearboxPawn")?;
    let willow_pawn_action = is_a(vm, seq, "WillowGame.WillowActionSequencePawn")?
        || has_prop(vm, seq, "MyWillowMind")?
        || has_prop(vm, seq, "MyWillowPawn")?
        || has_prop(vm, seq, "WillowAI")?;

    let mind_pawn = read_opt_obj(vm, mind, "Pawn", WHAT)?.and_then(|(_, o)| o);
    if let Some(p) = mind_pawn {
        resident(vm, p)?;
    }
    let willow_pawn = if is_willow_mind && willow_pawn_action {
        resolve_init_sequence_pawn(vm, mind, WHAT)?
    } else {
        None
    };
    let mind_comp = if is_willow_mind && willow_pawn_action {
        let c = read_opt_obj(vm, mind, "AIComponent", WHAT)?.and_then(|(_, o)| o);
        if let Some(comp) = c {
            resident(vm, comp)?;
        }
        c
    } else {
        None
    };

    // Validate scalar object declarations before writing.
    let gbx_mind_prop = if (is_gbx_mind || is_willow_mind) && gbx_pawn_action && has_prop(vm, seq, "MyGearboxMind")? {
        Some(read_obj(vm, seq, "MyGearboxMind", WHAT)?.0)
    } else {
        None
    };
    let gbx_pawn_prop = if (is_gbx_mind || is_willow_mind) && gbx_pawn_action && has_prop(vm, seq, "MyGearboxPawn")? {
        Some(read_obj(vm, seq, "MyGearboxPawn", WHAT)?.0)
    } else {
        None
    };
    let w_mind_prop = if is_willow_mind && willow_pawn_action && has_prop(vm, seq, "MyWillowMind")? {
        Some(read_obj(vm, seq, "MyWillowMind", WHAT)?.0)
    } else {
        None
    };
    let w_pawn_prop = if is_willow_mind && willow_pawn_action && has_prop(vm, seq, "MyWillowPawn")? {
        Some(read_obj(vm, seq, "MyWillowPawn", WHAT)?.0)
    } else {
        None
    };
    let w_ai_prop = if is_willow_mind && willow_pawn_action && has_prop(vm, seq, "WillowAI")? {
        Some(read_obj(vm, seq, "WillowAI", WHAT)?.0)
    } else {
        None
    };

    // Cast checks: GearboxPawn(mind.Pawn), WillowAIPawn(pawn), WillowAIComponent(mind.AIComponent).
    // When the target class exists in the class table, enforce IsA; in minimal toy fixtures where
    // only Engine.Pawn is defined without GearboxPawn/WillowAIPawn, keep the pawn if compatible.
    let gbx_pawn_val = match mind_pawn {
        Some(p) if vm.space.classes.by_path("GearboxFramework.GearboxPawn").is_some() => {
            is_a(vm, p, "GearboxFramework.GearboxPawn")?.then_some(p)
        }
        other => other,
    };
    let willow_pawn_val = match willow_pawn {
        Some(p) if vm.space.classes.by_path("WillowGame.WillowAIPawn").is_some() => {
            is_a(vm, p, "WillowGame.WillowAIPawn")?.then_some(p)
        }
        other => other,
    };
    let willow_ai_val = match mind_comp {
        Some(c) if vm.space.classes.by_path("WillowGame.WillowAIComponent").is_some() => {
            is_a(vm, c, "WillowGame.WillowAIComponent")?.then_some(c)
        }
        other => other,
    };

    // Commit writes.
    if let Some(p) = gbx_mind_prop {
        vm.space.write(seq, PropAddr::scalar(p), Value::Object(Some(mind)))?;
    }
    if let Some(p) = gbx_pawn_prop {
        vm.space.write(seq, PropAddr::scalar(p), Value::Object(gbx_pawn_val))?;
    }
    if let Some(p) = w_mind_prop {
        vm.space.write(seq, PropAddr::scalar(p), Value::Object(Some(mind)))?;
    }
    if let Some(p) = w_pawn_prop {
        vm.space.write(seq, PropAddr::scalar(p), Value::Object(willow_pawn_val))?;
    }
    if let Some(p) = w_ai_prop {
        vm.space.write(seq, PropAddr::scalar(p), Value::Object(willow_ai_val))?;
    }
    Ok(())
}

/// `AIComponent.InitAI()`, `WillowAIComponent.InitAI()`, and `WillowAIDenComponent.InitAI()` in `ParityMode::Off`
/// (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md section 1.2, UNVERIFIED in game).
///
/// Returns `Ok(true)` when base `AIComponent.InitAI()` ran (`bInitialized = true`), or `Ok(false)` when
/// `WillowAIComponent.InitAI()` returned early (missing `AI`, `Owner`, `WorldInfo`, or `WillowGameInfo`), leaving
/// `bInitialized` false and `AIDef` unset.
pub fn init_ai(vm: &mut Vm, component: ObjRef) -> Result<bool, VmError> {
    const WHAT: &str = "AIComponent.InitAI";
    if vm.parity != ParityMode::Off {
        return Err(bad(WHAT, "init_ai is Off-only"));
    }
    resident(vm, component)?;

    let is_willow = is_a(vm, component, "WillowGame.WillowAIComponent")?;
    let is_den = is_a(vm, component, "WillowGame.WillowAIDenComponent")?;

    // Preflight required base fields on component.
    let (init_prop, _) = read_bool(vm, component, "bInitialized", WHAT)?;
    let (_, _, ai) = read_obj_or_iface(vm, component, "AI", WHAT)?;
    let (aidef_prop, existing_aidef) = read_obj(vm, component, "AIDef", WHAT)?;
    let targeting_prop = read_opt_obj(vm, component, "TargetingDef", WHAT)?.map(|(p, _)| p);
    let last_state_update_prop = if has_prop(vm, component, "LastStateUpdateTime")? {
        Some(read_finite_float(vm, component, "LastStateUpdateTime", WHAT)?.0)
    } else {
        None
    };

    // WillowAIComponent gate: requires AI, Owner, Owner.WorldInfo, and WorldInfo.Game is WillowGameInfo.
    let mut willow_game: Option<ObjRef> = None;
    let mut willow_owner: Option<ObjRef> = None;
    let mut my_willow_mind_prop = None;
    let mut my_blackboard_prop = None;
    if is_willow {
        let (_, owner) = read_obj(vm, component, "Owner", WHAT)?;
        let (Some(ai_obj), Some(owner_obj)) = (ai, owner) else {
            return Ok(false);
        };
        resident(vm, ai_obj)?;
        resident(vm, owner_obj)?;
        let (_, wi) = read_obj(vm, owner_obj, "WorldInfo", WHAT)?;
        let Some(wi_obj) = wi else {
            return Ok(false);
        };
        resident(vm, wi_obj)?;
        let (_, game) = read_obj(vm, wi_obj, "Game", WHAT)?;
        let Some(game_obj) = game else {
            return Ok(false);
        };
        resident(vm, game_obj)?;
        if !is_a(vm, game_obj, "WillowGame.WillowGameInfo")? {
            return Ok(false);
        }
        my_willow_mind_prop = read_opt_obj(vm, component, "MyWillowMind", WHAT)?.map(|(p, _)| p);
        my_blackboard_prop = read_opt_obj(vm, component, "MyBlackboard", WHAT)?.map(|(p, _)| p);
        willow_game = Some(game_obj);
        willow_owner = Some(owner_obj);
    }

    // Den component preflight (SharedThreatDens and cooked ParentDenAI when Owner is a PopulationOpportunityDen).
    let mut den_shared: Vec<ObjRef> = Vec::new();
    let mut owner_is_den = false;
    let mut parent_den_prop = None;
    if is_den
        && let Some(owner_obj) = willow_owner
        && is_a(vm, owner_obj, "WillowGame.PopulationOpportunityDen")?
    {
        owner_is_den = true;
        parent_den_prop = read_opt_obj(vm, component, "ParentDenAI", WHAT)?.map(|(p, _)| p);
        let (_, _, items) = read_array(vm, owner_obj, "SharedThreatDens", WHAT)?;
        for item in items {
            match item {
                Value::Object(Some(shared_den)) => {
                    resident(vm, shared_den)?;
                    if let Some((_, Some(sc))) = read_opt_obj(vm, shared_den, "AIComponent", WHAT)? {
                        resident(vm, sc)?;
                        let _ = read_opt_bool(vm, sc, "bInitialized", WHAT)?;
                        let _ = read_opt_obj(vm, sc, "ParentDenAI", WHAT)?;
                    }
                    den_shared.push(shared_den);
                }
                Value::Object(None) => {}
                other => return Err(bad(WHAT, format!("SharedThreatDens entry holds {}, not an object", other.kind_name()))),
            }
        }
    }

    // Preflight blackboard lookup and fallback Allegiance field BEFORE any write.
    let blackboard_fn = if let (Some(game_obj), Some(_), Some(ai_obj)) = (willow_game, my_blackboard_prop, ai) {
        if let Some(f) = find_loaded_method_ro(vm, game_obj, "GetAIBlackboard")? {
            let alleg_fn = find_loaded_method_ro(vm, ai_obj, "GetAllegiance")?;
            if let Some(af) = alleg_fn {
                vm.check_call(af, Vec::new())?;
            }
            let fallback_alleg = if alleg_fn.is_none() {
                read_opt_obj(vm, ai_obj, "Allegiance", WHAT)?.and_then(|(_, o)| o)
            } else {
                None
            };
            vm.check_call(f, vec![Value::Object(fallback_alleg)])?;
            Some((f, alleg_fn, fallback_alleg))
        } else {
            None
        }
    } else {
        None
    };

    // Preflight AI's Pawn / Driver / AIComponent residency before any write (used by InitSequence).
    if let Some(ai_obj) = ai {
        resident(vm, ai_obj)?;
        let _ = resolve_init_sequence_pawn(vm, ai_obj, WHAT)?;
        if let Some((_, Some(c))) = read_opt_obj(vm, ai_obj, "AIComponent", WHAT)? {
            resident(vm, c)?;
        }
    }

    // Resolve template AIDefinition (preflight).
    let get_aidef_fn = match ai {
        Some(ai_obj) => find_loaded_method_ro(vm, ai_obj, "GetAIDefinition")?,
        None => None,
    };
    if let Some(f) = get_aidef_fn {
        vm.check_call(f, Vec::new())?;
    }

    let template_def_pre = if get_aidef_fn.is_none() {
        if let Some(ai_obj) = ai {
            if let Some((_, Some(ai_class))) = read_opt_obj(vm, ai_obj, "AIClass", WHAT)? {
                resident(vm, ai_class)?;
                read_opt_obj(vm, ai_class, "AIDef", WHAT)?.and_then(|(_, d)| d).or(existing_aidef)
            } else {
                existing_aidef
            }
        } else {
            None
        }
    } else {
        None
    };

    // If template_def is already known before any call, preflight its NodeList and action archetypes now.
    if let Some(tdef) = template_def_pre {
        preflight_aidef_for_init(vm, tdef, WHAT)?;
    }

    // --- Commit phase ---
    let entry = marks(vm);
    (|| -> Result<bool, VmError> {
        // WillowAIComponent prefix: MyBlackboard and MyWillowMind before base InitAI.
        if is_willow {
            if let (Some(game_obj), Some(bb_prop), Some((bb_fn, alleg_fn, fallback_alleg)), Some(ai_obj)) =
                (willow_game, my_blackboard_prop, blackboard_fn, ai)
            {
                let allegiance = if let Some(af) = alleg_fn {
                    vm.call(af, Some(ai_obj), vec![])?.ret
                } else {
                    Value::Object(fallback_alleg)
                };
                let bb = vm.call(bb_fn, Some(game_obj), vec![allegiance])?.ret;
                vm.space.write(component, PropAddr::scalar(bb_prop), bb)?;
            }
            if let (Some(m_prop), Some(owner_obj)) = (my_willow_mind_prop, willow_owner) {
                let wm = is_a(vm, owner_obj, "WillowGame.WillowMind")?.then_some(owner_obj);
                vm.space.write(component, PropAddr::scalar(m_prop), Value::Object(wm))?;
            }
        }

        // Base AIComponent.InitAI step 1: bInitialized = true.
        vm.space.write(component, PropAddr::scalar(init_prop), Value::Bool(true))?;

        // Step 2: require AI bound and templateDef non-None.
        let Some(ai_obj) = ai else {
            return Ok(true);
        };
        let template_def = if let Some(f) = get_aidef_fn {
            match vm.call(f, Some(ai_obj), vec![])?.ret {
                Value::Object(o) => o,
                other => {
                    return Err(bad(
                        WHAT,
                        format!("GetAIDefinition returned {}, not an object", other.kind_name()),
                    ));
                }
            }
        } else {
            template_def_pre
        };

        if let Some(tdef) = template_def {
            preflight_aidef_for_init(vm, tdef, WHAT)?;

            // Step 3: per-AI copy of templateDef stored in AIComponent.AIDef.
            let cloned_def = ow_combat::hit::copy_of(vm, tdef)?;
            vm.space.write(component, PropAddr::scalar(aidef_prop), Value::Object(Some(cloned_def)))?;

            // Step 4: copy templateDef.TargetingDef into AIComponent.TargetingDef.
            if let Some(tp) = targeting_prop
                && let Some((_, t_target)) = read_opt_obj(vm, tdef, "TargetingDef", WHAT)?
            {
                vm.space.write(component, PropAddr::scalar(tp), Value::Object(t_target))?;
            }

            // Step 5: walk NodeList in index order, cloning actions, setting fields, calling InitSequence and Init().
            let (nl_prop, _, mut nodes) = read_array(vm, cloned_def, "NodeList", WHAT)?;
            let parsed_tree = if let Some(first) = nodes.first()
                && struct_field_decl(vm, first, "Type", WHAT).is_ok()
            {
                Some(parse_tree_nodes(vm, &nodes)?)
            } else {
                None
            };
            let mut node_actions: Vec<Option<ObjRef>> = Vec::with_capacity(nodes.len());
            let mut created_actions: Vec<ObjRef> = Vec::new();
            for node in &mut nodes {
                // Write node.AI if present in node struct.
                if let Ok((ai_decl, _)) = struct_field_decl(vm, node, "AI", WHAT) {
                    let ai_val = match ai_decl.kind {
                        PropKind::Interface { .. } => Value::Interface(Some(ai_obj)),
                        _ => Value::Object(Some(ai_obj)),
                    };
                    set_field(vm, node, "AI", ai_val);
                }
                // Reset per-node tree fields.
                for (fname, val) in [
                    ("ActiveChild", -1),
                    ("NextActiveChild", -1),
                    ("LastRandomChild", -1),
                    ("NextSequentialChild", 0),
                ] {
                    if struct_field_decl(vm, node, fname, WHAT).is_ok() {
                        set_field(vm, node, fname, Value::Int(val));
                    }
                }
                if let Some(arch) = struct_obj(vm, node, "Action", WHAT)? {
                    let action = ow_combat::hit::copy_of(vm, arch)?;
                    set_field(vm, node, "Action", Value::Object(Some(action)));
                    let (a_init_prop, _) = read_bool(vm, action, "bInitialized", WHAT)?;
                    vm.space.write(action, PropAddr::scalar(a_init_prop), Value::Bool(true))?;
                    set_ai_field(vm, action, "AI", Some(ai_obj))?;
                    init_sequence(vm, ai_obj, action)?;
                    created_actions.push(action);
                    node_actions.push(Some(action));
                } else {
                    node_actions.push(None);
                }
            }
            vm.space.write(cloned_def, PropAddr::scalar(nl_prop), Value::Array(Rc::new(nodes)))?;

            // Register owners and in_flight BEFORE raising Init() (matching build()), so Init() and the trailing
            // forced state update share the exact Brains service used by tick_brain.
            let inserted_in_flight = {
                let service = brains(vm)?;
                let mut s = borrow(&service)?;
                for &action in &created_actions {
                    s.owners.insert(action, ai_obj);
                }
                s.in_flight.insert(ai_obj)
            };

            let init_and_update = (|| -> Result<(), VmError> {
                // Raise Init() on each created action in node order.
                for &action in &created_actions {
                    let init_fn = find_loaded_method_ro(vm, action, "Init")?
                        .ok_or_else(|| bad(WHAT, format!("{} declares no Init", path_of(vm, action))))?;
                    vm.call(init_fn, Some(action), vec![])?;
                }

                // Step 6: register Brain and run one forced periodic state update (`bForce = true`, sections 1.2 & 5.2)
                // when `component` belongs to a Mind with a Pawn and a valid Tree.
                let init_pawn = read_opt_obj(vm, ai_obj, "Pawn", WHAT)?.and_then(|(_, o)| o);
                let comp_matches_mind = match read_opt_obj(vm, ai_obj, "AIComponent", WHAT)? {
                    Some((_, Some(c))) => c == component,
                    _ => true,
                };
                if comp_matches_mind
                    && let (Some(pawn), Some(parsed)) = (init_pawn, parsed_tree)
                {
                    let mut actions = Vec::with_capacity(parsed.archetypes.len());
                    let mut rest_states = Vec::with_capacity(parsed.archetypes.len());
                    for (i, (kind, _)) in parsed.archetypes.into_iter().enumerate() {
                        let act = if kind == NodeKind::Action { node_actions[i] } else { None };
                        let rest = match act {
                            Some(a) => vm.space.heap.get(a)?.state,
                            None => None,
                        };
                        actions.push(act);
                        rest_states.push(rest);
                    }
                    let mut brain = Brain {
                        tree: parsed.tree,
                        actions,
                        can_run_if: parsed.can_run_if,
                        conditions: parsed.conditions,
                        rest_states,
                        last_tick_time: None,
                        pawn,
                        mind: ai_obj,
                    };
                    {
                        let service = brains(vm)?;
                        let mut s = borrow(&service)?;
                        s.failed_builds.remove(&ai_obj);
                        s.running.remove(&ai_obj);
                    }
                    let now = vm.clock.time_seconds();
                    let update_result = (|| -> Result<(), VmError> {
                        let snapshot = brain.clone();
                        brain.tree.state_update(&mut VmTree { vm, brain: &snapshot }, now)?;
                        let mut changes = Vec::new();
                        apply_finishes(vm, &mut brain, now, &mut changes)?;
                        if let Some(lsu_prop) = last_state_update_prop {
                            vm.space.write(component, PropAddr::scalar(lsu_prop), Value::Float(now))?;
                        }
                        super::vm::note_state_update(vm, ai_obj, now)?;
                        Ok(())
                    })();
                    put(vm, ai_obj, brain)?;
                    update_result?;
                }
                Ok(())
            })();

            if inserted_in_flight {
                borrow(&brains(vm)?)?.in_flight.remove(&ai_obj);
            }
            init_and_update?;
        }

        // WillowAIDenComponent: bind ParentDenAI (and side-table den-group) to an already-initialized SharedThreatDens
        // entry or self.
        if owner_is_den {
            let mut group_root = component;
            for shared_den in den_shared {
                if let Some((_, Some(sc))) = read_opt_obj(vm, shared_den, "AIComponent", WHAT)? {
                    let initialized = read_opt_bool(vm, sc, "bInitialized", WHAT)?.is_some_and(|(_, b)| b);
                    if initialized
                        && let Some(existing) = read_opt_obj(vm, sc, "ParentDenAI", WHAT)?
                            .and_then(|(_, o)| o)
                            .or_else(|| den_group(vm, sc))
                    {
                        group_root = existing;
                        break;
                    }
                }
            }
            if let Some(p) = parent_den_prop {
                vm.space.write(component, PropAddr::scalar(p), Value::Object(Some(group_root)))?;
            }
            let b = brains(vm)?;
            borrow(&b)?.den_groups.insert(component, group_root);
        }

        Ok(true)
    })()
    .map_err(|e| map_partial_writes(vm, entry, e))
}

/// Write-free, load-free preflight of `template_def` and all of its `NodeList[i].Action` archetypes.
fn preflight_aidef_for_init(vm: &Vm, template_def: ObjRef, what: &str) -> Result<(), VmError> {
    resident(vm, template_def)?;
    let _ = read_opt_obj(vm, template_def, "TargetingDef", what)?;
    let (_, _, nodes) = read_array(vm, template_def, "NodeList", what)?;
    if let Some(first) = nodes.first()
        && struct_field_decl(vm, first, "Type", what).is_ok()
    {
        let _ = parse_tree_nodes(vm, &nodes)?;
    }
    for node in &nodes {
        if let Some(arch) = struct_obj(vm, node, "Action", what)? {
            resident(vm, arch)?;
            let _ = read_bool(vm, arch, "bInitialized", what)?;
            let _ = read_obj_or_iface(vm, arch, "AI", what)?;
            let init_fn = find_loaded_method_ro(vm, arch, "Init")?
                .ok_or_else(|| bad(what, format!("{} declares no Init", path_of(vm, arch))))?;
            let declared = vm.function(init_fn).map_or(0, |d| d.params.len());
            if declared != 0 {
                return Err(bad(what, format!("{}.Init declares {declared} params, expected 0", path_of(vm, arch))));
            }
            vm.check_call(init_fn, Vec::new())?;
        }
    }
    Ok(())
}

/// Parsed structure of an `AIDefinition.NodeList` (read-only, load-free).
struct ParsedTree {
    tree: Tree,
    archetypes: Vec<(NodeKind, Option<ObjRef>)>,
    can_run_if: Vec<Option<ObjRef>>,
    conditions: Vec<Vec<Option<ObjRef>>>,
}

fn parse_tree_nodes(vm: &Vm, list: &[Value]) -> Result<ParsedTree, VmError> {
    let mut nodes = Vec::new();
    let (mut archetypes, mut can_run_if, mut conditions) = (Vec::new(), Vec::new(), Vec::new());
    for (i, data) in list.iter().enumerate() {
        let kind_byte = field(vm, data, "Type").map_or(0, |v| ow_combat::hit::access::integer(&v));
        let kind = u8::try_from(kind_byte)
            .ok()
            .and_then(NodeKind::of)
            .ok_or_else(|| error(format!("node {i} has the node type {kind_byte}")))?;
        let mut children = Vec::new();
        for c in ints(field(vm, data, "Children")) {
            children.push(usize::try_from(c).map_err(|_| error(format!("node {i} names child {c}")))?);
        }
        let mut n = Node::new(kind, children);
        n.has_resource = object_of(field(vm, data, "Resource")).is_some();
        let gate = object_of(field(vm, data, "CanRunIf"));
        n.has_can_run_if = gate.is_some();
        let conds: Vec<Option<ObjRef>> = field(vm, data, "Conditions")
            .and_then(|v| v.elements().map(<[Value]>::to_vec))
            .unwrap_or_default()
            .into_iter()
            .map(|v| object_of(Some(v)))
            .collect();
        n.conditions = conds.iter().map(Option::is_some).collect();
        n.timed_start = range(vm, data, "TimedStart");
        n.timed_reset = range(vm, data, "TimedReset");
        n.timed_fail = range(vm, data, "TimedFail");
        n.stop_if_cannot_run = field(vm, data, "bStopIfCannotRun").is_some_and(|v| truth(vm, &v));
        n.interrupt = field(vm, data, "bInterrupt").is_some_and(|v| truth(vm, &v));
        n.weights = field(vm, data, "Weights")
            .and_then(|v| v.elements().map(<[Value]>::to_vec))
            .unwrap_or_default()
            .iter()
            .map(|v| number(v) as f32)
            .collect();
        n.loop_count_max =
            ints(field(vm, data, "LoopCountMax")).into_iter().map(|x| i32::try_from(x).unwrap_or(i32::MAX)).collect();
        let archetype = object_of(field(vm, data, "Action"));
        n.has_action = archetype.is_some();
        nodes.push(n);
        archetypes.push((kind, archetype));
        can_run_if.push(gate);
        conditions.push(conds);
    }
    let tree = Tree::new(nodes)?;
    Ok(ParsedTree { tree, archetypes, can_run_if, conditions })
}

/// Whether `mind`'s `AIComponent` has already been initialized (`bInitialized == true`) in `ParityMode::Off`.
fn is_component_initialized_off(vm: &Vm, mind: ObjRef) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(false);
    }
    Ok(match read_opt_obj(vm, mind, "AIComponent", "InitAI")? {
        Some((_, Some(comp))) => {
            resident(vm, comp)?;
            read_opt_bool(vm, comp, "bInitialized", "InitAI")?.is_some_and(|(_, b)| b)
        }
        _ => false,
    })
}

fn read_tree_of(vm: &mut Vm, mind: ObjRef, pawn: ObjRef, aidef: ObjRef) -> Result<Brain, VmError> {
    let already_initialized = is_component_initialized_off(vm, mind)?;
    read_tree_of_inner(vm, mind, pawn, aidef, already_initialized)
}

fn read_tree_of_inner(
    vm: &mut Vm,
    mind: ObjRef,
    pawn: ObjRef,
    aidef: ObjRef,
    already_initialized: bool,
) -> Result<Brain, VmError> {
    let list = array(vm, aidef, "NodeList")?;
    // Parse and validate every node BEFORE allocating any clone (keeps failed builds write-free).
    let ParsedTree { tree, archetypes, can_run_if, conditions } = parse_tree_nodes(vm, &list)?;
    let mut actions = Vec::with_capacity(archetypes.len());
    if already_initialized {
        // Off: AIComponent is already initialized (`bInitialized == true`, per-AI AIDef and Actions already
        // cloned and Init()ed by `init_ai`). Adopt the existing per-AI actions without double-cloning.
        for (kind, action) in archetypes {
            actions.push(if kind == NodeKind::Action { action } else { None });
        }
    } else if vm.parity == ParityMode::Off {
        // Off (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md section 1.2, UNVERIFIED):
        // clone AIDef into a per-AI copy, populate per-AI Action copies in place in NodeList,
        // and initialize bInitialized, AI, and InitSequence fields.
        let cloned_def = ow_combat::hit::copy_of(vm, aidef)?;
        let mut cloned_list = array(vm, cloned_def, "NodeList")?;
        for (i, (kind, archetype)) in archetypes.into_iter().enumerate() {
            if let Some(node) = cloned_list.get_mut(i) {
                if let Ok((ai_decl, _)) = struct_field_decl(vm, node, "AI", "InitAI") {
                    let ai_val = match ai_decl.kind {
                        PropKind::Interface { .. } => Value::Interface(Some(mind)),
                        _ => Value::Object(Some(mind)),
                    };
                    set_field(vm, node, "AI", ai_val);
                }
                for (fname, val) in [
                    ("ActiveChild", -1),
                    ("NextActiveChild", -1),
                    ("LastRandomChild", -1),
                    ("NextSequentialChild", 0),
                ] {
                    if struct_field_decl(vm, node, fname, "InitAI").is_ok() {
                        set_field(vm, node, fname, Value::Int(val));
                    }
                }
            }
            let action = match archetype {
                Some(a) if kind == NodeKind::Action => {
                    let made = ow_combat::hit::copy_of(vm, a)?;
                    if let Some(node) = cloned_list.get_mut(i) {
                        set_field(vm, node, "Action", Value::Object(Some(made)));
                    }
                    if has_prop(vm, made, "bInitialized")? {
                        let (p, _) = read_bool(vm, made, "bInitialized", "InitAI")?;
                        vm.space.write(made, PropAddr::scalar(p), Value::Bool(true))?;
                    }
                    set_ai_field(vm, made, "AI", Some(mind))?;
                    init_sequence(vm, mind, made)?;
                    Some(made)
                }
                _ => None,
            };
            actions.push(action);
        }
        set(vm, cloned_def, "NodeList", Value::Array(Rc::new(cloned_list)))?;
        if let Some(component) = object(vm, mind, "AIComponent")? {
            set(vm, component, "AIDef", Value::Object(Some(cloned_def)))?;
            if has_prop(vm, component, "bInitialized")? {
                let (p, _) = read_bool(vm, component, "bInitialized", "InitAI")?;
                vm.space.write(component, PropAddr::scalar(p), Value::Bool(true))?;
            }
            set_ai_field(vm, component, "AI", Some(mind))?;
            if has_prop(vm, component, "MyWillowMind")? {
                set(vm, component, "MyWillowMind", Value::Object(Some(mind)))?;
            }
        }
    } else {
        for (kind, archetype) in archetypes {
            let action = match archetype {
                Some(a) if kind == NodeKind::Action => {
                    let made = ow_combat::hit::copy_of(vm, a)?;
                    set(vm, made, "MyWillowPawn", Value::Object(Some(pawn)))?;
                    set(vm, made, "MyWillowMind", Value::Object(Some(mind)))?;
                    Some(made)
                }
                _ => None,
            };
            actions.push(action);
        }
    }
    let rest_states = vec![None; actions.len()];
    Ok(Brain { tree, actions, can_run_if, conditions, rest_states, last_tick_time: None, pawn, mind })
}

/// The tree's world over the VM ([`TreeWorld`]).
struct VmTree<'a> {
    vm: &'a mut Vm,
    brain: &'a Brain,
}

impl VmTree<'_> {
    fn action(&self, node: usize) -> Result<ObjRef, VmError> {
        self.brain
            .actions
            .get(node)
            .copied()
            .flatten()
            .ok_or_else(|| error(format!("node {node} has no action object")))
    }

    fn event(&mut self, node: usize, name: &str, args: Vec<Value>) -> Result<Option<Value>, VmError> {
        let action = self.action(node)?;
        event(self.vm, action, name, args).map(Some)
    }
}

impl TreeWorld for VmTree<'_> {
    fn rand(&mut self) -> f32 {
        // The engine's integer random divided by 32768 (G26).
        f32::from(self.vm.rng.crt(CrtStream::AiDecision).rand15()) / 32768.0
    }

    fn evaluate(&mut self, node: usize, gate: Gate) -> Result<bool, VmError> {
        let evaluator = match gate {
            Gate::CanRunIf => self.brain.can_run_if.get(node).copied().flatten(),
            Gate::Condition(i) => self.brain.conditions.get(node).and_then(|c| c.get(i)).copied().flatten(),
        };
        let Some(evaluator) = evaluator else {
            return Ok(true);
        };
        let evaluator = ow_combat::hit::access::loaded(self.vm, evaluator)?;
        match call_method(self.vm, evaluator, "Evaluate", vec![Value::Object(Some(self.brain.pawn))])? {
            Some(v) => Ok(truth(self.vm, &v)),
            None => Err(NotYet::not_read(
                format!("the evaluator {} has no Evaluate", ow_combat::hit::access::class_name(self.vm, evaluator)),
                RECORD_MELEE,
            )
            .into()),
        }
    }

    fn can_run(&mut self, node: usize) -> Result<Option<String>, VmError> {
        let answer = self.event(node, "CanRun", vec![])?;
        Ok(match answer {
            Some(Value::Name(n)) => {
                let text = self.vm.space.names.text(n).into_owned();
                (!text.eq_ignore_ascii_case("None")).then_some(text)
            }
            _ => None,
        })
    }

    fn start(&mut self, node: usize) -> Result<(), VmError> {
        let action = self.action(node)?;
        if self.vm.parity == ParityMode::Off {
            // Off (section 1.2): clear bDoWorkFinished and set CurrentState before raising Start,
            // so IsRunning() is true during Start().
            let entry = marks(self.vm);
            if has_prop(self.vm, action, "bDoWorkFinished")? {
                let (p, _) = read_bool(self.vm, action, "bDoWorkFinished", "StartState")?;
                self.vm.space.write(action, PropAddr::scalar(p), Value::Bool(false))?;
            }
            set_running(self.vm, self.brain.mind, Some(Running::Action(action)))?;
            sync_current_state_dummy(self.vm, self.brain.mind, 1)
                .map_err(|e| map_partial_writes(self.vm, entry, e))?;
            self.event(node, "Start", vec![])
                .map(|_| ())
                .map_err(|e| map_partial_writes(self.vm, entry, e))
        } else {
            set_running(self.vm, self.brain.mind, Some(Running::Changing(action)))?;
            let result = self.event(node, "Start", vec![]).map(|_| ());
            set_running(self.vm, self.brain.mind, Some(Running::Action(action)))?;
            result
        }
    }

    fn stop(&mut self, node: usize, _failed: bool) -> Result<(), VmError> {
        let action = self.action(node)?;
        let service = brains(self.vm)?;
        if self.vm.parity == ParityMode::Off {
            // Off (section 1.3): clear CurrentState before calling Stop (so IsRunning() is false during Stop).
            let entry = marks(self.vm);
            set_running(self.vm, self.brain.mind, None)?;
            let mut cleared_dummy = false;
            let result = (|| -> Result<(), VmError> {
                sync_current_state_dummy(self.vm, self.brain.mind, 0)?;
                cleared_dummy = true;
                self.event(node, "Stop", vec![])?;
                if owner_is_live(self.vm, self.brain.mind)? {
                    if has_prop(self.vm, action, "bInitialized")?
                        && read_bool(self.vm, action, "bInitialized", "StopState")?.1
                        && has_prop(self.vm, action, "bInAtomicSection")?
                    {
                        let (p, _) = read_bool(self.vm, action, "bInAtomicSection", "StopState")?;
                        self.vm.space.write(action, PropAddr::scalar(p), Value::Bool(false))?;
                    }
                    goto_state_auto(self.vm, action)?;
                }
                Ok(())
            })()
            .map_err(|e| map_partial_writes(self.vm, entry, e));
            if result.is_err() {
                // Keep adapter bookkeeping in sync with tree.current when Stop errored.
                if cleared_dummy {
                    let _ = sync_current_state_dummy(self.vm, self.brain.mind, 1);
                }
                match borrow(&service) {
                    Ok(mut s) => {
                        s.running.insert(self.brain.mind, Running::Action(action));
                    }
                    Err(e) => return result.and(Err(e)),
                }
            }
            return result;
        }
        set_running(self.vm, self.brain.mind, Some(Running::Changing(action)))?;
        let result = (|| {
            self.event(node, "Stop", vec![])?;
            // The engine's "back to the default state" call after Stop is not read (NATIVE_AI_AWARENESS.md, "Not read
            // yet"): an action that Stop left in its rest state needs nothing more; any other is NotYet.
            let now_in = self.vm.space.heap.get(action)?.state;
            let rest = self.brain.rest_states.get(node).copied().flatten();
            if now_in != rest {
                let text =
                    |vm: &Vm, n: Option<NameId>| n.map_or("none".to_string(), |n| vm.space.names.text(n).into_owned());
                return Err(NotYet::not_read(
                    format!(
                        "the action default-state call at state stop: {} is in state {} after Stop, not {}",
                        ow_combat::hit::access::class_name(self.vm, action),
                        text(self.vm, now_in),
                        text(self.vm, rest)
                    ),
                    RECORD_AWARENESS,
                )
                .into());
            }
            Ok(())
        })();
        // No service borrow crosses a VM call. Restore only adapter bookkeeping, never script side effects.
        let running = result.as_ref().err().map(|_| Running::Action(action));
        match borrow(&service) {
            Ok(mut s) => {
                if let Some(running) = running {
                    s.running.insert(self.brain.mind, running);
                } else {
                    s.running.remove(&self.brain.mind);
                }
            }
            Err(e) => return result.and(Err(e)),
        }
        result
    }

    /// Periodic update locked check: in Off, `bInitialized && bInAtomicSection` (section 1.4, UNVERIFIED);
    /// under Reference, unchanged (`NotYet` when `bInAtomicSection` is set).
    fn locked(&mut self, node: usize) -> Result<bool, VmError> {
        let action = self.action(node)?;
        if self.vm.parity == ParityMode::Off {
            resident(self.vm, action)?;
            let (_, init) = read_bool(self.vm, action, "bInitialized", "AIComponent.locked")?;
            let (_, atomic) = read_bool(self.vm, action, "bInAtomicSection", "AIComponent.locked")?;
            return Ok(init && atomic);
        }
        match get(self.vm, action, "bInAtomicSection")? {
            Some(v) if !truth(self.vm, &v) => Ok(false),
            Some(_) => Err(NotYet::not_read(
                format!(
                    "whether the running action {} is locked: it is in an atomic section (the non-interruptible flag, \
                     the note's reading), and which flag is the update's \"running\" flag is not read",
                    ow_combat::hit::access::class_name(self.vm, action)
                ),
                RECORD_ACTIONS,
            )
            .into()),
            None => Err(NotYet::not_read(
                format!(
                    "whether the running action {} is locked: its class declares no bInAtomicSection",
                    ow_combat::hit::access::class_name(self.vm, action)
                ),
                RECORD_ACTIONS,
            )
            .into()),
        }
    }
}

/// What one brain tick did.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BrainReport {
    /// Part 1's tick.
    pub awareness: TickReport,
    /// The `Target_*` events sent, with the action nodes that got them in order.
    pub events: Vec<(String, Vec<usize>)>,
    /// Starts and stops, in order.
    pub changes: Vec<Change>,
    /// Whether the brain was built in this tick.
    pub built: bool,
}

/// What [`dry_select`] found: the leaf picked, if any, and each action node's `CanRun` failure name by node index.
pub type DrySelection = (Option<usize>, Vec<(usize, String)>);

/// The leaf the selection pass picks for `mind` now, and each action node's `CanRun` failure name, without starting
/// anything (for a report: the state update selects only once the running action is not locked, [`LOCK`]). The
/// selection's own writes (the next active children, the failure names) stay, as a selection pass leaves them.
pub fn dry_select(vm: &mut Vm, mind: ObjRef) -> Result<DrySelection, VmError> {
    let Some(mut brain) = take(vm, mind)? else {
        return Err(error("dry_select: the mind's brain is not built".to_string()));
    };
    let now = vm.clock.time_seconds();
    let snapshot = brain.clone();
    let picked = brain.tree.select(&mut VmTree { vm, brain: &snapshot }, now);
    let fails =
        brain.tree.nodes.iter().enumerate().filter_map(|(i, n)| n.action_fail_name.clone().map(|f| (i, f))).collect();
    put(vm, mind, brain)?;
    Ok((picked?, fails))
}

/// Raises the script event `name` on `action` with `args`. An action class without the event is an error (every
/// `ActionSequence` declares its events), and so is an event that declares other parameters than `args` fills: no
/// parameter is left to default silently. In the installed packages `Init`, `Start`, `Stop`, `Update` and `CanRun`
/// take none (`ActionSequence` and every override; checked with `research/script_disasm.py`) and `ActivateEvent` takes
/// the event name. Script that needs the frame time reads `WorldInfo.DeltaSeconds`, the world's to set, not this
/// adapter's. Nothing writes it yet (no map load), so that script reads the class default: the frame time action
/// script sees is UNVERIFIED until the world sets it.
fn event(vm: &mut Vm, action: ObjRef, name: &str, args: Vec<Value>) -> Result<Value, VmError> {
    let class = vm.space.heap.get(action)?.class;
    let state = vm.space.heap.get(action)?.state;
    let Some(f) = vm.find_method(class, name, state)? else {
        return Err(error(format!("the action {} has no {name}", ow_combat::hit::access::class_name(vm, action))));
    };
    let declared = vm.function(f).map_or(0, |d| d.params.len());
    if declared != args.len() {
        return Err(error(format!(
            "the action {}: {name} declares {declared} parameters and the adapter passes {}",
            ow_combat::hit::access::class_name(vm, action),
            args.len()
        )));
    }
    Ok(vm.call(f, Some(action), args)?.ret)
}

fn take(vm: &mut Vm, mind: ObjRef) -> Result<Option<Brain>, VmError> {
    let b = brains(vm)?;
    Ok(borrow(&b)?.brains.remove(&mind))
}

fn put(vm: &mut Vm, mind: ObjRef, brain: Brain) -> Result<(), VmError> {
    let b = brains(vm)?;
    borrow(&b)?.brains.insert(mind, brain);
    Ok(())
}

/// How many queued `Finish` calls one application may run per node of the tree (a Rust-only bound: an action whose
/// `Start` calls `Finish` at once, with no `TimedReset`, is selected and finishes again for ever).
const FINISHES_PER_NODE: usize = 4;

/// Applies the queued `Finish` calls of `brain`'s actions, at most [`FINISHES_PER_NODE`] per node of the tree; past
/// that, an error naming the action, and the queue of `brain`'s actions is dropped.
fn apply_finishes(vm: &mut Vm, brain: &mut Brain, now: f32, changes: &mut Vec<Change>) -> Result<(), VmError> {
    let limit = brain.tree.nodes.len().saturating_mul(FINISHES_PER_NODE).max(FINISHES_PER_NODE);
    let mut applied = 0usize;
    loop {
        let next = {
            let b = brains(vm)?;
            let mut b = borrow(&b)?;
            let at = b.finishes.iter().position(|(a, _)| brain.actions.contains(&Some(*a)));
            at.map(|i| b.finishes.remove(i))
        };
        let Some((action, failed)) = next else {
            return Ok(());
        };
        let Some(node) = brain.actions.iter().position(|a| *a == Some(action)) else {
            continue;
        };
        applied += 1;
        if applied > limit {
            let b = brains(vm)?;
            borrow(&b)?.finishes.retain(|(a, _)| !brain.actions.contains(&Some(*a)));
            return Err(error(format!(
                "more than {limit} Finish calls of this brain's actions in one tick, the last from {} (node {node}): an \
                 action whose script calls Finish at once and that the tree selects again (no TimedReset) would never \
                 settle",
                ow_combat::hit::access::class_name(vm, action)
            )));
        }
        let snapshot = brain.clone();
        let change = brain.tree.finish(&mut VmTree { vm, brain: &snapshot }, now, node, failed)?;
        changes.push(change);
    }
}

/// Keeps `AIComponent.CurrentState.Dummy` in sync with `Brains.running` in Off when `CurrentState.Dummy` is declared.
fn sync_current_state_dummy(vm: &mut Vm, mind: ObjRef, dummy: i32) -> Result<(), VmError> {
    let Some((_, Some(comp))) = read_opt_obj(vm, mind, "AIComponent", "StartState")? else {
        return Ok(());
    };
    if !has_prop(vm, comp, "CurrentState")? {
        return Ok(());
    }
    if let Ok((p, _, mut st)) = read_struct(vm, comp, "CurrentState", "StartState")
        && struct_int(vm, &st, "Dummy", "StartState").is_ok()
    {
        set_field(vm, &mut st, "Dummy", Value::Int(dummy));
        vm.space.write(comp, PropAddr::scalar(p), st)?;
    }
    Ok(())
}

/// Whether `mind`'s component `Owner` (or `mind` itself when `Owner` is not declared on a toy component)
/// is set and neither `bDeleteMe` nor destroyed (section 1.3 step 3, UNVERIFIED).
fn owner_is_live(vm: &Vm, mind: ObjRef) -> Result<bool, VmError> {
    let owner = match read_opt_obj(vm, mind, "AIComponent", "StopState")? {
        Some((_, Some(comp))) => match read_opt_obj(vm, comp, "Owner", "StopState")? {
            Some((_, o)) => o,
            None => Some(mind),
        },
        _ => Some(mind),
    };
    let Some(owner) = owner else {
        return Ok(false);
    };
    let obj = vm.space.heap.get(owner)?;
    if obj.destroyed {
        return Ok(false);
    }
    if let Some((_, true)) = read_opt_bool(vm, owner, "bDeleteMe", "StopState")? {
        return Ok(false);
    }
    Ok(true)
}

/// Looks up `Core.Object.GotoState` without failing on minimal toy directories that omit `Core.upk`, while
/// propagating real package load/corruption errors (`dialog_templates.rs` `StoreError::PackageNotFound` pattern).
fn find_goto_state_if_present(vm: &mut Vm) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    const GOTO_STATE: &str = "Core.Object.GotoState";
    if vm.defs.packages().root().as_os_str().is_empty() {
        return vm.find_function_if_any(GOTO_STATE);
    }
    let pkg = ow_core::PackageName::parse("Core")
        .map_err(|e| bad(GOTO_STATE, format!("invalid package name: {e}")))?;
    let pkg_present = {
        let (_, store) = vm.defs.code_mut();
        match store.load(&pkg) {
            Ok(_) => true,
            Err(ow_package::store::StoreError::PackageNotFound(_)) => false,
            Err(e) => return Err(bad(GOTO_STATE, format!("{e}"))),
        }
    };
    if pkg_present {
        vm.find_function_if_any(GOTO_STATE)
    } else {
        match vm.find_function_if_any(GOTO_STATE) {
            Ok(id) => Ok(id),
            Err(_) => Ok(None),
        }
    }
}

/// Calls `action.GotoState('Auto', '', false, false)` through the VM state machine in Off (section 1.3, UNVERIFIED).
fn goto_state_auto(vm: &mut Vm, action: ObjRef) -> Result<(), VmError> {
    if let Some(f) = find_goto_state_if_present(vm)?
        && vm.is_bound(f)
    {
        let auto_name = vm.space.names.intern("Auto");
        vm.call(
            f,
            Some(action),
            vec![
                Value::Name(auto_name),
                Value::Name(NameId::NONE),
                Value::Bool(false),
                Value::Bool(false),
            ],
        )?;
        return Ok(());
    }
    // Minimal synthetic fixtures without Core.Object.GotoState / state exports: clear active state to None.
    vm.space.heap.get_mut(action)?.state = None;
    Ok(())
}

/// One AI tick of `mind` at the VM's world time (module documentation).
pub fn tick_brain(vm: &mut Vm, host: &mut dyn Host, mind: ObjRef, globals: ObjRef) -> Result<BrainReport, VmError> {
    tick_brain_inner(vm, host, mind, globals, None)
}

/// One AI tick of `mind` with an explicit raw `delta` (seconds) for Off's tree-action state step
/// (section 2.3, UNVERIFIED).
pub fn tick_brain_with_delta(
    vm: &mut Vm,
    host: &mut dyn Host,
    mind: ObjRef,
    globals: ObjRef,
    delta: f32,
) -> Result<BrainReport, VmError> {
    if !delta.is_finite() || delta < 0.0 {
        return Err(bad("tick_brain_with_delta", format!("delta must be finite and non-negative, got {delta}")));
    }
    tick_brain_inner(vm, host, mind, globals, Some(delta))
}

fn tick_brain_inner(
    vm: &mut Vm,
    host: &mut dyn Host,
    mind: ObjRef,
    globals: ObjRef,
    explicit_delta: Option<f32>,
) -> Result<BrainReport, VmError> {
    // In flight while built or ticked: script callbacks see that the mind has a brain (review r3 of #429).
    borrow(&brains(vm)?)?.in_flight.insert(mind);
    let result = tick_brain_held(vm, host, mind, globals, explicit_delta);
    borrow(&brains(vm)?)?.in_flight.remove(&mind);
    result
}

fn tick_brain_held(
    vm: &mut Vm,
    host: &mut dyn Host,
    mind: ObjRef,
    globals: ObjRef,
    explicit_delta: Option<f32>,
) -> Result<BrainReport, VmError> {
    let mut report = BrainReport::default();
    let now = vm.clock.time_seconds();
    let mut brain = match take(vm, mind)? {
        Some(b) => b,
        None => {
            // Not kept: these can stop being true (module documentation, step 1).
            let (pawn, aidef) = setup(vm, mind)?;
            let known = borrow(&brains(vm)?)?
                .failed_builds
                .get(&mind)
                .filter(|(p, d, _)| (*p, *d) == (pawn, aidef))
                .map(|(_, _, e)| e.clone());
            if let Some(e) = known {
                return Err(e);
            }
            match build(vm, mind, pawn, aidef) {
                Ok(b) => {
                    borrow(&brains(vm)?)?.failed_builds.remove(&mind);
                    report.built = true;
                    b
                }
                Err(e) => {
                    borrow(&brains(vm)?)?.failed_builds.insert(mind, (pawn, aidef, e.clone()));
                    return Err(e);
                }
            }
        }
    };
    let delta = explicit_delta.unwrap_or_else(|| {
        let d = brain.last_tick_time.map_or(now.max(0.0), |prev| (now - prev).max(0.0));
        if d.is_finite() { d } else { 0.0 }
    });
    let result = tick_with(vm, host, mind, globals, now, delta, &mut brain, &mut report);
    brain.last_tick_time = Some(now);
    put(vm, mind, brain)?;
    result.map(|()| report)
}

/// The brain of `mind` for `pawn` and `aidef`: the tree read, `Init` raised on each action, each action's rest state
/// noted. A failure is kept by [`tick_brain`] with the pawn and `AIDef`, so the archetypes are not copied again each
/// tick.
fn build(vm: &mut Vm, mind: ObjRef, pawn: ObjRef, aidef: ObjRef) -> Result<Brain, VmError> {
    let already_initialized = is_component_initialized_off(vm, mind)?;
    let mut b = read_tree_of_inner(vm, mind, pawn, aidef, already_initialized)?;
    {
        let service = brains(vm)?;
        let mut s = borrow(&service)?;
        // Init may query this action or another created action. Register all of them first;
        // release the service borrow before invoking any script callback.
        for action in b.actions.iter().flatten() {
            s.owners.insert(*action, mind);
        }
    }
    if !already_initialized {
        for action in b.actions.iter().flatten() {
            event(vm, *action, "Init", vec![])?;
        }
    }
    for (i, action) in b.actions.iter().enumerate() {
        if let Some(a) = action {
            b.rest_states[i] = vm.space.heap.get(*a)?.state;
        }
    }
    Ok(b)
}

/// What `mind`'s tree runs, as the natives see it ([`LOCK`]); `None` for nothing.
fn set_running(vm: &mut Vm, mind: ObjRef, what: Option<Running>) -> Result<(), VmError> {
    let service = brains(vm)?;
    let mut s = borrow(&service)?;
    match what {
        Some(r) => s.running.insert(mind, r),
        None => s.running.remove(&mind),
    };
    Ok(())
}

/// Evaluates `OnHold()` for `mind`'s component during `tick_with` in Off (includes hard-attached parent holds
/// when the component is a full `WillowAIComponent` declaring `Owner` and `CurrentTarget`).
fn component_on_hold_off(vm: &Vm, mind: ObjRef) -> Result<bool, VmError> {
    if let Some((_, Some(comp))) = read_opt_obj(vm, mind, "AIComponent", "AIComponent.Tick")?
        && is_a(vm, comp, "WillowGame.WillowAIComponent")?
        && has_prop(vm, comp, "Owner")?
        && has_prop(vm, comp, "CurrentTarget")?
    {
        return willow_on_hold_eval(vm, comp, 0, &mut Vec::new());
    }
    Ok(state(vm, mind).is_some_and(|s| s.on_hold))
}

#[allow(clippy::too_many_arguments)]
fn tick_with(
    vm: &mut Vm,
    host: &mut dyn Host,
    mind: ObjRef,
    globals: ObjRef,
    now: f32,
    delta: f32,
    brain: &mut Brain,
    report: &mut BrainReport,
) -> Result<(), VmError> {
    report.awareness = tick_mind(vm, host, mind, globals)?;
    let on_hold = if vm.parity == ParityMode::Off {
        component_on_hold_off(vm, mind)?
    } else {
        state(vm, mind).is_some_and(|s| s.on_hold)
    };
    if on_hold {
        // Off (section 1.2): AIComponent.Tick while on hold calls StopState(bFailed = true).
        // Reference keeps the earlier bFailed = false behavior unchanged.
        let failed = vm.parity == ParityMode::Off;
        let snapshot = brain.clone();
        if let Some(leaf) = brain.tree.stop_state(&mut VmTree { vm, brain: &snapshot }, now, failed)? {
            report.changes.push(Change { stopped: Some((leaf, failed)), ..Change::default() });
        }
        return Ok(());
    }
    for effect in report.awareness.effects.clone() {
        let (name, target) = match effect {
            Effect::TimedStartsReArmed => {
                let snapshot = brain.clone();
                brain.tree.rearm_timed_starts(&mut VmTree { vm, brain: &snapshot }, now);
                continue;
            }
            Effect::TargetLost(t) => ("Target_Lost", t),
            Effect::TargetAcquired(t) => ("Target_Acquired", t),
            _ => continue,
        };
        let _ = target;
        // The running action first, then every other action in node order (L8).
        let mut order: Vec<usize> = brain.tree.current.into_iter().collect();
        order.extend((0..brain.actions.len()).filter(|&i| brain.actions[i].is_some() && Some(i) != brain.tree.current));
        let name_value = Value::Name(vm.space.names.intern(name));
        for &node in &order {
            if let Some(action) = brain.actions[node] {
                event(vm, action, "ActivateEvent", vec![name_value.clone()])?;
            }
        }
        report.events.push((name.to_string(), order));
    }
    // A Finish called from an event handler takes effect before the running action's Update (review r1 L6).
    apply_finishes(vm, brain, now, &mut report.changes)?;
    if let Some(leaf) = brain.tree.current
        && let Some(action) = brain.actions[leaf]
    {
        event(vm, action, "Update", vec![])?;
        apply_finishes(vm, brain, now, &mut report.changes)?;
        // Off (section 2.3): UpdateState(DeltaTime) raises Update(), re-checks CurrentState/Action,
        // then runs the tree-action state step with raw DeltaTime (no StoredDeltaTime, no ParentSequence notice).
        if vm.parity == ParityMode::Off
            && brain.tree.current == Some(leaf)
            && brain.actions[leaf] == Some(action)
        {
            super::movement::step_tree_action(vm, action, delta)?;
            apply_finishes(vm, brain, now, &mut report.changes)?;
        }
    } else {
        apply_finishes(vm, brain, now, &mut report.changes)?;
    }
    let snapshot = brain.clone();
    let timed = brain.tree.timed_fail_tick(&mut VmTree { vm, brain: &snapshot }, now)?;
    if timed != Change::default() {
        report.changes.push(timed);
    }
    if report.awareness.state_update {
        let snapshot = brain.clone();
        let change = brain.tree.state_update(&mut VmTree { vm, brain: &snapshot }, now)?;
        if change != Change::default() {
            report.changes.push(change);
        }
        apply_finishes(vm, brain, now, &mut report.changes)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// The natives
// ---------------------------------------------------------------------------------------------------------------

pub const FINISH: &str = "GearboxFramework.ActionSequence.Finish";
pub const TRIGGER_BEHAVIOR: &str = "GearboxFramework.ActionSequence.TriggerBehavior";
pub const READ_AS_ANALYST: [&str; 7] = [
    "GearboxFramework.ActionSequence.StartAtomic",
    "GearboxFramework.ActionSequence.StopAtomic",
    "GearboxFramework.ActionSequence.IsAtomic",
    "GearboxFramework.ActionSequence.IsRunning",
    "GearboxFramework.ActionSequence.IsActionReadyToFinish",
    "GearboxFramework.ActionSequence.RangeIsValid",
    "GearboxFramework.ActionSequence.GetRangeValue",
];
pub const LATENT_MOVES: [&str; 5] = [
    "WillowGame.WillowActionSequencePawn.FollowPath",
    "WillowGame.WillowActionSequencePawn.WaitForPath",
    "WillowGame.WillowActionSequencePawn.FinishPath",
    "WillowGame.WillowActionSequencePawn.WaitForPawnToTurn",
    "WillowGame.WillowActionSequencePawn.WaitForPawnToStop",
];

/// `WillowAIComponent`'s replacements of the base hold kind (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md section 1.1;
/// Off implements hard-attach parent delegation + `SetLookAtTarget`; Reference keeps the base rule unchanged).
pub const WILLOW_BASE_KIND: [&str; 3] = [
    "WillowGame.WillowAIComponent.Hold",
    "WillowGame.WillowAIComponent.Release",
    "WillowGame.WillowAIComponent.OnHold",
];

/// Native `InitAI` entry points bound in `ParityMode::Off` when declared.
pub const INIT_AI_PATHS: [&str; 3] = [
    "GearboxFramework.AIComponent.InitAI",
    "WillowGame.WillowAIComponent.InitAI",
    "WillowGame.WillowAIDenComponent.InitAI",
];

/// Native `InitSequence` entry points bound in `ParityMode::Off` when declared.
pub const INIT_SEQUENCE_PATHS: [&str; 2] = [
    "GearboxFramework.GearboxMind.InitSequence",
    "WillowGame.WillowMind.InitSequence",
];

/// `WillowAIPawn.GetParent()` and `WillowPawn.GetParent()` (section 1.1, UNVERIFIED in game), read-only & load-free.
fn willow_ai_pawn_get_parent(vm: &Vm, pawn: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    resident(vm, pawn)?;
    if is_a(vm, pawn, "WillowGame.WillowAIPawn")? {
        // 1. SpawnParent (returned by reference without dereferencing).
        if let Some((_, Some(sp))) = read_opt_obj(vm, pawn, "SpawnParent", what)? {
            return Ok(Some(sp));
        }
        // 2. BodyClass.bOnlyDisplayParentInfoWhileAttached && Base is a WillowPawn (load-free IsA, no deref).
        if let Some((_, Some(body_class))) = read_opt_obj(vm, pawn, "BodyClass", what)? {
            resident(vm, body_class)?;
            if let Some((_, true)) = read_opt_bool(vm, body_class, "bOnlyDisplayParentInfoWhileAttached", what)?
                && let Some((_, Some(base))) = read_opt_obj(vm, pawn, "Base", what)?
                && is_a(vm, base, "WillowGame.WillowPawn")?
            {
                return Ok(Some(base));
            }
        }
    }
    // 3. Fallback: WillowPawn.GetParent().
    if let Some((_, Some(_veh))) = read_opt_obj(vm, pawn, "DrivenVehicle", what)? {
        return Err(NotYet::not_read(
            "WillowPawn.GetParent with DrivenVehicle set: vehicle live-driver presence virtuals",
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }
    if let Some((_, Some(owner))) = read_opt_obj(vm, pawn, "Owner", what)?
        && is_a(vm, owner, "WillowGame.WillowPawn")?
    {
        return Ok(Some(owner));
    }
    Ok(None)
}

/// Validates a `WillowAIComponent` receiver and its `Holds` element struct (`HoldName`, `Tag`), `Owner`, and
/// `CurrentTarget` without writing or loading.
fn preflight_willow_hold_component(
    vm: &Vm,
    comp: ObjRef,
    what: &str,
) -> Result<(ow_object::ids::PropId, PropKind, Vec<Value>, Option<ObjRef>), VmError> {
    resident(vm, comp)?;
    if !is_a(vm, comp, "WillowGame.WillowAIComponent")? {
        return Err(bad(what, format!("{} is not a WillowAIComponent", path_of(vm, comp))));
    }
    let (holds_prop, elem_kind, holds) = read_array(vm, comp, "Holds", what)?;
    let PropKind::Struct(sid) = elem_kind else {
        return Err(bad(what, "Holds elements are not a struct".to_string()));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, "Holds struct layout missing"))?;
    let hn_id = vm.space.names.find("HoldName").ok_or_else(|| bad(what, "Holds struct declares no HoldName"))?;
    let tg_id = vm.space.names.find("Tag").ok_or_else(|| bad(what, "Holds struct declares no Tag"))?;
    let (_, hn_decl) = layout.field(hn_id).ok_or_else(|| bad(what, "Holds struct declares no HoldName"))?;
    let (_, tg_decl) = layout.field(tg_id).ok_or_else(|| bad(what, "Holds struct declares no Tag"))?;
    if !matches!(hn_decl.kind, PropKind::Name) || hn_decl.array_dim != 1 {
        return Err(bad(what, "Holds.HoldName is not declared as a scalar Name"));
    }
    if !matches!(tg_decl.kind, PropKind::Object { .. }) || tg_decl.array_dim != 1 {
        return Err(bad(what, "Holds.Tag is not declared as a scalar Object"));
    }
    let (_, owner) = read_obj(vm, comp, "Owner", what)?;
    let _ = read_obj(vm, comp, "CurrentTarget", what)?;
    Ok((holds_prop, elem_kind, holds, owner))
}

/// `WillowAIComponent.OnHold()` (section 1.1, UNVERIFIED in game): hard-attach parent delegation with cycle/depth
/// bound `PARENT_DEPTH`, falling back to `!Holds.is_empty()`. Read-only and load-free.
fn willow_on_hold_eval(vm: &Vm, comp: ObjRef, depth: usize, visited: &mut Vec<ObjRef>) -> Result<bool, VmError> {
    const WHAT: &str = "WillowAIComponent.OnHold";
    if depth >= PARENT_DEPTH || visited.contains(&comp) {
        return Err(bad(WHAT, format!("hard-attach parent chain loops or exceeds depth {PARENT_DEPTH}")));
    }
    visited.push(comp);
    resident(vm, comp)?;
    if depth == 0 || is_a(vm, comp, "WillowGame.WillowAIComponent")? {
        let (_, _, holds, owner) = preflight_willow_hold_component(vm, comp, WHAT)?;
        if let Some(owner_obj) = owner
            && is_a(vm, owner_obj, "WillowGame.WillowMind")?
        {
            resident(vm, owner_obj)?;
            if let Some(pawn) = read_obj(vm, owner_obj, "MyWillowPawn", WHAT)?.1 {
                resident(vm, pawn)?;
                let (_, hard_attach) = read_bool(vm, pawn, "bHardAttach", WHAT)?;
                if hard_attach
                    && let Some(parent_obj) = willow_ai_pawn_get_parent(vm, pawn, WHAT)?
                    && is_a(vm, parent_obj, "WillowGame.WillowAIPawn")?
                {
                    resident(vm, parent_obj)?;
                    if let Some(parent_mind) = read_obj(vm, parent_obj, "MyWillowMind", WHAT)?.1 {
                        resident(vm, parent_mind)?;
                        if let Some(parent_comp) = read_obj(vm, parent_mind, "AIComponent", WHAT)?.1
                            && willow_on_hold_eval(vm, parent_comp, depth + 1, visited)?
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        return Ok(!holds.is_empty());
    }
    // Base AIComponent reached recursively through a parent mind.
    let (_, _, holds) = read_array(vm, comp, "Holds", WHAT)?;
    Ok(!holds.is_empty())
}

/// Preflights `MyWillowPawn.SetLookAtTarget` lookup and parameter schema before `Hold`/`Release` writes `Holds`.
fn preflight_set_look_at_target(
    vm: &Vm,
    owner: Option<ObjRef>,
    what: &str,
) -> Result<Option<(ObjRef, ow_object::ids::FuncId, ow_object::ids::StructId)>, VmError> {
    let Some(owner_obj) = owner else {
        return Ok(None);
    };
    if !is_a(vm, owner_obj, "WillowGame.WillowMind")? {
        return Ok(None);
    }
    resident(vm, owner_obj)?;
    let Some(pawn) = read_obj(vm, owner_obj, "MyWillowPawn", what)?.1 else {
        return Ok(None);
    };
    resident(vm, pawn)?;
    let func = find_loaded_method_ro(vm, pawn, "SetLookAtTarget")?
        .ok_or_else(|| bad(what, format!("{} declares no SetLookAtTarget", path_of(vm, pawn))))?;
    let decl = vm
        .function(func)
        .ok_or_else(|| bad(what, "SetLookAtTarget declaration missing"))?;
    if decl.params.len() != 2 {
        return Err(bad(what, format!("SetLookAtTarget declares {} params, expected 2", decl.params.len())));
    }
    if !matches!(decl.params[0].kind, PropKind::Object { .. }) || decl.params[0].array_dim != 1 {
        return Err(bad(what, "SetLookAtTarget param 0 (NewTarget) is not a scalar object"));
    }
    let PropKind::Struct(vec_sid) = decl.params[1].kind else {
        return Err(bad(what, "SetLookAtTarget param 1 (NewOffset) is not a struct"));
    };
    if decl.params[1].array_dim != 1 {
        return Err(bad(what, "SetLookAtTarget param 1 (NewOffset) is not scalar"));
    }
    let zero_vec = vm
        .space
        .classes
        .default_value(&PropKind::Struct(vec_sid))
        .map_err(ow_object::heap::HeapError::from)?;
    vm.check_call(func, vec![Value::Object(None), zero_vec])?;
    Ok(Some((pawn, func, vec_sid)))
}

fn n_willow_on_hold(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    let on = willow_on_hold_eval(c.vm, me, 0, &mut Vec::new())?;
    Ok(Value::Bool(on))
}

fn n_willow_hold_or_release(c: &mut NativeCall<'_>, add: bool) -> Result<Value, VmError> {
    let what = if add { "WillowAIComponent.Hold" } else { "WillowAIComponent.Release" };
    let me = this(c)?;
    let (holds_prop, elem_kind, mut items, owner) = preflight_willow_hold_component(c.vm, me, what)?;
    let name = match c.arg(0)? {
        Value::Name(n) => Value::Name(*n),
        other => return Err(bad(what, format!("HoldName holds {}, not a Name", other.kind_name()))),
    };
    let tag = match c.arg(1)? {
        Value::Object(o) => *o,
        Value::None => None,
        other => return Err(bad(what, format!("Tag holds {}, not an Object", other.kind_name()))),
    };
    // Preflight OnHold parent chain AND SetLookAtTarget lookup BEFORE mutating Holds.
    let _ = willow_on_hold_eval(c.vm, me, 0, &mut Vec::new())?;
    let look_at = preflight_set_look_at_target(c.vm, owner, what)?;

    // --- Commit phase ---
    let entry = marks(c.vm);
    let same = |vm: &Vm, v: &Value| {
        field(vm, v, "HoldName").as_ref() == Some(&name) && object_of(field(vm, v, "Tag")) == tag
    };
    let at = items.iter().position(|v| same(c.vm, v));
    if add {
        if tag.is_some() && at.is_none() {
            let mut item = c.vm.space.classes.default_value(&elem_kind).map_err(ow_object::heap::HeapError::from)?;
            set_field(c.vm, &mut item, "HoldName", name);
            set_field(c.vm, &mut item, "Tag", Value::Object(tag));
            items.push(item);
            c.vm.space.write(me, PropAddr::scalar(holds_prop), Value::Array(Rc::new(items)))?;
        }
    } else if let Some(i) = at {
        items.remove(i);
        c.vm.space.write(me, PropAddr::scalar(holds_prop), Value::Array(Rc::new(items)))?;
    }

    // Step 2: evaluate OnHold() virtually (runs even when step 1 made no change).
    let on = willow_on_hold_eval(c.vm, me, 0, &mut Vec::new()).map_err(|e| map_partial_writes(c.vm, entry, e))?;

    // Step 3: dispatch SetLookAtTarget through the VM on the matching polarity.
    let dispatch = if add { on } else { !on };
    if dispatch && let Some((pawn, func, vec_sid)) = look_at {
        let target = if add { None } else { read_obj(c.vm, me, "CurrentTarget", what)?.1 };
        let mut zero_vec = c
            .vm
            .space
            .classes
            .default_value(&PropKind::Struct(vec_sid))
            .map_err(ow_object::heap::HeapError::from)?;
        for axis in ["X", "Y", "Z"] {
            set_field(c.vm, &mut zero_vec, axis, Value::Float(0.0));
        }
        c.vm
            .call(func, Some(pawn), vec![Value::Object(target), zero_vec])
            .map_err(|e| map_partial_writes(c.vm, entry, e))?;
    }
    Ok(Value::None)
}

fn n_init_ai(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    init_ai(c.vm, me)?;
    Ok(Value::None)
}

fn n_init_sequence(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    let seq = match c.arg(0)? {
        Value::Object(Some(o)) => *o,
        Value::Object(None) | Value::None => return Ok(Value::None),
        other => return Err(bad("InitSequence", format!("arg 0 holds {}, not an object", other.kind_name()))),
    };
    init_sequence(c.vm, me, seq)?;
    Ok(Value::None)
}

/// Binds the actions' natives the VM declares (module documentation, "What the actions reach").
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

/// Binds `f` to the declared native `path` when nothing binds it yet. `#[track_caller]`, so the shadow audit names the
/// file that called it (lane SHADOW-AUDIT-FOLLOWUPS-2); `movement.rs` calls it directly for the same reason.
#[track_caller]
pub(crate) fn bind(vm: &mut Vm, path: &str, f: NativeFn) -> Result<(), VmError> {
    let Ok(id) = vm.find_function(path) else {
        return Ok(());
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) {
        return Ok(());
    }
    if !vm.is_bound(id) {
        vm.register_native_for(id, f)?;
    }
    Ok(())
}

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        brains(vm)?;
        bind(vm, FINISH, Rc::new(n_finish))?;
        register_activate_event(vm)?;
        bind(vm, TRIGGER_BEHAVIOR, Rc::new(n_trigger_behavior))?;
        // The Willow component's own Hold, Release and OnHold (other native keys):
        // in Off, hard-attach parent delegation + SetLookAtTarget (section 1.1, UNVERIFIED in game);
        // under Reference, unchanged (keeps the base rule below). Bound in mutually exclusive branches so
        // `actions::Pack::register` incurs zero self-shadows.
        if vm.parity == ParityMode::Off {
            bind(vm, WILLOW_BASE_KIND[0], Rc::new(|c| n_willow_hold_or_release(c, true)))?;
            bind(vm, WILLOW_BASE_KIND[1], Rc::new(|c| n_willow_hold_or_release(c, false)))?;
            bind(vm, WILLOW_BASE_KIND[2], Rc::new(n_willow_on_hold))?;
            for path in INIT_AI_PATHS {
                bind(vm, path, Rc::new(n_init_ai))?;
            }
            for path in INIT_SEQUENCE_PATHS {
                bind(vm, path, Rc::new(n_init_sequence))?;
            }
        } else {
            bind(vm, WILLOW_BASE_KIND[0], hold_body("Holds", true))?;
            bind(vm, WILLOW_BASE_KIND[1], hold_body("Holds", false))?;
            bind(
                vm,
                WILLOW_BASE_KIND[2],
                Rc::new(|c: &mut NativeCall<'_>| {
                    let me = this(c)?;
                    Ok(Value::Bool(!array(c.vm, me, "Holds")?.is_empty()))
                }),
            )?;
        }
        for (list, path) in [
            ("Holds", "GearboxFramework.AIComponent.Hold"),
            ("TargetHolds", "GearboxFramework.AIComponent.HoldTarget"),
        ] {
            bind(vm, path, hold_body(list, true))?;
        }
        for (list, path) in [
            ("Holds", "GearboxFramework.AIComponent.Release"),
            ("TargetHolds", "GearboxFramework.AIComponent.ReleaseTarget"),
        ] {
            bind(vm, path, hold_body(list, false))?;
        }
        for (list, path) in [
            ("Holds", "GearboxFramework.AIComponent.OnHold"),
            ("TargetHolds", "GearboxFramework.AIComponent.TargetOnHold"),
        ] {
            bind(
                vm,
                path,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    // Review r1 of #842 (finding 3): in Off, `TargetOnHold` shares `ow-combat`'s load-free, resident,
                    // scalar (`array_dim == 1`), exact-class admission with the other four typed hold queries.
                    if c.vm.parity == ParityMode::Off && list == "TargetHolds" {
                        return Ok(Value::Bool(ow_combat::holds::typed_hold_query_off(c.vm, c.this, list)?));
                    }
                    let me = this(c)?;
                    Ok(Value::Bool(!array(c.vm, me, list)?.is_empty()))
                }),
            )?;
        }
        bind_locomotion(vm)?;
        // W7-AI part 3 (decision 2026-11-19-16): the waits, target records and mind queries of NATIVE_AI_MOVEMENT.md,
        // Off only; the latent moves it does not bind keep the NotYet below.
        super::movement::register(vm)?;
        for path in LATENT_MOVES {
            bind(
                vm,
                path,
                Rc::new(move |_c: &mut NativeCall<'_>| -> Result<Value, VmError> {
                    Err(NotYet::layer_absent(
                        format!("{path}: a latent movement action"),
                        "ow-vm (latent actions other than Sleep; a host-driven latent action is a seam)",
                        RECORD_AWARENESS,
                    )
                    .into())
                }),
            )?;
        }
        // The action-sequence natives ([`LOCK`]): Off only; under Reference they stay unbound (the stub policy).
        if vm.parity == ParityMode::Off {
            let bodies: [(&str, NativeFn); 7] = [
                (READ_AS_ANALYST[0], Rc::new(|c| n_atomic(c, Some(true)))),
                (READ_AS_ANALYST[1], Rc::new(|c| n_atomic(c, Some(false)))),
                (READ_AS_ANALYST[2], Rc::new(|c| n_atomic(c, None))),
                (READ_AS_ANALYST[3], Rc::new(n_is_running)),
                (READ_AS_ANALYST[4], Rc::new(n_ready_to_finish)),
                (READ_AS_ANALYST[5], Rc::new(|c| Ok(Value::Bool(arg_range(c)?.valid())))),
                (READ_AS_ANALYST[6], Rc::new(n_range_value)),
            ];
            for (path, body) in bodies {
                bind(vm, path, body)?;
            }
        }
        Ok(())
    }
}

// ActionSequence.StartAtomic (Some(true)), StopAtomic (Some(false)), IsAtomic (None) (section 1.2, UNVERIFIED).
// On an uninitialized action (`bInitialized == false`), StartAtomic/StopAtomic are no-ops and IsAtomic returns false.
fn n_atomic(c: &mut NativeCall<'_>, write: Option<bool>) -> Result<Value, VmError> {
    let action = this(c)?;
    let what = match write {
        Some(true) => "StartAtomic",
        Some(false) => "StopAtomic",
        None => "IsAtomic",
    };
    resident(c.vm, action)?;
    let (_, init) = read_bool(c.vm, action, "bInitialized", what)?;
    let (atomic_prop, atomic_val) = read_bool(c.vm, action, "bInAtomicSection", what)?;
    if !init {
        return Ok(if write.is_some() { Value::None } else { Value::Bool(false) });
    }
    match write {
        Some(on) => {
            c.vm.space.write(action, PropAddr::scalar(atomic_prop), Value::Bool(on))?;
            Ok(Value::None)
        }
        None => Ok(Value::Bool(atomic_val)),
    }
}

// ActionSequence.IsRunning (section 1.2, UNVERIFIED): true iff `action.AI` is set and that AI's
// AIComponent has a non-None `CurrentState` whose `Action == action`.
fn n_is_running(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ActionSequence.IsRunning";
    let action = this(c)?;
    resident(c.vm, action)?;
    let (_, _, ai) = read_obj_or_iface(c.vm, action, "AI", WHAT)?;
    let Some(ai_obj) = ai else {
        return Ok(Value::Bool(false));
    };
    resident(c.vm, ai_obj)?;
    if let Some(service) = c.vm.service::<Brains>() {
        let s = borrow(&service)?;
        if s.brains.contains_key(&ai_obj) || s.in_flight.contains(&ai_obj) {
            return Ok(Value::Bool(matches!(s.running.get(&ai_obj), Some(Running::Action(a)) if *a == action)));
        }
    }
    // No built/in-flight brain for `ai_obj`: check its AIComponent if declared.
    if let Some((_, Some(comp))) = read_opt_obj(c.vm, ai_obj, "AIComponent", WHAT)? {
        resident(c.vm, comp)?;
        if has_prop(c.vm, comp, "CurrentState")? {
            let (_, _, st) = read_struct(c.vm, comp, "CurrentState", WHAT)?;
            let ptr = struct_int(c.vm, &st, "Dummy", WHAT)?;
            if ptr != 0 {
                return Err(NotYet::not_read(
                    "ActionSequence.IsRunning: non-zero CurrentState pointer without a represented Brain",
                    RECORD_HOLDS_AND_MOVEMENT,
                )
                .into());
            }
        }
    }
    Ok(Value::Bool(false))
}

// ActionSequence.IsActionReadyToFinish (section 1.5, UNVERIFIED): shared identically by all 13 native
// ActionSequence subclasses. Checks `StateFrame.Code == None` up `ParentSequence`.
fn n_ready_to_finish(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let action = this(c)?;
    ready_to_finish(c.vm, action, &mut ow_vm::states::has_state_code).map(Value::Bool)
}

/// `IsActionReadyToFinish` rule up the `ParentSequence` chain (section 1.5, UNVERIFIED):
/// `has_code` checks whether `StateFrame.Code != None` (true both while stepping and while paused at a latent wait,
/// false once state code has run out or been cleared). Refuses an uninitialized action with no state frame rather
/// than inventing an answer.
fn ready_to_finish(
    vm: &mut Vm,
    action: ObjRef,
    has_code: &mut dyn FnMut(&mut Vm, ObjRef) -> Result<bool, VmError>,
) -> Result<bool, VmError> {
    const WHAT: &str = "ActionSequence.IsActionReadyToFinish";
    let mut at = action;
    let mut seen = Vec::new();
    loop {
        resident(vm, at)?;
        let (_, init) = read_bool(vm, at, "bInitialized", WHAT)?;
        let (_, parent) = read_obj(vm, at, "ParentSequence", WHAT)?;
        if has_code(vm, at)? {
            return Ok(false);
        }
        // Native dereferences StateFrame without a null check: refuse when neither initialized nor in a state.
        if !init && vm.space.heap.get(at)?.state.is_none() {
            return Err(bad(
                WHAT,
                format!("{} has no initialized StateFrame (bInitialized is clear and no active state)", path_of(vm, at)),
            ));
        }
        seen.push(at);
        match parent {
            None => return Ok(true),
            Some(parent_obj) => {
                if seen.contains(&parent_obj) || seen.len() >= PARENT_DEPTH {
                    return Err(bad(
                        WHAT,
                        format!("the ParentSequence chain loops or is deeper than {PARENT_DEPTH}"),
                    ));
                }
                at = parent_obj;
            }
        }
    }
}

/// The `Range` argument (`MinVal`, `MaxVal`).
fn arg_range(c: &NativeCall<'_>) -> Result<Range, VmError> {
    let v = c.arg(0)?;
    let end = |name: &str| -> Result<f32, VmError> {
        field(c.vm, v, name)
            .map(|x| ow_combat::hit::access::to_f32(number(&x)))
            .ok_or_else(|| error(format!("the range argument has no {name}")))
    };
    Ok(Range::new(end("MinVal")?, end("MaxVal")?))
}

// ActionSequence.GetRangeValue ([`LOCK`]).
fn n_range_value(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let range = arg_range(c)?;
    if !range.valid() {
        return Ok(Value::Float(0.0));
    }
    let r = f32::from(c.vm.rng.crt(CrtStream::AiDecision).rand15());
    Ok(Value::Float(range.min + (range.max - range.min) * r / 32767.0))
}

fn this(c: &NativeCall<'_>) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| error("an action native called without an object".to_string()))
}

/// `AIComponent.ActivateEvent(EventName)`, the AI component's event broadcast (lane FIX-ACTIVATE-EVENT, decision
/// 2026-11-19-42). Implemented from `docs/verification/NATIVE_SLICE_OFF_STOPS.md` alone (clean room: the analyst was
/// lane FIX-SLICE-OFF-1); every rule is **UNVERIFIED** in the running game. `ParityMode::Off` only
/// ([`register_activate_event`]); under Reference the key stays unbound, so the slice's C++ stub serves it.
pub const ACTIVATE_EVENT: &str = "GearboxFramework.AIComponent.ActivateEvent";

/// The analyst note of [`ACTIVATE_EVENT`].
pub const RECORD_SLICE_STOPS: &str = "docs/verification/NATIVE_SLICE_OFF_STOPS.md";

/// `AIComponent.ActivateEvent(EventName)` in `ParityMode::Off` (section 1.6, UNVERIFIED in game):
/// 1. Returns false immediately unless `AI` is bound and `AIDef` is set.
/// 2. Operates directly on the per-AI `AIComponent.AIDef.NodeList`.
/// 3. If `CurrentState` is set and `CurrentState.Action` is non-None, delivers `ActivateEvent(EventName)`
///    to `CurrentState.Action` first (no extra native side effects).
/// 4. Walks `AIDef.NodeList` in index order and delivers `ActivateEvent(EventName)` to every remaining node
///    whose `Action` is non-None.
/// 5. Always returns false.
fn n_activate_event(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "AIComponent.ActivateEvent";
    let me = this(c)?;
    let event_name = match c.arg(0)? {
        Value::Name(n) => *n,
        other => return Err(bad(UNIT, format!("EventName holds {}, not a Name", other.kind_name()))),
    };
    let vm = &mut *c.vm;
    resident(vm, me)?;
    let (_, _, ai) = read_obj_or_iface(vm, me, "AI", UNIT)?;
    let (_, definition) = read_obj(vm, me, "AIDef", UNIT)?;
    let (Some(ai_obj), Some(definition)) = (ai, definition) else {
        return Ok(Value::Bool(false));
    };
    resident(vm, ai_obj)?;
    resident(vm, definition)?;

    // Validate CurrentState pointer struct.
    let (_, _, st) = read_struct(vm, me, "CurrentState", UNIT)?;
    let pointer = struct_int(vm, &st, "Dummy", UNIT)?;

    // Identify running action (if tracked by Brains for `ai_obj`).
    let running_action = match vm.service::<Brains>() {
        Some(svc) => {
            let s = borrow(&svc)?;
            match s.running.get(&ai_obj) {
                Some(Running::Action(a)) => Some(*a),
                _ => None,
            }
        }
        None => None,
    };
    if running_action.is_none() && pointer != 0 {
        return Err(bad(
            UNIT,
            "CurrentState.Dummy is non-zero without a represented running action".to_string(),
        ));
    }

    // Validate NodeList and collect per-AI recipients in delivery order (running action first, then remaining).
    let (_, _, nodes) = read_array(vm, definition, "NodeList", UNIT)?;
    let mut list_actions: Vec<ObjRef> = Vec::new();
    for node in &nodes {
        if let Some(a) = struct_obj(vm, node, "Action", UNIT)? {
            list_actions.push(a);
        }
    }

    let mut order: Vec<ObjRef> = Vec::with_capacity(list_actions.len() + 1);
    if let Some(running) = running_action {
        order.push(running);
    }
    for a in list_actions {
        if Some(a) != running_action {
            order.push(a);
        }
    }

    // Preflight EVERY recipient (residency + loaded ActivateEvent with 1 param) BEFORE calling any handler.
    let mut deliveries: Vec<(ObjRef, ow_object::ids::FuncId)> = Vec::with_capacity(order.len());
    for a in order {
        resident(vm, a)?;
        let f = find_loaded_method_ro(vm, a, "ActivateEvent")?
            .ok_or_else(|| bad(UNIT, format!("{} declares no ActivateEvent", path_of(vm, a))))?;
        let declared = vm.function(f).map_or(0, |d| d.params.len());
        if declared != 1 {
            return Err(bad(
                UNIT,
                format!("{}.ActivateEvent declares {declared} params, expected 1", path_of(vm, a)),
            ));
        }
        vm.check_call(f, vec![Value::Name(event_name)])?;
        deliveries.push((a, f));
    }

    // Deliver in order; any NotYet after a prior handler wrote gets the partial-writes prefix.
    let entry = marks(vm);
    for (a, f) in deliveries {
        vm.call(f, Some(a), vec![Value::Name(event_name)])
            .map_err(|e| map_partial_writes(vm, entry, e))?;
    }
    Ok(Value::Bool(false))
}

/// Binds [`ACTIVATE_EVENT`] in `ParityMode::Off` (nothing under Reference). A key another pack bound first keeps its
/// binding. Worlds that do not register [`Pack`] (the mission and slice runs) call this directly.
pub fn register_activate_event(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind(vm, ACTIVATE_EVENT, Rc::new(n_activate_event))
}

fn arg_name(c: &NativeCall<'_>, i: usize) -> Result<Option<ow_object::ids::NameId>, VmError> {
    if i >= c.arg_count() {
        return Ok(None);
    }
    Ok(match c.arg(i)? {
        Value::Name(n) => Some(*n),
        _ => None,
    })
}

// ActionSequence.Finish(optional bool bFailed): queued (module documentation); in Off also sets bDoWorkFinished = true.
fn n_finish(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let action = this(c)?;
    let failed = c.arg_count() > 0 && c.has(0) && truth(c.vm, c.arg(0)?);
    if c.vm.parity == ParityMode::Off && has_prop(c.vm, action, "bDoWorkFinished")? {
        let (p, _) = read_bool(c.vm, action, "bDoWorkFinished", "ActionSequence.Finish")?;
        c.vm.space.write(action, PropAddr::scalar(p), Value::Bool(true))?;
    }
    let b = brains(c.vm)?;
    borrow(&b)?.finishes.push((action, failed));
    Ok(Value::None)
}

// ActionSequence.TriggerBehavior(OutputName): the event for the pawn's behavior consumer, through the kernel's
// consumer routing (`BroadcastBehaviorEventFromScript` with the pawn's handle).
fn n_trigger_behavior(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let action = this(c)?;
    let Some(name) = arg_name(c, 0)? else {
        return Ok(Value::None);
    };
    let Some(pawn) = object(c.vm, action, "MyWillowPawn")? else {
        return Ok(Value::None);
    };
    let Some(handle) = get(c.vm, pawn, "ConsumerHandle")? else {
        return Ok(Value::None);
    };
    let f = c.vm.find_function(ow_behavior::kernel::natives::BROADCAST_FROM_SCRIPT)?;
    c.vm.call(f, None, vec![handle, Value::Name(name)])?;
    Ok(Value::None)
}

/// `Hold` / `Release` on the component's list `list` of (`HoldName`, `Tag`) pairs (G26): a hold is added unless the same
/// pair is there or the tag is None; a release removes the pair. The Willow head-look side effects
/// (`SetLookAtTarget`) are presentation and not sent; the Willow `OnHold` extra case is not decoded (the base rule
/// answers it: UNVERIFIED).
fn hold_body(list: &'static str, add: bool) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| {
        let me = this(c)?;
        let name = c.arg(0)?.clone();
        let tag = match c.arg(1)? {
            Value::Object(o) => *o,
            _ => None,
        };
        let mut items = array(c.vm, me, list)?;
        let same = |vm: &Vm, v: &Value| {
            field(vm, v, "HoldName").as_ref() == Some(&name) && object_of(field(vm, v, "Tag")) == tag
        };
        let at = items.iter().position(|v| same(c.vm, v));
        if add {
            if tag.is_none() || at.is_some() {
                return Ok(Value::None);
            }
            let class = c.vm.space.heap.get(me)?.class;
            let entry_kind =
                c.vm.space
                    .classes
                    .props(class)
                    .map_err(ow_object::heap::HeapError::from)?
                    .into_iter()
                    .find(|(_, d)| c.vm.space.names.text(d.name).eq_ignore_ascii_case(list))
                    .and_then(|(_, d)| match &d.kind {
                        ow_object::layout::PropKind::Array(inner) => Some((**inner).clone()),
                        _ => None,
                    })
                    .ok_or_else(|| error(format!("the component has no {list} array")))?;
            let mut entry = c.vm.space.classes.default_value(&entry_kind).map_err(ow_object::heap::HeapError::from)?;
            set_field(c.vm, &mut entry, "HoldName", name.clone());
            set_field(c.vm, &mut entry, "Tag", Value::Object(tag));
            items.push(entry);
        } else if let Some(i) = at {
            items.remove(i);
        } else {
            return Ok(Value::None);
        }
        set(c.vm, me, list, Value::Array(Rc::new(items)))?;
        Ok(Value::None)
    })
}

/// The installed movement host, if any.
pub(super) fn locomotion_host(vm: &mut Vm) -> Result<Option<Rc<RefCell<dyn Locomotion>>>, VmError> {
    let b = brains(vm)?;
    let b = borrow(&b)?;
    Ok(b.locomotion.clone())
}

fn locomotion(vm: &mut Vm) -> Result<Rc<RefCell<dyn Locomotion>>, VmError> {
    let b = brains(vm)?;
    let b = borrow(&b)?;
    b.locomotion.clone().ok_or_else(|| {
        NotYet::layer_absent("the AI's movement", "the host (ow_ai::awareness::actions::install_locomotion)", DECISION)
            .into()
    })
}

/// A vector argument's X, Y and Z; a value without them is an error (a wrong argument would otherwise send the pawn
/// to the origin).
fn vector(vm: &Vm, v: &Value) -> Result<Vec3, VmError> {
    let axis = |n: &str| {
        field(vm, v, n)
            .map(|x| number(&x) as f32)
            .ok_or_else(|| error(format!("a movement native's vector argument has no {n}")))
    };
    Ok([axis("X")?, axis("Y")?, axis("Z")?])
}

/// The pawn of an action native's object (an action: its `MyWillowPawn`).
fn action_pawn(c: &mut NativeCall<'_>) -> Result<ObjRef, VmError> {
    let me = this(c)?;
    object(c.vm, me, "MyWillowPawn")?.ok_or_else(|| error("the action has no MyWillowPawn".to_string()))
}

/// The movement natives answered by [`Locomotion`] for the action's pawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    PathIsValid,
    Invalidate,
    Reached,
    CanMoveTo,
    Speed,
}

fn bind_locomotion(vm: &mut Vm) -> Result<(), VmError> {
    let path_body: NativeFn = Rc::new(|c: &mut NativeCall<'_>| {
        let handle = this(c)?;
        let dest = vector(c.vm, c.arg(1)?)?;
        let host = locomotion(c.vm)?;
        let ok = host
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("the AI's movement host"))?
            .create_path(c.vm, handle, dest)?;
        Ok(Value::Bool(ok))
    });
    bind(vm, "GearboxFramework.GearboxNavigationHandle.CreatePathToLocation", path_body.clone())?;
    bind(vm, "WillowGame.WillowNavigationHandle.CreateConstrainedPath", path_body)?;
    let clear: NativeFn = Rc::new(|c: &mut NativeCall<'_>| {
        let handle = this(c)?;
        let stop = c.arg_count() > 0 && truth(c.vm, c.arg(0)?);
        let host = locomotion(c.vm)?;
        let ok = host
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("the AI's movement host"))?
            .clear_path(c.vm, handle, stop)?;
        Ok(Value::Bool(ok))
    });
    bind(vm, "GearboxFramework.GearboxNavigationHandle.ClearPath", clear.clone())?;
    bind(vm, "WillowGame.WillowNavigationHandle.ClearPath", clear)?;
    for (path, op) in [
        ("WillowGame.WillowActionSequencePawn.PathIsValid", Move::PathIsValid),
        ("WillowGame.WillowActionSequencePawn.InvalidatePath", Move::Invalidate),
        ("WillowGame.WillowActionSequencePawn.ReachedDestination", Move::Reached),
        ("WillowGame.WillowActionSequencePawn.CanMoveTo", Move::CanMoveTo),
        ("WillowGame.WillowActionSequencePawn.SetPawnMovementSpeed", Move::Speed),
    ] {
        bind(
            vm,
            path,
            Rc::new(move |c: &mut NativeCall<'_>| {
                let pawn = action_pawn(c)?;
                let goal = match op {
                    Move::CanMoveTo => vector(c.vm, c.arg(0)?)?,
                    _ => [0.0; 3],
                };
                let speed = match op {
                    Move::Speed => u8::try_from(ow_combat::hit::access::integer(c.arg(0)?)).unwrap_or(0),
                    _ => 0,
                };
                let host = locomotion(c.vm)?;
                let mut h = host.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("the AI's movement host"))?;
                Ok(match op {
                    Move::PathIsValid => Value::Bool(h.path_is_valid(c.vm, pawn)?),
                    Move::Invalidate => {
                        h.invalidate_path(c.vm, pawn)?;
                        Value::None
                    }
                    Move::Reached => Value::Bool(h.reached_destination(c.vm, pawn)?),
                    Move::CanMoveTo => Value::Bool(h.can_move_to(c.vm, pawn, goal)?),
                    Move::Speed => {
                        h.set_movement_speed(c.vm, pawn, speed)?;
                        Value::None
                    }
                })
            }),
        )?;
    }
    bind(
        vm,
        "WillowGame.WillowPawn.GetNearestPositionOnNavMesh",
        Rc::new(|c: &mut NativeCall<'_>| {
            let pawn = this(c)?;
            let host = locomotion(c.vm)?;
            let point = host
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("the AI's movement host"))?
                .nearest_on_navmesh(c.vm, pawn)?;
            let kind =
                c.vm.function(c.function)
                    .and_then(|d| d.result.as_ref())
                    .map(|r| r.kind.clone())
                    .ok_or_else(|| error("GetNearestPositionOnNavMesh declares no result".to_string()))?;
            let mut based = c.vm.space.classes.default_value(&kind).map_err(ow_object::heap::HeapError::from)?;
            if let Some(p) = point
                && let Some(mut position) = field(c.vm, &based, "Position")
            {
                for (axis, x) in ["X", "Y", "Z"].iter().zip(p) {
                    set_field(c.vm, &mut position, axis, Value::Float(x));
                }
                set_field(c.vm, &mut based, "Position", position);
            }
            Ok(based)
        }),
    )?;
    Ok(())
}
