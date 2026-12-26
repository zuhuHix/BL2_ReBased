//! Owner: lane W7-AI (part 3). The action-sequence latent waits, the action-sequence state step, the AI component's
//! target-record queries and the mind queries the note reads, coded from `docs/verification/NATIVE_AI_MOVEMENT.md`
//! alone by a lane that did not read the executable (clean room). AI-assisted (Claude Code). Decision `2026-11-19-16`.
//! Every rule is the note's reading, **UNVERIFIED** in the running game.
//!
//! **`ParityMode::Off` only.** There is no C++ AI to stand in for under Reference: there these natives keep the
//! bindings `actions` gives them (the latent moves `NotYet`, the rest unbound, so the stub policy refuses them).
//!
//! **The waits** run on the action object through the VM's host latent seam (`ow_vm::latent`, decision 2026-11-19-07):
//! the native starts the wait and the kind's poll ends it on a later step, as the note's shared shape says (a wait
//! starts in one step and is first polled in the next). A starter that does not begin a wait returns at once and the
//! script's next statement runs in the same step.
//! - `ActionSequence.Sleep(Seconds)`: only with the action's `bInitialized` set: `LatentFloat` = `Seconds`, then each
//!   poll subtracts the delta and the wait ends when what is left is below half the delta; the end sets `LatentFloat`
//!   to 0. While `bInitialized` is clear the poll changes nothing. Single precision.
//! - `WaitForPath()`: waits only with `MyNavHandle` set and the handle's `bInitialized` set; ends on the first poll on
//!   which the path is valid, by the movement host's `PathIsValid` answer (`Locomotion::path_is_valid`, the same as the
//!   non-latent native). No time-out.
//! - `FollowPath()`: an invalid path is no wait. A valid one asks the navigation handle to start following, and the
//!   wait's end is the handle's "active path" answer and the action's "path ended" routine: neither is a movement-host
//!   answer today, and the note leaves both open (its question 2): `NotYet { LayerAbsent }` naming the navigation mesh.
//! - `FinishPath()`: no handle is no wait; with one, the handle's "finished" answer is the nav mesh's
//!   (`NotYet { LayerAbsent }`).
//! - `WaitForPawnToTurn()`: always waits. With `MyWillowPawn` set, computes `WillowPawn.GetAimDirection()` (or
//!   `Controller.Rotation` on `WillowPlayerPawn`) from `AimOffset` (or `Actor.Rotation`, refusing
//!   `bArbitraryOrientation && bUseLikeHeadLookAt` with `NotYet { LayerAbsent }` naming skeletal mesh socket
//!   transforms), records `LastYawCheck`, and polls with [`turn_wait_continues`] and `FacingPolicy == FACE_NoChange`
//!   (`NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` section 2.1, decision `2026-12-04-39`, **UNVERIFIED**).
//! - `WaitForPawnToStop()`: always waits; ends when every component of `MyGearboxPawn`'s `Velocity` and
//!   `Acceleration` is exactly 0 (checked finite). A `None` `MyGearboxPawn` is a `VmError::Script` precondition error
//!   (section 2.2, confirmed).
//! - `ActionSequence.InterruptLatentAction()`: the end routine at once: the wait ends and `LatentFloat` becomes 0.
//!
//! **The state steps** (section 2.3, **UNVERIFIED**):
//! - [`step_tree_action`]: called by `actions::tick_brain` / `tick_brain_with_delta` in Off after `Update()` with raw
//!   `DeltaTime`, gated on `bInitialized && !bDoWorkFinished && StateFrame.Code != None`, never notifying
//!   `ParentSequence`.
//! - [`step_action`]: rule-engine state step (`ow_vm::states::process_action_sequence`); when state code runs out on an
//!   action with `ParentSequence`, runs child-finished cleanup (`ChildSequence.ParentSequence = None`, `StopSequence()`,
//!   `parent.ChildSequence = None`, `AttachedRule.MyActionSequence = parent`, and `parent.EndLatentAction()` ending poll
//!   1001; non-empty `FlagValuesToSetOnEnd` with `MyRuleEngine` stays `NotYet { NotPorted }`).
//!
//! **Target records** (`AIComponent.GetTargetRecord(optional bParent)`, `GetTargetRecordFor(A, optional bParent)`):
//! the first non-empty record of the component's `Targets` whose `Target` is `A` (for `GetTargetRecord`, `A` is
//! `CurrentTarget`); no actor answers None. With `bParent` the search climbs to the parent component: no component
//! has a parent in this port yet (`super::vm`, "No parent"), so a lone one searches its own list, and one whose
//! awareness state says it has a parent is `NotYet` (the den's records). The port keeps its records in
//! Rust (`super::record`) and writes no `WillowMindTargetInfo` objects into `Targets`, so these answer None, which is
//! why the attacks' `Target_Acquired` finds no record (the note's explanation). Mirroring the records as VM objects
//! needs the record's fields as the game fills them, which the note does not give: an open item.
//!
//! **The mind's queries** (`WillowMind`, sections 2.4–2.5, decision `2026-12-04-39`, **UNVERIFIED**):
//! - `GetPopOpDen`: reads `GearboxGlobals.ThePopulationMaster.OpportunityList[PopulationOpportunityIndex].LoadedOpportunity`
//!   via `WorldQuery` and casts to `PopulationOpportunityDen`.
//! - `IsTooFarFromHome`: false with no `Pawn` or den; else strict 2D distance `> PatrolRadius`.
//! - `IsInScriptedMovement`: clears `FollowActor = None` only when it is an `Engine.Pawn` with `bDeleteMe || bIsDead`,
//!   then checks `ScriptedMoveTarget`, `ScriptedFocus`, `bScriptedHoldPosition`, or `FollowActor`.
//! - `ShouldLookAtPlayer`: evaluates/expires `LookAtPlayer` (`Object.Flag`), prunes `PawnsUsingMe` (clearing
//!   `MissionsAcceptedByPrimaryUser` and calling `OnNewPrimaryUser` when entries are removed with a live front), and
//!   falls back to `AIClass.bWatchPlayerWhenUsed && LastUsedTime > 0.0 && now - LastUsedTime < AIClass.WatchPlayerTime`.
//! - `CheckForPerch`: drops `bDeleteMe` slot perch, refuses `!bFoundPerches` with `NotYet { LayerAbsent }` naming
//!   world actor spatial query, filters `Den.Perches` (`User`, `PerchDef`, `bEnabled`, `!bDeleteMe`, `!IsOnCooldown`,
//!   `bCombatPerch`, `BodyClass.BodyTag` in `AnimMap[*].Key`, `TargetVolumes`, combat `UseHeight`/`UseRadius`, `CanUseExpression`), and
//!   selects closest 2D or `CrtStream::AiDecision` random.

use std::rc::Rc;

use ow_combat::hit::access::{array, get, object, set, set_field, truth};
use ow_core::rand::{CrtStream, Rand15};
use ow_core::units::Rotator;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;
use ow_vm::latent::{self, HostLatentKind, HostLatentPoll, LatentStatus};

use super::Vec3;
use super::actions::{Locomotion, locomotion_host};
use super::preflight::{
    RECORD_HOLDS_AND_MOVEMENT, bad, check_skipped_prop, find_loaded_method_ro, has_prop, is_a, map_partial_writes,
    marks, path_of,
    read_array, read_bool, read_finite_float, read_int, read_obj, read_opt_bool, read_opt_obj, read_rotator,
    read_struct, read_vec3, resident, struct_field_decl, struct_finite_float, struct_obj, world_now,
};

#[cfg(test)]
mod tests;

/// The note these rules come from.
pub const RECORD_MOVEMENT: &str = "docs/verification/NATIVE_AI_MOVEMENT.md";

/// Maximum chain depth for rule-engine `ParentSequence` cleanup.
const PARENT_DEPTH: usize = 32;

