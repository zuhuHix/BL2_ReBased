//! Synthetic unit tests for Off kill XP & level-up natives (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` sections 2, 5.1,
//! and 7; decision `2026-12-04-NNN`; AGENTS.md rule 9). Every value is invented. AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn opt_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    let mut d = decl(vm, name, kind);
    d.flags |= PropertyDecl::OPTIONAL;
    d
}

struct Fx {
    vm: Vm,
    pool_ref: StructId,
    dt_mod_st: StructId,
    seat_st: StructId,
    bm_entry_st: StructId,
    game: ObjRef,
    gri: ObjRef,
    wg: ObjRef,
    gdef: ObjRef,
    pool_mgr: ObjRef,
    dmg_src_bullet: ClassId,
    dmg_src_sniper: ClassId,
    dmg_src_melee: ClassId,
    fn_calc: FuncId,
    fn_award: FuncId,
    fn_earn: FuncId,
    fn_req: FuncId,
    fn_max: FuncId,
    fn_pts: FuncId,
    fn_apply: FuncId,
    fn_record_pts: FuncId,
    fn_lcd: FuncId,
    fn_broadcast: FuncId,
    fn_client_lvl: FuncId,
    fn_online_cfg: FuncId,
    level_up_log: Rc<RefCell<Vec<(i32, i32, i32, u8)>>>,
}

