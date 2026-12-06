//! Owner: lane IMPL-MAYA-RESOLVERS-AND-EVALUATORS. Clean-room `ParityMode::Off` implementations of the five Maya
//! `ExpressionEvaluator` natives recorded in `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` sections
//! 4.1-4.5 (analyst lane ANALYST-KILL-XP-AND-MAYA-RESOLVERS; clean room: coded from the tracked note alone, without
//! inspecting the executable or raw analysis output). AI-assisted (Antigravity).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged:
//! - `WeaponActionAvailableExpressionEvaluator`, `HealthStateExpressionEvaluator`, and
//!   `VehiclePassengerExpressionEvaluator` keep their prior behavior in `ParityMode::Reference` and run the full
//!   sections 4.1-4.3 rules in `ParityMode::Off`.
//! - `PostureStateExpressionEvaluator` (section 4.4) and `SkillExpressionEvaluator` (section 4.5) are bound in
//!   `ParityMode::Off` only and stay unbound in `ParityMode::Reference`.

use std::rc::Rc;

use ow_combat::hit::bind;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::flag_expression::WriteCounters;
use super::{arg_obj, script_error, this};
use crate::skills::{DEPTH_BUDGET, SkillState};

/// The record these Off evaluator rules follow.
pub const RECORD_MAYA: &str = "NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md section 4";

/// `WillowGame.PostureStateExpressionEvaluator.Evaluate` (section 4.4, Off only).
pub const POSTURE_STATE_PATH: &str = "WillowGame.PostureStateExpressionEvaluator.Evaluate";

/// `WillowGame.SkillExpressionEvaluator.Evaluate` (section 4.5, Off only).
pub const SKILL_EXPRESSION_PATH: &str = "WillowGame.SkillExpressionEvaluator.Evaluate";

const WILLOW_PC: &str = "WillowGame.WillowPlayerController";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_WEAPON: &str = "WillowGame.WillowWeapon";
const WILLOW_GAME_INFO: &str = "WillowGame.WillowGameInfo";
const WILLOW_VEHICLE: &str = "WillowGame.WillowVehicle";
const WILLOW_VEHICLE_BASE: &str = "WillowGame.WillowVehicleBase";
const ENGINE_CONTROLLER: &str = "Engine.Controller";
const ENGINE_PAWN: &str = "Engine.Pawn";

/// Binds the two new Maya evaluators (`PostureStateExpressionEvaluator` and `SkillExpressionEvaluator`) in
/// `ParityMode::Off` only, first-wins. `ParityMode::Reference` binds nothing.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind(
        vm,
        POSTURE_STATE_PATH,
        Rc::new(|c: &mut NativeCall<'_>| {
            let start = WriteCounters::of(c.vm);
            posture_state_off(c).map_err(|e| start.mark(c.vm, e))
        }),
    )?;
    bind(
        vm,
        SKILL_EXPRESSION_PATH,
        Rc::new(|c: &mut NativeCall<'_>| {
            let start = WriteCounters::of(c.vm);
            skill_expression_off(c).map_err(|e| start.mark(c.vm, e))
        }),
    )
}

// ---------------------------------------------------------------------------------------------------------------
// Strict read-only / load-free field and ancestry helpers
// ---------------------------------------------------------------------------------------------------------------

fn require_resident(vm: &Vm, o: ObjRef, who: &str, role: &str) -> Result<(), VmError> {
    let obj = vm.space.heap.get(o)?;
    let needed = vm
        .space
        .classes
        .get_layout(obj.class)
        .map(|l| l.slot_count() as usize)
        .unwrap_or(0);
    let short_slots = obj.slots.len() < needed;
    let store_unloaded = vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o);
    if short_slots || store_unloaded {
        let name = vm
            .defs
            .handle_path(o)
            .unwrap_or_else(|| ow_attr::eval::object_path(&vm.space, o));
        return Err(NotYet::not_read(
            format!("{who}: {role} {name} is not resident (a load is a write)"),
            RECORD_MAYA,
        )
        .into());
    }
    Ok(())
}