/// The layer a path wait needs beyond what the movement host answers.
const NAV_MESH: &str = "the navigation mesh (the handle's path following and finish answers)";

pub const SLEEP: &str = "GearboxFramework.ActionSequence.Sleep";
pub const INTERRUPT: &str = "GearboxFramework.ActionSequence.InterruptLatentAction";
pub const WAIT_FOR_PATH: &str = "WillowGame.WillowActionSequencePawn.WaitForPath";
pub const FOLLOW_PATH: &str = "WillowGame.WillowActionSequencePawn.FollowPath";
pub const FINISH_PATH: &str = "WillowGame.WillowActionSequencePawn.FinishPath";
pub const WAIT_FOR_TURN: &str = "WillowGame.WillowActionSequencePawn.WaitForPawnToTurn";
pub const WAIT_FOR_STOP: &str = "WillowGame.WillowActionSequencePawn.WaitForPawnToStop";
pub const TARGET_RECORD: &str = "GearboxFramework.AIComponent.GetTargetRecord";
pub const TARGET_RECORD_FOR: &str = "GearboxFramework.AIComponent.GetTargetRecordFor";
pub const POP_OP_DEN: &str = "WillowGame.WillowMind.GetPopOpDen";
pub const TOO_FAR_FROM_HOME: &str = "WillowGame.WillowMind.IsTooFarFromHome";
pub const IN_SCRIPTED_MOVEMENT: &str = "WillowGame.WillowMind.IsInScriptedMovement";
pub const LOOK_AT_PLAYER: &str = "WillowGame.WillowMind.ShouldLookAtPlayer";
pub const CHECK_FOR_PERCH: &str = "WillowGame.WillowMind.CheckForPerch";

/// The host latent kinds, by name.
const KIND_SLEEP: &str = "ow-ai ActionSequence.Sleep";
const KIND_PATH: &str = "ow-ai WillowActionSequencePawn.WaitForPath";
const KIND_TURN: &str = "ow-ai WillowActionSequencePawn.WaitForPawnToTurn";
const KIND_STOP: &str = "ow-ai WillowActionSequencePawn.WaitForPawnToStop";

fn error(message: String) -> VmError {
    VmError::Script { function: "ai movement".to_string(), message }
}

fn this(c: &NativeCall<'_>) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| error("an AI native called without an object".to_string()))
}

/// A bool field the class must declare.
fn flag(vm: &mut Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let v = get(vm, o, name)?.ok_or_else(|| error(format!("the object declares no {name}")))?;
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, name) {
        check_skipped_prop(vm, o, p, name)?;
    }
    Ok(truth(vm, &v))
}

/// A float field the class must declare.
fn float(vm: &mut Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    let v = get(vm, o, name)?;
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, name) {
        check_skipped_prop(vm, o, p, name)?;
    }
    match v {
        Some(Value::Float(f)) => Ok(f),
        Some(other) => Err(error(format!("{name} holds {}, not a float", other.kind_name()))),
        None => Err(error(format!("the object declares no {name}"))),
    }
}

fn write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    if set(vm, o, name, v)? {
        Ok(())
    } else {
        Err(error(format!("the object declares no {name}")))
    }
}

/// The kind registered as `name`, registering it with `poll` on first use.
fn kind(vm: &mut Vm, name: &str, poll: fn() -> HostLatentPoll) -> Result<HostLatentKind, VmError> {
    match latent::host_latent_kind(vm, name)? {
        Some(k) => Ok(k),
        None => latent::register_host_latent(vm, name, poll()),
    }
}

/// The movement host, or `NotYet { LayerAbsent }` naming the navigation mesh.
fn host(vm: &mut Vm) -> Result<Rc<std::cell::RefCell<dyn Locomotion>>, VmError> {
    locomotion_host(vm)?.ok_or_else(|| {
        NotYet::layer_absent("a path wait: the path's validity", "the navigation mesh (a movement host)", RECORD_MOVEMENT)
            .into()
    })
}

/// The action's pawn's path validity, as the non-latent `PathIsValid` answers it.
fn path_is_valid(vm: &mut Vm, action: ObjRef) -> Result<bool, VmError> {
    let pawn = object(vm, action, "MyWillowPawn")?.ok_or_else(|| error("the action has no MyWillowPawn".to_string()))?;
    let h = host(vm)?;
    let mut h = h.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("the AI's movement host"))?;
    h.path_is_valid(vm, pawn)
}

// ---------------------------------------------------------------------------------------------------------------
// The waits
// ---------------------------------------------------------------------------------------------------------------

fn sleep_poll() -> HostLatentPoll {
    Rc::new(|vm, action, _ticket, delta| {
        if !flag(vm, action, "bInitialized")? {
            return Ok(LatentStatus::Pending);
        }
        let left = float(vm, action, "LatentFloat")? - delta;
        if left < 0.5 * delta {
            write(vm, action, "LatentFloat", Value::Float(0.0))?;
            Ok(LatentStatus::Done)
        } else {
            write(vm, action, "LatentFloat", Value::Float(left))?;
            Ok(LatentStatus::Pending)
        }
    })
}

fn n_sleep(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    if !flag(c.vm, me, "bInitialized")? {
        return Ok(Value::None);
    }
    let seconds = match c.arg(0)? {
        Value::Float(f) => *f,
        Value::None => 0.0,
        other => return Err(error(format!("Sleep's Seconds holds {}, not a float", other.kind_name()))),
    };
    write(c.vm, me, "LatentFloat", Value::Float(seconds))?;
    let k = kind(c.vm, KIND_SLEEP, sleep_poll)?;
    latent::start_host_latent(c, k)?;
    Ok(Value::None)
}

fn n_interrupt(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    if let Some(h) = latent::host_latent_of(c.vm, me)? {
        latent::finish_host_latent(c.vm, me, h.ticket())?;
    }
    write(c.vm, me, "LatentFloat", Value::Float(0.0))?;
    Ok(Value::None)
}

fn path_poll() -> HostLatentPoll {
    Rc::new(|vm, action, _ticket, _delta| {
        Ok(if path_is_valid(vm, action)? { LatentStatus::Done } else { LatentStatus::Pending })
    })
}

fn n_wait_for_path(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    let Some(handle) = object(c.vm, me, "MyNavHandle")? else {
        return Ok(Value::None);
    };
    if !flag(c.vm, handle, "bInitialized")? {
        return Ok(Value::None);
    }
    let k = kind(c.vm, KIND_PATH, path_poll)?;
    latent::start_host_latent(c, k)?;
    Ok(Value::None)
}

fn n_follow_path(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    if !path_is_valid(c.vm, me)? {
        return Ok(Value::None);
    }
    Err(NotYet::layer_absent(
        "FollowPath on a valid path: the handle's start of the follow, its \"active path\" answer and the action's \
         \"path ended\" routine (NATIVE_AI_MOVEMENT.md open question 2)",
        NAV_MESH,
        RECORD_MOVEMENT,
    )
    .into())
}

fn n_finish_path(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    if object(c.vm, me, "MyNavHandle")?.is_none() {
        return Ok(Value::None);
    }
    Err(NotYet::layer_absent("FinishPath with a navigation handle: the handle's \"finished\" answer", NAV_MESH, RECORD_MOVEMENT)
        .into())
}

/// The name of scalar byte enum field `name` of `o` (checks `array_dim == 1`).
fn enum_name(vm: &mut Vm, o: ObjRef, name: &str) -> Result<String, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{} is not defined (reading {name})", path_of(vm, o)),
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }
    let p = vm.space.prop(class, name).ok_or_else(|| error(format!("the object declares no {name}")))?;
    check_skipped_prop(vm, o, p, name)?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| error(format!("{name} has no declaration")))?;
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return Err(error(format!("{name} is not an enum byte")));
    };
    if decl.array_dim != 1 {
        return Err(error(format!("{name} is not a scalar enum byte (array_dim {})", decl.array_dim)));
    }
    let b = match get(vm, o, name)? {
        Some(Value::Byte(b)) => b,
        _ => return Err(error(format!("{name} does not hold a byte"))),
    };
    let values = vm.space.classes.enum_layout(e).map(|l| l.values().to_vec()).unwrap_or_default();
    let n = values.get(usize::from(b)).ok_or_else(|| error(format!("{name} is {b}, outside its enum")))?;
    Ok(vm.space.names.text(*n).into_owned())
}

