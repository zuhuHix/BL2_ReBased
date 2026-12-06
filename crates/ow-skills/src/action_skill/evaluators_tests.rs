//! Synthetic unit tests for the five Maya `ExpressionEvaluator` rules in `ParityMode::Off` and `ParityMode::Reference`
//! preservation (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` sections 4.1-4.5; AGENTS.md rule 9: invented classes, objects
//! and values only).

use std::cell::Cell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;

use super::evaluators::{POSTURE_STATE_PATH, SKILL_EXPRESSION_PATH};
use super::{NATIVE_PATHS, Pack};
use crate::skills::SkillState;
use crate::skills::fixture::Fx;

struct EvalWorld {
    vm: Vm,
    wpc: ObjRef,
    plain_ctrl: ObjRef,
    pawn: ObjRef,
    weapon: ObjRef,
    thing: ObjRef,
    world_info: ObjRef,
    plain_game: ObjRef,
    manager: ObjRef,
    skill_def_a: ObjRef,
    skill_def_b: ObjRef,
    willow_vehicle_c: ClassId,
    vehicle_base_c: ClassId,
    rider_seat_c: ClassId,
    passenger_seat_c: ClassId,
    weapon_eval_c: ClassId,
    health_eval_c: ClassId,
    vehicle_eval_c: ClassId,
    posture_eval_c: ClassId,
    skill_eval_c: ClassId,
    skill_c: ClassId,
}

fn declare_fn(vm: &mut Vm, path: &str, params: Vec<PropKind>, result: Option<PropKind>) -> FuncId {
    let (class, name) = path.rsplit_once('.').unwrap();
    let owner = vm.find_class(class).unwrap();
    let leaf = class.rsplit('.').next().unwrap();
    let kinds: Vec<String> = params.iter().map(|_| "x".to_string()).collect();
    let key = format!("{leaf}.{name}({})", kinds.join(","));
    let params = params
        .into_iter()
        .enumerate()
        .map(|(i, k)| PropertyDecl::new(vm.space.names.intern(&format!("P{i}")), k))
        .collect();
    let mut decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
        .with_owner(owner)
        .with_params(params);
    if let Some(r) = result {
        decl = decl.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), r));
    }
    vm.declare_function(decl).unwrap()
}