fn fx_in(mode: ParityMode) -> Fx {
    let attrs = AttributeSystem::standard().unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(attrs), mode);
    vm.add_service(crate::hit::CombatState::default()).unwrap();

    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let cls_prop = PropKind::Class { meta: object };
    let actor = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();

    // AttributeInitializationData + curve formula structs for GlobalAttributeValueResolver slot 0.
    let init_props = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_data = vm
        .space
        .classes
        .define_struct("GearboxFramework.AttributeInitializationData", None, init_props)
        .unwrap();

    // Formula structs matching ow-attr's AttributeInitializationDefinition evaluator.
    let formula_props = vec![
        decl(&mut vm, "bEnabled", PropKind::Bool),
        decl(&mut vm, "Multiplier", PropKind::Struct(init_data)),
        decl(&mut vm, "Level", PropKind::Struct(init_data)),
        decl(&mut vm, "Power", PropKind::Struct(init_data)),
        decl(&mut vm, "Offset", PropKind::Struct(init_data)),
    ];
    let formula_st = vm.space.classes.define_struct("Engine.AttributeInitializationFormula", None, formula_props).unwrap();
    let cond_props = vec![
        decl(&mut vm, "bEnabled", PropKind::Bool),
        decl(&mut vm, "DefaultBaseValue", PropKind::Struct(init_data)),
        decl(&mut vm, "ConditionalExpressionList", PropKind::Array(Box::new(PropKind::Struct(init_data)))),
    ];
    let cond_st = vm.space.classes.define_struct("Engine.ConditionalInitializationExpressions", None, cond_props).unwrap();
    let var_props = vec![
        decl(&mut vm, "bEnabled", PropKind::Bool),
        decl(&mut vm, "bUseIntegerRandomization", PropKind::Bool),
        decl(&mut vm, "LowerBound", PropKind::Struct(init_data)),
        decl(&mut vm, "UpperBound", PropKind::Struct(init_data)),
    ];
    let var_st = vm.space.classes.define_struct("Engine.AttributeRandomVariance", None, var_props).unwrap();
    let range_props = vec![
        decl(&mut vm, "bEnableMinValueRestriction", PropKind::Bool),
        decl(&mut vm, "bEnableMaxValueRestriction", PropKind::Bool),
        decl(&mut vm, "MinValue", PropKind::Struct(init_data)),
        decl(&mut vm, "MaxValue", PropKind::Struct(init_data)),
    ];
    let range_st = vm.space.classes.define_struct("Engine.AttributeRangeRestriction", None, range_props).unwrap();
    let init_def_props = vec![
        decl(&mut vm, "ValueFormula", PropKind::Struct(formula_st)),
        decl(&mut vm, "ConditionalInitialization", PropKind::Struct(cond_st)),
        decl(&mut vm, "RandomVariance", PropKind::Struct(var_st)),
        decl(&mut vm, "RangeRestriction", PropKind::Struct(range_st)),
        decl(&mut vm, "BaseValueMode", byte.clone()),
        decl(&mut vm, "RoundingMode", byte.clone()),
    ];
    vm.space.classes.define("Engine.AttributeInitializationDefinition", Some(object), init_def_props).unwrap();
    let attr_def_props = vec![
        decl(&mut vm, "ContextResolverChain", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "ValueResolverChain", PropKind::Array(Box::new(o.clone()))),
    ];
    vm.space.classes.define("Engine.AttributeDefinitionBase", Some(object), attr_def_props).unwrap();
    let global_vr_props = vec![decl(&mut vm, "GlobalAttribute", byte.clone())];
    vm.space.classes.define("WillowGame.GlobalAttributeValueResolver", Some(object), global_vr_props).unwrap();
    vm.space
        .classes
        .define("GearboxFramework.NoContextNeededAttributeContextResolver", Some(object), vec![])
        .unwrap();

    // ResourcePoolReference, ResourcePoolManager, ResourcePool, ExperienceResourcePool.
    let ref_props = vec![
        decl(&mut vm, "PoolManager", o.clone()),
        decl(&mut vm, "PoolIndexInManager", byte.clone()),
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "Data", o.clone()),
    ];
    let pool_ref = vm.space.classes.define_struct("Engine.ResourcePoolReference", None, ref_props).unwrap();
    let mgr_props = vec![decl(&mut vm, "ResourcePools", o.clone()).with_array_dim(16)];
    vm.space.classes.define("Engine.ResourcePoolManager", Some(actor), mgr_props).unwrap();
    let pool_props = vec![
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "CurrentValue", PropKind::Float),
        decl(&mut vm, "MaxValue", PropKind::Float),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "LastModifiedTime", PropKind::Float),
    ];
    let pool_cls = vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let exp_pool_props = vec![
        decl(&mut vm, "ExpAllPointsScale", PropKind::Float),
        decl(&mut vm, "ExpCombatPointsScale", PropKind::Float),
        decl(&mut vm, "ExpMissionPointsScale", PropKind::Float),
    ];
    let exp_pool_cls = vm
        .space
        .classes
        .define("WillowGame.ExperienceResourcePool", Some(pool_cls), exp_pool_props)
        .unwrap();

    // XP tables & BalanceModifierDefinition.
    let p = vec![decl(&mut vm, "KillerExpBonus", PropKind::Float), decl(&mut vm, "ExpWeight", PropKind::Float)];
    let weight_st = vm.space.classes.define_struct("WillowGame.ExpAwardWeight", None, p).unwrap();
    let p = vec![
        decl(&mut vm, "HigherLevelEnemyExpScale", PropKind::Float),
        decl(&mut vm, "LowerLevelEnemyExpScale", PropKind::Float),
    ];
    let level_diff_st = vm.space.classes.define_struct("WillowGame.ExpScaleByLevelDifferenceEntry", None, p).unwrap();
    let p = vec![
        decl(&mut vm, "DamageSource", cls_prop.clone()),
        decl(&mut vm, "TypeDefinition", o.clone()),
        decl(&mut vm, "Multiplier", PropKind::Float),
    ];
    let dt_mod_st = vm.space.classes.define_struct("WillowGame.DamageTypeExpModifier", None, p).unwrap();
    let p = vec![
        decl(&mut vm, "MinEffectiveLevel", PropKind::Int),
        decl(&mut vm, "XPGainedFromCombatMultiplier", PropKind::Float),
    ];
    let bm_entry_st = vm.space.classes.define_struct("WillowGame.BalanceModifierEntry", None, p).unwrap();
    let bm_props = vec![
        decl(&mut vm, "BalanceModifiers", PropKind::Array(Box::new(PropKind::Struct(bm_entry_st)))),
        decl(&mut vm, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", PropKind::Float).with_array_dim(2),
    ];
    vm.space.classes.define("WillowGame.BalanceModifierDefinition", Some(object), bm_props).unwrap();

    // GlobalsDefinition + WillowGlobals.
    let gdef_props = vec![
        decl(&mut vm, "BaseEnemyExperienceFormula", PropKind::Struct(init_data)),
        decl(&mut vm, "VehicleVSCharacterExpModifier", PropKind::Struct(init_data)),
        decl(&mut vm, "DamageTypeExpModifiers", PropKind::Array(Box::new(PropKind::Struct(dt_mod_st)))),
        decl(&mut vm, "ExpAwardWeights", PropKind::Array(Box::new(PropKind::Struct(weight_st)))),
        decl(&mut vm, "ExpScaleByLevelDifference", PropKind::Array(Box::new(PropKind::Struct(level_diff_st)))),
        decl(&mut vm, "ExpPointsRequiredForLevel", PropKind::Struct(init_data)),
        decl(&mut vm, "MaximumPossiblePlayerLevelCap", PropKind::Int),
    ];
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), gdef_props).unwrap();
    let wg_props = vec![
        decl(&mut vm, "TheGlobalsDefinition", o.clone()),
        decl(&mut vm, "PlayThroughBasedBalanceModifiers", PropKind::Array(Box::new(o.clone()))),
    ];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), wg_props).unwrap();

    // WorldInfo, GameInfo, GRI, PRI, Controllers, Pawns, Vehicles.
    let wi_props = vec![
        decl(&mut vm, "GRI", o.clone()),
        decl(&mut vm, "Game", o.clone()),
        decl(&mut vm, "TimeSeconds", PropKind::Float),
    ];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
    let game_props = vec![decl(&mut vm, "EffectiveNumPlayers", PropKind::Int)];
    vm.space.classes.define("WillowGame.WillowGameInfo", Some(actor), game_props).unwrap();
    let gri_props = vec![
        decl(&mut vm, "PRIArray", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "CurrentPlaythrough", PropKind::Int),
    ];
    vm.space.classes.define("WillowGame.WillowGameReplicationInfo", Some(actor), gri_props).unwrap();
    let pri_props = vec![decl(&mut vm, "Owner", o.clone())];
    let pri_base = vm.space.classes.define("Engine.PlayerReplicationInfo", Some(actor), pri_props).unwrap();
    let wpri_props = vec![
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "ExpPointsNextLevelAt", PropKind::Int),
        decl(&mut vm, "GeneralSkillPoints", PropKind::Int),
        decl(&mut vm, "SpecialistSkillPoints", PropKind::Int),
        decl(&mut vm, "LevelUpCount", PropKind::Int),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerReplicationInfo", Some(pri_base), wpri_props).unwrap();

    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "DrivenVehicle", o.clone()),
        decl(&mut vm, "GameStage", PropKind::Int),
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "SecondWindReason", byte.clone()),
    ];
    let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn_cls), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), vec![]).unwrap();
    let veh_cls = vm.space.classes.define("Engine.Vehicle", Some(pawn_cls), vec![]).unwrap();
    let seat_p = vec![decl(&mut vm, "SeatPawn", o.clone())];
    let seat_st = vm.space.classes.define_struct("WillowGame.VehicleSeatInstance", None, seat_p).unwrap();
    let wveh_props = vec![decl(&mut vm, "Seats", PropKind::Array(Box::new(PropKind::Struct(seat_st))))];
    vm.space.classes.define("WillowGame.WillowVehicle", Some(veh_cls), wveh_props).unwrap();

    let ctrl_props = vec![
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
    ];
    let ctrl_cls = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    let pc_cls = vm.space.classes.define("Engine.PlayerController", Some(ctrl_cls), vec![]).unwrap();
    let wpc_props = vec![
        decl(&mut vm, "ExpScaleForCriticalHitKills", PropKind::Float),
        decl(&mut vm, "ExpPool", PropKind::Struct(pool_ref)),
        decl(&mut vm, "ExpPointsLoadedFromSavedGame", PropKind::Int),
        decl(&mut vm, "PlayerClass", o.clone()),
        decl(&mut vm, "MyWillowPawn", o.clone()),
        decl(&mut vm, "bSuppressLevelUpCount", PropKind::Bool),
    ];
    let wpc_cls = vm.space.classes.define("WillowGame.WillowPlayerController", Some(pc_cls), wpc_props).unwrap();
    let bad_crit_props = vec![decl(&mut vm, "ExpScaleForCriticalHitKills", PropKind::Float).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayCritWpc", Some(pc_cls), bad_crit_props).unwrap();

    let dmg_src_base = vm.space.classes.define("Engine.DamageType", Some(object), vec![]).unwrap();
    let dmg_src_bullet = vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dmg_src_base), vec![]).unwrap();
    let dmg_src_sniper = vm.space.classes.define("WillowGame.WillowDmgSource_Sniper", Some(dmg_src_bullet), vec![]).unwrap();
    let dmg_src_melee = vm.space.classes.define("WillowGame.WillowDmgSource_Melee", Some(dmg_src_base), vec![]).unwrap();
    vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), vec![]).unwrap();
    let xp_pipe_cls = vm.space.classes.define("WillowGame.WillowExperiencePipeline", Some(object), vec![]).unwrap();
    let leviathan_cls = vm.space.classes.define("WillowGame.WillowLeviathanService", Some(object), vec![]).unwrap();

    // Declare natives on the VM.
    let d_calc = FunctionDecl::native(
        ObjectPath::parse(CALC_KILL_XP).unwrap(),
        "WillowExperiencePipeline.CalculateExperiencePointsForKill",
    )
    .with_owner(xp_pipe_cls)
    .with_params(vec![
        decl(&mut vm, "KillerWPC", o.clone()),
        decl(&mut vm, "KilledPawn", o.clone()),
        decl(&mut vm, "bCriticalHit", PropKind::Bool),
        decl(&mut vm, "DamageSource", cls_prop.clone()),
        decl(&mut vm, "DamageTypeDef", o.clone()),
    ])
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Float));
    let fn_calc = vm.declare_function(d_calc).unwrap();
    let d_award = FunctionDecl::native(
        ObjectPath::parse(AWARD_PARTY_XP).unwrap(),
        "WillowExperiencePipeline.AwardCombatExperienceToParty",
    )
    .with_owner(xp_pipe_cls)
    .with_params(vec![
        decl(&mut vm, "TotalExpPoints", PropKind::Float),
        decl(&mut vm, "KillerWPC", o.clone()),
        decl(&mut vm, "KilledActor", o.clone()),
    ]);
    let fn_award = vm.declare_function(d_award).unwrap();
    let d_earn = FunctionDecl::native(ObjectPath::parse(EXP_EARN).unwrap(), "WillowPlayerController.ExpEarn")
        .with_owner(wpc_cls)
        .with_params(vec![
            decl(&mut vm, "Exp", PropKind::Int),
            opt_decl(&mut vm, "ExpType", byte.clone()),
            opt_decl(&mut vm, "bShowFeedback", PropKind::Bool),
        ]);
    let fn_earn = vm.declare_function(d_earn).unwrap();
    vm.declare_method(wpc_cls, "ExpEarn", None, fn_earn).unwrap();
    let d_req = FunctionDecl::native(
        ObjectPath::parse(GET_EXP_FOR_LEVEL).unwrap(),
        "WillowPlayerController.GetExpPointsRequiredForLevel",
    )
    .with_owner(wpc_cls)
    .with_params(vec![decl(&mut vm, "Level", PropKind::Int)])
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Int));
    let fn_req = vm.declare_function(d_req).unwrap();
    vm.declare_method(wpc_cls, "GetExpPointsRequiredForLevel", None, fn_req).unwrap();
    let d_max = FunctionDecl::native(ObjectPath::parse(GET_MAX_EXP_LEVEL).unwrap(), "WillowPlayerController.GetMaxExpLevel")
        .with_owner(wpc_cls)
        .with_result(decl(&mut vm, "ReturnValue", PropKind::Int));
    let fn_max = vm.declare_function(d_max).unwrap();
    vm.declare_method(wpc_cls, "GetMaxExpLevel", None, fn_max).unwrap();
    let d_pts = FunctionDecl::native(ObjectPath::parse(GET_EXP_POINTS).unwrap(), "WillowPlayerController.GetExpPoints")
        .with_owner(wpc_cls)
        .with_result(decl(&mut vm, "ReturnValue", PropKind::Int));
    let fn_pts = vm.declare_function(d_pts).unwrap();
    vm.declare_method(wpc_cls, "GetExpPoints", None, fn_pts).unwrap();
    let d_apply = FunctionDecl::native(
        ObjectPath::parse(APPLY_EXP_TO_LEVEL).unwrap(),
        "ExperienceResourcePool.ApplyExpPointsToExpLevel",
    )
    .with_owner(exp_pool_cls)
    .with_params(vec![opt_decl(&mut vm, "bCheated", PropKind::Bool)]);
    let fn_apply = vm.declare_function(d_apply).unwrap();
    vm.declare_method(exp_pool_cls, "ApplyExpPointsToExpLevel", None, fn_apply).unwrap();

    // Presentation stand-in native declarations.
    let fn_record_pts = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(RECORD_POINTS_EARNED).unwrap(), "WillowLeviathanService.RecordPointsEarnedEventForPlayer")
                .with_owner(leviathan_cls),
        )
        .unwrap();
    let fn_lcd = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(UPDATE_LCD_EXP).unwrap(), "WillowPlayerController.UpdateLcdExp").with_owner(wpc_cls),
        )
        .unwrap();
    let fn_broadcast = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(BROADCAST_LOCALIZED_WILLOW).unwrap(), "WillowPlayerController.BroadcastLocalizedMessage")
                .with_owner(wpc_cls),
        )
        .unwrap();
    let fn_client_lvl = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(CLIENT_ON_LEVEL_CHANGE).unwrap(), "WillowPlayerController.ClientOnExpLevelChange")
                .with_owner(wpc_cls),
        )
        .unwrap();
    let fn_online_cfg = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(SET_NEEDS_UPDATE_SETTINGS).unwrap(), "WillowPlayerController.SetNeedsUpdateOnlineGameSettings")
                .with_owner(wpc_cls),
        )
        .unwrap();

    // Synthetic ExpLevelUp hook modeling WillowPlayerController.ExpLevelUp + OnExpLevelChange (§2.4 step 6):
    // increments ExpLevel, awards +1 GeneralSkillPoints (+1 SpecialistSkillPoints), sets pawn SecondWindReason = 2
    // and GameStage = ExpLevel, and updates ExpPointsNextLevelAt = GetExpPointsRequiredForLevel(ExpLevel + 1).
    let level_up_log: Rc<RefCell<Vec<(i32, i32, i32, u8)>>> = Rc::new(RefCell::new(Vec::new()));
    let log_cb = level_up_log.clone();
    let d_lvl_up = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowPlayerController.ExpLevelUp").unwrap(),
        "WillowPlayerController.ExpLevelUp",
    )
    .with_owner(wpc_cls)
    .with_params(vec![decl(&mut vm, "bCheated", PropKind::Bool)]);
    let fn_lvl_up = vm.declare_function(d_lvl_up).unwrap();
    vm.declare_method(wpc_cls, "ExpLevelUp", None, fn_lvl_up).unwrap();
    vm.register_native_for(
        fn_lvl_up,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let wpc = c.this.unwrap();
            let pri = scalar_object_opt(c.vm, wpc, "PlayerReplicationInfo", "ExpLevelUp")?.unwrap();
            let lvl = scalar_int(c.vm, pri, "ExpLevel", "ExpLevelUp")?;
            let max_lvl = get_max_exp_level_off(c.vm, wpc)?;
            if lvl < max_lvl {
                let new_lvl = lvl + 1;
                let pri_cls = c.vm.space.heap.get(pri)?.class;
                let p_lvl = c.vm.space.prop(pri_cls, "ExpLevel").unwrap();
                c.vm.space.write(pri, PropAddr::scalar(p_lvl), Value::Int(new_lvl))?;
                let gsp = scalar_int(c.vm, pri, "GeneralSkillPoints", "ExpLevelUp")? + 1;
                let p_gsp = c.vm.space.prop(pri_cls, "GeneralSkillPoints").unwrap();
                c.vm.space.write(pri, PropAddr::scalar(p_gsp), Value::Int(gsp))?;
                let ssp = scalar_int(c.vm, pri, "SpecialistSkillPoints", "ExpLevelUp")? + 1;
                let p_ssp = c.vm.space.prop(pri_cls, "SpecialistSkillPoints").unwrap();
                c.vm.space.write(pri, PropAddr::scalar(p_ssp), Value::Int(ssp))?;
                let mut sw_reason = 0u8;
                if let Some(pawn) = scalar_object_opt(c.vm, wpc, "MyWillowPawn", "ExpLevelUp")? {
                    let pcls = c.vm.space.heap.get(pawn)?.class;
                    let p_sw = c.vm.space.prop(pcls, "SecondWindReason").unwrap();
                    c.vm.space.write(pawn, PropAddr::scalar(p_sw), Value::Byte(2))?;
                    let p_gs = c.vm.space.prop(pcls, "GameStage").unwrap();
                    c.vm.space.write(pawn, PropAddr::scalar(p_gs), Value::Int(new_lvl))?;
                    sw_reason = 2;
                }
                let next_req = get_exp_points_required_for_level_off(c.vm, wpc, new_lvl + 1)?;
                let p_next = c.vm.space.prop(pri_cls, "ExpPointsNextLevelAt").unwrap();
                c.vm.space.write(pri, PropAddr::scalar(p_next), Value::Int(next_req))?;
                log_cb.borrow_mut().push((new_lvl, gsp, next_req, sw_reason));
            }
            Ok(Value::None)
        }),
    )
    .unwrap();

    // Allocate WorldInfo, Game, GRI, WillowGlobals, GlobalsDefinition, PoolManager.
    let make_obj = |vm: &mut Vm, path: &str| {
        let c = vm.space.classes.by_path(path).unwrap();
        vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    };
    let set_obj = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let world = make_obj(&mut vm, "Engine.WorldInfo");
    let game = make_obj(&mut vm, "WillowGame.WillowGameInfo");
    let gri = make_obj(&mut vm, "WillowGame.WillowGameReplicationInfo");
    let wg = make_obj(&mut vm, "WillowGame.WillowGlobals");
    let gdef = make_obj(&mut vm, "WillowGame.GlobalsDefinition");
    let pool_mgr = make_obj(&mut vm, "Engine.ResourcePoolManager");
    set_obj(&mut vm, world, "Game", Value::Object(Some(game)));
    set_obj(&mut vm, world, "GRI", Value::Object(Some(gri)));
    set_obj(&mut vm, world, "TimeSeconds", Value::Float(12.5));
    set_obj(&mut vm, game, "EffectiveNumPlayers", Value::Int(1));
    set_obj(&mut vm, wg, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    set_obj(&mut vm, gdef, "MaximumPossiblePlayerLevelCap", Value::Int(50));

    // Simple synthetic XP curve using GlobalAttributeValueResolver slot 0:
    // f(n) = 100 * n^2 (so f(1) = 100; required(1) = 0, required(2) = 300, required(3) = 800, required(50) = 249900).
    let slot0_ctx = make_obj(&mut vm, "GearboxFramework.NoContextNeededAttributeContextResolver");
    let slot0_vr = make_obj(&mut vm, "WillowGame.GlobalAttributeValueResolver");
    set_obj(&mut vm, slot0_vr, "GlobalAttribute", Value::Byte(0));
    let slot0_attr = make_obj(&mut vm, "Engine.AttributeDefinitionBase");
    set_obj(&mut vm, slot0_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(slot0_ctx))]));
    set_obj(&mut vm, slot0_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(slot0_vr))]));
    let const_init = |c: f32| {
        Value::structure(init_data, vec![Value::Float(c), Value::Object(None), Value::Object(None), Value::Float(1.0)])
    };
    let attr_init = Value::structure(
        init_data,
        vec![Value::Float(0.0), Value::Object(Some(slot0_attr)), Value::Object(None), Value::Float(1.0)],
    );
    let curve_def = make_obj(&mut vm, "Engine.AttributeInitializationDefinition");
    let formula_val = Value::structure(
        formula_st,
        vec![Value::Bool(true), const_init(100.0), attr_init, const_init(2.0), const_init(0.0)],
    );
    set_obj(&mut vm, curve_def, "ValueFormula", formula_val);
    let curve_init = Value::structure(
        init_data,
        vec![Value::Float(0.0), Value::Object(None), Value::Object(Some(curve_def)), Value::Float(1.0)],
    );
    set_obj(&mut vm, gdef, "ExpPointsRequiredForLevel", curve_init);
    set_obj(&mut vm, gdef, "BaseEnemyExperienceFormula", const_init(100.0));
    set_obj(&mut vm, gdef, "VehicleVSCharacterExpModifier", const_init(0.4));

    // ExpAwardWeights: 1 player -> (bonus 0.0, weight 1.0); 2 players -> (bonus 0.25, weight 0.5).
    let weights = vec![
        Value::structure(weight_st, vec![Value::Float(0.0), Value::Float(1.0)]),
        Value::structure(weight_st, vec![Value::Float(0.25), Value::Float(0.5)]),
    ];
    set_obj(&mut vm, gdef, "ExpAwardWeights", Value::array(weights));
    // ExpScaleByLevelDifference: diff 1 -> (1.5, 0.8), diff 2 -> (2.0, 0.5).
    let diffs = vec![
        Value::structure(level_diff_st, vec![Value::Float(1.5), Value::Float(0.8)]),
        Value::structure(level_diff_st, vec![Value::Float(2.0), Value::Float(0.5)]),
    ];
    set_obj(&mut vm, gdef, "ExpScaleByLevelDifference", Value::array(diffs));

    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(wg);
    with_state(&vm, |s| {
        s.world = Some(world);
        s.globals = Some(gdef);
    })
    .unwrap();

    Fx {
        vm,
        pool_ref,
        dt_mod_st,
        seat_st,
        bm_entry_st,
        game,
        gri,
        wg,
        gdef,
        pool_mgr,
        dmg_src_bullet,
        dmg_src_sniper,
        dmg_src_melee,
        fn_calc,
        fn_award,
        fn_earn,
        fn_req,
        fn_max,
        fn_pts,
        fn_apply,
        fn_record_pts,
        fn_lcd,
        fn_broadcast,
        fn_client_lvl,
        fn_online_cfg,
        level_up_log,
    }
}