/// Composes an aim delta rotation `(pitch_delta, yaw_delta, 0)` with an actor's world rotation
/// (for `WillowAnimNodeAimOffset` with `bArbitraryOrientation == true` and `bUseLikeHeadLookAt == false`,
/// section 2.1, UNVERIFIED).
fn compose_aim_arbitrary(actor_rot: Rotator, pitch_delta: i32, yaw_delta: i32) -> Vec3 {
    let unit = std::f64::consts::TAU / 65536.0;
    let (ap, ay, ar) = (
        f64::from(actor_rot.pitch) * unit,
        f64::from(actor_rot.yaw) * unit,
        f64::from(actor_rot.roll) * unit,
    );
    let (dp, dy) = (f64::from(pitch_delta) * unit, f64::from(yaw_delta) * unit);
    let (sp, cp) = (ow_core::num::sin_f64(ap), ow_core::num::cos_f64(ap));
    let (sy, cy) = (ow_core::num::sin_f64(ay), ow_core::num::cos_f64(ay));
    let (sr, cr) = (ow_core::num::sin_f64(ar), ow_core::num::cos_f64(ar));

    // Actor basis axes in world space (UE3 FRotationMatrix).
    let ax = [cp * cy, cp * sy, sp];
    let ay_vec = [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp];
    let az = [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp];

    // Local aim delta forward vector.
    let dcp = ow_core::num::cos_f64(dp);
    let lx = dcp * ow_core::num::cos_f64(dy);
    let ly = dcp * ow_core::num::sin_f64(dy);
    let lz = ow_core::num::sin_f64(dp);

    let wx = lx * ax[0] + ly * ay_vec[0] + lz * az[0];
    let wy = lx * ax[1] + ly * ay_vec[1] + lz * az[1];
    let wz = lx * ax[2] + ly * ay_vec[2] + lz * az[2];
    let len = ow_core::num::sqrt_f64(wx * wx + wy * wy + wz * wz);
    if len == 0.0 {
        [1.0, 0.0, 0.0]
    } else {
        [(wx / len) as f32, (wy / len) as f32, (wz / len) as f32]
    }
}

/// `WillowPawn.GetAimDirection()` (and `WillowPlayerPawn.GetAimDirection()`) in `ParityMode::Off`
/// (NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md section 2.1, UNVERIFIED in game). Read-only and load-free.
pub fn pawn_aim_direction(vm: &Vm, pawn: ObjRef) -> Result<Vec3, VmError> {
    const WHAT: &str = "WillowPawn.GetAimDirection";
    resident(vm, pawn)?;

    // WillowPlayerPawn override: when Controller is set, convert Controller.Rotation to forward vector.
    if is_a(vm, pawn, "WillowGame.WillowPlayerPawn")?
        && let Some((_, Some(ctrl))) = read_opt_obj(vm, pawn, "Controller", WHAT)?
    {
        resident(vm, ctrl)?;
        let rot = read_rotator(vm, ctrl, "Rotation", WHAT)?;
        return Ok(super::facing(rot));
    }

    // WillowPawn / WillowAIPawn / WillowAICranePawn / DeployableTurretActor:
    // check AimOffset (WillowAnimNodeAimOffset).
    if let Some((_, Some(ao))) = read_opt_obj(vm, pawn, "AimOffset", WHAT)? {
        resident(vm, ao)?;
        let (_, _, aim_val) = read_struct(vm, ao, "Aim", WHAT)?;
        let aim_x = struct_finite_float(vm, &aim_val, "X", WHAT)?.clamp(-1.0, 1.0);
        let aim_y = struct_finite_float(vm, &aim_val, "Y", WHAT)?.clamp(-1.0, 1.0);
        let (_, yaw_range) = read_finite_float(vm, ao, "YawRange", WHAT)?;
        let (_, pitch_up) = read_finite_float(vm, ao, "PitchRangeUp", WHAT)?;
        let (_, pitch_down) = read_finite_float(vm, ao, "PitchRangeDown", WHAT)?;
        let (_, arbitrary) = read_bool(vm, ao, "bArbitraryOrientation", WHAT)?;

        let yaw_delta = ow_core::num::trunc_i64_wrap_i32(f64::from(yaw_range * 182.04445_f32 * aim_x));
        let pitch_range = if aim_y >= 0.0 { pitch_up } else { pitch_down };
        let pitch_delta = ow_core::num::trunc_i64_wrap_i32(f64::from(pitch_range * 182.04445_f32 * aim_y));

        // Owning skeletal mesh's actor (missing -> zero rotator).
        let actor = if let Some((_, Some(skel))) = read_opt_obj(vm, ao, "SkelComponent", WHAT)? {
            resident(vm, skel)?;
            if has_prop(vm, skel, "Owner")? {
                match read_obj(vm, skel, "Owner", WHAT)?.1 {
                    Some(owner) => {
                        resident(vm, owner)?;
                        owner
                    }
                    None => return Ok(super::facing(Rotator::default())),
                }
            } else {
                pawn
            }
        } else {
            pawn
        };
        let actor_rot = read_rotator(vm, actor, "Rotation", WHAT)?;
        if !arbitrary {
            let yaw = wrap16(actor_rot.yaw.wrapping_add(yaw_delta));
            return Ok(super::facing(Rotator::new(pitch_delta, yaw, 0)));
        }
        let (_, head_look_at) = read_bool(vm, ao, "bUseLikeHeadLookAt", WHAT)?;
        if head_look_at {
            return Err(NotYet::layer_absent(
                "WillowPawn.GetAimDirection with bArbitraryOrientation && bUseLikeHeadLookAt: PivotOverrideSocket \
                 transform",
                "skeletal mesh socket transforms",
                RECORD_HOLDS_AND_MOVEMENT,
            )
            .into());
        }
        return Ok(compose_aim_arbitrary(actor_rot, pitch_delta, yaw_delta));
    }

    // AimOffset is None: pawn's world Actor.Rotation forward unit vector.
    let rot = read_rotator(vm, pawn, "Rotation", WHAT)?;
    Ok(super::facing(rot))
}

fn turn_poll() -> HostLatentPoll {
    Rc::new(|vm, action, _ticket, _delta| {
        const WHAT: &str = "WaitForPawnToTurn";
        resident(vm, action)?;
        let (_, pawn) = read_obj(vm, action, "MyWillowPawn", WHAT)?;
        let (_, mind) = read_obj(vm, action, "MyWillowMind", WHAT)?;
        let (Some(pawn), Some(mind)) = (pawn, mind) else {
            return Ok(LatentStatus::Done);
        };
        resident(vm, pawn)?;
        resident(vm, mind)?;
        if enum_name(vm, mind, "FacingPolicy")? == "FACE_NoChange" {
            return Ok(LatentStatus::Done);
        }
        let dir = pawn_aim_direction(vm, pawn)?;
        let target_yaw = yaw_of(dir[0], dir[1]);
        let desired = read_rotator(vm, pawn, "DesiredRotation", WHAT)?;
        let (last_prop, last_yaw) = read_int(vm, action, "LastYawCheck", WHAT)?;
        if turn_wait_continues(desired.yaw, target_yaw, last_yaw) {
            vm.space.write(action, PropAddr::scalar(last_prop), Value::Int(target_yaw))?;
            Ok(LatentStatus::Pending)
        } else {
            Ok(LatentStatus::Done)
        }
    })
}