fn eval_world(mode: ParityMode) -> EvalWorld {
    let mut fx = Fx::new();
    let object = fx.object;
    let obj = PropKind::Object { class: object };
    let objs = PropKind::Array(Box::new(obj.clone()));
    let byte = PropKind::Byte { enum_: None };

    let actor_c = fx.define(
        "Engine.Actor",
        None,
        vec![
            ("WorldInfo", obj.clone()),
            ("Instigator", obj.clone()),
            ("Role", byte.clone()),
        ],
    );
    let wi_c = fx.define("Engine.WorldInfo", Some(actor_c), vec![("Game", obj.clone())]);
    let game_c = fx.define("Engine.GameInfo", Some(actor_c), vec![]);
    let _wg_c = fx.define(
        "WillowGame.WillowGameInfo",
        Some(game_c),
        vec![("GlobalSkillManager", obj.clone())],
    );
    let ctrl_c = fx.define("Engine.Controller", Some(actor_c), vec![("Pawn", obj.clone())]);
    let pc_c = fx.define("Engine.PlayerController", Some(ctrl_c), vec![]);
    let wpc_c = fx.define("WillowGame.WillowPlayerController", Some(pc_c), vec![]);
    let pawn_c = fx.define(
        "Engine.Pawn",
        Some(actor_c),
        vec![
            ("Controller", obj.clone()),
            ("DrivenVehicle", obj.clone()),
            ("bIsCrouched", PropKind::Bool),
            ("bIsInjured", PropKind::Bool),
            ("bIsSprinting", PropKind::Int),
        ],
    );
    let willow_pawn_c = fx.define("WillowGame.WillowPawn", Some(pawn_c), vec![]);
    let vehicle_c = fx.define("Engine.Vehicle", Some(pawn_c), vec![]);
    let vehicle_base_c = fx.define("WillowGame.WillowVehicleBase", Some(vehicle_c), vec![]);
    let willow_vehicle_c = fx.define("WillowGame.WillowVehicle", Some(vehicle_base_c), vec![]);
    let passenger_seat_c = fx.define("WillowGame.ToyPassengerSeat", Some(vehicle_base_c), vec![]);
    let rider_seat_c = fx.define("WillowGame.ToyAttachedRiderSeat", Some(vehicle_base_c), vec![]);
    let _weapon_c = fx.define("WillowGame.WillowWeapon", Some(actor_c), vec![]);

    let mgr_c = fx.define(
        "WillowGame.SkillEffectManager",
        Some(actor_c),
        vec![("ActiveSkills", objs)],
    );
    let skill_c = fx.define(
        "WillowGame.Skill",
        None,
        vec![
            ("Definition", obj.clone()),
            ("SkillInstigator", obj.clone()),
            ("SkillState", byte.clone()),
        ],
    );
    let weapon_eval_c = fx.define("WillowGame.WeaponActionAvailableExpressionEvaluator", None, vec![]);
    let health_eval_c = fx.w.space.classes.by_path("WillowGame.HealthStateExpressionEvaluator").unwrap();
    let vehicle_eval_c = fx
        .w
        .space
        .classes
        .by_path("WillowGame.VehiclePassengerExpressionEvaluator")
        .unwrap();
    let posture_eval_c = fx.define(
        "WillowGame.PostureStateExpressionEvaluator",
        None,
        vec![
            ("bStanding", PropKind::Bool),
            ("bCrouched", PropKind::Bool),
            ("bInjured", PropKind::Bool),
            ("bSprinting", PropKind::Bool),
        ],
    );
    let skill_eval_c = fx.define(
        "WillowGame.SkillExpressionEvaluator",
        None,
        vec![("Skill", obj.clone()), ("SkillState", byte.clone())],
    );

    let skill_def_a = fx.skill("Pkg.SkillA", "SkillA", "SKILL_TYPE_Action", 1);
    let skill_def_b = fx.skill("Pkg.SkillB", "SkillB", "SKILL_TYPE_Passive", 5);

    let world_info = fx.obj("Engine.WorldInfo", "WI_0");
    let game = fx.obj("WillowGame.WillowGameInfo", "WG_0");
    let plain_game = fx.obj("Engine.GameInfo", "PlainGame_0");
    let manager = fx.obj("WillowGame.SkillEffectManager", "Mgr_0");
    fx.set(world_info, "Game", Value::Object(Some(game)));
    fx.set(game, "GlobalSkillManager", Value::Object(Some(manager)));
    fx.set(game, "Role", Value::Byte(3));

    let wpc = fx.obj("WillowGame.WillowPlayerController", "WPC_0");
    let plain_ctrl = fx.obj("Engine.Controller", "Ctrl_0");
    let pawn = fx.obj("WillowGame.WillowPawn", "Maya_0");
    let weapon = fx.obj("WillowGame.WillowWeapon", "Gun_0");
    let thing = fx.obj("Core.Object", "Thing_0");

    fx.set(wpc, "WorldInfo", Value::Object(Some(world_info)));
    fx.set(wpc, "Pawn", Value::Object(Some(pawn)));
    fx.set(pawn, "Controller", Value::Object(Some(wpc)));
    fx.set(plain_ctrl, "WorldInfo", Value::Object(Some(world_info)));
    fx.set(weapon, "Instigator", Value::Object(Some(pawn)));

    let space = std::mem::take(&mut fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        mode,
    );
    let _ = (wpc_c, willow_pawn_c, mgr_c, wi_c);
    for path in [
        NATIVE_PATHS[6],
        NATIVE_PATHS[7],
        NATIVE_PATHS[8],
        POSTURE_STATE_PATH,
        SKILL_EXPRESSION_PATH,
    ] {
        declare_fn(&mut vm, path, vec![obj.clone()], Some(PropKind::Bool));
    }
    declare_fn(
        &mut vm,
        "WillowGame.WillowPlayerController.CanPerformWeaponAction",
        vec![byte],
        Some(PropKind::Bool),
    );
    for m in ["IsAliveAndWell", "IsInjured", "IsDead"] {
        declare_fn(&mut vm, &format!("WillowGame.WillowPawn.{m}"), vec![], Some(PropKind::Bool));
    }
    declare_fn(&mut vm, "Engine.Pawn.GetVehicle", vec![], Some(obj.clone()));
    declare_fn(&mut vm, "Engine.Vehicle.GetVehicle", vec![], Some(obj.clone()));
    declare_fn(
        &mut vm,
        "WillowGame.ToyPassengerSeat.IsAttachedRiderSeat",
        vec![],
        Some(PropKind::Bool),
    );
    declare_fn(
        &mut vm,
        "WillowGame.ToyAttachedRiderSeat.IsAttachedRiderSeat",
        vec![],
        Some(PropKind::Bool),
    );
    Pack.register(&mut vm).unwrap();
    EvalWorld {
        vm,
        wpc,
        plain_ctrl,
        pawn,
        weapon,
        thing,
        world_info,
        plain_game,
        manager,
        skill_def_a,
        skill_def_b,
        willow_vehicle_c,
        vehicle_base_c,
        rider_seat_c,
        passenger_seat_c,
        weapon_eval_c,
        health_eval_c,
        vehicle_eval_c,
        posture_eval_c,
        skill_eval_c,
        skill_c,
    }
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn call_eval(vm: &mut Vm, path: &str, eval: ObjRef, ctx: Option<ObjRef>) -> Result<bool, VmError> {
    let id = vm.find_function(path).unwrap();
    match vm.call(id, Some(eval), vec![Value::Object(ctx)])?.ret {
        Value::Bool(b) => Ok(b),
        other => panic!("expected bool, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.1: WeaponActionAvailableExpressionEvaluator
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn weapon_action_available_off_returns_false_for_none_and_non_wpc_and_calls_wpc_with_zero() {
    let mut e = eval_world(ParityMode::Off);
    let seen_arg = Rc::new(Cell::new(None::<u8>));
    let allow = Rc::new(Cell::new(true));
    let seen_c = seen_arg.clone();
    let allow_c = allow.clone();
    ow_combat::hit::bind_fn(
        &mut e.vm,
        "WillowGame.WillowPlayerController.CanPerformWeaponAction",
        move |c| {
            let b = match c.arg(0)? {
                Value::Byte(b) => *b,
                other => panic!("expected byte arg, got {other:?}"),
            };
            seen_c.set(Some(b));
            Ok(Value::Bool(allow_c.get()))
        },
    )
    .unwrap();

    let eval = e.vm.instantiate(e.weapon_eval_c, "WeaponEval").unwrap();
    let path = NATIVE_PATHS[8];

    // None, non-WPC controller, pawn, and non-actor -> false without calling CanPerformWeaponAction.
    for ctx in [None, Some(e.plain_ctrl), Some(e.pawn), Some(e.thing)] {
        assert_eq!(call_eval(&mut e.vm, path, eval, ctx).unwrap(), false, "{ctx:?}");
        assert_eq!(seen_arg.get(), None);
    }

    // WPC -> calls CanPerformWeaponAction(0) and returns its bool.
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    assert_eq!(seen_arg.get(), Some(0));
    allow.set(false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);

    // Reference mode unchanged: None and non-WPC still refuse NotRead.
    let mut r = eval_world(ParityMode::Reference);
    let r_eval = r.vm.instantiate(r.weapon_eval_c, "WeaponEvalRef").unwrap();
    for ctx in [None, Some(r.plain_ctrl)] {
        let err = call_eval(&mut r.vm, path, r_eval, ctx).unwrap_err();
        assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.2: HealthStateExpressionEvaluator
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn health_state_off_handles_zero_flags_short_circuit_or_and_non_wpc() {
    let mut e = eval_world(ParityMode::Off);
    let healthy = Rc::new(Cell::new(false));
    let injured = Rc::new(Cell::new(false));
    let dead = Rc::new(Cell::new(false));
    let calls_h = Rc::new(Cell::new(0u32));
    let calls_i = Rc::new(Cell::new(0u32));
    let calls_d = Rc::new(Cell::new(0u32));

    for (name, flag, count) in [
        ("WillowGame.WillowPawn.IsAliveAndWell", healthy.clone(), calls_h.clone()),
        ("WillowGame.WillowPawn.IsInjured", injured.clone(), calls_i.clone()),
        ("WillowGame.WillowPawn.IsDead", dead.clone(), calls_d.clone()),
    ] {
        ow_combat::hit::bind_fn(&mut e.vm, name, move |_| {
            count.set(count.get() + 1);
            Ok(Value::Bool(flag.get()))
        })
        .unwrap();
    }

    let eval = e.vm.instantiate(e.health_eval_c, "HealthEval").unwrap();
    let path = NATIVE_PATHS[7];

    // Zero flags -> false with zero method calls.
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);
    assert_eq!((calls_h.get(), calls_i.get(), calls_d.get()), (0, 0, 0));

    // Non-WPC (plain Controller or Pawn directly) and WPC with Pawn == None -> false.
    set(&mut e.vm, eval, "bHealthy", Value::Bool(true));
    healthy.set(true);
    for ctx in [None, Some(e.plain_ctrl), Some(e.pawn), Some(e.thing)] {
        assert_eq!(call_eval(&mut e.vm, path, eval, ctx).unwrap(), false, "{ctx:?}");
    }
    set(&mut e.vm, e.wpc, "Pawn", Value::Object(None));
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);
    set(&mut e.vm, e.wpc, "Pawn", Value::Object(Some(e.pawn)));
    assert_eq!((calls_h.get(), calls_i.get(), calls_d.get()), (0, 0, 0));

    // All three flags enabled + healthy=true -> short-circuits after IsAliveAndWell (IsInjured/IsDead NOT called).
    set(&mut e.vm, eval, "bInjured", Value::Bool(true));
    set(&mut e.vm, eval, "bDead", Value::Bool(true));
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    assert_eq!((calls_h.get(), calls_i.get(), calls_d.get()), (1, 0, 0));

    // healthy=false, injured=true -> short-circuits after IsInjured (IsDead NOT called).
    healthy.set(false);
    injured.set(true);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    assert_eq!((calls_h.get(), calls_i.get(), calls_d.get()), (2, 1, 0));

    // healthy=false, injured=false, dead=true -> checks all three and returns true.
    injured.set(false);
    dead.set(true);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    assert_eq!((calls_h.get(), calls_i.get(), calls_d.get()), (3, 2, 1));

    // All three predicates false -> returns false.
    dead.set(false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);
    assert_eq!((calls_h.get(), calls_i.get(), calls_d.get()), (4, 3, 2));

    // Reference mode unchanged: multi-flag and zero-flag stay NotRead.
    let mut r = eval_world(ParityMode::Reference);
    let r_eval = r.vm.instantiate(r.health_eval_c, "HealthEvalRef").unwrap();
    let err = call_eval(&mut r.vm, path, r_eval, Some(r.wpc)).unwrap_err();
    assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead));
    set(&mut r.vm, r_eval, "bHealthy", Value::Bool(true));
    set(&mut r.vm, r_eval, "bInjured", Value::Bool(true));
    let err = call_eval(&mut r.vm, path, r_eval, Some(r.wpc)).unwrap_err();
    assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead));
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.3: VehiclePassengerExpressionEvaluator
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn vehicle_passenger_off_distinguishes_on_foot_driver_passenger_and_attached_rider() {
    let mut e = eval_world(ParityMode::Off);
    let eval = e.vm.instantiate(e.vehicle_eval_c, "VehEval").unwrap();
    let path = NATIVE_PATHS[6];

    // MED-1: an unbound native `GetVehicle` refuses with `NotYet { NotRead }` (no undocumented fallback).
    set(&mut e.vm, eval, "bNotInVehicle", Value::Bool(true));
    let err = call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap_err();
    assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead));

    // Bind synthetic GetVehicle methods for plain pawn (None) and vehicle (this), plus seat IsAttachedRiderSeat.
    ow_combat::hit::bind_fn(&mut e.vm, "Engine.Pawn.GetVehicle", |_| Ok(Value::Object(None))).unwrap();
    ow_combat::hit::bind_fn(&mut e.vm, "Engine.Vehicle.GetVehicle", |c| Ok(Value::Object(c.this))).unwrap();
    ow_combat::hit::bind_fn(&mut e.vm, "WillowGame.ToyPassengerSeat.IsAttachedRiderSeat", |_| {
        Ok(Value::Bool(false))
    })
    .unwrap();
    ow_combat::hit::bind_fn(&mut e.vm, "WillowGame.ToyAttachedRiderSeat.IsAttachedRiderSeat", |_| {
        Ok(Value::Bool(true))
    })
    .unwrap();

    let configure = |vm: &mut Vm, not_in: bool, driver: bool, passenger: bool, attached: bool| {
        set(vm, eval, "bNotInVehicle", Value::Bool(not_in));
        set(vm, eval, "bDriver", Value::Bool(driver));
        set(vm, eval, "bPassenger", Value::Bool(passenger));
        set(vm, eval, "bAttachedRider", Value::Bool(attached));
    };

    // None, non-WPC, or WPC with Pawn == None -> false (even if bNotInVehicle == true).
    configure(&mut e.vm, true, true, true, true);
    for ctx in [None, Some(e.plain_ctrl), Some(e.pawn)] {
        assert_eq!(call_eval(&mut e.vm, path, eval, ctx).unwrap(), false, "{ctx:?}");
    }
    set(&mut e.vm, e.wpc, "Pawn", Value::Object(None));
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);
    set(&mut e.vm, e.wpc, "Pawn", Value::Object(Some(e.pawn)));

    // 1. On foot (not in a vehicle) -> bNotInVehicle.
    configure(&mut e.vm, true, false, false, false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    configure(&mut e.vm, false, true, true, true);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);

    // 2. Driver in WillowVehicle (direct Pawn): WillowVehicle returns is_attached=false.
    let driver_veh = e.vm.instantiate(e.willow_vehicle_c, "Runner_0").unwrap();
    set(&mut e.vm, e.wpc, "Pawn", Value::Object(Some(driver_veh)));
    configure(&mut e.vm, true, false, false, false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);
    configure(&mut e.vm, false, true, false, false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true, "bDriver on WillowVehicle");
    configure(&mut e.vm, false, false, true, false);
    assert_eq!(
        call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(),
        true,
        "bPassenger with !is_attached"
    );
    configure(&mut e.vm, false, false, false, true);
    assert_eq!(
        call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(),
        false,
        "bAttachedRider false on driver"
    );

    // 3. Passenger seat (non-WillowVehicle, IsAttachedRiderSeat() == false) via DrivenVehicle (bCheckBase=true).
    let pass_seat = e.vm.instantiate(e.passenger_seat_c, "TurretSeat_0").unwrap();
    set(&mut e.vm, e.wpc, "Pawn", Value::Object(Some(e.pawn)));
    set(&mut e.vm, e.pawn, "DrivenVehicle", Value::Object(Some(pass_seat)));
    configure(&mut e.vm, false, true, false, false);
    assert_eq!(
        call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(),
        false,
        "passenger seat is not WillowVehicle"
    );
    configure(&mut e.vm, false, false, true, false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    configure(&mut e.vm, false, false, false, true);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);

    // 4. Attached-rider seat (non-WillowVehicle, IsAttachedRiderSeat() == true).
    let rider_seat = e.vm.instantiate(e.rider_seat_c, "BackSeat_0").unwrap();
    set(&mut e.vm, e.pawn, "DrivenVehicle", Value::Object(Some(rider_seat)));
    configure(&mut e.vm, false, true, false, false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);
    configure(&mut e.vm, false, false, true, false);
    assert_eq!(
        call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(),
        false,
        "attached rider does not match bPassenger"
    );
    configure(&mut e.vm, false, false, false, true);
    assert_eq!(
        call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(),
        true,
        "attached rider matches bAttachedRider"
    );

    // 5. WillowVehicleBase default is_attached == false.
    let base_veh = e.vm.instantiate(e.vehicle_base_c, "BaseSeat_0").unwrap();
    set(&mut e.vm, e.pawn, "DrivenVehicle", Value::Object(Some(base_veh)));
    configure(&mut e.vm, false, false, true, false);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), true);
    configure(&mut e.vm, false, false, false, true);
    assert_eq!(call_eval(&mut e.vm, path, eval, Some(e.wpc)).unwrap(), false);

    // Reference mode unchanged: Engine.Vehicle pawn stays NotRead.
    let mut r = eval_world(ParityMode::Reference);
    let r_eval = r.vm.instantiate(r.vehicle_eval_c, "VehEvalRef").unwrap();
    let r_veh = r.vm.instantiate(r.willow_vehicle_c, "RunnerRef").unwrap();
    set(&mut r.vm, r.wpc, "Pawn", Value::Object(Some(r_veh)));
    let err = call_eval(&mut r.vm, path, r_eval, Some(r.wpc)).unwrap_err();
    assert!(matches!(err, VmError::NotYet(n) if n.missing == Missing::NotRead));
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.4: PostureStateExpressionEvaluator (Off only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn posture_state_off_covers_all_four_flags_and_context_forms_and_stays_unbound_in_reference() {
    let mut e = eval_world(ParityMode::Off);
    let eval = e.vm.instantiate(e.posture_eval_c, "PostureEval").unwrap();
    let configure = |vm: &mut Vm, standing: bool, crouched: bool, injured: bool, sprinting: bool| {
        set(vm, eval, "bStanding", Value::Bool(standing));
        set(vm, eval, "bCrouched", Value::Bool(crouched));
        set(vm, eval, "bInjured", Value::Bool(injured));
        set(vm, eval, "bSprinting", Value::Bool(sprinting));
    };

    // Context forms: WillowPawn, Controller -> Pawn, WillowWeapon -> Instigator; None and Thing -> false.
    configure(&mut e.vm, true, false, false, false);
    for ctx in [Some(e.pawn), Some(e.wpc), Some(e.weapon)] {
        assert_eq!(
            call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, ctx).unwrap(),
            true,
            "standing context {ctx:?}"
        );
    }
    for ctx in [None, Some(e.thing), Some(e.plain_ctrl)] {
        assert_eq!(
            call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, ctx).unwrap(),
            false,
            "no pawn context {ctx:?}"
        );
    }

    // All four flags false -> false.
    configure(&mut e.vm, false, false, false, false);
    assert_eq!(call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(), false);

    // Standing + sprinting -> bStanding is STILL true (sprinting does not negate standing) AND bSprinting is true!
    set(&mut e.vm, e.pawn, "bIsSprinting", Value::Int(1));
    configure(&mut e.vm, true, false, false, false);
    assert_eq!(
        call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(),
        true,
        "standing + sprinting = true for bStanding"
    );
    configure(&mut e.vm, false, false, false, true);
    assert_eq!(
        call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(),
        true,
        "bSprinting when bIsSprinting != 0"
    );

    // Crouched -> negates bStanding, satisfies bCrouched.
    set(&mut e.vm, e.pawn, "bIsSprinting", Value::Int(0));
    set(&mut e.vm, e.pawn, "bIsCrouched", Value::Bool(true));
    configure(&mut e.vm, true, false, false, false);
    assert_eq!(call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(), false);
    configure(&mut e.vm, false, true, false, false);
    assert_eq!(call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(), true);

    // Injured -> negates bStanding, satisfies bInjured.
    set(&mut e.vm, e.pawn, "bIsCrouched", Value::Bool(false));
    set(&mut e.vm, e.pawn, "bIsInjured", Value::Bool(true));
    configure(&mut e.vm, true, false, false, false);
    assert_eq!(call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(), false);
    configure(&mut e.vm, false, false, true, false);
    assert_eq!(call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(), true);
    configure(&mut e.vm, false, false, false, true);
    assert_eq!(call_eval(&mut e.vm, POSTURE_STATE_PATH, eval, Some(e.pawn)).unwrap(), false);

    // Reference mode: stays unbound!
    let mut r = eval_world(ParityMode::Reference);
    let fid = r.vm.find_function(POSTURE_STATE_PATH).unwrap();
    let key = r.vm.function(fid).unwrap().native_key.as_deref().unwrap();
    assert!(!r.vm.has_native(key), "PostureState stays unbound in Reference");
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4.5: SkillExpressionEvaluator (Off only)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn skill_expression_off_covers_active_paused_deactivated_under_both_run_states_and_reference() {
    let mut e = eval_world(ParityMode::Off);
    let eval = e.vm.instantiate(e.skill_eval_c, "SkillEval").unwrap();
    set(&mut e.vm, eval, "Skill", Value::Object(Some(e.skill_def_a)));

    let make_skill = |vm: &mut Vm, name: &str, def: ObjRef, inst: ObjRef, state: SkillState| {
        let s = vm.instantiate(e.skill_c, name).unwrap();
        set(vm, s, "Definition", Value::Object(Some(def)));
        set(vm, s, "SkillInstigator", Value::Object(Some(inst)));
        set(vm, s, "SkillState", Value::Byte(state.byte()));
        s
    };

    // ESS_Running = 0, ESS_NotRunning = 1.
    // No active skills: ESS_Running -> false, ESS_NotRunning -> true (via both Controller and Pawn context!).
    set(&mut e.vm, eval, "SkillState", Value::Byte(0));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.pawn)).unwrap(), false);
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), true);
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.pawn)).unwrap(), true);

    // Deactivated skill does NOT count as running (even for same instigator & definition).
    let s_deact = make_skill(&mut e.vm, "S_Deact", e.skill_def_a, e.wpc, SkillState::Deactivated);
    let s_other_def = make_skill(&mut e.vm, "S_OtherDef", e.skill_def_b, e.wpc, SkillState::Active);
    let s_other_inst = make_skill(&mut e.vm, "S_OtherInst", e.skill_def_a, e.plain_ctrl, SkillState::Active);
    set(
        &mut e.vm,
        e.manager,
        "ActiveSkills",
        Value::array(vec![
            Value::Object(None),
            Value::Object(Some(s_deact)),
            Value::Object(Some(s_other_def)),
            Value::Object(Some(s_other_inst)),
        ]),
    );
    set(&mut e.vm, eval, "SkillState", Value::Byte(0));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), true);

    // Paused skill COUNTS as running!
    let s_paused = make_skill(&mut e.vm, "S_Paused", e.skill_def_a, e.wpc, SkillState::Paused);
    set(
        &mut e.vm,
        e.manager,
        "ActiveSkills",
        Value::array(vec![Value::Object(Some(s_deact)), Value::Object(Some(s_paused))]),
    );
    set(&mut e.vm, eval, "SkillState", Value::Byte(0));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), true);
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);

    // Active skill COUNTS as running!
    let s_active = make_skill(&mut e.vm, "S_Active", e.skill_def_a, e.wpc, SkillState::Active);
    set(
        &mut e.vm,
        e.manager,
        "ActiveSkills",
        Value::array(vec![Value::Object(Some(s_active))]),
    );
    set(&mut e.vm, eval, "SkillState", Value::Byte(0));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), true);
    // Any non-zero SkillState byte counts as ESS_NotRunning (!is_running).
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);
    set(&mut e.vm, eval, "SkillState", Value::Byte(2));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);

    // LOW-4: Skill == None scans ActiveSkills literally (matches a non-Deactivated skill whose Definition == None).
    let s_none_def = e.vm.instantiate(e.skill_c, "S_NoneDef").unwrap();
    set(&mut e.vm, s_none_def, "Definition", Value::Object(None));
    set(&mut e.vm, s_none_def, "SkillInstigator", Value::Object(Some(e.wpc)));
    set(&mut e.vm, s_none_def, "SkillState", Value::Byte(SkillState::Active.byte()));
    set(&mut e.vm, eval, "Skill", Value::Object(None));
    set(&mut e.vm, e.manager, "ActiveSkills", Value::array(vec![Value::Object(Some(s_active))]));
    set(&mut e.vm, eval, "SkillState", Value::Byte(0));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), true);
    set(
        &mut e.vm,
        e.manager,
        "ActiveSkills",
        Value::array(vec![Value::Object(Some(s_active)), Value::Object(Some(s_none_def))]),
    );
    set(&mut e.vm, eval, "SkillState", Value::Byte(0));
    assert_eq!(
        call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(),
        true,
        "Skill == None matches an Active skill with Definition == None"
    );
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);
    set(&mut e.vm, eval, "Skill", Value::Object(Some(e.skill_def_a)));

    // Missing controller / non-actor / non-WillowGameInfo -> always false (even under ESS_NotRunning).
    set(&mut e.vm, eval, "SkillState", Value::Byte(1));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, None).unwrap(), false);
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.thing)).unwrap(), false);
    set(&mut e.vm, e.world_info, "Game", Value::Object(Some(e.plain_game)));
    assert_eq!(call_eval(&mut e.vm, SKILL_EXPRESSION_PATH, eval, Some(e.wpc)).unwrap(), false);

    // LOW-5: Controller whose class declares no WorldInfo and with no Actors service -> NotYet { NotRead }.
    {
        let mut fx = Fx::new();
        let obj = PropKind::Object { class: fx.object };
        let byte = PropKind::Byte { enum_: None };
        let ctrl_no_wi_c = fx.define("Engine.Controller", None, vec![]);
        let eval_c = fx.define(
            "WillowGame.SkillExpressionEvaluator",
            None,
            vec![("Skill", obj.clone()), ("SkillState", byte)],
        );
        let ctrl_no_wi = fx.obj("Engine.Controller", "CtrlNoWI");
        let eval_no_wi = fx.obj("WillowGame.SkillExpressionEvaluator", "EvalNoWI");
        let space = std::mem::take(&mut fx.w.space);
        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let _ = (ctrl_no_wi_c, eval_c);
        declare_fn(&mut vm, SKILL_EXPRESSION_PATH, vec![obj], Some(PropKind::Bool));
        Pack.register(&mut vm).unwrap();
        let before_writes = vm.space.heap.committed_writes();
        let before_loads = vm.defs.load_transitions();
        let err = call_eval(&mut vm, SKILL_EXPRESSION_PATH, eval_no_wi, Some(ctrl_no_wi)).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
        assert_eq!(vm.space.heap.committed_writes(), before_writes);
        assert_eq!(vm.defs.load_transitions(), before_loads);
    }

    // Reference mode: stays unbound!
    let mut r = eval_world(ParityMode::Reference);
    let fid = r.vm.find_function(SKILL_EXPRESSION_PATH).unwrap();
    let key = r.vm.function(fid).unwrap().native_key.as_deref().unwrap();
    assert!(!r.vm.has_native(key), "SkillExpression stays unbound in Reference");
}