fn fx() -> Fx {
    let mut x = fx_in(ParityMode::Off);
    register_xp_progression_off(&mut x.vm).unwrap();
    x
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn set_at(&mut self, o: ObjRef, name: &str, i: u32, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::element(p, i), v).unwrap();
    }
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn marks(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), self.vm.defs.load_transitions())
    }
    /// Creates a player `(wpc, pri, pawn, exp_pool)` at `level`, slotted into `pool_mgr` at `slot`.
    fn player(&mut self, level: i32, slot: u8) -> (ObjRef, ObjRef, ObjRef, ObjRef) {
        let wpc = self.make("WillowGame.WillowPlayerController");
        let pri = self.make("WillowGame.WillowPlayerReplicationInfo");
        let pawn = self.make("WillowGame.WillowPawn");
        let pool = self.make("WillowGame.ExperienceResourcePool");
        let pdef = self.make("Core.Object");
        let pclass = self.make("Core.Object");

        self.set(pri, "Owner", Value::Object(Some(wpc)));
        self.set(pri, "ExpLevel", Value::Int(level));
        let next_req = get_exp_points_required_for_level_off(&mut self.vm, wpc, level + 1).unwrap();
        self.set(pri, "ExpPointsNextLevelAt", Value::Int(next_req));

        self.set(pawn, "Controller", Value::Object(Some(wpc)));
        self.set(pawn, "GameStage", Value::Int(level));

        self.set(pool, "PoolGUID", Value::Byte(slot + 1));
        self.set(pool, "CurrentValue", Value::Float(0.0));
        self.set(pool, "MaxValue", Value::Float(next_req as f32));
        self.set(pool, "Definition", Value::Object(Some(pdef)));
        self.set(pool, "Owner", Value::Object(Some(wpc)));
        self.set(pool, "ExpAllPointsScale", Value::Float(1.0));
        self.set(pool, "ExpCombatPointsScale", Value::Float(1.0));
        self.set(pool, "ExpMissionPointsScale", Value::Float(1.0));
        let mgr = self.pool_mgr;
        self.set_at(mgr, "ResourcePools", u32::from(slot), Value::Object(Some(pool)));

        let pref = Value::structure(
            self.pool_ref,
            vec![Value::Object(Some(mgr)), Value::Byte(slot), Value::Byte(slot + 1), Value::Object(None)],
        );
        self.set(wpc, "ExpPool", pref);
        self.set(wpc, "PlayerReplicationInfo", Value::Object(Some(pri)));
        self.set(wpc, "Pawn", Value::Object(Some(pawn)));
        self.set(wpc, "MyWillowPawn", Value::Object(Some(pawn)));
        self.set(wpc, "PlayerClass", Value::Object(Some(pclass)));
        self.set(wpc, "ExpScaleForCriticalHitKills", Value::Float(1.0));
        (wpc, pri, pawn, pool)
    }
    fn enemy(&mut self, stage: i32) -> ObjRef {
        let e = self.make("WillowGame.WillowAIPawn");
        self.set(e, "GameStage", Value::Int(stage));
        self.set(e, "ExpLevel", Value::Int(stage));
        e
    }
    fn calc(&mut self, killer: Option<ObjRef>, killed: Option<ObjRef>, crit: bool, src: Option<ClassId>, dt: Option<ObjRef>) -> Result<f32, VmError> {
        let out = self.vm.call(
            self.fn_calc,
            None,
            vec![
                Value::Object(killer),
                Value::Object(killed),
                Value::Bool(crit),
                Value::Class(src),
                Value::Object(dt),
            ],
        )?;
        match out.ret {
            Value::Float(f) => Ok(f),
            other => panic!("expected Float, got {other:?}"),
        }
    }
}