/// Checks whether `o` is a `base_path` (or subclass), refusing a negative answer over an engine-native stand-in class
/// (`NotYet { NotRead }`) rather than silently answering `false`.
fn is_a_checked(vm: &Vm, o: ObjRef, base_path: &str, who: &str) -> Result<bool, VmError> {
    let Some(base) = vm.space.classes.by_path(base_path) else {
        return Ok(false);
    };
    let class = vm.space.heap.get(o)?.class;
    if class == base || vm.space.classes.is_child_of(class, base) {
        return Ok(true);
    }
    if let Some(stand_in) = native_stand_in(vm, class) {
        return Err(NotYet::not_read(
            format!("{who}: whether native stand-in class {stand_in} is a {base_path}"),
            RECORD_MAYA,
        )
        .into());
    }
    Ok(false)
}

fn native_stand_in(vm: &Vm, class: ClassId) -> Option<String> {
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        if vm.space.classes.is_native(c) {
            return Some(
                vm.space
                    .classes
                    .get_layout(c)
                    .map(|l| l.path().as_str().to_string())
                    .unwrap_or_default(),
            );
        }
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    None
}

fn scalar_decl(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(script_error(
            who,
            format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o)),
        ));
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(script_error(who, format!("property {name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(script_error(
            who,
            format!("property {name} has array_dim {}, expected scalar (1)", decl.array_dim),
        ));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!(
                "{who}: {}.{} was skipped during decode",
                ow_attr::eval::class_path(&vm.space, o),
                name
            ),
            RECORD_MAYA,
        )
        .into());
    }
    Ok((prop, decl.kind.clone()))
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<bool, VmError> {
    let (prop, kind) = scalar_decl(vm, o, name, who)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(script_error(
            who,
            format!("property {name} is declared as {kind:?}, expected bool"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok(*b),
        other => Err(script_error(
            who,
            format!("{name}: expected bool, found {}", other.kind_name()),
        )),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<i32, VmError> {
    let (prop, kind) = scalar_decl(vm, o, name, who)?;
    if !matches!(kind, PropKind::Int | PropKind::IntAttribute) {
        return Err(script_error(
            who,
            format!("property {name} is declared as {kind:?}, expected int"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Int(i) => Ok(*i),
        other => Err(script_error(
            who,
            format!("{name}: expected int, found {}", other.kind_name()),
        )),
    }
}

fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<u8, VmError> {
    let (prop, kind) = scalar_decl(vm, o, name, who)?;
    if !matches!(kind, PropKind::Byte { .. } | PropKind::ByteAttribute { .. }) {
        return Err(script_error(
            who,
            format!("property {name} is declared as {kind:?}, expected byte"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok(*b),
        other => Err(script_error(
            who,
            format!("{name}: expected byte, found {}", other.kind_name()),
        )),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<Option<ObjRef>, VmError> {
    let (prop, kind) = scalar_decl(vm, o, name, who)?;
    if !matches!(kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_error(
            who,
            format!("property {name} is declared as {kind:?}, expected object reference"),
        ));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Object(r) | Value::Interface(r) => Ok(*r),
        other => Err(script_error(
            who,
            format!("{name}: expected object reference, found {}", other.kind_name()),
        )),
    }
}

/// Strictly load-free method preflight (`Vm::find_loaded_method` + synthetic path lookup when no package code layer
/// is present, never calling `Vm::find_method` / loading cold class code):
/// - `Err(NotYet { NotRead })` when any class in `o`'s chain has unloaded package code;
/// - `Ok(Some(f))` when `name` is a loaded script function or a bound native (checked via `Vm::is_bound_unaudited`);
/// - `Ok(None)` when `name` is undeclared on the loaded class chain or is an unbound native.
fn callable_method(
    vm: &mut Vm,
    o: ObjRef,
    name: &str,
    who: &str,
) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let found = match vm.find_loaded_method(class, name, None) {
        None => {
            let cls = ow_attr::eval::class_path(&vm.space, o);
            return Err(NotYet::not_read(
                format!("{who}: {name} on {cls} (class code is not loaded; a load is a write)"),
                RECORD_MAYA,
            )
            .into());
        }
        Some(Some(f)) => Some(f),
        Some(None) => {
            let mut by_path = None;
            if vm.defs.packages().root().as_os_str().is_empty() {
                let mut cursor = Some(class);
                let mut steps = 0usize;
                while let Some(c) = cursor {
                    steps += 1;
                    if steps > DEPTH_BUDGET {
                        break;
                    }
                    let layout = vm.space.classes.layout(c);
                    let path = format!("{}.{name}", layout.path().as_str());
                    cursor = layout.super_class();
                    if let Ok(Some(f)) = vm.find_function_if_any(&path) {
                        by_path = Some(f);
                        break;
                    }
                }
            }
            by_path
        }
    };
    let Some(f) = found else {
        return Ok(None);
    };
    let Some(decl) = vm.function(f) else {
        return Ok(None);
    };
    if decl.is_native() && !vm.is_bound_unaudited(f) {
        return Ok(None);
    }
    Ok(Some(f))
}

/// Load-free preflight + boolean invocation for Off evaluators: never loads cold class code before refusing an
/// unavailable or unbound method.
fn call_bool_loaded(
    vm: &mut Vm,
    o: ObjRef,
    name: &str,
    args: Vec<Value>,
    who: &str,
) -> Result<bool, VmError> {
    let Some(f) = callable_method(vm, o, name, who)? else {
        let cls = ow_attr::eval::class_path(&vm.space, o);
        return Err(NotYet::not_read(
            format!("{who}: {name} on {cls} (no bound implementation)"),
            RECORD_MAYA,
        )
        .into());
    };
    match vm.call(f, Some(o), args)?.ret {
        Value::Bool(b) => Ok(b),
        other => Err(script_error(
            name,
            format!("expected a bool result, found {}", other.kind_name()),
        )),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.1: WeaponActionAvailableExpressionEvaluator.Evaluate (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.WeaponActionAvailableExpressionEvaluator.Evaluate(Context)` in `ParityMode::Off` (section 4.1,
/// UNVERIFIED):
/// 1. `Context == None` or not a `WillowGame.WillowPlayerController`: returns `false`.
/// 2. Otherwise invokes `WPC.CanPerformWeaponAction(0)` (byte `0`) and returns its boolean result.
pub(crate) fn weapon_action_available_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHO: &str = "WillowGame.WeaponActionAvailableExpressionEvaluator.Evaluate";
    let start = WriteCounters::of(c.vm);
    let result = (|| -> Result<Value, VmError> {
        let _me = this(c, WHO)?;
        let Some(ctx) = arg_obj(c, 0)? else {
            return Ok(Value::Bool(false));
        };
        if !is_a_checked(c.vm, ctx, WILLOW_PC, WHO)? {
            return Ok(Value::Bool(false));
        }
        Ok(Value::Bool(call_bool_loaded(
            c.vm,
            ctx,
            "CanPerformWeaponAction",
            vec![Value::Byte(0)],
            WHO,
        )?))
    })();
    result.map_err(|e| start.mark(c.vm, e))
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.2: HealthStateExpressionEvaluator.Evaluate (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.HealthStateExpressionEvaluator.Evaluate(Context)` in `ParityMode::Off` (section 4.2, UNVERIFIED):
/// 1. Casts `Context` to `WillowGame.WillowPlayerController`; if `None` or `WPC.Pawn == None`, returns `false`.
/// 2. Short-circuiting OR in exact order:
///    - `bHealthy && WPC.Pawn.IsAliveAndWell()`
///    - `bInjured && WPC.Pawn.IsInjured()`
///    - `bDead && WPC.Pawn.IsDead()`
/// 3. Otherwise (including all three flags false): returns `false`.
pub(crate) fn health_state_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHO: &str = "WillowGame.HealthStateExpressionEvaluator.Evaluate";
    let start = WriteCounters::of(c.vm);
    let result = (|| -> Result<Value, VmError> {
        let me = this(c, WHO)?;
        require_resident(c.vm, me, WHO, "HealthStateExpressionEvaluator")?;
        let b_healthy = scalar_bool(c.vm, me, "bHealthy", WHO)?;
        let b_injured = scalar_bool(c.vm, me, "bInjured", WHO)?;
        let b_dead = scalar_bool(c.vm, me, "bDead", WHO)?;
        let Some(ctx) = arg_obj(c, 0)? else {
            return Ok(Value::Bool(false));
        };
        if !is_a_checked(c.vm, ctx, WILLOW_PC, WHO)? {
            return Ok(Value::Bool(false));
        }
        require_resident(c.vm, ctx, WHO, "WillowPlayerController")?;
        let Some(pawn) = scalar_object(c.vm, ctx, "Pawn", WHO)? else {
            return Ok(Value::Bool(false));
        };
        for (enabled, method) in [
            (b_healthy, "IsAliveAndWell"),
            (b_injured, "IsInjured"),
            (b_dead, "IsDead"),
        ] {
            if enabled && call_bool_loaded(c.vm, pawn, method, vec![], WHO)? {
                return Ok(Value::Bool(true));
            }
        }
        Ok(Value::Bool(false))
    })();
    result.map_err(|e| start.mark(c.vm, e))
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.3: VehiclePassengerExpressionEvaluator.Evaluate (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `Pawn.GetVehicle()` helper (section 4.3, UNVERIFIED): calls `GetVehicle` when declared as a loaded script function
/// or bound native; returns `NotYet { NotRead }` when undeclared, cold (unloaded class code), or an unbound native.
fn pawn_get_vehicle(vm: &mut Vm, pawn: ObjRef, who: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(f) = callable_method(vm, pawn, "GetVehicle", who)? else {
        let cls = ow_attr::eval::class_path(&vm.space, pawn);
        return Err(NotYet::not_read(
            format!("{who}: GetVehicle on {cls} (no bound implementation)"),
            RECORD_MAYA,
        )
        .into());
    };
    match vm.call(f, Some(pawn), vec![])?.ret {
        Value::Object(o) | Value::Interface(o) => Ok(o),
        Value::None => Ok(None),
        other => Err(script_error(
            who,
            format!("GetVehicle returned {}, expected an object reference", other.kind_name()),
        )),
    }
}

/// `Vehicle.IsAttachedRiderSeat()` helper (section 4.3 step 4): invokes a loaded script or bound native override when
/// present; refuses `NotYet { NotRead }` when class code is cold; otherwise returns `false` for
/// `WillowGame.WillowVehicle` (and its subclasses) or exact `WillowGame.WillowVehicleBase`, and refuses
/// `NotYet { NotRead }` for any other vehicle/seat class with no bound implementation.
fn vehicle_is_attached_rider_seat(vm: &mut Vm, vehicle: ObjRef, who: &str) -> Result<bool, VmError> {
    if let Some(f) = callable_method(vm, vehicle, "IsAttachedRiderSeat", who)? {
        return match vm.call(f, Some(vehicle), vec![])?.ret {
            Value::Bool(b) => Ok(b),
            other => Err(script_error(
                who,
                format!("IsAttachedRiderSeat returned {}, expected bool", other.kind_name()),
            )),
        };
    }
    let cls = ow_attr::eval::class_path(&vm.space, vehicle);
    if is_a_checked(vm, vehicle, WILLOW_VEHICLE, who)? || cls.eq_ignore_ascii_case(WILLOW_VEHICLE_BASE) {
        return Ok(false);
    }
    Err(NotYet::not_read(
        format!("{who}: IsAttachedRiderSeat on {cls} (no bound implementation)"),
        RECORD_MAYA,
    )
    .into())
}

/// `WillowGame.VehiclePassengerExpressionEvaluator.Evaluate(Context)` in `ParityMode::Off` (section 4.3, UNVERIFIED):
/// 1. Casts `Context` to `WillowGame.WillowPlayerController`; if `None` or `WPC.Pawn == None`, returns `false`.
/// 2. `WPC.IsInVehicle(bCheckBase = true, out vehicle)`: `Pawn.GetVehicle()`, else `Pawn.DrivenVehicle.GetVehicle()`.
/// 3. Not in a vehicle -> `bNotInVehicle`.
/// 4. In a vehicle -> `is_attached = vehicle.IsAttachedRiderSeat()`; true if `bDriver && vehicle is WillowVehicle`,
///    else true if `(bAttachedRider && is_attached) || (bPassenger && !is_attached)`, else `false`.
pub(crate) fn vehicle_passenger_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHO: &str = "WillowGame.VehiclePassengerExpressionEvaluator.Evaluate";
    let start = WriteCounters::of(c.vm);
    let result = (|| -> Result<Value, VmError> {
        let me = this(c, WHO)?;
        require_resident(c.vm, me, WHO, "VehiclePassengerExpressionEvaluator")?;
        let b_not_in_vehicle = scalar_bool(c.vm, me, "bNotInVehicle", WHO)?;
        let b_driver = scalar_bool(c.vm, me, "bDriver", WHO)?;
        let b_passenger = scalar_bool(c.vm, me, "bPassenger", WHO)?;
        let b_attached_rider = scalar_bool(c.vm, me, "bAttachedRider", WHO)?;

        let Some(ctx) = arg_obj(c, 0)? else {
            return Ok(Value::Bool(false));
        };
        if !is_a_checked(c.vm, ctx, WILLOW_PC, WHO)? {
            return Ok(Value::Bool(false));
        }
        require_resident(c.vm, ctx, WHO, "WillowPlayerController")?;
        let Some(pawn) = scalar_object(c.vm, ctx, "Pawn", WHO)? else {
            return Ok(Value::Bool(false));
        };
        require_resident(c.vm, pawn, WHO, "Pawn")?;

        let mut vehicle = pawn_get_vehicle(c.vm, pawn, WHO)?;
        if vehicle.is_none()
            && let Some(driven) = scalar_object(c.vm, pawn, "DrivenVehicle", WHO)?
        {
            require_resident(c.vm, driven, WHO, "DrivenVehicle")?;
            vehicle = pawn_get_vehicle(c.vm, driven, WHO)?;
        }

        let Some(vehicle) = vehicle else {
            return Ok(Value::Bool(b_not_in_vehicle));
        };
        let is_attached = vehicle_is_attached_rider_seat(c.vm, vehicle, WHO)?;
        if b_driver && is_a_checked(c.vm, vehicle, WILLOW_VEHICLE, WHO)? {
            return Ok(Value::Bool(true));
        }
        if (b_attached_rider && is_attached) || (b_passenger && !is_attached) {
            return Ok(Value::Bool(true));
        }
        Ok(Value::Bool(false))
    })();
    result.map_err(|e| start.mark(c.vm, e))
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.4: PostureStateExpressionEvaluator.Evaluate (Off only)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowGame.PostureStateExpressionEvaluator.Evaluate(Context)` in `ParityMode::Off` (section 4.4, UNVERIFIED):
/// 1. Resolves a `WillowPawn`: `Context` if `WillowPawn`, else `Controller.Pawn` if `Controller`, else
///    `Weapon.Instigator` if `WillowWeapon`, else `None`.
/// 2. `pawn == None` -> `false`.
/// 3. Evaluates `(bStanding && !bIsCrouched && !bIsInjured) || (bCrouched && bIsCrouched) || (bInjured && bIsInjured)
///    || (bSprinting && bIsSprinting != 0)`.
fn posture_state_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHO: &str = POSTURE_STATE_PATH;
    let me = this(c, WHO)?;
    require_resident(c.vm, me, WHO, "PostureStateExpressionEvaluator")?;
    let b_standing = scalar_bool(c.vm, me, "bStanding", WHO)?;
    let b_crouched = scalar_bool(c.vm, me, "bCrouched", WHO)?;
    let b_injured = scalar_bool(c.vm, me, "bInjured", WHO)?;
    let b_sprinting = scalar_bool(c.vm, me, "bSprinting", WHO)?;

    let Some(ctx) = arg_obj(c, 0)? else {
        return Ok(Value::Bool(false));
    };
    let pawn = if is_a_checked(c.vm, ctx, WILLOW_PAWN, WHO)? {
        Some(ctx)
    } else if is_a_checked(c.vm, ctx, ENGINE_CONTROLLER, WHO)? {
        require_resident(c.vm, ctx, WHO, "Controller")?;
        match scalar_object(c.vm, ctx, "Pawn", WHO)? {
            Some(p) if is_a_checked(c.vm, p, WILLOW_PAWN, WHO)? => Some(p),
            _ => None,
        }
    } else if is_a_checked(c.vm, ctx, WILLOW_WEAPON, WHO)? {
        require_resident(c.vm, ctx, WHO, "WillowWeapon")?;
        match scalar_object(c.vm, ctx, "Instigator", WHO)? {
            Some(p) if is_a_checked(c.vm, p, WILLOW_PAWN, WHO)? => Some(p),
            _ => None,
        }
    } else {
        None
    };

    let Some(pawn) = pawn else {
        return Ok(Value::Bool(false));
    };
    require_resident(c.vm, pawn, WHO, "WillowPawn")?;
    let is_crouched = scalar_bool(c.vm, pawn, "bIsCrouched", WHO)?;
    let is_injured = scalar_bool(c.vm, pawn, "bIsInjured", WHO)?;
    let is_sprinting = scalar_int(c.vm, pawn, "bIsSprinting", WHO)?;

    let holds = (b_standing && !is_crouched && !is_injured)
        || (b_crouched && is_crouched)
        || (b_injured && is_injured)
        || (b_sprinting && is_sprinting != 0);
    Ok(Value::Bool(holds))
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.5: SkillExpressionEvaluator.Evaluate (Off only)
// ---------------------------------------------------------------------------------------------------------------

/// Strict `SkillEffectManager.IsSkillActive(Controller, SkillDefinition)` scan with residency & `array_dim == 1`
/// checks: returns `true` iff any non-None `Skill` has `Definition == skill_def`, `SkillInstigator == Some(ctrl)`,
/// and `SkillState != SKILL_Deactivated` (so both `Active` and `Paused` count as running).
fn is_skill_active_strict(
    vm: &Vm,
    manager: ObjRef,
    ctrl: ObjRef,
    skill_def: Option<ObjRef>,
    who: &str,
) -> Result<bool, VmError> {
    require_resident(vm, manager, who, "SkillEffectManager")?;
    let (prop, kind) = scalar_decl(vm, manager, "ActiveSkills", who)?;
    if !matches!(&kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) {
        return Err(script_error(
            who,
            format!("ActiveSkills is declared as {kind:?}, expected array of object references"),
        ));
    }
    let val = vm.space.read(manager, PropAddr::scalar(prop))?;
    let Some(entries) = val.elements() else {
        return Err(script_error(
            who,
            format!("ActiveSkills holds {}, expected array", val.kind_name()),
        ));
    };
    for entry in entries {
        let skill = match entry {
            Value::Object(None) => continue,
            Value::Object(Some(o)) => *o,
            other => {
                return Err(script_error(
                    who,
                    format!("ActiveSkills entry holds {}, expected object reference", other.kind_name()),
                ));
            }
        };
        require_resident(vm, skill, who, "Skill")?;
        let def = scalar_object(vm, skill, "Definition", who)?;
        let inst = scalar_object(vm, skill, "SkillInstigator", who)?;
        let state = scalar_byte(vm, skill, "SkillState", who)?;
        if def == skill_def && inst == Some(ctrl) && state != SkillState::Deactivated.byte() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Resolves `WorldInfo` for `ctrl`: reads `ctrl.WorldInfo` when declared on `ctrl`'s class, else falls back to the
/// world's `Actors` service `world_info()`. Refuses with `NotYet { NotRead }` when `ctrl` declares no `WorldInfo` and
/// no `Actors` service is installed (matching `ow-attr`).
fn controller_world_info(vm: &Vm, ctrl: ObjRef, who: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(ctrl)?.class;
    if vm.space.prop(class, "WorldInfo").is_some() {
        return scalar_object(vm, ctrl, "WorldInfo", who);
    }
    if let Some(actors) = vm.service::<ow_world::actors::Actors>() {
        let wi = actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ow_world::actors::Actors"))?
            .world_info();
        return Ok(wi);
    }
    Err(NotYet::not_read(
        format!(
            "{who}: {} declares no WorldInfo and no Actors service is installed",
            ow_attr::eval::class_path(&vm.space, ctrl)
        ),
        RECORD_MAYA,
    )
    .into())
}

/// `WillowGame.SkillExpressionEvaluator.Evaluate(Context)` in `ParityMode::Off` (section 4.5, UNVERIFIED):
/// 1. Resolves `Controller`: `Context` if `Engine.Controller`, else `Pawn.Controller` if `Engine.Pawn`.
/// 2. Fetches `WorldInfo.Game` cast to `WillowGameInfo`; if `ctrl == None` or `WillowGameInfo == None`, returns
///    `false`.
/// 3. Fetches `SkillEffectManager` via `GetSkillManager()`; if `None`, returns `false`. Checks
///    `is_running = SkillEffectManager.IsSkillActive(ctrl, Skill)` (`Active` and `Paused` count as running;
///    `Deactivated` does not).
/// 4. `SkillState == 0` (`ESS_Running`): returns `is_running`; else (`ESS_NotRunning (1)` or any non-zero byte):
///    returns `!is_running`.
fn skill_expression_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHO: &str = SKILL_EXPRESSION_PATH;
    let me = this(c, WHO)?;
    require_resident(c.vm, me, WHO, "SkillExpressionEvaluator")?;
    let skill_def = scalar_object(c.vm, me, "Skill", WHO)?;
    let skill_state = scalar_byte(c.vm, me, "SkillState", WHO)?;

    let Some(ctx) = arg_obj(c, 0)? else {
        return Ok(Value::Bool(false));
    };
    let ctrl = if is_a_checked(c.vm, ctx, ENGINE_CONTROLLER, WHO)? {
        Some(ctx)
    } else if is_a_checked(c.vm, ctx, ENGINE_PAWN, WHO)? {
        require_resident(c.vm, ctx, WHO, "Pawn")?;
        match scalar_object(c.vm, ctx, "Controller", WHO)? {
            Some(ctrl) if is_a_checked(c.vm, ctrl, ENGINE_CONTROLLER, WHO)? => Some(ctrl),
            _ => None,
        }
    } else {
        None
    };
    let Some(ctrl) = ctrl else {
        return Ok(Value::Bool(false));
    };
    require_resident(c.vm, ctrl, WHO, "Controller")?;

    let Some(world_info) = controller_world_info(c.vm, ctrl, WHO)? else {
        return Ok(Value::Bool(false));
    };
    require_resident(c.vm, world_info, WHO, "WorldInfo")?;
    let Some(game) = scalar_object(c.vm, world_info, "Game", WHO)? else {
        return Ok(Value::Bool(false));
    };
    if !is_a_checked(c.vm, game, WILLOW_GAME_INFO, WHO)? {
        return Ok(Value::Bool(false));
    }
    require_resident(c.vm, game, WHO, "WillowGameInfo")?;
    let manager = match scalar_object(c.vm, game, "GlobalSkillManager", WHO)? {
        Some(m) => m,
        None => {
            // Check `Role` for skipped decode before delegating to `get_skill_manager`.
            let _ = scalar_byte(c.vm, game, "Role", WHO)?;
            let Some(m) = super::manager::get_skill_manager(c.vm, game)? else {
                return Ok(Value::Bool(false));
            };
            m
        }
    };
    let is_running = is_skill_active_strict(c.vm, manager, ctrl, skill_def, WHO)?;
    let holds = if skill_state == 0 {
        is_running
    } else {
        !is_running
    };
    Ok(Value::Bool(holds))
}