/// Clean-room regression (MED-1 / Sol r1): when `GetVehicle` is undeclared on a pawn or vehicle class,
/// `VehiclePassengerExpressionEvaluator.Evaluate` refuses with `NotYet { NotRead }` (no unsupported class fallback)
/// with zero heap writes and zero loads.
#[test]
fn vehicle_passenger_off_refuses_undeclared_get_vehicle_with_not_read() {
    let mut fx = Fx::new();
    let obj = PropKind::Object { class: fx.object };
    let actor_c = fx.define("Engine.Actor", None, vec![]);
    let ctrl_c = fx.define("Engine.Controller", Some(actor_c), vec![("Pawn", obj.clone())]);
    let _wpc_c = fx.define("WillowGame.WillowPlayerController", Some(ctrl_c), vec![]);
    let pawn_c = fx.define("Engine.Pawn", Some(actor_c), vec![("DrivenVehicle", obj.clone())]);
    let _wpawn_c = fx.define("WillowGame.WillowPawn", Some(pawn_c), vec![]);
    let veh_c = fx.define("Engine.Vehicle", Some(pawn_c), vec![]);
    let wveh_base_c = fx.define("WillowGame.WillowVehicleBase", Some(veh_c), vec![]);
    let _wveh_c = fx.define("WillowGame.WillowVehicle", Some(wveh_base_c), vec![]);
    let wpc = fx.obj("WillowGame.WillowPlayerController", "Wpc");
    let pawn = fx.obj("WillowGame.WillowPawn", "MayaPawn");
    let veh = fx.obj("WillowGame.WillowVehicle", "Runner");
    let eval = fx.obj("WillowGame.VehiclePassengerExpressionEvaluator", "VehEval");
    let space = std::mem::take(&mut fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    declare_fn(&mut vm, NATIVE_PATHS[6], vec![obj], Some(PropKind::Bool));
    Pack.register(&mut vm).unwrap();

    set(&mut vm, eval, "bNotInVehicle", Value::Bool(true));
    set(&mut vm, eval, "bDriver", Value::Bool(true));
    for (label, target_pawn) in [("on-foot WillowPawn", pawn), ("WillowVehicle", veh)] {
        set(&mut vm, wpc, "Pawn", Value::Object(Some(target_pawn)));
        let before_writes = vm.space.heap.committed_writes();
        let before_loads = vm.defs.load_transitions();
        let before_code = vm.class_code_loads();
        let err = call_eval(&mut vm, NATIVE_PATHS[6], eval, Some(wpc)).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("GetVehicle")),
            "{label}: expected NotRead for undeclared GetVehicle, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), before_writes, "{label}: 0 writes");
        assert_eq!(vm.defs.load_transitions(), before_loads, "{label}: 0 loads");
        assert_eq!(vm.class_code_loads(), before_code, "{label}: 0 class code loads");
    }
}