#[test]
fn calculate_kill_xp_covers_vehicles_crit_and_independent_damage_type_modifiers() {
    let mut x = fx();
    let (wpc, _pri, pawn, _pool) = x.player(5, 0);
    x.set(wpc, "ExpScaleForCriticalHitKills", Value::Float(1.25));
    let enemy = x.enemy(5);
    let dt_fire = x.make("Engine.DamageTypeDefinition");
    let dt_shock = x.make("Engine.DamageTypeDefinition");

    // 1. Plain kill: base 100.0.
    assert_eq!(x.calc(Some(wpc), Some(enemy), false, None, None).unwrap(), 100.0);

    // 2. Crit kill: 100.0 * 1.25 = 125.0.
    assert_eq!(x.calc(Some(wpc), Some(enemy), true, None, None).unwrap(), 125.0);

    // 3. DamageTypeExpModifiers: independent DamageSource (IsChildOf) and TypeDefinition (exact ObjRef) scans,
    //    first-match-wins on each scan.
    let rows = vec![
        Value::structure(x.dt_mod_st, vec![Value::Class(Some(x.dmg_src_bullet)), Value::Object(None), Value::Float(1.5)]),
        Value::structure(x.dt_mod_st, vec![Value::Class(Some(x.dmg_src_sniper)), Value::Object(None), Value::Float(9.0)]),
        Value::structure(x.dt_mod_st, vec![Value::Class(None), Value::Object(Some(dt_fire)), Value::Float(2.0)]),
        Value::structure(x.dt_mod_st, vec![Value::Class(None), Value::Object(Some(dt_fire)), Value::Float(9.0)]),
    ];
    x.set(x.gdef, "DamageTypeExpModifiers", Value::array(rows));
    // Sniper inherits Bullet -> matches row 0 (1.5, NOT row 1's 9.0); dt_fire matches row 2 (2.0, NOT row 3's 9.0);
    // crit = 1.25 -> 100 * 1.25 * 1.5 * 2.0 = 375.0!
    let xp_both = x.calc(Some(wpc), Some(enemy), true, Some(x.dmg_src_sniper), Some(dt_fire)).unwrap();
    assert_eq!(xp_both, 375.0);
    // Non-matching source (Melee) and non-matching dt_shock -> both stay 1.0 -> 100.0.
    assert_eq!(x.calc(Some(wpc), Some(enemy), false, Some(x.dmg_src_melee), Some(dt_shock)).unwrap(), 100.0);

    // 4. Unoccupied WillowVehicle returns 0.0 immediately (skipping crit & DamageTypeExpModifiers).
    let veh = x.make("WillowGame.WillowVehicle");
    let seat_pawn = x.make("Engine.Pawn"); // Controller == None -> unoccupied
    let seat_val = Value::structure(x.seat_st, vec![Value::Object(Some(seat_pawn))]);
    x.set(veh, "Seats", Value::array(vec![seat_val]));
    assert_eq!(x.calc(Some(wpc), Some(veh), true, Some(x.dmg_src_sniper), Some(dt_fire)).unwrap(), 0.0);

    // 5. Occupied WillowVehicle keeps vehicle mult 1.0 and runs step 4 (375.0).
    let driver_ctrl = x.make("Engine.Controller");
    x.set(seat_pawn, "Controller", Value::Object(Some(driver_ctrl)));
    assert_eq!(x.calc(Some(wpc), Some(veh), true, Some(x.dmg_src_sniper), Some(dt_fire)).unwrap(), 375.0);

    // 6. Killer in vehicle killing on-foot enemy applies VehicleVSCharacterExpModifier (0.4):
    //    100 * 0.4 * 1.25 = 50.0 (no damage source / type).
    x.set(pawn, "DrivenVehicle", Value::Object(Some(veh)));
    assert_eq!(x.calc(Some(wpc), Some(enemy), true, None, None).unwrap(), 50.0);
}