fn n_wait_for_turn(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WaitForPawnToTurn";
    let me = this(c)?;
    resident(c.vm, me)?;
    let (_, pawn) = read_obj(c.vm, me, "MyWillowPawn", WHAT)?;
    // Preflight pawn direction and LastYawCheck BEFORE starting the latent wait or writing.
    let initial_yaw = if let Some(pawn) = pawn {
        let dir = pawn_aim_direction(c.vm, pawn)?;
        let (last_prop, _) = read_int(c.vm, me, "LastYawCheck", WHAT)?;
        Some((last_prop, yaw_of(dir[0], dir[1])))
    } else {
        None
    };
    let k = kind(c.vm, KIND_TURN, turn_poll)?;
    latent::start_host_latent(c, k)?;
    if let Some((last_prop, yaw)) = initial_yaw {
        c.vm.space.write(me, PropAddr::scalar(last_prop), Value::Int(yaw))?;
    }
    Ok(Value::None)
}

/// A direction's yaw in Unreal rotation units: `atan2(y, x) * 65535 / (2 pi)`, rounded to the nearest integer. The
/// note does not give the precision; this computes in double through `ow_core::num` (UNVERIFIED).
pub fn yaw_of(x: f32, y: f32) -> i32 {
    if !x.is_finite() || !y.is_finite() {
        return 0;
    }
    let turns = ow_core::num::atan2_f64(f64::from(y), f64::from(x)) * 65535.0 / std::f64::consts::TAU;
    ow_core::num::trunc_i32_f64(turns.round())
}

/// An angle wrapped to a signed 16-bit angle.
fn wrap16(a: i32) -> i32 {
    i32::from(a as i16)
}

/// `WaitForPawnToTurn`'s poll rule (the note's step 3): with `desired` the pawn's `DesiredRotation.Yaw`, `target` the
/// target yaw now and `last` the `LastYawCheck`, whether the wait continues: the error (`desired - target`, wrapped)
/// is above 255 in magnitude and either it and the previous error (`desired - last`, wrapped) are on the same side
/// (both positive, or both zero or negative), or either magnitude is above 16383. The caller then stores `target` in
/// `LastYawCheck`.
pub fn turn_wait_continues(desired: i32, target: i32, last: i32) -> bool {
    let error = wrap16(desired.wrapping_sub(target));
    let previous = wrap16(desired.wrapping_sub(last));
    error.abs() > 255 && ((error > 0) == (previous > 0) || previous.abs() > 16383 || error.abs() > 16383)
}

fn stop_poll() -> HostLatentPoll {
    Rc::new(|vm, action, _ticket, _delta| {
        const WHAT: &str = "WaitForPawnToStop";
        resident(vm, action)?;
        let Some(pawn) = read_obj(vm, action, "MyGearboxPawn", WHAT)?.1 else {
            // Section 2.2 (confirmed): native reads MyGearboxPawn.Velocity/Acceleration without a null check.
            return Err(bad(
                WHAT,
                "WaitForPawnToStop: MyGearboxPawn is None (native dereferences without null check)",
            ));
        };
        resident(vm, pawn)?;
        for name in ["Velocity", "Acceleration"] {
            let v = read_vec3(vm, pawn, name, WHAT)?;
            if v.iter().any(|&x| x != 0.0) {
                return Ok(LatentStatus::Pending);
            }
        }
        Ok(LatentStatus::Done)
    })
}