/// Sol r1 finding 5: `callable_method` uses `Vm::find_loaded_method` so a cold class (package code not yet loaded)
/// refuses with `NotYet { NotRead }` without incrementing `vm.class_code_loads()`.
#[test]
fn callable_method_cold_refusal_loads_zero_class_code() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::script::ScriptToy;

    let dir = std::env::temp_dir().join(format!(
        "ow-skills-eval-cold-code-{}",
        std::process::id(),
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let engine_pkg = {
        let mut t = ScriptToy::new(&["Object"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "DrivenVehicle", 0, obj);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "Pawn", 0, pawn);
        t.build()
    };
    let willow_pkg = {
        let mut t = ScriptToy::new(&["Bool"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng, "Object");
        let ctrl = t.p.add_import("Core", "Class", eng, "Controller");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");
        let _wpc = t.class("WillowPlayerController", ctrl);
        let _wpawn = t.class("WillowPawn", pawn);
        let eval = t.class("VehiclePassengerExpressionEvaluator", obj);
        t.prop("Bool", eval, "bNotInVehicle", 0, 0);
        t.prop("Bool", eval, "bDriver", 0, 0);
        t.prop("Bool", eval, "bPassenger", 0, 0);
        t.prop("Bool", eval, "bAttachedRider", 0, 0);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine_pkg.as_slice()), ("WillowGame.upk", willow_pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_c = vm.defs.class_id(&mut vm.space, "Engine.Object").unwrap();
    let wpc_c = vm.defs.class_id(&mut vm.space, "WillowGame.WillowPlayerController").unwrap();
    let wpawn_c = vm.defs.class_id(&mut vm.space, "WillowGame.WillowPawn").unwrap();
    let eval_c = vm
        .defs
        .class_id(&mut vm.space, "WillowGame.VehiclePassengerExpressionEvaluator")
        .unwrap();
    assert_eq!(
        vm.find_loaded_method(wpawn_c, "GetVehicle", None),
        None,
        "WillowPawn class code must still be cold before Evaluate"
    );

    declare_fn(&mut vm, NATIVE_PATHS[6], vec![PropKind::Object { class: obj_c }], Some(PropKind::Bool));
    Pack.register(&mut vm).unwrap();

    let wpc = vm.instantiate(wpc_c, "Wpc").unwrap();
    let pawn = vm.instantiate(wpawn_c, "MayaPawn").unwrap();
    let eval = vm.instantiate(eval_c, "VehEval").unwrap();
    set(&mut vm, wpc, "Pawn", Value::Object(Some(pawn)));

    let before_code = vm.class_code_loads();
    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    let err = call_eval(&mut vm, NATIVE_PATHS[6], eval, Some(wpc)).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("class code")),
        "cold WillowPawn must refuse with NotRead, got {err:?}"
    );
    assert_eq!(vm.class_code_loads(), before_code, "cold preflight must load 0 class code");
    assert_eq!(vm.space.heap.committed_writes(), before_writes, "0 heap writes");
    assert_eq!(vm.defs.load_transitions(), before_loads, "0 def loads");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 finding 1: direct and inherited skipped properties in `evaluators.rs` refuse with `NotYet { NotRead }`
/// rather than reading default slot values (e.g. a skipped `Skill.SkillState` must not look `Deactivated`, and an
/// inherited skipped `PostureStateExpressionEvaluator.bStanding` must not look `false`).
#[test]
fn evaluators_off_refuse_direct_and_inherited_skipped_properties() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::{Export, ints, script::ScriptToy};

    let dir = std::env::temp_dir().join(format!(
        "ow-skills-eval-skipped-{}",
        std::process::id(),
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let engine_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Int"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        t.prop("Object", actor, "WorldInfo", 0, obj);
        t.prop("Byte", actor, "Role", 0, 0);
        let wi = t.class("WorldInfo", actor);
        t.prop("Object", wi, "Game", 0, actor);
        let pawn = t.class("Pawn", actor);
        t.prop("Object", pawn, "Controller", 0, actor);
        t.prop("Bool", pawn, "bIsCrouched", 0, 0);
        t.prop("Bool", pawn, "bIsInjured", 0, 0);
        t.prop("Int", pawn, "bIsSprinting", 0, 0);
        let ctrl = t.class("Controller", actor);
        t.prop("Object", ctrl, "Pawn", 0, pawn);
        t.build()
    };
    let willow_pkg = {
        use ow_package::testkit::reflect::toy_array_of;
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Array"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng, "Object");
        let actor = t.p.add_import("Core", "Class", eng, "Actor");
        let pawn = t.p.add_import("Core", "Class", eng, "Pawn");
        let _wpawn = t.class("WillowPawn", pawn);
        let wgame = t.class("WillowGameInfo", actor);
        t.prop("Object", wgame, "GlobalSkillManager", 0, obj);
        let smgr = t.class("SkillEffectManager", obj);
        toy_array_of(&mut t, smgr, "ActiveSkills", "Object", obj);
        let _sdef = t.class("SkillDefinition", obj);
        let skill = t.class("Skill", obj);
        t.prop("Object", skill, "Definition", 0, obj);
        t.prop("Object", skill, "SkillInstigator", 0, obj);
        t.prop("Byte", skill, "SkillState", 0, 0);
        let posture = t.class("PostureStateExpressionEvaluator", obj);
        t.prop("Bool", posture, "bStanding", 0, 0);
        t.prop("Bool", posture, "bCrouched", 0, 0);
        t.prop("Bool", posture, "bInjured", 0, 0);
        t.prop("Bool", posture, "bSprinting", 0, 0);
        let skill_eval = t.class("SkillExpressionEvaluator", obj);
        t.prop("Object", skill_eval, "Skill", 0, obj);
        t.prop("Byte", skill_eval, "SkillState", 0, 0);
        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let wp = t.p.add_import("Core", "Package", 0, "WillowGame");
        let skill_imp = t.p.add_import("Core", "Class", wp, "Skill");
        let posture_imp = t.p.add_import("Core", "Class", wp, "PostureStateExpressionEvaluator");

        // 1. Direct skip on Skill.SkillState (mismatched/malformed IntProperty payload on ByteProperty slot).
        let mut skill_body = ints(&[0]);
        skill_body.extend(t.p.tag("SkillState", "IntProperty", &[0x01]));
        skill_body.extend_from_slice(&t.none);
        t.p.add_export(skill_imp, "Skill_SkippedState", skill_body);

        // 2. Archetype skips PostureStateExpressionEvaluator.bStanding (malformed BoolProperty tag: non-zero payload),
        //    and child inherits the skip.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("bStanding", "IntProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(posture_imp, "Posture_ArchSkipped", arch_body);

        let mut child_body = ints(&[0]);
        child_body.extend_from_slice(&t.none);
        let mut child = Export::new(posture_imp, "Posture_ChildInheritsSkip", child_body);
        child.archetype = arch;
        t.p.add_export_with(child);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", engine_pkg.as_slice()),
            ("WillowGame.upk", willow_pkg.as_slice()),
            ("GD_EvalSkip.upk", data_pkg.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_c = vm.find_class("Engine.Object").unwrap();
    let wi_c = vm.find_class("Engine.WorldInfo").unwrap();
    let ctrl_c = vm.find_class("Engine.Controller").unwrap();
    let wpawn_c = vm.find_class("WillowGame.WillowPawn").unwrap();
    let wgame_c = vm.find_class("WillowGame.WillowGameInfo").unwrap();
    let smgr_c = vm.find_class("WillowGame.SkillEffectManager").unwrap();
    let sdef_c = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let skill_c = vm.find_class("WillowGame.Skill").unwrap();
    let posture_c = vm.find_class("WillowGame.PostureStateExpressionEvaluator").unwrap();
    let skill_eval_c = vm.find_class("WillowGame.SkillExpressionEvaluator").unwrap();

    declare_fn(&mut vm, POSTURE_STATE_PATH, vec![PropKind::Object { class: obj_c }], Some(PropKind::Bool));
    declare_fn(&mut vm, SKILL_EXPRESSION_PATH, vec![PropKind::Object { class: obj_c }], Some(PropKind::Bool));
    Pack.register(&mut vm).unwrap();

    // Direct skip: Skill.SkillState -> SkillExpressionEvaluator refuses with NotRead.
    let skill = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_EvalSkip.Skill_SkippedState").unwrap())
        .unwrap()
        .unwrap();
    let p_state = vm.space.prop(skill_c, "SkillState").unwrap();
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, skill, p_state));

    let wi = vm.instantiate(wi_c, "WI").unwrap();
    let game = vm.instantiate(wgame_c, "WG").unwrap();
    let smgr = vm.instantiate(smgr_c, "SMgr").unwrap();
    let ctrl = vm.instantiate(ctrl_c, "Ctrl").unwrap();
    let sdef = vm.instantiate(sdef_c, "SDef").unwrap();
    let skill_eval = vm.instantiate(skill_eval_c, "SkillEval").unwrap();
    set(&mut vm, ctrl, "WorldInfo", Value::Object(Some(wi)));
    set(&mut vm, wi, "Game", Value::Object(Some(game)));
    set(&mut vm, game, "GlobalSkillManager", Value::Object(Some(smgr)));
    set(&mut vm, skill, "Definition", Value::Object(Some(sdef)));
    set(&mut vm, skill, "SkillInstigator", Value::Object(Some(ctrl)));
    set(&mut vm, smgr, "ActiveSkills", Value::array(vec![Value::Object(Some(skill))]));
    set(&mut vm, skill_eval, "Skill", Value::Object(Some(sdef)));
    set(&mut vm, skill_eval, "SkillState", Value::Byte(0));

    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    let err = call_eval(&mut vm, SKILL_EXPRESSION_PATH, skill_eval, Some(ctrl)).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "direct skipped SkillState must refuse with NotRead, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), before_writes);
    assert_eq!(vm.defs.load_transitions(), before_loads);

    // Inherited skip: PostureStateExpressionEvaluator.bStanding -> refuses with NotRead.
    let posture_child = vm
        .defs
        .find(
            &mut vm.space,
            &ObjectPath::parse("GD_EvalSkip.Posture_ChildInheritsSkip").unwrap(),
        )
        .unwrap()
        .unwrap();
    let p_standing = vm.space.prop(posture_c, "bStanding").unwrap();
    assert!(vm.defs.is_skipped_or_inherited(&vm.space, posture_child, p_standing));
    let wpawn = vm.instantiate(wpawn_c, "WPawn").unwrap();

    let before_writes = vm.space.heap.committed_writes();
    let before_loads = vm.defs.load_transitions();
    let err = call_eval(&mut vm, POSTURE_STATE_PATH, posture_child, Some(wpawn)).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "inherited skipped bStanding must refuse with NotRead, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), before_writes);
    assert_eq!(vm.defs.load_transitions(), before_loads);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Pre-Sol audit (#853): `callable_method` uses `Vm::is_bound_unaudited(f)` so package-scoped natives registered via
/// `register_native_in` are recognized and read-only evaluation never records bogus entries in `vm.native_shadows()`.
#[test]
fn callable_method_recognizes_package_scoped_native_without_shadow_audit_pollution() {
    let mut fx = Fx::new();
    let obj = PropKind::Object { class: fx.object };
    let actor_c = fx.define("Engine.Actor", None, vec![]);
    let ctrl_c = fx.define("Engine.Controller", Some(actor_c), vec![("Pawn", obj.clone())]);
    let _wpc_c = fx.define("WillowGame.WillowPlayerController", Some(ctrl_c), vec![]);
    let pawn_c = fx.define("Engine.Pawn", Some(actor_c), vec![("DrivenVehicle", obj.clone())]);
    let veh_c = fx.define("Engine.Vehicle", Some(pawn_c), vec![]);
    let wveh_base_c = fx.define("WillowGame.WillowVehicleBase", Some(veh_c), vec![]);
    let _wveh_c = fx.define("WillowGame.WillowVehicle", Some(wveh_base_c), vec![]);
    let wpc = fx.obj("WillowGame.WillowPlayerController", "Wpc");
    let pawn = fx.obj("Engine.Pawn", "Pawn");
    let veh = fx.obj("WillowGame.WillowVehicle", "Runner");
    let eval = fx.obj("WillowGame.VehiclePassengerExpressionEvaluator", "VehEval");
    let space = std::mem::take(&mut fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    vm.audit_native_shadows();
    declare_fn(&mut vm, NATIVE_PATHS[6], vec![obj.clone()], Some(PropKind::Bool));
    Pack.register(&mut vm).unwrap();
    // Register GetVehicle via package-scoped `register_native_in` (invisible to global `vm.has_native`).
    let gv_f = declare_fn(&mut vm, "Engine.Pawn.GetVehicle", vec![], Some(obj));
    vm.declare_method(pawn_c, "GetVehicle", None, gv_f).unwrap();
    let gv_key = vm.function(gv_f).unwrap().native_key.clone().unwrap();
    vm.register_native_in("Engine", &gv_key, Rc::new(move |_| Ok(Value::Object(Some(veh)))))
        .unwrap();

    set(&mut vm, wpc, "Pawn", Value::Object(Some(pawn)));
    set(&mut vm, eval, "bDriver", Value::Bool(true));
    assert!(call_eval(&mut vm, NATIVE_PATHS[6], eval, Some(wpc)).unwrap());
    assert!(vm.native_shadows().is_empty(), "callable_method must not pollute native_shadows(): {:?}", vm.native_shadows());
}