#[test]
fn award_combat_xp_covers_level_diff_party_weights_playthrough_and_truncation() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    // 3 players: p_killer at level 5 (matched with enemy 5), p_low at level 3 (-2 -> HigherLevelEnemyExpScale 2.0),
    // p_high at level 7 (+2 -> LowerLevelEnemyExpScale 0.5).
    let (wpc_k, _pri_k, _pk, pool_k) = x.player(5, 0);
    let (wpc_low, _pri_l, _pl, pool_low) = x.player(3, 1);
    let (wpc_high, _pri_h, _ph, pool_high) = x.player(7, 2);
    let pri_k = x.get(wpc_k, "PlayerReplicationInfo");
    let pri_l = x.get(wpc_low, "PlayerReplicationInfo");
    let pri_h = x.get(wpc_high, "PlayerReplicationInfo");
    x.set(x.gri, "PRIArray", Value::array(vec![pri_k, pri_l, pri_h]));
    // EffectiveNumPlayers = 2 -> row 1: bonus 0.25, weight 0.5 (killer_share = 0.75 * total, party_share = 0.5 * total).
    x.set(x.game, "EffectiveNumPlayers", Value::Int(2));
    let enemy = x.enemy(5);

    // TotalExpPoints = 45.0 -> killer_share = 33.75 (trunc -> 33);
    // p_low (3 vs 5, diff 2 -> 2.0): party_share = 22.5 * 2.0 = 45.0 (trunc -> 45);
    // p_high (7 vs 5, diff 2 -> 0.5): party_share = 22.5 * 0.5 = 11.25 (trunc -> 11).
    x.vm.call(x.fn_award, None, vec![Value::Float(45.0), Value::Object(Some(wpc_k)), Value::Object(Some(enemy))]).unwrap();
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(33.0));
    assert_eq!(x.get(pool_low, "CurrentValue"), Value::Float(45.0));
    assert_eq!(x.get(pool_high, "CurrentValue"), Value::Float(11.0));
    assert_eq!(x.get(pool_k, "LastModifiedTime"), Value::Float(12.5));

    // UVHM (pt = 2) backward scan of BalanceModifiers by MinEffectiveLevel:
    // entries: [MinEffectiveLevel 1 -> 0.5, MinEffectiveLevel 5 -> 1.2, MinEffectiveLevel 5 -> 2.0, MinEffectiveLevel 60 -> 5.0].
    // Backward scan for player_level 5 hits the LAST MinEffectiveLevel <= 5 (2.0, NOT 1.2!).
    let bm_uvhm = x.make("WillowGame.BalanceModifierDefinition");
    let bm_entries = vec![
        Value::structure(x.bm_entry_st, vec![Value::Int(1), Value::Float(0.5)]),
        Value::structure(x.bm_entry_st, vec![Value::Int(5), Value::Float(1.2)]),
        Value::structure(x.bm_entry_st, vec![Value::Int(5), Value::Float(2.0)]),
        Value::structure(x.bm_entry_st, vec![Value::Int(60), Value::Float(5.0)]),
    ];
    x.set(bm_uvhm, "BalanceModifiers", Value::array(bm_entries));
    x.set_at(bm_uvhm, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", 0, Value::Float(0.1));
    x.set_at(bm_uvhm, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", 1, Value::Float(0.25));
    x.set(
        x.wg,
        "PlayThroughBasedBalanceModifiers",
        Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(bm_uvhm))]),
    );
    x.set(x.gri, "PRIArray", Value::array(vec![x.get(wpc_k, "PlayerReplicationInfo")]));
    // EffectiveNumPlayers = 0 -> outside table -> fallback bonus 0.0, weight 1.0!
    x.set(x.game, "EffectiveNumPlayers", Value::Int(0));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(2));
    x.set(pool_k, "CurrentValue", Value::Float(0.0));
    x.vm.call(x.fn_award, None, vec![Value::Float(10.4), Value::Object(Some(wpc_k)), Value::Object(Some(enemy))]).unwrap();
    // 10.4 * 2.0 = 20.8 -> trunc -> 20.
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(20.0));

    // Over-50 attenuation in PT1 (pt = 1, player_level = 50 -> 0.25 from PlayThroughBasedBalanceModifiers[2]):
    let pri_k_obj = match x.get(wpc_k, "PlayerReplicationInfo") { Value::Object(Some(o)) => o, _ => panic!() };
    x.set(pri_k_obj, "ExpLevel", Value::Int(50));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(1));
    x.set(pool_k, "CurrentValue", Value::Float(0.0));
    let enemy50 = x.enemy(50);
    x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc_k)), Value::Object(Some(enemy50))]).unwrap();
    // 100.0 * 0.25 = 25.0.
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(25.0));

    // Non-balanced KilledActor (plain Engine.Actor): skips level-difference scaling AND Leviathan telemetry.
    let plain_actor = x.make("Engine.Actor");
    x.set(pri_k_obj, "ExpLevel", Value::Int(5));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(0));
    x.set(pool_k, "CurrentValue", Value::Float(0.0));
    let log_before = x.vm.log.len();
    x.vm.call(x.fn_award, None, vec![Value::Float(17.9), Value::Object(Some(wpc_k)), Value::Object(Some(plain_actor))]).unwrap();
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(17.0));
    // Only ExpEarn's own telemetry + LCD line (no extra AwardCombatExperienceToParty telemetry line for plain_actor).
    let lev_lines = x.vm.log[log_before..].iter().filter(|l| l.as_str() == HEADLESS_LEVIATHAN_XP_LINE).count();
    assert_eq!(lev_lines, 1);
}