fn n_wait_for_stop(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let k = kind(c.vm, KIND_STOP, stop_poll)?;
    latent::start_host_latent(c, k)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// The state steps (tree-action step vs rule-engine step)
// ---------------------------------------------------------------------------------------------------------------

/// Tree-action state step called from `AIComponent.Tick` (`UpdateState(DeltaTime)`, section 2.3 item 1, UNVERIFIED):
/// gated on `bInitialized && !bDoWorkFinished && StateFrame.Code != None`, uses raw `delta`, stops at the 5th state
/// change, and **never** notifies `ParentSequence`.
pub fn step_tree_action(vm: &mut Vm, action: ObjRef, delta: f32) -> Result<(), VmError> {
    const WHAT: &str = "step_tree_action";
    if !delta.is_finite() || delta < 0.0 {
        return Err(bad(WHAT, format!("delta must be finite and non-negative, got {delta}")));
    }
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    resident(vm, action)?;
    let (_, init) = read_bool(vm, action, "bInitialized", WHAT)?;
    let done = read_opt_bool(vm, action, "bDoWorkFinished", WHAT)?.is_some_and(|(_, b)| b);
    if !init || done || !ow_vm::states::has_state_code(vm, action)? {
        return Ok(());
    }
    ow_vm::states::process_action_sequence(vm, action, delta)
}

/// Clears any pending host latent action and zeroes `LatentFloat` on `action` (`EndLatentAction`, section 2.3).
fn end_latent_action(vm: &mut Vm, action: ObjRef) -> Result<(), VmError> {
    if let Some(h) = latent::host_latent_of(vm, action)? {
        latent::finish_host_latent(vm, action, h.ticket())?;
    }
    if has_prop(vm, action, "LatentFloat")? {
        let (p, _) = read_finite_float(vm, action, "LatentFloat", "EndLatentAction")?;
        vm.space.write(action, PropAddr::scalar(p), Value::Float(0.0))?;
    }
    Ok(())
}

/// Rule-engine `ParentSequence` child-finished routine (`bAbortParent = false`, section 2.3 item 2, UNVERIFIED):
/// 1. If `parent.ChildSequence` is set: clears `child.ParentSequence = None`, runs child stop cleanup
///    (clears `child.ChildSequence = None`, checks `FlagValuesToSetOnEnd`, raises `StopSequence()`, calls
///    `EndLatentAction()`, and repeats up any remaining `ParentSequence` link), and clears `parent.ChildSequence = None`.
/// 2. Restores `parent.AttachedRule.MyActionSequence = parent` when present.
/// 3. Calls `parent.EndLatentAction()` (clearing `LatentAction` and `LatentFloat`, ending poll 1001 wait).
fn notify_parent_child_finished(vm: &mut Vm, parent: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "ActionSequence.ChildFinished";
    resident(vm, parent)?;

    // Preflight parent and child before mutating.
    let child_prop_opt = read_opt_obj(vm, parent, "ChildSequence", WHAT)?;
    let child_opt = child_prop_opt.and_then(|(_, c)| c);
    let attached_rule = read_opt_obj(vm, parent, "AttachedRule", WHAT)?.and_then(|(_, r)| r);
    if let Some(rule) = attached_rule {
        resident(vm, rule)?;
        let _ = read_opt_obj(vm, rule, "MyActionSequence", WHAT)?;
    }
    if has_prop(vm, parent, "LatentFloat")? {
        let _ = read_finite_float(vm, parent, "LatentFloat", WHAT)?;
    }

    if let Some(child) = child_opt {
        preflight_stop_sequence(vm, child, WHAT)?;
    }

    // --- Commit phase ---
    let entry = marks(vm);
    if let (Some((parent_child_prop, _)), Some(child)) = (child_prop_opt, child_opt) {
        let (c_parent_prop, _) = read_obj(vm, child, "ParentSequence", WHAT)?;
        vm.space.write(child, PropAddr::scalar(c_parent_prop), Value::Object(None))?;

        // Child stop cleanup (repeating up any remaining ParentSequence link with cycle bound).
        let mut cursor = Some(child);
        let mut seen: Vec<ObjRef> = Vec::new();
        while let Some(cur) = cursor {
            if seen.contains(&cur) || seen.len() >= PARENT_DEPTH {
                return Err(bad(
                    WHAT,
                    format!("StopSequence cleanup ParentSequence chain loops or exceeds depth {PARENT_DEPTH}"),
                ));
            }
            seen.push(cur);
            if let Some((cc_prop, _)) = read_opt_obj(vm, cur, "ChildSequence", WHAT)? {
                vm.space.write(cur, PropAddr::scalar(cc_prop), Value::Object(None))?;
            }
            if let Some(stop_fn) =
                find_loaded_method_ro(vm, cur, "StopSequence").map_err(|e| map_partial_writes(vm, entry, e))?
            {
                let declared = vm.function(stop_fn).map_or(0, |d| d.params.len());
                if declared != 0 {
                    return Err(bad(
                        WHAT,
                        format!("{}.StopSequence declares {declared} params, expected 0", path_of(vm, cur)),
                    ));
                }
                vm.call(stop_fn, Some(cur), vec![]).map_err(|e| map_partial_writes(vm, entry, e))?;
            }
            end_latent_action(vm, cur)?;
            cursor = read_opt_obj(vm, cur, "ParentSequence", WHAT)?.and_then(|(_, p)| p);
            if let Some(next_p) = cursor {
                preflight_stop_sequence(vm, next_p, WHAT).map_err(|e| map_partial_writes(vm, entry, e))?;
            }
        }
        vm.space.write(parent, PropAddr::scalar(parent_child_prop), Value::Object(None))?;
    }

    if let Some(rule) = attached_rule
        && let Some((cur_seq_prop, _)) = read_opt_obj(vm, rule, "MyActionSequence", WHAT)?
    {
        vm.space.write(rule, PropAddr::scalar(cur_seq_prop), Value::Object(Some(parent)))?;
    }

    end_latent_action(vm, parent)?;
    Ok(())
}

/// Write-free preflight of one sequence node in `notify_parent_child_finished` stop cleanup.
fn preflight_stop_sequence(vm: &Vm, seq: ObjRef, what: &str) -> Result<(), VmError> {
    resident(vm, seq)?;
    let _ = read_obj(vm, seq, "ParentSequence", what)?;
    let _ = read_opt_obj(vm, seq, "ChildSequence", what)?;
    if has_prop(vm, seq, "LatentFloat")? {
        let _ = read_finite_float(vm, seq, "LatentFloat", what)?;
    }
    if has_prop(vm, seq, "FlagValuesToSetOnEnd")? {
        let (_, _, flags) = read_array(vm, seq, "FlagValuesToSetOnEnd", what)?;
        if !flags.is_empty()
            && let Some((_, Some(_))) = read_opt_obj(vm, seq, "MyRuleEngine", what)?
        {
            return Err(NotYet::not_ported(
                "ActionSequence child-finished: applying non-empty FlagValuesToSetOnEnd through MyRuleEngine",
                RECORD_HOLDS_AND_MOVEMENT,
            )
            .into());
        }
    }
    if let Some(stop_fn) = find_loaded_method_ro(vm, seq, "StopSequence")? {
        let declared = vm.function(stop_fn).map_or(0, |d| d.params.len());
        if declared != 0 {
            return Err(bad(
                what,
                format!("{}.StopSequence declares {declared} params, expected 0", path_of(vm, seq)),
            ));
        }
        vm.check_call(stop_fn, Vec::new())?;
    }
    Ok(())
}

/// One rule-engine action-sequence state step of `action` with `delta` (section 2.3 item 2, UNVERIFIED).
/// When state code runs out and `ParentSequence` is set, runs the parent's child-finished cleanup and ends
/// the parent's pending latent wait (poll 1001).
pub fn step_action(vm: &mut Vm, action: ObjRef, delta: f32) -> Result<(), VmError> {
    const WHAT: &str = "step_action";
    if !delta.is_finite() || delta < 0.0 {
        return Err(bad(WHAT, format!("delta must be finite and non-negative, got {delta}")));
    }
    resident(vm, action)?;
    let had_code = ow_vm::states::has_state_code(vm, action)?;
    ow_vm::states::process_action_sequence(vm, action, delta)?;
    if had_code
        && !ow_vm::states::has_state_code(vm, action)?
        && let Some(parent) = read_obj(vm, action, "ParentSequence", WHAT)?.1
    {
        notify_parent_child_finished(vm, parent)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Target records and the mind's queries
// ---------------------------------------------------------------------------------------------------------------

/// The first non-empty record of `component`'s `Targets` whose `Target` is `actor`.
fn record_for(vm: &mut Vm, component: ObjRef, actor: Option<ObjRef>) -> Result<Value, VmError> {
    let Some(actor) = actor else {
        return Ok(Value::Object(None));
    };
    for record in array(vm, component, "Targets")? {
        let Value::Object(Some(r)) = record else {
            continue;
        };
        if object(vm, r, "Target")? == Some(actor) {
            return Ok(Value::Object(Some(r)));
        }
    }
    Ok(Value::Object(None))
}

/// The search with `bParent`: on a component with a parent the note climbs to the parent's records, which this port
/// does not model (`super::vm`, "No parent"), so that case is `NotYet`; otherwise the component's own list.
fn record_for_parent(
    vm: &mut Vm,
    component: ObjRef,
    actor: Option<ObjRef>,
    b_parent: bool,
    has_parent: bool,
) -> Result<Value, VmError> {
    if b_parent && has_parent && actor.is_some() {
        return Err(NotYet::not_ported(
            "AIComponent.GetTargetRecordFor with bParent on a component with a parent (a population den member): the \
             parent's records",
            RECORD_MOVEMENT,
        )
        .into());
    }
    record_for(vm, component, actor)
}

/// The optional `bParent` argument at `index` (absent: false).
fn b_parent(c: &NativeCall<'_>, index: usize) -> Result<bool, VmError> {
    if index >= c.arg_count() {
        return Ok(false);
    }
    Ok(truth(c.vm, c.arg(index)?))
}

fn n_target_record(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    let current = object(c.vm, me, "CurrentTarget")?;
    let parent = b_parent(c, 0)?;
    let has_parent = super::vm::component_has_parent(c.vm, me)?;
    record_for_parent(c.vm, me, current, parent, has_parent)
}

fn n_target_record_for(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    let actor = match c.arg(0)? {
        Value::Object(o) => *o,
        _ => None,
    };
    let parent = b_parent(c, 1)?;
    let has_parent = super::vm::component_has_parent(c.vm, me)?;
    record_for_parent(c.vm, me, actor, parent, has_parent)
}

/// `WillowMind.GetPopOpDen()` in `ParityMode::Off` (section 2.5, UNVERIFIED in game), read-only and load-free.
/// Reads `GearboxGlobals.ThePopulationMaster.OpportunityList[PopulationOpportunityIndex].LoadedOpportunity`
/// and casts to `WillowGame.PopulationOpportunityDen`.
pub fn get_pop_op_den(vm: &Vm, mind: ObjRef) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "WillowMind.GetPopOpDen";
    resident(vm, mind)?;
    let (_, idx) = read_int(vm, mind, "PopulationOpportunityIndex", WHAT)?;
    let globals = match vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => q
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_world::query::WorldQuery"))?
            .globals(),
        None => None,
    };
    let Some(globals) = globals else {
        return Ok(None);
    };
    resident(vm, globals)?;
    let Some(master) = read_obj(vm, globals, "ThePopulationMaster", WHAT)?.1 else {
        return Ok(None);
    };
    resident(vm, master)?;
    let (_, _, list) = read_array(vm, master, "OpportunityList", WHAT)?;
    let Ok(uidx) = usize::try_from(idx) else {
        return Ok(None);
    };
    let Some(entry) = list.get(uidx) else {
        return Ok(None);
    };
    let Some(opp) = struct_obj(vm, entry, "LoadedOpportunity", WHAT)? else {
        return Ok(None);
    };
    if is_a(vm, opp, "WillowGame.PopulationOpportunityDen")? {
        Ok(Some(opp))
    } else {
        Ok(None)
    }
}

fn n_pop_op_den(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c)?;
    Ok(Value::Object(get_pop_op_den(c.vm, me)?))
}

fn n_too_far_from_home(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowMind.IsTooFarFromHome";
    let me = this(c)?;
    resident(c.vm, me)?;
    let Some(pawn) = read_obj(c.vm, me, "Pawn", WHAT)?.1 else {
        return Ok(Value::Bool(false));
    };
    let Some(den) = get_pop_op_den(c.vm, me)? else {
        return Ok(Value::Bool(false));
    };
    resident(c.vm, pawn)?;
    resident(c.vm, den)?;
    let pawn_loc = read_vec3(c.vm, pawn, "Location", WHAT)?;
    let den_loc = read_vec3(c.vm, den, "Location", WHAT)?;
    let (_, radius) = read_finite_float(c.vm, den, "PatrolRadius", WHAT)?;
    let dx = f64::from(pawn_loc[0]) - f64::from(den_loc[0]);
    let dy = f64::from(pawn_loc[1]) - f64::from(den_loc[1]);
    let dist_2d = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    Ok(Value::Bool(dist_2d > f64::from(radius)))
}

/// `WillowMind.IsInScriptedMovement()` in `ParityMode::Off` (section 2.4, UNVERIFIED in game):
/// clears `FollowActor = None` only when it is an `Engine.Pawn` with `bDeleteMe || bIsDead` (a non-`Pawn`
/// `FollowActor` is never cleared even when `bDeleteMe` is set), then returns whether any of
/// `ScriptedMoveTarget`, `ScriptedFocus`, `bScriptedHoldPosition`, or `FollowActor` is set.
fn n_in_scripted_movement(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowMind.IsInScriptedMovement";
    let me = this(c)?;
    resident(c.vm, me)?;
    let (follow_prop, mut follow_actor) = read_obj(c.vm, me, "FollowActor", WHAT)?;
    let (_, move_target) = read_obj(c.vm, me, "ScriptedMoveTarget", WHAT)?;
    let (_, scripted_focus) = read_obj(c.vm, me, "ScriptedFocus", WHAT)?;
    let (_, hold_pos) = read_bool(c.vm, me, "bScriptedHoldPosition", WHAT)?;

    let mut clear_follow = false;
    if let Some(fa) = follow_actor
        && is_a(c.vm, fa, "Engine.Pawn")?
    {
        resident(c.vm, fa)?;
        let (_, delete_me) = read_bool(c.vm, fa, "bDeleteMe", WHAT)?;
        let (_, is_dead) = read_bool(c.vm, fa, "bIsDead", WHAT)?;
        if delete_me || is_dead {
            clear_follow = true;
        }
    }
    if clear_follow {
        c.vm.space.write(me, PropAddr::scalar(follow_prop), Value::Object(None))?;
        follow_actor = None;
    }
    let any = move_target.is_some() || scripted_focus.is_some() || hold_pos || follow_actor.is_some();
    Ok(Value::Bool(any))
}

/// Reads an `Object.Flag` scalar byte/int/bool field as non-zero bool.
fn flag_field_nonzero(vm: &Vm, flag_val: &Value, name: &str, what: &str) -> Result<bool, VmError> {
    let (decl, val) = struct_field_decl(vm, flag_val, name, what)?;
    match (&decl.kind, val) {
        (PropKind::Byte { .. }, Value::Byte(b)) => Ok(*b != 0),
        (PropKind::Int, Value::Int(i)) => Ok(*i != 0),
        (PropKind::Bool, Value::Bool(b)) => Ok(*b),
        _ => Err(bad(what, format!("Object.Flag.{name} is not a scalar byte/int/bool"))),
    }
}

/// Writes `0` or `1` to an `Object.Flag` scalar byte/int/bool field, preserving its declared kind.
fn set_flag_field(vm: &Vm, flag_val: &mut Value, name: &str, on: bool, what: &str) -> Result<(), VmError> {
    let kind = struct_field_decl(vm, flag_val, name, what)?.0.kind.clone();
    let v = match kind {
        PropKind::Byte { .. } => Value::Byte(u8::from(on)),
        PropKind::Int => Value::Int(i32::from(on)),
        PropKind::Bool => Value::Bool(on),
        _ => return Err(bad(what, format!("Object.Flag.{name} is not a scalar byte/int/bool"))),
    };
    set_field(vm, flag_val, name, v);
    Ok(())
}

/// `WillowMind.ShouldLookAtPlayer()` in `ParityMode::Off` (section 2.5, UNVERIFIED in game):
/// 1. False if `MyWillowPawn` is None, `AIClass` is None, or no world exists.
/// 2. Evaluates `LookAtPlayer` (`Object.Flag`): expires when `Value != 0 && Duration > 0.0001` and
///    `now < RaisedTime || now - RaisedTime > Duration`; returns true if `Value != 0` after the check.
/// 3. Runs `MyWillowPawn.GetPrimaryUser()` pruning on `PawnsUsingMe` (emptying `MissionsAcceptedByPrimaryUser`
///    and raising `OnNewPrimaryUser()` when entries are removed and a live front remains); true if a live user exists.
/// 4. Else true iff `AIClass.bWatchPlayerWhenUsed && LastUsedTime > 0.0 && now - LastUsedTime < AIClass.WatchPlayerTime`.
fn n_look_at_player(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowMind.ShouldLookAtPlayer";
    let me = this(c)?;
    resident(c.vm, me)?;
    let (_, pawn_opt) = read_obj(c.vm, me, "MyWillowPawn", WHAT)?;
    let (_, ai_class_opt) = read_obj(c.vm, me, "AIClass", WHAT)?;
    let (Some(pawn), Some(ai_class)) = (pawn_opt, ai_class_opt) else {
        return Ok(Value::Bool(false));
    };
    let Some(now) = world_now(c.vm, me, WHAT)? else {
        return Ok(Value::Bool(false));
    };

    // Preflight LookAtPlayer (Object.Flag).
    let (lap_prop, _, mut lap_val) = read_struct(c.vm, me, "LookAtPlayer", WHAT)?;
    let lap_on = flag_field_nonzero(c.vm, &lap_val, "Value", WHAT)?;
    let _ = flag_field_nonzero(c.vm, &lap_val, "Raised", WHAT)?;
    let _ = flag_field_nonzero(c.vm, &lap_val, "Lowered", WHAT)?;
    let raised_time = struct_finite_float(c.vm, &lap_val, "RaisedTime", WHAT)?;
    let _ = struct_finite_float(c.vm, &lap_val, "LoweredTime", WHAT)?;
    let duration = struct_finite_float(c.vm, &lap_val, "Duration", WHAT)?;

    let expired = lap_on && duration > 0.0001 && (now < raised_time || (now - raised_time) > duration);
    let lap_after = lap_on && !expired;

    // Preflight GetPrimaryUser and fallback BEFORE any write when LookAtPlayer will not return true.
    let mut pawns_using_prop = None;
    let mut missions_prop = None;
    let mut kept_users: Vec<Value> = Vec::new();
    let mut any_removed = false;
    let mut live_front: Option<ObjRef> = None;
    let mut new_primary_fn = None;
    let mut fallback_answer = false;

    if !lap_after {
        resident(c.vm, pawn)?;
        let (pu_prop, _, users) = read_array(c.vm, pawn, "PawnsUsingMe", WHAT)?;
        pawns_using_prop = Some(pu_prop);
        for item in users {
            match item {
                Value::Object(None) => any_removed = true,
                Value::Object(Some(u)) => {
                    resident(c.vm, u)?;
                    let destroyed = c.vm.space.heap.get(u)?.destroyed;
                    let delete_me = read_opt_bool(c.vm, u, "bDeleteMe", WHAT)?.is_some_and(|(_, b)| b);
                    if destroyed || delete_me {
                        any_removed = true;
                    } else {
                        if live_front.is_none() {
                            live_front = Some(u);
                        }
                        kept_users.push(Value::Object(Some(u)));
                    }
                }
                other => {
                    return Err(bad(
                        WHAT,
                        format!("PawnsUsingMe entry holds {}, not an object", other.kind_name()),
                    ));
                }
            }
        }
        if any_removed {
            let (m_prop, _, _) = read_array(c.vm, pawn, "MissionsAcceptedByPrimaryUser", WHAT)?;
            missions_prop = Some(m_prop);
            if live_front.is_some() {
                let f = find_loaded_method_ro(c.vm, pawn, "OnNewPrimaryUser")?
                    .ok_or_else(|| bad(WHAT, format!("{} declares no OnNewPrimaryUser", path_of(c.vm, pawn))))?;
                let declared = c.vm.function(f).map_or(0, |d| d.params.len());
                if declared != 0 {
                    return Err(bad(
                        WHAT,
                        format!("{}.OnNewPrimaryUser declares {declared} params, expected 0", path_of(c.vm, pawn)),
                    ));
                }
                c.vm.check_call(f, Vec::new())?;
                new_primary_fn = Some(f);
            }
        }
        if live_front.is_none() {
            resident(c.vm, ai_class)?;
            let (_, watch) = read_bool(c.vm, ai_class, "bWatchPlayerWhenUsed", WHAT)?;
            let (_, watch_time) = read_finite_float(c.vm, ai_class, "WatchPlayerTime", WHAT)?;
            let (_, last_used) = read_finite_float(c.vm, me, "LastUsedTime", WHAT)?;
            fallback_answer = watch && last_used > 0.0 && (now - last_used) < watch_time;
        }
    }

    // --- Commit phase ---
    let entry = marks(c.vm);
    if expired {
        set_flag_field(c.vm, &mut lap_val, "Value", false, WHAT)?;
        set_flag_field(c.vm, &mut lap_val, "Raised", false, WHAT)?;
        set_flag_field(c.vm, &mut lap_val, "Lowered", true, WHAT)?;
        set_field(c.vm, &mut lap_val, "LoweredTime", Value::Float(now));
        set_field(c.vm, &mut lap_val, "RaisedTime", Value::Float(0.0));
        set_field(c.vm, &mut lap_val, "Duration", Value::Float(0.0));
        c.vm.space.write(me, PropAddr::scalar(lap_prop), lap_val)?;
    }
    if lap_after {
        return Ok(Value::Bool(true));
    }
    if any_removed {
        if let Some(pu_prop) = pawns_using_prop {
            c.vm.space.write(pawn, PropAddr::scalar(pu_prop), Value::Array(Rc::new(kept_users)))?;
        }
        if let Some(m_prop) = missions_prop {
            c.vm.space.write(pawn, PropAddr::scalar(m_prop), Value::Array(Rc::new(Vec::new())))?;
        }
        if let Some(f) = new_primary_fn {
            c.vm.call(f, Some(pawn), vec![])
                .map_err(|e| map_partial_writes(c.vm, entry, e))?;
        }
    }
    if live_front.is_some() {
        return Ok(Value::Bool(true));
    }
    Ok(Value::Bool(fallback_answer))
}