#[test]
fn exp_earn_and_apply_exp_handle_clamping_scales_and_multi_level_up() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc, pri, pawn, pool) = x.player(1, 0);

    // GetMaxExpLevel = 50; curve: f(n) = 100 * n^2, f(1) = 100 -> req(1)=0, req(2)=300, req(3)=800, req(4)=1500.
    assert_eq!(x.vm.call(x.fn_max, Some(wpc), vec![]).unwrap().ret, Value::Int(50));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(1)]).unwrap().ret, Value::Int(0));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(2)]).unwrap().ret, Value::Int(300));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(3)]).unwrap().ret, Value::Int(800));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(4)]).unwrap().ret, Value::Int(1500));

    // ExpEarn scales by type (Combat=1 -> ExpCombatPointsScale 1.5, Mission=2 -> ExpMissionPointsScale 0.5,
    // Generic=0 -> 1.0, All 2.0).
    x.set(pool, "ExpMissionPointsScale", Value::Float(0.5));
    x.set(pool, "ExpAllPointsScale", Value::Float(2.0));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(100), Value::Byte(EXPERIENCE_MISSION), Value::Bool(true)]).unwrap();
    // 100 * 0.5 * 2.0 = 100.0.
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(100.0));
    // Now add 300 Combat XP at 1.5 * 2.0 = 900 -> total 1000 -> crosses both level 2 (300) and level 3 (800)!
    x.set(pool, "ExpCombatPointsScale", Value::Float(1.5));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(300), Value::Byte(EXPERIENCE_COMBAT), Value::Bool(true)]).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(1000.0));
    assert_eq!(x.vm.call(x.fn_pts, Some(wpc), vec![]).unwrap().ret, Value::Int(1000));

    // ApplyExpPointsToExpLevel(false) runs multi-level loop: 1 -> 2 -> 3, updates next-at to 1500, LevelUpCount += 1!
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(3));
    assert_eq!(x.get(pri, "GeneralSkillPoints"), Value::Int(2));
    assert_eq!(x.get(pri, "SpecialistSkillPoints"), Value::Int(2));
    assert_eq!(x.get(pri, "ExpPointsNextLevelAt"), Value::Int(1500));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(1));
    assert_eq!(x.get(pool, "MaxValue"), Value::Float(1500.0));
    assert_eq!(x.get(pawn, "SecondWindReason"), Value::Byte(2));
    assert_eq!(x.get(pawn, "GameStage"), Value::Int(3));
    assert_eq!(*x.level_up_log.borrow(), vec![(2, 1, 800, 2), (3, 2, 1500, 2)]);

    // Cap clamping: huge ExpEarn clamps CurrentValue at req(50) = 249900; ApplyExpPointsToExpLevel stops at level 50.
    let cap = get_exp_points_required_for_level_off(&mut x.vm, wpc, 50).unwrap();
    assert_eq!(cap, 249_900);
    x.set(pool, "ExpAllPointsScale", Value::Float(1.0));
    x.set(pool, "ExpCombatPointsScale", Value::Float(1.0));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(1_000_000), Value::Byte(EXPERIENCE_GENERIC), Value::Bool(true)]).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(cap as f32));
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(50));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(2));

    // ExpPointsNextLevelAt < 1 stops the loop immediately without calling ExpLevelUp.
    x.set(pri, "ExpLevel", Value::Int(4));
    x.set(pri, "ExpPointsNextLevelAt", Value::Int(0));
    let log_count = x.level_up_log.borrow().len();
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.level_up_log.borrow().len(), log_count, "ExpPointsNextLevelAt < 1 must not level up");

    // ExpPointsLoadedFromSavedGame > cap is returned by GetExpPoints.
    x.set(wpc, "ExpPointsLoadedFromSavedGame", Value::Int(cap + 500));
    assert_eq!(x.vm.call(x.fn_pts, Some(wpc), vec![]).unwrap().ret, Value::Int(cap + 500));

    // Presentation stand-in natives log their labelled UNVERIFIED harness lines when enabled.
    let log_start = x.vm.log.len();
    for f in [x.fn_record_pts, x.fn_lcd, x.fn_broadcast, x.fn_client_lvl, x.fn_online_cfg] {
        x.vm.call(f, Some(wpc), vec![]).unwrap();
    }
    assert_eq!(
        &x.vm.log[log_start..],
        &[
            HEADLESS_LEVIATHAN_XP_LINE,
            HEADLESS_LCD_EXP_LINE,
            HEADLESS_BROADCAST_MSG_LINE,
            HEADLESS_CLIENT_LEVEL_LINE,
            HEADLESS_ONLINE_SETTINGS_LINE,
        ]
    );
}