fn bool_arg(c: &NativeCall<'_>, idx: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(idx) {
        return Err(bad(what, format!("missing bool argument at index {idx}")));
    }
    match c.arg(idx)? {
        Value::Bool(b) => Ok(*b),
        Value::Byte(b) => Ok(*b != 0),
        other => Err(bad(what, format!("argument {idx} holds {}, not a bool", other.kind_name()))),
    }
}

/// `WillowMind.CheckForPerch(bool bCombat, bool bClosest)` in `ParityMode::Off`
/// (`NATIVE_AI_MOVEMENT.md` + `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` section 2.5, UNVERIFIED in game).
fn n_check_for_perch(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowMind.CheckForPerch";
    let me = this(c)?;
    let b_combat = bool_arg(c, 0, WHAT)?;
    let b_closest = bool_arg(c, 1, WHAT)?;
    resident(c.vm, me)?;

    let slot_name = if b_combat { "CombatPerch" } else { "PatrolPerch" };
    let (slot_prop, existing) = read_obj(c.vm, me, slot_name, WHAT)?;
    let (_, pawn_opt) = read_obj(c.vm, me, "Pawn", WHAT)?;
    let (_, my_willow_pawn) = read_obj(c.vm, me, "MyWillowPawn", WHAT)?;
    let mind_loc = read_vec3(c.vm, me, "Location", WHAT)?;

    // Step 1: check existing perch in slot.
    let mut drop_existing = false;
    if let Some(perch) = existing {
        resident(c.vm, perch)?;
        let destroyed = c.vm.space.heap.get(perch)?.destroyed;
        let delete_me = read_bool(c.vm, perch, "bDeleteMe", WHAT)?.1;
        if destroyed || delete_me {
            drop_existing = true;
        } else {
            return Ok(Value::None);
        }
    }

    // Step 2: check Pawn, BodyClass, and GetPopOpDen().
    let body_class_opt = match pawn_opt {
        Some(p) => {
            resident(c.vm, p)?;
            read_obj(c.vm, p, "BodyClass", WHAT)?.1
        }
        None => None,
    };
    let den_opt = get_pop_op_den(c.vm, me)?;
    let (Some(pawn), Some(body_class), Some(den)) = (pawn_opt, body_class_opt, den_opt) else {
        if drop_existing {
            c.vm.space.write(me, PropAddr::scalar(slot_prop), Value::Object(None))?;
        }
        return Ok(Value::None);
    };
    resident(c.vm, body_class)?;
    resident(c.vm, den)?;

    // Step 3a: den perch refresh gate (bFoundPerches). Refused before any write if clear.
    let (_, found_perches) = read_bool(c.vm, den, "bFoundPerches", WHAT)?;
    if !found_perches {
        return Err(NotYet::layer_absent(
            "WillowMind.CheckForPerch: PopulationOpportunityDen perch refresh (bFoundPerches is clear)",
            "world actor spatial query",
            RECORD_HOLDS_AND_MOVEMENT,
        )
        .into());
    }

    let now = world_now(c.vm, me, WHAT)?;
    let (_, pawn_body_tag) = read_obj(c.vm, body_class, "BodyTag", WHAT)?;
    let pawn_loc = read_vec3(c.vm, pawn, "Location", WHAT)?;

    // Read mind.GetTarget() (AIComponent.CurrentTarget, or None if no AIComponent).
    let mind_target = match read_opt_obj(c.vm, me, "AIComponent", WHAT)?.and_then(|(_, o)| o) {
        Some(comp) => {
            resident(c.vm, comp)?;
            read_obj(c.vm, comp, "CurrentTarget", WHAT)?.1
        }
        None => None,
    };

    // Preflight all den perches and gather pure-check candidates (with optional CanUseExpression evaluator).
    let (_, _, perches) = read_array(c.vm, den, "Perches", WHAT)?;
    struct Candidate {
        perch: ObjRef,
        user_prop: ow_object::ids::PropId,
        dist_2d_sq: f64,
        expr: Option<(ObjRef, ow_object::ids::FuncId)>,
    }
    let mut pre_candidates: Vec<Candidate> = Vec::new();

    for entry in perches {
        let perch = match entry {
            Value::Object(Some(p)) => p,
            Value::Object(None) => continue,
            other => {
                return Err(bad(
                    WHAT,
                    format!("Den.Perches entry holds {}, not an object", other.kind_name()),
                ));
            }
        };
        resident(c.vm, perch)?;
        let (user_prop, user) = read_obj(c.vm, perch, "User", WHAT)?;
        let (_, perch_def_opt) = read_obj(c.vm, perch, "PerchDef", WHAT)?;
        let (_, enabled) = read_bool(c.vm, perch, "bEnabled", WHAT)?;
        let (_, delete_me) = read_bool(c.vm, perch, "bDeleteMe", WHAT)?;
        let destroyed = c.vm.space.heap.get(perch)?.destroyed;
        let (_, cooldown_time) = read_finite_float(c.vm, perch, "CooldownTime", WHAT)?;
        let perch_loc = read_vec3(c.vm, perch, "Location", WHAT)?;

        if user.is_some() || !enabled || delete_me || destroyed {
            continue;
        }
        let Some(perch_def) = perch_def_opt else {
            continue;
        };
        resident(c.vm, perch_def)?;

        // Perch check 1: IsOnCooldown() must be false (on cooldown iff world exists && now < CooldownTime).
        if now.is_some_and(|t| t < cooldown_time) {
            continue;
        }

        // PerchDef.bCombatPerch == bCombat.
        let (_, is_combat_perch) = read_bool(c.vm, perch_def, "bCombatPerch", WHAT)?;
        if is_combat_perch != b_combat {
            continue;
        }

        // Body-tag check: BodyClass.BodyTag non-None and found in PerchDef.AnimMap[*].Key (cooked PerchAnimData.Key).
        let (_, _, anim_map) = read_array(c.vm, perch_def, "AnimMap", WHAT)?;
        let Some(body_tag) = pawn_body_tag else {
            continue;
        };
        let mut body_tag_matched = false;
        for anim_entry in &anim_map {
            if struct_obj(c.vm, anim_entry, "Key", WHAT)? == Some(body_tag) {
                body_tag_matched = true;
                break;
            }
        }
        if !body_tag_matched {
            continue;
        }

        // Perch check 2: TargetVolumes (empty passes; else mind.GetTarget() in some Volume.Touching).
        let (_, _, target_vols) = read_array(c.vm, perch, "TargetVolumes", WHAT)?;
        if !target_vols.is_empty() {
            let Some(target) = mind_target else {
                continue;
            };
            let mut in_volume = false;
            for vol_val in target_vols {
                let vol = match vol_val {
                    Value::Object(Some(v)) => v,
                    Value::Object(None) => continue,
                    other => {
                        return Err(bad(
                            WHAT,
                            format!("Perch.TargetVolumes entry holds {}, not an object", other.kind_name()),
                        ));
                    }
                };
                resident(c.vm, vol)?;
                let (_, _, touching) = read_array(c.vm, vol, "Touching", WHAT)?;
                for t_val in touching {
                    if let Value::Object(Some(t)) = t_val
                        && t == target
                    {
                        in_volume = true;
                        break;
                    }
                }
                if in_volume {
                    break;
                }
            }
            if !in_volume {
                continue;
            }
        }

        // Distance check for combat perches (strict UseHeight vertical and UseRadius horizontal).
        if b_combat {
            let (_, use_height) = read_finite_float(c.vm, perch, "UseHeight", WHAT)?;
            let (_, use_radius) = read_finite_float(c.vm, perch, "UseRadius", WHAT)?;
            let dz = (f64::from(perch_loc[2]) - f64::from(pawn_loc[2])).abs();
            let dx = f64::from(perch_loc[0]) - f64::from(pawn_loc[0]);
            let dy = f64::from(perch_loc[1]) - f64::from(pawn_loc[1]);
            let dist_2d = ow_core::num::sqrt_f64(dx * dx + dy * dy);
            if !(dz < f64::from(use_height) && dist_2d < f64::from(use_radius)) {
                continue;
            }
        }

        // Preflight CanUseExpression (Perch check 3).
        let (_, expr_opt) = read_obj(c.vm, perch_def, "CanUseExpression", WHAT)?;
        let expr = if let Some(expr_obj) = expr_opt {
            resident(c.vm, expr_obj)?;
            let eval_fn = find_loaded_method_ro(c.vm, expr_obj, "Evaluate")?
                .ok_or_else(|| bad(WHAT, format!("{} declares no Evaluate", path_of(c.vm, expr_obj))))?;
            let declared = c.vm.function(eval_fn).map_or(0, |d| d.params.len());
            if declared != 1 {
                return Err(bad(
                    WHAT,
                    format!("{}.Evaluate declares {declared} params, expected 1", path_of(c.vm, expr_obj)),
                ));
            }
            c.vm.check_call(eval_fn, vec![Value::Object(Some(me))])?;
            Some((expr_obj, eval_fn))
        } else {
            None
        };

        let mdx = f64::from(perch_loc[0]) - f64::from(mind_loc[0]);
        let mdy = f64::from(perch_loc[1]) - f64::from(mind_loc[1]);
        pre_candidates.push(Candidate {
            perch,
            user_prop,
            dist_2d_sq: mdx * mdx + mdy * mdy,
            expr,
        });
    }

    // --- Commit phase ---
    let entry = marks(c.vm);
    if drop_existing {
        c.vm.space.write(me, PropAddr::scalar(slot_prop), Value::Object(None))?;
    }

    // Evaluate CanUseExpression(mind) on pre-filtered candidates.
    let mut candidates: Vec<Candidate> = Vec::with_capacity(pre_candidates.len());
    for cand in pre_candidates {
        if let Some((expr_obj, eval_fn)) = cand.expr {
            let ret = c
                .vm
                .call(eval_fn, Some(expr_obj), vec![Value::Object(Some(me))])
                .map_err(|e| map_partial_writes(c.vm, entry, e))?
                .ret;
            if !truth(c.vm, &ret) {
                continue;
            }
        }
        candidates.push(cand);
    }

    if candidates.is_empty() {
        c.vm.space.write(me, PropAddr::scalar(slot_prop), Value::Object(None))?;
        return Ok(Value::None);
    }

    let pick_idx = if b_closest {
        let mut best_i = 0usize;
        let mut best_d = candidates[0].dist_2d_sq;
        for (i, cand) in candidates.iter().enumerate().skip(1) {
            if cand.dist_2d_sq < best_d {
                best_d = cand.dist_2d_sq;
                best_i = i;
            }
        }
        best_i
    } else {
        usize::from(c.vm.rng.crt(CrtStream::AiDecision).rand15()) % candidates.len()
    };

    let chosen = &candidates[pick_idx];
    c.vm.space.write(me, PropAddr::scalar(slot_prop), Value::Object(Some(chosen.perch)))?;
    c.vm.space
        .write(chosen.perch, PropAddr::scalar(chosen.user_prop), Value::Object(my_willow_pawn))?;
    Ok(Value::None)
}

/// Binds the natives of this module in `ParityMode::Off` (module documentation); `actions::Pack` calls it before it
/// binds its own `NotYet` for the latent moves, which then keep only the ones left unbound here.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    // Called directly (not through a fn pointer), so `actions::bind`'s #[track_caller] names this file (lane
    // SHADOW-AUDIT-FOLLOWUPS-2).
    for (path, body) in bodies(vm) {
        super::actions::bind(vm, path, body)?;
    }
    Ok(())
}

/// The paths [`register`] binds and their bodies: the 14 stock natives in `ParityMode::Off`, none under Reference.
pub(crate) fn bodies(vm: &Vm) -> Vec<(&'static str, NativeFn)> {
    if vm.parity != ParityMode::Off {
        return Vec::new();
    }
    let bodies: [(&'static str, NativeFn); 14] = [
        (SLEEP, Rc::new(n_sleep)),
        (INTERRUPT, Rc::new(n_interrupt)),
        (WAIT_FOR_PATH, Rc::new(n_wait_for_path)),
        (FOLLOW_PATH, Rc::new(n_follow_path)),
        (FINISH_PATH, Rc::new(n_finish_path)),
        (WAIT_FOR_TURN, Rc::new(n_wait_for_turn)),
        (WAIT_FOR_STOP, Rc::new(n_wait_for_stop)),
        (TARGET_RECORD, Rc::new(n_target_record)),
        (TARGET_RECORD_FOR, Rc::new(n_target_record_for)),
        (POP_OP_DEN, Rc::new(n_pop_op_den)),
        (TOO_FAR_FROM_HOME, Rc::new(n_too_far_from_home)),
        (IN_SCRIPTED_MOVEMENT, Rc::new(n_in_scripted_movement)),
        (LOOK_AT_PLAYER, Rc::new(n_look_at_player)),
        (CHECK_FOR_PERCH, Rc::new(n_check_for_perch)),
    ];
    bodies.into_iter().collect()
}