#[test]
fn preflight_rejects_unloaded_malformed_and_disabled_presentation_with_zero_writes() {
    let mut x = fx();
    let (wpc, _pri, _pawn, pool) = x.player(1, 0);
    let enemy = x.enemy(1);
    x.set(x.gri, "PRIArray", Value::array(vec![x.get(wpc, "PlayerReplicationInfo")]));

    // 1. Disabled headless presentation stand-in -> NotRead with ZERO writes in ExpEarn, Award, Apply, and stand-ins.
    let before = x.marks();
    match x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(100), Value::Byte(1), Value::Bool(true)]) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead, got {other:?}"),
    }
    match x.vm.call(x.fn_award, None, vec![Value::Float(50.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead, got {other:?}"),
    }
    match x.vm.call(x.fn_record_pts, Some(wpc), vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "zero writes on disabled presentation refusals");
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(0.0));

    // 2. Unloaded cold handle -> NotRead, zero writes.
    let cold_enemy = x.lazy("WillowGame.WillowAIPawn");
    let before_cold = x.marks();
    assert!(matches!(
        x.calc(Some(wpc), Some(cold_enemy), false, None, None),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(x.marks(), before_cold);

    // 3. Fixed-array ExpScaleForCriticalHitKills & non-finite TotalExpPoints -> VmError::Script, zero writes.
    let bad_wpc = x.make("Test.ArrayCritWpc");
    let before_bad = x.marks();
    assert!(matches!(x.calc(Some(bad_wpc), Some(enemy), true, None, None), Err(VmError::Script { .. })));
    for bad_f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches!(
            x.vm.call(x.fn_award, None, vec![Value::Float(bad_f), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
            Err(VmError::Script { .. })
        ));
    }
    assert_eq!(x.marks(), before_bad);
}

#[test]
fn reference_mode_is_completely_unchanged() {
    let mut x = fx_in(ParityMode::Reference);
    assert!(matches!(
        enable_headless_xp_presentation_no_op(&mut x.vm),
        Err(VmError::Registration { .. })
    ));
    // register_xp_progression_off binds nothing in Reference.
    register_xp_progression_off(&mut x.vm).unwrap();
    for f in [x.fn_calc, x.fn_award, x.fn_earn, x.fn_req, x.fn_max, x.fn_pts, x.fn_apply, x.fn_record_pts, x.fn_lcd] {
        assert!(!x.vm.is_bound(f), "Reference register_xp_progression_off must bind nothing");
    }
    // Pack's xp::register binds ONLY CalculateExperiencePointsForKill and AwardCombatExperienceToParty in Reference,
    // leaving Off-only level-up and presentation natives unbound.
    register(&mut x.vm).unwrap();
    assert!(x.vm.is_bound(x.fn_calc));
    assert!(x.vm.is_bound(x.fn_award));
    for f in [x.fn_earn, x.fn_req, x.fn_max, x.fn_pts, x.fn_apply, x.fn_record_pts, x.fn_lcd, x.fn_broadcast, x.fn_client_lvl, x.fn_online_cfg] {
        assert!(!x.vm.is_bound(f), "Reference xp::register must not bind Off-only natives");
    }
}
