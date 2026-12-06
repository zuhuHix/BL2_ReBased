//! Synthetic unit tests for Off kill XP & level-up natives (reconciled `NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md`
//! PR #848 @ `081f626`, sections 2, 5.1, and 7; decision `2026-12-04-30`; AGENTS.md rule 9). Every value is invented.
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::{ClassBodySpec, class_body};
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_package::testkit::{Export, ints};
use ow_vm::api::{FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const INTERFACE_FLAG: u32 = 2 | 0x0000_4000;
const NATIVE_FN_FLAGS: u32 = 0x0400 | 0x0002_0000;

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn opt_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    let mut d = decl(vm, name, kind);
    d.flags |= PropertyDecl::OPTIONAL;
    d
}

/// Real `UClass` payload with an explicit interface list, matching `links5_13_14_tests.rs`.
fn real_class(
    t: &mut ScriptToy,
    name: &str,
    super_ref: i32,
    within: i32,
    flags: u32,
    interfaces: &[i32],
) -> i32 {
    let at = t.p.next_export();
    let spec = ClassBodySpec {
        flags,
        interfaces: interfaces.iter().map(|&c| (c, 0)).collect(),
        ..ClassBodySpec::new(super_ref, within, at + 1)
    };
    let body = class_body(&mut t.p, &spec);
    let mut e = Export::new(0, name, body);
    e.super_ = super_ref;
    assert_eq!(t.p.add_export_with(e), at);
    let mut default = ints(&[0]);
    default.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
    at
}

struct Fx {
    vm: Vm,
    actors: Rc<RefCell<ow_world::actors::Actors>>,
    pool_ref: StructId,
    dt_mod_st: StructId,
    seat_st: StructId,
    bm_entry_st: StructId,
    init_data: StructId,
    var_st: StructId,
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
    fn_record_lvl: FuncId,
    fn_lcd: FuncId,
    level_up_log: Rc<RefCell<Vec<(i32, i32, i32, u8)>>>,
    get_exp_level_calls: Rc<RefCell<Vec<ObjRef>>>,
}

fn fx_in(mode: ParityMode) -> Fx {
    let attrs = AttributeSystem::standard().unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(attrs), mode);
    vm.add_service(crate::hit::CombatState::default()).unwrap();

    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let cls_prop = PropKind::Class { meta: object };
    let actor_p = vec![decl(&mut vm, "bDeleteMe", PropKind::Bool)];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_p).unwrap();
    // On DefStore::new_empty(), implements_read_only uses is_child_of; balanced classes inherit from this interface
    // here, while the dedicated `balanced_actor_interface_table_exercises_implements_read_only_and_get_exp_level` test
    // exercises real UClass interface tables via ScriptToy.
    let balanced_iface = vm.space.classes.define("Engine.IBalancedActor", Some(actor), vec![]).unwrap();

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
        decl(&mut vm, "MinValue", PropKind::FloatAttribute),
        decl(&mut vm, "MaxValue", PropKind::FloatAttribute),
        decl(&mut vm, "LastCurrentValue", PropKind::Float),
        decl(&mut vm, "LastMinValue", PropKind::Float),
        decl(&mut vm, "LastMaxValue", PropKind::Float),
        decl(&mut vm, "bCreatedAndNotModified", PropKind::Bool),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "LastModifiedTime", PropKind::Float),
    ];
    let pool_cls = vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let exp_pool_props = vec![
        decl(&mut vm, "ExpAllPointsScale", PropKind::FloatAttribute),
        decl(&mut vm, "ExpCombatPointsScale", PropKind::FloatAttribute),
        decl(&mut vm, "ExpMissionPointsScale", PropKind::FloatAttribute),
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
    let bm_cls = vm.space.classes.define("WillowGame.BalanceModifierDefinition", Some(object), bm_props).unwrap();
    let bm_obj = PropKind::Object { class: bm_cls };

    // GlobalsDefinition + WillowGlobals.
    let gdef_props = vec![
        decl(&mut vm, "BaseEnemyExperienceFormula", PropKind::Struct(init_data)),
        decl(&mut vm, "VehicleVSCharacterExpModifier", PropKind::Struct(init_data)),
        decl(&mut vm, "DamageTypeExpModifiers", PropKind::Array(Box::new(PropKind::Struct(dt_mod_st)))),
        decl(&mut vm, "ExpAwardWeights", PropKind::Array(Box::new(PropKind::Struct(weight_st)))),
        decl(&mut vm, "ExpScaleByLevelDifference", PropKind::Array(Box::new(PropKind::Struct(level_diff_st)))),
        decl(&mut vm, "ExpPointsRequiredForLevel", PropKind::Struct(init_data)),
    ];
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), gdef_props).unwrap();
    let wg_props = vec![
        decl(&mut vm, "TheGlobalsDefinition", o.clone()),
        decl(&mut vm, "PlayThroughBasedBalanceModifiers", PropKind::Array(Box::new(bm_obj))),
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
    // PRI variant without LevelUpCount (LOW-6 refusal test).
    let wpri_no_count_props = vec![
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "ExpPointsNextLevelAt", PropKind::Int),
    ];
    let wpri_no_count = vm
        .space
        .classes
        .define("Test.NoCountPriBase", Some(pri_base), wpri_no_count_props)
        .unwrap();
    let _ = wpri_no_count;

    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "DrivenVehicle", o.clone()),
        decl(&mut vm, "GameStage", PropKind::Int),
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "SecondWindReason", byte.clone()),
    ];
    let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(balanced_iface), pawn_props).unwrap();
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn_cls), vec![]).unwrap();
    let ai_pawn_cls = vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), vec![]).unwrap();
    let veh_cls = vm.space.classes.define("Engine.Vehicle", Some(pawn_cls), vec![]).unwrap();
    let seat_p = vec![decl(&mut vm, "SeatPawn", o.clone())];
    let seat_st = vm.space.classes.define_struct("WillowGame.VehicleSeatInstance", None, seat_p).unwrap();
    let wveh_props = vec![decl(&mut vm, "Seats", PropKind::Array(Box::new(PropKind::Struct(seat_st))))];
    vm.space.classes.define("WillowGame.WillowVehicle", Some(veh_cls), wveh_props).unwrap();

    let ctrl_props = vec![
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
    ];
    let ctrl_cls = vm.space.classes.define("Engine.Controller", Some(balanced_iface), ctrl_props).unwrap();
    let pc_p = vec![decl(&mut vm, "Player", o.clone())];
    let pc_cls = vm.space.classes.define("Engine.PlayerController", Some(ctrl_cls), pc_p).unwrap();
    let wpc_props = vec![
        decl(&mut vm, "ExpScaleForCriticalHitKills", PropKind::Float),
        decl(&mut vm, "ExpPool", PropKind::Struct(pool_ref)),
        decl(&mut vm, "ExpPointsLoadedFromSavedGame", PropKind::Int),
        decl(&mut vm, "PlayerClass", o.clone()),
        decl(&mut vm, "MyWillowPawn", o.clone()),
        decl(&mut vm, "bSuppressCoopLevelUpDing", PropKind::Bool),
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

    // Declare natives on the VM with exact reconciled WillowGame.upk signatures.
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
    // Reconciled ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType).
    let d_earn = FunctionDecl::native(ObjectPath::parse(EXP_EARN).unwrap(), "WillowPlayerController.ExpEarn")
        .with_owner(wpc_cls)
        .with_params(vec![
            decl(&mut vm, "Exp", PropKind::Int),
            decl(&mut vm, "Source", byte.clone()),
            opt_decl(&mut vm, "ExpType", byte.clone()),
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

    // IBalancedActor.GetExpLevel() bindings for WPC and WillowAIPawn (MED-3).
    let get_exp_level_calls: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let calls_ai = get_exp_level_calls.clone();
    let d_ai_exp = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowAIPawn.GetExpLevel").unwrap(),
        "WillowAIPawn.GetExpLevel",
    )
    .with_owner(ai_pawn_cls)
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Int));
    let fn_ai_exp = vm.declare_function(d_ai_exp).unwrap();
    vm.declare_method(ai_pawn_cls, "GetExpLevel", None, fn_ai_exp).unwrap();
    vm.register_native_for(
        fn_ai_exp,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let this = c.this.unwrap();
            calls_ai.borrow_mut().push(this);
            Ok(Value::Int(scalar_int(c.vm, this, "ExpLevel", "WillowAIPawn.GetExpLevel")?))
        }),
    )
    .unwrap();
    let calls_wpc = get_exp_level_calls.clone();
    let d_wpc_exp = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowPlayerController.GetExpLevel").unwrap(),
        "WillowPlayerController.GetExpLevel",
    )
    .with_owner(wpc_cls)
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Int));
    let fn_wpc_exp = vm.declare_function(d_wpc_exp).unwrap();
    vm.declare_method(wpc_cls, "GetExpLevel", None, fn_wpc_exp).unwrap();
    vm.register_native_for(
        fn_wpc_exp,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let this = c.this.unwrap();
            calls_wpc.borrow_mut().push(this);
            let pri = scalar_object_opt(c.vm, this, "PlayerReplicationInfo", "WPC.GetExpLevel")?.unwrap();
            Ok(Value::Int(scalar_int(c.vm, pri, "ExpLevel", "WPC.GetExpLevel")?))
        }),
    )
    .unwrap();

    // True native presentation stand-in declarations (LOW-9).
    let fn_record_pts = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(RECORD_POINTS_EARNED).unwrap(),
                "WillowLeviathanService.RecordPointsEarnedEventForPlayer",
            )
            .with_owner(leviathan_cls),
        )
        .unwrap();
    let fn_record_lvl = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(RECORD_PLAYER_LEVEL_EVENT).unwrap(),
                "WillowLeviathanService.RecordPlayerCharacterGainedLevelEventForPlayer",
            )
            .with_owner(leviathan_cls),
        )
        .unwrap();
    let fn_lcd = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(UPDATE_LCD_EXP).unwrap(), "WillowPlayerController.UpdateLcdExp")
                .with_owner(wpc_cls),
        )
        .unwrap();

    // Synthetic ExpLevelUp hook modeling WillowPlayerController.ExpLevelUp + OnExpLevelChange (§2.4 step 6).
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

    let weights = vec![
        Value::structure(weight_st, vec![Value::Float(0.0), Value::Float(1.0)]),
        Value::structure(weight_st, vec![Value::Float(0.25), Value::Float(0.5)]),
    ];
    set_obj(&mut vm, gdef, "ExpAwardWeights", Value::array(weights));
    let diffs = vec![
        Value::structure(level_diff_st, vec![Value::Float(1.5), Value::Float(0.8)]),
        Value::structure(level_diff_st, vec![Value::Float(2.0), Value::Float(0.5)]),
    ];
    set_obj(&mut vm, gdef, "ExpScaleByLevelDifference", Value::array(diffs));

    let mut actors_svc = ow_world::actors::Actors::new(actor);
    actors_svc.place_world_info(world).unwrap();
    let actors = vm.add_service(actors_svc).unwrap();
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(wg);
    with_state(&vm, |s| {
        s.world = Some(world);
        s.globals = Some(gdef);
    })
    .unwrap();

    Fx {
        vm,
        actors,
        pool_ref,
        dt_mod_st,
        seat_st,
        bm_entry_st,
        init_data,
        var_st,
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
        fn_record_lvl,
        fn_lcd,
        level_up_log,
        get_exp_level_calls,
    }
}

fn fx() -> Fx {
    let mut x = fx_in(ParityMode::Off);
    register(&mut x.vm).unwrap();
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
    /// Creates a local player `(wpc, pri, pawn, exp_pool)` at `level`, slotted into `pool_mgr` at `slot`.
    fn player(&mut self, level: i32, slot: u8) -> (ObjRef, ObjRef, ObjRef, ObjRef) {
        let (wpc, pri, pawn, pool) = self.remote_player(level, slot);
        self.actors.borrow_mut().add_local_player(wpc).unwrap();
        (wpc, pri, pawn, pool)
    }
    /// Creates a remote (non-local) player `(wpc, pri, pawn, exp_pool)` at `level`, slotted into `pool_mgr` at `slot`.
    fn remote_player(&mut self, level: i32, slot: u8) -> (ObjRef, ObjRef, ObjRef, ObjRef) {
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
        self.set(pool, "MinValue", Value::Float(0.0));
        self.set(pool, "MaxValue", Value::Float(42.0));
        self.set(pool, "LastCurrentValue", Value::Float(0.0));
        self.set(pool, "LastMinValue", Value::Float(-1.0));
        self.set(pool, "LastMaxValue", Value::Float(-1.0));
        self.set(pool, "bCreatedAndNotModified", Value::Bool(true));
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
        self.set(wpc, "bSuppressCoopLevelUpDing", Value::Bool(false));
        (wpc, pri, pawn, pool)
    }
    fn enemy(&mut self, level: i32) -> ObjRef {
        let e = self.make("WillowGame.WillowAIPawn");
        // Set GameStage deliberately different from ExpLevel to prove GetExpLevel() (not GameStage) is used!
        self.set(e, "GameStage", Value::Int(99));
        self.set(e, "ExpLevel", Value::Int(level));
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

    // 1. Plain kill: base 100.0; MED-3: CalculateExperiencePointsForKill must NOT call GetExpLevel().
    assert_eq!(x.calc(Some(wpc), Some(enemy), false, None, None).unwrap(), 100.0);
    assert!(x.get_exp_level_calls.borrow().is_empty(), "CalculateExperiencePointsForKill must not call GetExpLevel");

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
    let xp_both = x.calc(Some(wpc), Some(enemy), true, Some(x.dmg_src_sniper), Some(dt_fire)).unwrap();
    assert_eq!(xp_both, 375.0);
    assert_eq!(x.calc(Some(wpc), Some(enemy), false, Some(x.dmg_src_melee), Some(dt_shock)).unwrap(), 100.0);

    // 4. Unoccupied WillowVehicle returns 0.0 immediately (skipping crit & DamageTypeExpModifiers).
    let veh = x.make("WillowGame.WillowVehicle");
    let seat_pawn = x.make("Engine.Pawn");
    let seat_val = Value::structure(x.seat_st, vec![Value::Object(Some(seat_pawn))]);
    x.set(veh, "Seats", Value::array(vec![seat_val]));
    assert_eq!(x.calc(Some(wpc), Some(veh), true, Some(x.dmg_src_sniper), Some(dt_fire)).unwrap(), 0.0);

    // 5. Occupied WillowVehicle keeps vehicle mult 1.0 and runs step 4 (375.0).
    let driver_ctrl = x.make("Engine.Controller");
    x.set(seat_pawn, "Controller", Value::Object(Some(driver_ctrl)));
    assert_eq!(x.calc(Some(wpc), Some(veh), true, Some(x.dmg_src_sniper), Some(dt_fire)).unwrap(), 375.0);

    // 6a. Ordinary pawn with only DrivenVehicle set does NOT count as in-vehicle (`bCheckBase = false`, §2.2 & §4.3):
    //     crit kill stays 100 * 1.25 = 125.0 (NOT 50.0!), and an ordinary victim pawn with DrivenVehicle set does NOT
    //     trigger the unoccupied-vehicle 0.0 short-circuit.
    x.set(pawn, "DrivenVehicle", Value::Object(Some(veh)));
    assert_eq!(x.calc(Some(wpc), Some(enemy), true, None, None).unwrap(), 125.0);
    let unoccupied_veh = x.make("WillowGame.WillowVehicle");
    x.set(enemy, "DrivenVehicle", Value::Object(Some(unoccupied_veh)));
    assert_eq!(x.calc(Some(wpc), Some(enemy), true, None, None).unwrap(), 125.0);
    x.set(enemy, "DrivenVehicle", Value::Object(None));

    // 6b. Actual Engine.Vehicle / WillowVehicle as KillerWPC.Pawn killing an on-foot enemy applies
    //     VehicleVSCharacterExpModifier (0.4): 100 * 0.4 * 1.25 = 50.0.
    x.set(wpc, "Pawn", Value::Object(Some(veh)));
    assert_eq!(x.calc(Some(wpc), Some(enemy), true, None, None).unwrap(), 50.0);
}

#[test]
fn award_combat_xp_covers_level_diff_party_weights_playthrough_and_truncation() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc_k, _pri_k, _pk, pool_k) = x.player(5, 0);
    let (wpc_low, _pri_l, _pl, pool_low) = x.player(3, 1);
    let (wpc_high, _pri_h, _ph, pool_high) = x.player(7, 2);
    let pri_k = x.get(wpc_k, "PlayerReplicationInfo");
    let pri_l = x.get(wpc_low, "PlayerReplicationInfo");
    let pri_h = x.get(wpc_high, "PlayerReplicationInfo");
    x.set(x.gri, "PRIArray", Value::array(vec![pri_k, pri_l, pri_h]));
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
    // MED-3: GetExpLevel() was called on enemy and all three players (ignoring enemy's GameStage=99).
    assert_eq!(x.get_exp_level_calls.borrow().as_slice(), &[enemy, wpc_k, wpc_low, wpc_high]);

    // UVHM (pt = 2) backward scan of BalanceModifiers by MinEffectiveLevel (populated at PlaythroughToBalance - 1).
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
    x.set(x.game, "EffectiveNumPlayers", Value::Int(0));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(2));
    x.set(pool_k, "CurrentValue", Value::Float(0.0));
    x.vm.call(x.fn_award, None, vec![Value::Float(10.4), Value::Object(Some(wpc_k)), Value::Object(Some(enemy))]).unwrap();
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(20.0));

    // Over-50 attenuation in PT1 (pt = 1, player_level = 50 -> 0.25 from PlayThroughBasedBalanceModifiers[2]).
    let pri_k_obj = match x.get(wpc_k, "PlayerReplicationInfo") { Value::Object(Some(o)) => o, _ => panic!() };
    x.set(pri_k_obj, "ExpLevel", Value::Int(50));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(1));
    x.set(pool_k, "CurrentValue", Value::Float(0.0));
    let enemy50 = x.enemy(50);
    x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc_k)), Value::Object(Some(enemy50))]).unwrap();
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(25.0));

    // Non-balanced KilledActor (plain Engine.Actor): skips level-difference scaling AND Leviathan telemetry.
    let plain_actor = x.make("Engine.Actor");
    x.set(pri_k_obj, "ExpLevel", Value::Int(5));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(0));
    x.set(pool_k, "CurrentValue", Value::Float(0.0));
    let log_before = x.vm.log.len();
    x.vm.call(x.fn_award, None, vec![Value::Float(17.9), Value::Object(Some(wpc_k)), Value::Object(Some(plain_actor))]).unwrap();
    assert_eq!(x.get(pool_k, "CurrentValue"), Value::Float(17.0));
    let lev_lines = x.vm.log[log_before..].iter().filter(|l| l.as_str() == HEADLESS_LEVIATHAN_XP_LINE).count();
    assert_eq!(lev_lines, 1);
}

/// HIGH-1: Playthrough multiplier refuses negative `CurrentPlaythrough` and refuses typed `NotRead` (never silently
/// `1.0`!) whenever `pt >= 2` or `player_level >= 50` and `WillowGlobals`, `PlayThroughBasedBalanceModifiers`, the
/// target slot, `BalanceModifiers`, or `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs` is missing.
#[test]
fn high1_playthrough_multiplier_refuses_negative_and_missing_balance_modifiers() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc, pri, _pawn, pool) = x.player(5, 0);
    let enemy = x.enemy(5);
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri))]));

    // 1. Negative CurrentPlaythrough -> VmError::Script, zero writes.
    x.set(x.gri, "CurrentPlaythrough", Value::Int(-1));
    let before = x.marks();
    let e = x
        .vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))])
        .unwrap_err();
    assert!(matches!(e, VmError::Script { .. }) && e.to_string().contains("negative"), "{e}");
    assert_eq!(x.marks(), before);

    // 2. pt = 2 with unpopulated PlayThroughBasedBalanceModifiers (empty array) -> NotRead, zero writes.
    x.set(x.gri, "CurrentPlaythrough", Value::Int(2));
    let before = x.marks();
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(x.marks(), before);

    // 3. pt = 2 with slot 2 == None -> NotRead.
    x.set(x.gri, "CurrentPlaythrough", Value::Int(2));
    x.set(
        x.wg,
        "PlayThroughBasedBalanceModifiers",
        Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(None)]),
    );
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // 4. pt = 1 with player_level = 50 and slot 2 out of bounds -> NotRead.
    x.set(x.gri, "CurrentPlaythrough", Value::Int(1));
    x.set(pri, "ExpLevel", Value::Int(50));
    x.set(x.wg, "PlayThroughBasedBalanceModifiers", Value::array(vec![Value::Object(None)]));
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // 5. Minimal VM: WillowGlobals declaring no PlayThroughBasedBalanceModifiers and BalanceModifierDefinition
    //    declaring no BalanceModifiers / ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs -> NotRead.
    let mut vm_min = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_c = vm_min.space.classes.define("Core.Object", None, vec![]).unwrap();
    let wg_no_mods_c = vm_min.space.classes.define("WillowGame.WillowGlobals", Some(obj_c), vec![]).unwrap();
    let wg_no_mods = vm_min.space.alloc(wg_no_mods_c, "WG", None, Origin::Runtime).unwrap();
    assert!(matches!(
        combat_playthrough_multiplier_off(&vm_min, Some(wg_no_mods), 2, 5, WHAT_AWARD),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    let mut vm_min_bm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_c2 = vm_min_bm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let bm_empty_c = vm_min_bm
        .space
        .classes
        .define("WillowGame.BalanceModifierDefinition", Some(obj_c2), vec![])
        .unwrap();
    let wg_c2_p = vec![decl(
        &mut vm_min_bm,
        "PlayThroughBasedBalanceModifiers",
        PropKind::Array(Box::new(PropKind::Object { class: bm_empty_c })),
    )];
    let wg_c2 = vm_min_bm
        .space
        .classes
        .define("WillowGame.WillowGlobals", Some(obj_c2), wg_c2_p)
        .unwrap();
    let bm_empty = vm_min_bm.space.alloc(bm_empty_c, "BM", None, Origin::Runtime).unwrap();
    let wg2 = vm_min_bm.space.alloc(wg_c2, "WG", None, Origin::Runtime).unwrap();
    let p_mods = vm_min_bm.space.prop(wg_c2, "PlayThroughBasedBalanceModifiers").unwrap();
    vm_min_bm
        .space
        .write(
            wg2,
            PropAddr::scalar(p_mods),
            Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(bm_empty))]),
        )
        .unwrap();
    assert!(matches!(
        combat_playthrough_multiplier_off(&vm_min_bm, Some(wg2), 2, 5, WHAT_AWARD),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        combat_playthrough_multiplier_off(&vm_min_bm, Some(wg2), 0, 50, WHAT_AWARD),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(0.0));
}

#[test]
fn exp_earn_and_apply_exp_handle_clamping_scales_snapshot_tail_and_multi_level_up() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc, pri, pawn, pool) = x.player(1, 0);

    // GetMaxExpLevel = 50 (LOW-10); curve: f(n) = 100 * n^2, f(1) = 100 -> req(1)=0, req(2)=300, req(3)=800, req(4)=1500.
    assert_eq!(x.vm.call(x.fn_max, Some(wpc), vec![]).unwrap().ret, Value::Int(50));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(1)]).unwrap().ret, Value::Int(0));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(2)]).unwrap().ret, Value::Int(300));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(3)]).unwrap().ret, Value::Int(800));
    assert_eq!(x.vm.call(x.fn_req, Some(wpc), vec![Value::Int(4)]).unwrap().ret, Value::Int(1500));

    // Reconciled ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType):
    // Omitted ExpType defaults to EXPERIENCE_GENERIC (0) -> type_scale = 1.0 (even when Mission scale is 0.5).
    x.set(pool, "ExpMissionPointsScale", Value::Float(0.5));
    x.set(pool, "ExpAllPointsScale", Value::Float(2.0));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(50), Value::Byte(2)]).unwrap();
    // 50 * 1.0 * 2.0 = 100.0 (NOT 50 * 0.5 * 2.0!).
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(100.0));

    // Explicit ExpType = EXPERIENCE_MISSION (2) uses ExpMissionPointsScale (0.5): +100 * 0.5 * 2.0 = +100 -> 200.0.
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(100), Value::Byte(2), Value::Byte(EXPERIENCE_MISSION)]).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(200.0));

    // Combat XP (Source=1, ExpType=1 -> ExpCombatPointsScale 1.5): +300 * 1.5 * 2.0 = +900 -> 1100.0 -> crosses 2 and 3!
    x.set(pool, "ExpCombatPointsScale", Value::Float(1.5));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(300), Value::Byte(EES_XP_COMBAT), Value::Byte(EXPERIENCE_COMBAT)]).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(1100.0));
    assert_eq!(x.vm.call(x.fn_pts, Some(wpc), vec![]).unwrap().ret, Value::Int(1100));

    // Finding 1 (Sol r1): Unsuppressed multi-level ApplyExpPointsToExpLevel(false) runs 1 -> 2 -> 3, increments
    // LevelUpCount ONCE, and stops immediately with typed NotRead (prefixed `"stopped after partial writes: "`) at
    // the unread post-LevelUpCount HUD/replication notification helper (excluded from hub ruling 2026-12-04-26),
    // leaving MaxValue and the pool snapshot fields untouched!
    match x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "post-LevelUpCount NotRead must carry partial-write prefix: {n}"
            );
            assert!(n.what.contains(POST_LEVEL_UP_NOTIFICATION), "{n}");
        }
        other => panic!("expected NotRead after LevelUpCount increment, got {other:?}"),
    }
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(3));
    assert_eq!(x.get(pri, "GeneralSkillPoints"), Value::Int(2));
    assert_eq!(x.get(pri, "SpecialistSkillPoints"), Value::Int(2));
    assert_eq!(x.get(pri, "ExpPointsNextLevelAt"), Value::Int(1500));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(1));
    assert_eq!(x.get(pool, "MaxValue"), Value::Float(42.0), "MaxValue must NOT be written");
    assert_eq!(x.get(pool, "bCreatedAndNotModified"), Value::Bool(true), "snapshot tail must NOT run after NotRead");
    assert_eq!(x.get(pool, "LastCurrentValue"), Value::Float(0.0), "snapshot tail must NOT run after NotRead");
    assert_eq!(x.get(pool, "LastMinValue"), Value::Float(-1.0), "snapshot tail must NOT run after NotRead");
    assert_eq!(x.get(pool, "LastMaxValue"), Value::Float(-1.0), "snapshot tail must NOT run after NotRead");
    assert_eq!(x.get(pawn, "SecondWindReason"), Value::Byte(2));
    assert_eq!(x.get(pawn, "GameStage"), Value::Int(3));
    assert_eq!(*x.level_up_log.borrow(), vec![(2, 1, 800, 2), (3, 2, 1500, 2)]);

    // MED-4 + LOW-6: When bSuppressCoopLevelUpDing is true, did_level_up stays false (LevelUpCount unchanged),
    // AND the pool snapshot tail STILL runs!
    x.set(wpc, "bSuppressCoopLevelUpDing", Value::Bool(true));
    x.set(pool, "bCreatedAndNotModified", Value::Bool(true));
    x.set(pool, "LastCurrentValue", Value::Float(1100.0));
    x.set(pool, "MinValue", Value::Float(5.0));
    x.set(pool, "MaxValue", Value::Float(77.0));
    x.set(pool, "CurrentValue", Value::Float(1600.0));
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(4));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(1), "bSuppressCoopLevelUpDing suppressed LevelUpCount");
    assert_eq!(x.get(wpc, "bSuppressCoopLevelUpDing"), Value::Bool(false), "all-suppressed loop clears suppress flag");
    assert_eq!(x.get(pool, "MaxValue"), Value::Float(77.0), "MaxValue untouched");
    assert_eq!(x.get(pool, "bCreatedAndNotModified"), Value::Bool(false), "tail ran even with did_level_up == false");
    assert_eq!(x.get(pool, "LastCurrentValue"), Value::Float(1600.0));
    assert_eq!(x.get(pool, "LastMinValue"), Value::Float(5.0));
    assert_eq!(x.get(pool, "LastMaxValue"), Value::Float(77.0));

    // Else branch (CurrentValue < ExpPointsNextLevelAt): clears bSuppressCoopLevelUpDing = false, keeps
    // bCreatedAndNotModified == true when |CurrentValue - LastCurrentValue| <= 0.0001.
    x.set(wpc, "bSuppressCoopLevelUpDing", Value::Bool(true));
    x.set(pool, "bCreatedAndNotModified", Value::Bool(true));
    x.set(pool, "CurrentValue", Value::Float(1600.00005));
    x.set(pool, "LastCurrentValue", Value::Float(1600.0));
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(wpc, "bSuppressCoopLevelUpDing"), Value::Bool(false));
    assert_eq!(x.get(pool, "bCreatedAndNotModified"), Value::Bool(true), "delta <= 0.0001 keeps bCreatedAndNotModified");

    // Cap clamping: huge ExpEarn clamps CurrentValue at req(50) = 249900; unsuppressed ApplyExpPointsToExpLevel stops
    // at level 50, increments LevelUpCount once (1 -> 2), and stops with NotRead at the unread notification helper.
    let cap = get_exp_points_required_for_level_off(&mut x.vm, wpc, 50).unwrap();
    assert_eq!(cap, 249_900);
    x.set(pool, "ExpAllPointsScale", Value::Float(1.0));
    x.set(pool, "ExpCombatPointsScale", Value::Float(1.0));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(1_000_000), Value::Byte(0), Value::Byte(EXPERIENCE_GENERIC)]).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(cap as f32));
    assert!(matches!(
        x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]),
        Err(VmError::NotYet(n))
            if n.missing == Missing::NotRead
                && n.what.starts_with("stopped after partial writes: ")
                && n.what.contains(POST_LEVEL_UP_NOTIFICATION)
    ));
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(50));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(2));
    assert_eq!(x.get(pool, "LastCurrentValue"), Value::Float(1600.00005), "snapshot tail untouched after NotRead");

    // ExpPointsNextLevelAt < 1 stops loop immediately without calling ExpLevelUp, clears bSuppressCoopLevelUpDing,
    // and still runs snapshot tail.
    x.set(wpc, "bSuppressCoopLevelUpDing", Value::Bool(true));
    x.set(pri, "ExpLevel", Value::Int(4));
    x.set(pri, "ExpPointsNextLevelAt", Value::Int(0));
    x.set(pool, "LastMaxValue", Value::Float(-9.0));
    let log_count = x.level_up_log.borrow().len();
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.level_up_log.borrow().len(), log_count);
    assert_eq!(x.get(wpc, "bSuppressCoopLevelUpDing"), Value::Bool(false));
    assert_eq!(x.get(pool, "LastMaxValue"), Value::Float(77.0));

    // Class ancestry checks precede residency: slotless non-ExperienceResourcePool receiver returns Script error,
    // and slotless non-WPC pool owner in ApplyExpPointsToExpLevel returns Ok(()) cleanly.
    let wrong_pool = x.make("Engine.Actor");
    x.vm.space.heap.get_mut(wrong_pool).unwrap().slots.clear();
    assert!(matches!(
        apply_exp_points_to_exp_level_off(&mut x.vm, wrong_pool, false),
        Err(VmError::Script { .. })
    ));
    let non_wpc_owner = x.make("WillowGame.WillowAIPawn");
    x.vm.space.heap.get_mut(non_wpc_owner).unwrap().slots.clear();
    x.set(pool, "Owner", Value::Object(Some(non_wpc_owner)));
    apply_exp_points_to_exp_level_off(&mut x.vm, pool, false).unwrap();
    x.set(pool, "Owner", Value::Object(Some(wpc)));

    // ExpPointsLoadedFromSavedGame > cap is returned by GetExpPoints.
    x.set(wpc, "ExpPointsLoadedFromSavedGame", Value::Int(cap + 500));
    assert_eq!(x.vm.call(x.fn_pts, Some(wpc), vec![]).unwrap().ret, Value::Int(cap + 500));

    // LOW-9: Only true native presentation stand-ins are bound and log their labelled UNVERIFIED harness lines.
    let log_start = x.vm.log.len();
    for f in [x.fn_record_pts, x.fn_record_lvl, x.fn_lcd] {
        x.vm.call(f, Some(wpc), vec![]).unwrap();
    }
    assert_eq!(
        &x.vm.log[log_start..],
        &[
            HEADLESS_LEVIATHAN_XP_LINE,
            HEADLESS_LEVIATHAN_LEVEL_LINE,
            HEADLESS_LCD_EXP_LINE,
        ]
    );
}

/// MED-3: Interface-backed ScriptToy fixture exercising real `Vm::implements_read_only` + `IBalancedActor.GetExpLevel()`:
/// - cold/unresolved interface table -> `NotRead` with zero writes;
/// - resolved implementer -> calls `GetExpLevel()`;
/// - non-implementer -> returns `Ok(None)` (skips level-diff scaling);
/// - implementer missing `GetExpLevel` -> `NotRead`.
#[test]
fn med3_balanced_actor_interface_table_exercises_implements_read_only_and_get_exp_level() {
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "ow-combat-xp-iface-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let mut eng = ScriptToy::with_imports(&["Class", "Function", "IntProperty"]);
    let obj = real_class(&mut eng, "Object", 0, 1, 2, &[]);
    let actor = real_class(&mut eng, "Actor", obj, obj, 2, &[]);
    let iface = real_class(&mut eng, "IBalancedActor", obj, obj, INTERFACE_FLAG, &[]);
    let balanced_pawn = real_class(&mut eng, "ToyBalancedPawn", actor, obj, 2, &[iface]);
    let spec = FunctionSpec::new(NATIVE_FN_FLAGS, "GetExpLevel");
    eng.function(balanced_pawn, "GetExpLevel", &[], Some(("Int", 0)), &[], &spec, |_| None);
    let broken_balanced = real_class(&mut eng, "ToyNoMethodBalanced", actor, obj, 2, &[iface]);
    let _ = broken_balanced;
    let plain = real_class(&mut eng, "ToyPlainActor", actor, obj, 2, &[]);
    let _ = plain;
    let bytes = eng.build();

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    vm.defs.code_mut().1.load(&PackageName::parse("Engine").unwrap()).unwrap();

    let bp_cls = vm.find_class("Engine.ToyBalancedPawn").unwrap();
    let broken_cls = vm.find_class("Engine.ToyNoMethodBalanced").unwrap();
    let plain_cls = vm.find_class("Engine.ToyPlainActor").unwrap();
    let _ = vm.find_class("Engine.IBalancedActor").unwrap();

    let bp = vm.space.alloc(bp_cls, "BP", None, Origin::Runtime).unwrap();
    let broken = vm.space.alloc(broken_cls, "Broken", None, Origin::Runtime).unwrap();
    let plain_obj = vm.space.alloc(plain_cls, "Plain", None, Origin::Runtime).unwrap();

    // 1. Unresolved interface table on ToyBalancedPawn -> NotRead with zero writes/loads.
    let before = (vm.space.heap.committed_writes(), vm.defs.load_transitions(), vm.class_code_loads());
    assert!(matches!(
        preflight_balanced_exp_level_off(&vm, bp, WHAT_AWARD),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("interface table is not resolved")
    ));
    assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions(), vm.class_code_loads()), before);

    // 2. Resolve interface tables and load class code; bind GetExpLevel returning 14.
    vm.resolve_interface_tables(bp_cls);
    vm.resolve_interface_tables(broken_cls);
    vm.resolve_interface_tables(plain_cls);
    let f = vm.find_method(bp_cls, "GetExpLevel", None).unwrap().unwrap();
    vm.register_native_for(f, Rc::new(|_| Ok(Value::Int(14)))).unwrap();
    // Ensure broken_cls code is loaded too so find_loaded_method sees Some(None).
    let _ = vm.find_method(broken_cls, "GetExpLevel", None).unwrap();

    // 3. Resolved implementer -> preflight returns Some(f) and call returns 14.
    let got_f = preflight_balanced_exp_level_off(&vm, bp, WHAT_AWARD).unwrap().expect("implements IBalancedActor");
    assert_eq!(call_balanced_exp_level_off(&mut vm, bp, got_f, WHAT_AWARD).unwrap(), 14);

    // 4. Plain non-implementer -> Ok(None).
    assert_eq!(preflight_balanced_exp_level_off(&vm, plain_obj, WHAT_AWARD).unwrap(), None);

    // 5. Implementer missing GetExpLevel -> NotRead (never falls back to GameStage/ExpLevel property).
    assert!(matches!(
        preflight_balanced_exp_level_off(&vm, broken, WHAT_AWARD),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("has no GetExpLevel")
    ));

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// LOW-7 & LOW-8 & general preflight:
/// - Disabled headless presentation in ExpEarn refuses BEFORE writing global slot 0 or the heap (LOW-7).
/// - 2-player party where player 2 fails preflight (e.g., level 50 with missing PlayThroughBasedBalanceModifiers or
///   cold ExpPool) leaves player 1 with ZERO writes (LOW-8).
/// - Cold handles, fixed-array scalars, non-finite floats, and missing LevelUpCount (LOW-6) refuse with zero writes.
#[test]
fn preflight_rejects_disabled_presentation_partial_party_unloaded_and_malformed_with_zero_writes() {
    let mut x = fx();
    let (wpc1, pri1, _pawn1, pool1) = x.player(1, 0);
    let (_wpc2, pri2, _pawn2, pool2) = x.player(50, 1);
    let enemy = x.enemy(1);
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri1)), Value::Object(Some(pri2))]));

    // LOW-7: Sentinel in global slot 0 must remain untouched when ExpEarn refuses for disabled presentation.
    {
        let cx = EvalCx::new(&mut x.vm);
        cx.world.global_slots().set(0, 777.0f32).unwrap();
    }
    let before = x.marks();
    match x.vm.call(x.fn_earn, Some(wpc1), vec![Value::Int(100), Value::Byte(1), Value::Byte(1)]) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead, got {other:?}"),
    }
    {
        let cx = EvalCx::new(&mut x.vm);
        assert_eq!(cx.world.global_slots().get(0), 777.0, "LOW-7: global slot 0 must not be written on refusal");
    }
    match x.vm.call(x.fn_record_pts, Some(wpc1), vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead, got {other:?}"),
    }
    match x.vm.call(x.fn_record_lvl, Some(wpc1), vec![]) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(x.marks(), before, "zero writes on disabled presentation refusals");
    assert_eq!(x.get(pool1, "CurrentValue"), Value::Float(0.0));

    // LOW-8: With presentation enabled, player 2 is level 50 in PT0 without PlayThroughBasedBalanceModifiers[2];
    // preflight must refuse BEFORE player 1 receives any XP!
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let before_party = x.marks();
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(50.0), Value::Object(Some(wpc1)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(x.marks(), before_party, "LOW-8: player 1 must get zero writes when player 2 fails preflight");
    assert_eq!(x.get(pool1, "CurrentValue"), Value::Float(0.0));
    assert_eq!(x.get(pool2, "CurrentValue"), Value::Float(0.0));

    // Unloaded cold handle -> NotRead, zero writes.
    let cold_enemy = x.lazy("WillowGame.WillowAIPawn");
    let before_cold = x.marks();
    assert!(matches!(
        x.calc(Some(wpc1), Some(cold_enemy), false, None, None),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(x.marks(), before_cold);

    // Fixed-array ExpScaleForCriticalHitKills & non-finite TotalExpPoints -> VmError::Script, zero writes.
    let bad_wpc = x.make("Test.ArrayCritWpc");
    let before_bad = x.marks();
    assert!(matches!(x.calc(Some(bad_wpc), Some(enemy), true, None, None), Err(VmError::Script { .. })));
    for bad_f in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches!(
            x.vm.call(x.fn_award, None, vec![Value::Float(bad_f), Value::Object(Some(wpc1)), Value::Object(Some(enemy))]),
            Err(VmError::Script { .. })
        ));
    }
    assert_eq!(x.marks(), before_bad);
    // LOW-6: Undeclared PRI.LevelUpCount is refused in preflight (never silently skipped), with zero writes.
    let mut vm_min = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    enable_headless_xp_presentation_no_op(&mut vm_min).unwrap();
    let obj_c = vm_min.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj_c };
    let pool_p = vec![
        decl(&mut vm_min, "CurrentValue", PropKind::Float),
        decl(&mut vm_min, "MinValue", PropKind::Float),
        decl(&mut vm_min, "MaxValue", PropKind::Float),
        decl(&mut vm_min, "LastCurrentValue", PropKind::Float),
        decl(&mut vm_min, "LastMinValue", PropKind::Float),
        decl(&mut vm_min, "LastMaxValue", PropKind::Float),
        decl(&mut vm_min, "bCreatedAndNotModified", PropKind::Bool),
        decl(&mut vm_min, "Definition", o.clone()),
        decl(&mut vm_min, "Owner", o.clone()),
    ];
    let pool_c = vm_min.space.classes.define("WillowGame.ExperienceResourcePool", Some(obj_c), pool_p).unwrap();
    let wpc_p = vec![
        decl(&mut vm_min, "PlayerReplicationInfo", o.clone()),
        decl(&mut vm_min, "PlayerClass", o.clone()),
        decl(&mut vm_min, "bSuppressCoopLevelUpDing", PropKind::Bool),
    ];
    let wpc_c = vm_min.space.classes.define("WillowGame.WillowPlayerController", Some(obj_c), wpc_p).unwrap();
    let pri_p = vec![
        decl(&mut vm_min, "ExpLevel", PropKind::Int),
        decl(&mut vm_min, "ExpPointsNextLevelAt", PropKind::Int),
    ];
    let pri_c = vm_min.space.classes.define("WillowGame.WillowPlayerReplicationInfo", Some(obj_c), pri_p).unwrap();
    let def_o = vm_min.space.alloc(obj_c, "Def", None, Origin::Runtime).unwrap();
    let pcls_o = vm_min.space.alloc(obj_c, "PCls", None, Origin::Runtime).unwrap();
    let wpc_o = vm_min.space.alloc(wpc_c, "Wpc", None, Origin::Runtime).unwrap();
    let pri_o = vm_min.space.alloc(pri_c, "Pri", None, Origin::Runtime).unwrap();
    let pool_o = vm_min.space.alloc(pool_c, "Pool", None, Origin::Runtime).unwrap();
    for (target, field_name, val) in [
        (wpc_o, "PlayerReplicationInfo", Value::Object(Some(pri_o))),
        (wpc_o, "PlayerClass", Value::Object(Some(pcls_o))),
        (pool_o, "Definition", Value::Object(Some(def_o))),
        (pool_o, "Owner", Value::Object(Some(wpc_o))),
        (pool_o, "CurrentValue", Value::Float(500.0)),
        (pri_o, "ExpLevel", Value::Int(1)),
        (pri_o, "ExpPointsNextLevelAt", Value::Int(300)),
    ] {
        let cls = vm_min.space.heap.get(target).unwrap().class;
        let prop = vm_min.space.prop(cls, field_name).unwrap();
        vm_min.space.write(target, PropAddr::scalar(prop), val).unwrap();
    }
    let writes_before = vm_min.space.heap.committed_writes();
    let err = apply_exp_points_to_exp_level_off(&mut vm_min, pool_o, false).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }) && err.to_string().contains("LevelUpCount"), "{err}");
    assert_eq!(vm_min.space.heap.committed_writes(), writes_before, "LOW-6: zero writes when LevelUpCount is undeclared");
}

#[test]
fn reference_mode_is_completely_unchanged() {
    let mut x = fx_in(ParityMode::Reference);
    assert!(!is_progression_registered(&x.vm));
    assert!(matches!(
        enable_headless_xp_presentation_no_op(&mut x.vm),
        Err(VmError::Registration { .. })
    ));
    // Pack's xp::register binds ONLY CalculateExperiencePointsForKill and AwardCombatExperienceToParty in Reference,
    // leaving all five Off-only progression natives and three Off-only presentation natives unbound.
    register(&mut x.vm).unwrap();
    assert!(!is_progression_registered(&x.vm));
    assert!(x.vm.is_bound(x.fn_calc));
    assert!(x.vm.is_bound(x.fn_award));
    for f in [x.fn_earn, x.fn_req, x.fn_max, x.fn_pts, x.fn_apply, x.fn_record_pts, x.fn_record_lvl, x.fn_lcd] {
        assert!(!x.vm.is_bound(f), "Reference xp::register must not bind Off-only natives");
    }
}

/// Cooked UPK layout regression:
/// - `Engine.ResourcePool` declares `AssociatedProvider` (not `Owner`) and `PoolIdleDelayStartTime` (not `LastModifiedTime`).
/// - `BalanceModifierDefinition.BalanceModification.MinEffectiveLevel` is a `ByteProperty`.
#[test]
fn cooked_upk_associated_provider_idle_time_and_byte_min_effective_level() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    enable_headless_xp_presentation_no_op(&mut vm).unwrap();
    let obj_c = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj_c };
    let pool_p = vec![
        decl(&mut vm, "CurrentValue", PropKind::Float),
        decl(&mut vm, "MinValue", PropKind::Float),
        decl(&mut vm, "MaxValue", PropKind::Float),
        decl(&mut vm, "LastCurrentValue", PropKind::Float),
        decl(&mut vm, "LastMinValue", PropKind::Float),
        decl(&mut vm, "LastMaxValue", PropKind::Float),
        decl(&mut vm, "bCreatedAndNotModified", PropKind::Bool),
        decl(&mut vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "AssociatedProvider", o.clone()),
    ];
    let pool_c = vm.space.classes.define("WillowGame.ExperienceResourcePool", Some(obj_c), pool_p).unwrap();
    let wpc_p = vec![
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
        decl(&mut vm, "PlayerClass", o.clone()),
        decl(&mut vm, "bSuppressCoopLevelUpDing", PropKind::Bool),
    ];
    let wpc_c = vm.space.classes.define("WillowGame.WillowPlayerController", Some(obj_c), wpc_p).unwrap();
    let pri_p = vec![
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "ExpPointsNextLevelAt", PropKind::Int),
        decl(&mut vm, "LevelUpCount", PropKind::Int),
    ];
    let pri_c = vm.space.classes.define("WillowGame.WillowPlayerReplicationInfo", Some(obj_c), pri_p).unwrap();
    let bm_p = vec![
        decl(&mut vm, "MinEffectiveLevel", PropKind::Byte { enum_: None }),
        decl(&mut vm, "XPGainedFromCombatMultiplier", PropKind::Float),
    ];
    let bm_struct = vm
        .space
        .classes
        .define_struct("WillowGame.BalanceModifierDefinition.BalanceModification", None, bm_p)
        .unwrap();
    let bm_def_p = vec![decl(
        &mut vm,
        "BalanceModifiers",
        PropKind::Array(Box::new(PropKind::Struct(bm_struct))),
    )];
    let bm_def_c = vm
        .space
        .classes
        .define("WillowGame.BalanceModifierDefinition", Some(obj_c), bm_def_p)
        .unwrap();
    let wg_p = vec![decl(
        &mut vm,
        "PlayThroughBasedBalanceModifiers",
        PropKind::Array(Box::new(PropKind::Object { class: bm_def_c })),
    )];
    let wg_c = vm.space.classes.define("WillowGame.WillowGlobals", Some(obj_c), wg_p).unwrap();

    // 1. Byte MinEffectiveLevel reads cleanly via shared ow-balance playthrough validator.
    let bm_val = Value::Struct(Rc::new(ow_object::value::StructValue {
        ty: bm_struct,
        fields: vec![Value::Byte(50), Value::Float(1.5)],
    }));
    let bm_o = vm.space.alloc(bm_def_c, "BM", None, Origin::Runtime).unwrap();
    let p_bm_mods = vm.space.prop(bm_def_c, "BalanceModifiers").unwrap();
    vm.space.write(bm_o, PropAddr::scalar(p_bm_mods), Value::array(vec![bm_val])).unwrap();
    let wg_o = vm.space.alloc(wg_c, "WG", None, Origin::Runtime).unwrap();
    let p_wg_mods = vm.space.prop(wg_c, "PlayThroughBasedBalanceModifiers").unwrap();
    vm.space
        .write(
            wg_o,
            PropAddr::scalar(p_wg_mods),
            Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(bm_o))]),
        )
        .unwrap();
    assert_eq!(combat_playthrough_multiplier_off(&vm, Some(wg_o), 2, 50, WHAT_AWARD).unwrap(), 1.5);
    assert_eq!(combat_playthrough_multiplier_off(&vm, Some(wg_o), 2, 49, WHAT_AWARD).unwrap(), 1.0);

    // 2. Pool with AssociatedProvider (and no Owner) resolves owner and passes preflight up to ExpLevelUp.
    let def_o = vm.space.alloc(obj_c, "Def", None, Origin::Runtime).unwrap();
    let pcls_o = vm.space.alloc(obj_c, "PCls", None, Origin::Runtime).unwrap();
    let wpc_o = vm.space.alloc(wpc_c, "Wpc", None, Origin::Runtime).unwrap();
    let pri_o = vm.space.alloc(pri_c, "Pri", None, Origin::Runtime).unwrap();
    let pool_o = vm.space.alloc(pool_c, "Pool", None, Origin::Runtime).unwrap();
    for (target, field_name, val) in [
        (wpc_o, "PlayerReplicationInfo", Value::Object(Some(pri_o))),
        (wpc_o, "PlayerClass", Value::Object(Some(pcls_o))),
        (pool_o, "Definition", Value::Object(Some(def_o))),
        (pool_o, "AssociatedProvider", Value::Object(Some(wpc_o))),
        (pool_o, "CurrentValue", Value::Float(250.0)),
        (pool_o, "bCreatedAndNotModified", Value::Bool(true)),
        (pri_o, "ExpLevel", Value::Int(1)),
        (pri_o, "ExpPointsNextLevelAt", Value::Int(300)),
    ] {
        let cls = vm.space.heap.get(target).unwrap().class;
        let prop = vm.space.prop(cls, field_name).unwrap();
        vm.space.write(target, PropAddr::scalar(prop), val).unwrap();
    }
    assert_eq!(pool_owner_off(&vm, pool_o, WHAT_APPLY).unwrap(), Some(wpc_o));
    // Below next_at: ApplyExpPointsToExpLevel still snapshots LastCurrentValue and clears bCreatedAndNotModified.
    apply_exp_points_to_exp_level_off(&mut vm, pool_o, false).unwrap();
    let p_last = vm.space.prop(pool_c, "LastCurrentValue").unwrap();
    let p_created = vm.space.prop(pool_c, "bCreatedAndNotModified").unwrap();
    assert_eq!(*vm.space.read(pool_o, PropAddr::scalar(p_last)).unwrap(), Value::Float(250.0));
    assert_eq!(*vm.space.read(pool_o, PropAddr::scalar(p_created)).unwrap(), Value::Bool(false));
}

#[test]
fn apply_exp_level_up_wraps_mid_loop_not_yet_with_after_partial_writes() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_c = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj_c };
    let wpc_p = vec![
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
        decl(&mut vm, "PlayerClass", o.clone()),
        decl(&mut vm, "bSuppressCoopLevelUpDing", PropKind::Bool),
    ];
    let wpc_c = vm.space.classes.define("WillowGame.WillowPlayerController", Some(obj_c), wpc_p).unwrap();
    let pri_p = vec![
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "ExpPointsNextLevelAt", PropKind::Int),
        decl(&mut vm, "LevelUpCount", PropKind::Int),
    ];
    let pri_c = vm.space.classes.define("WillowGame.WillowPlayerReplicationInfo", Some(obj_c), pri_p).unwrap();
    let pool_p = vec![
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "AssociatedProvider", o.clone()),
        decl(&mut vm, "CurrentValue", PropKind::Float),
        decl(&mut vm, "MinValue", PropKind::Float),
        decl(&mut vm, "MaxValue", PropKind::Float),
        decl(&mut vm, "LastCurrentValue", PropKind::Float),
        decl(&mut vm, "LastMinValue", PropKind::Float),
        decl(&mut vm, "LastMaxValue", PropKind::Float),
        decl(&mut vm, "bCreatedAndNotModified", PropKind::Bool),
    ];
    let pool_c = vm.space.classes.define("WillowGame.ExperienceResourcePool", Some(obj_c), pool_p).unwrap();
    // Register ExpLevelUp that advances level 1 -> 2 on call 1 (mutating heap), then refuses NotYet on call 2.
    let mut lvl_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowPlayerController.ExpLevelUp").unwrap(),
        "WillowPlayerController.ExpLevelUp(bool)",
    )
    .with_owner(wpc_c);
    let mut p_cheated = decl(&mut vm, "bCheated", PropKind::Bool);
    p_cheated.flags |= PropertyDecl::PARAM;
    lvl_decl.params = vec![p_cheated];
    let lvl_fn = vm.declare_function(lvl_decl).unwrap();
    vm.declare_method(wpc_c, "ExpLevelUp", None, lvl_fn).unwrap();
    let pri_o = vm.space.alloc(pri_c, "Pri", None, Origin::Runtime).unwrap();
    let calls = Rc::new(std::cell::Cell::new(0u32));
    let calls_cb = calls.clone();
    vm.register_native_for(
        lvl_fn,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let n = calls_cb.get();
            calls_cb.set(n + 1);
            if n == 0 {
                let p_lvl = c.vm.space.prop(pri_c, "ExpLevel").unwrap();
                let p_next = c.vm.space.prop(pri_c, "ExpPointsNextLevelAt").unwrap();
                c.vm.space.write(pri_o, PropAddr::scalar(p_lvl), Value::Int(2))?;
                c.vm.space.write(pri_o, PropAddr::scalar(p_next), Value::Int(400))?;
                Ok(Value::None)
            } else {
                Err(NotYet::not_read("second level-up synthetic stop", RECORD_OFF).into())
            }
        }),
    )
    .unwrap();
    enable_headless_xp_presentation_no_op(&mut vm).unwrap();

    let def_o = vm.space.alloc(obj_c, "Def", None, Origin::Runtime).unwrap();
    let pcls_o = vm.space.alloc(obj_c, "PCls", None, Origin::Runtime).unwrap();
    let wpc_o = vm.space.alloc(wpc_c, "Wpc", None, Origin::Runtime).unwrap();
    let pool_o = vm.space.alloc(pool_c, "Pool", None, Origin::Runtime).unwrap();
    for (target, field_name, val) in [
        (wpc_o, "PlayerReplicationInfo", Value::Object(Some(pri_o))),
        (wpc_o, "PlayerClass", Value::Object(Some(pcls_o))),
        (pool_o, "Definition", Value::Object(Some(def_o))),
        (pool_o, "AssociatedProvider", Value::Object(Some(wpc_o))),
        (pool_o, "CurrentValue", Value::Float(500.0)),
        (pri_o, "ExpLevel", Value::Int(1)),
        (pri_o, "ExpPointsNextLevelAt", Value::Int(200)),
    ] {
        let cls = vm.space.heap.get(target).unwrap().class;
        let prop = vm.space.prop(cls, field_name).unwrap();
        vm.space.write(target, PropAddr::scalar(prop), val).unwrap();
    }

    let err = apply_exp_points_to_exp_level_off(&mut vm, pool_o, false).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "mid-loop NotYet must be prefixed with partial writes: {n}"
            );
            assert!(n.what.contains("second level-up synthetic stop"), "{n}");
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
    assert_eq!(calls.get(), 2);
}

/// Pre-Sol audit (#852):
/// 1. `award_combat_experience_to_party_off` propagates `resolve_exp_pool_off` errors in preflight (no `.ok()`
///    swallowing), so a cold `ExpPool` on player 2 refuses write-free BEFORE player 1 receives any XP.
/// 2. `apply_exp_points_to_exp_level_off` checks `PRI.LevelUpCount` overflow in preflight (when not suppressed)
///    BEFORE invoking `ExpLevelUp`, keeping heap writes at 0 on overflow.
#[test]
fn pre_sol_preflight_propagates_party_exp_pool_error_and_level_up_count_overflow_write_free() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc1, pri1, _pawn1, pool1) = x.player(1, 0);
    let (wpc2, pri2, _pawn2, _pool2) = x.player(1, 1);
    let enemy = x.enemy(1);
    // Replace player 2's pool slot (index 1) with a cold (unloaded) ExpPool handle.
    let cold_pool = x.lazy("WillowGame.ExperienceResourcePool");
    let mgr = x.pool_mgr;
    x.set_at(mgr, "ResourcePools", 1, Value::Object(Some(cold_pool)));
    let _ = wpc2;
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri1)), Value::Object(Some(pri2))]));

    let before_party = x.marks();
    let err = x
        .vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc1)), Value::Object(Some(enemy))])
        .unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert!(!n.what.starts_with("stopped after partial writes: "), "must fail in preflight: {n}");
        }
        other => panic!("expected NotYet for cold ExpPool on player 2, got {other:?}"),
    }
    assert_eq!(x.marks(), before_party, "player 1 must receive zero writes when player 2 has cold ExpPool");
    assert_eq!(x.get(pool1, "CurrentValue"), Value::Float(0.0));

    // Case 2: PRI.LevelUpCount == i32::MAX must fail write-free in preflight before ExpLevelUp runs.
    x.set(pri1, "LevelUpCount", Value::Int(i32::MAX));
    x.set(pri1, "ExpLevel", Value::Int(1));
    x.set(pri1, "ExpPointsNextLevelAt", Value::Int(100));
    x.set(pool1, "CurrentValue", Value::Float(250.0));
    let before_ovf = x.marks();
    let err = apply_exp_points_to_exp_level_off(&mut x.vm, pool1, false).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("LevelUpCount overflow")), "{err:?}");
    assert_eq!(x.marks(), before_ovf, "LevelUpCount overflow must refuse write-free before calling ExpLevelUp");
    assert_eq!(x.get(pri1, "ExpLevel"), Value::Int(1));
}

/// Wave 5 hardening (#852): an empty `ExpScaleByLevelDifference` array with `p_lvl != e_lvl` must not underflow
/// `min(rows.len()) - 1` or index out of bounds; it leaves the XP share unscaled.
#[test]
fn award_combat_experience_empty_level_diff_table_does_not_panic() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    x.set(x.gdef, "ExpScaleByLevelDifference", Value::array(vec![]));
    let (wpc, pri, _pawn, pool) = x.player(1, 0);
    let enemy = x.enemy(5);
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri))]));

    x.vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))])
        .unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(100.0));
}

/// Sol r1 finding 3:
/// - Shared `ow-balance` playthrough validation checks `BalanceModifierDefinition` class ancestry strictly BEFORE
///   residency (a cold wrong-class handle refuses as bad data, never `NotRead`).
/// - Direct and archetype-inherited decode skips (`DefStore::is_skipped_or_inherited`) on `BalanceModifiers`,
///   `DamageTypeExpModifiers`, `ExpAwardWeights`, `ExpPool`, and `PlayerClass` refuse with typed
///   `NotYet { LayerAbsent("ow-defs") }` rather than looking like empty tables or missing fields.
/// - `resolve_exp_pool_off` checks `ExperienceResourcePool` ancestry strictly before residency.
#[test]
fn sol_r1_finding3_shared_playthrough_ancestry_before_residency_and_decode_skips() {
    // Part A: Ancestry strictly before residency for cold wrong-class BalanceModifierDefinition and non-XP pool.
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc, pri, _pawn, pool) = x.player(5, 0);
    let enemy = x.enemy(5);
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri))]));
    x.set(x.gri, "CurrentPlaythrough", Value::Int(2));
    // Cold (unloaded) Engine.Actor placed in PlayThroughBasedBalanceModifiers[2] -> Attr BadData, NOT NotRead!
    let cold_wrong_bm = x.lazy("Engine.Actor");
    let wg_cls = x.vm.space.heap.get(x.wg).unwrap().class;
    let p_mods = x.vm.space.prop(wg_cls, "PlayThroughBasedBalanceModifiers").unwrap();
    // Bypass PropKind::Object class check on Heap::write by setting slot directly on a wider-typed synthetic WG, OR
    // via a subclass / direct slot mutation; here we test directly on the resident_off helper via a test WG.
    let _ = p_mods;
    let mut vm_anc = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_c = vm_anc.space.classes.define("Core.Object", None, vec![]).unwrap();
    let actor_c = vm_anc.space.classes.define("Engine.Actor", Some(obj_c), vec![]).unwrap();
    let bm_c = vm_anc.space.classes.define("WillowGame.BalanceModifierDefinition", Some(obj_c), vec![]).unwrap();
    let wg_c_p = vec![decl(
        &mut vm_anc,
        "PlayThroughBasedBalanceModifiers",
        PropKind::Array(Box::new(PropKind::Object { class: bm_c })),
    )];
    let wg_c = vm_anc
        .space
        .classes
        .define("WillowGame.WillowGlobals", Some(obj_c), wg_c_p)
        .unwrap();
    let wg_o = vm_anc.space.alloc(wg_c, "WG", None, Origin::Runtime).unwrap();
    let cold_actor = vm_anc.space.alloc_stand_in(actor_c, "ColdActor", Origin::Default { class: actor_c }).unwrap();
    // Place cold_actor into slot 0 directly (simulating a malformed cooked reference) to verify ancestry runs before residency.
    vm_anc.space.heap.get_mut(wg_o).unwrap().slots[0] =
        Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(cold_actor))]);
    let err = combat_playthrough_multiplier_off(&vm_anc, Some(wg_o), 2, 5, WHAT_AWARD).unwrap_err();
    assert!(
        matches!(err, VmError::Attr(ow_attr::api::AttrError::BadData { .. })),
        "cold wrong-class BalanceModifierDefinition must fail ancestry as BadData before residency: {err:?}"
    );
    let _ = cold_wrong_bm;

    // Non-ExperienceResourcePool cold stand-in in ResourcePools slot -> resolve_exp_pool_off returns Ok(None) (ancestry before residency).
    let cold_non_xp_pool = x.lazy("Engine.ResourcePool");
    let mgr = x.pool_mgr;
    x.set_at(mgr, "ResourcePools", 0, Value::Object(Some(cold_non_xp_pool)));
    assert_eq!(resolve_exp_pool_off(&x.vm, wpc).unwrap(), None);
    x.set_at(mgr, "ResourcePools", 0, Value::Object(Some(pool)));
    assert_eq!(resolve_exp_pool_off(&x.vm, wpc).unwrap(), Some(pool));
    let _ = enemy;

    // Part B: Real cooked synthetic DefStore testing BOTH direct and archetype-inherited decode skips on:
    // BalanceModifiers, DamageTypeExpModifiers, ExpAwardWeights, ExpPool, and PlayerClass.
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "ow-combat-xp-skips-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let pkg_bytes = {
        use ow_package::testkit::reflect::{toy_array_of, toy_struct};
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "ArrayProperty",
            "StructProperty",
            "IntProperty",
            "FloatProperty",
            "ByteProperty",
            "BoolProperty",
            "ClassProperty",
        ]);
        let obj_c = t.class("Object", 0);
        let pool_ref_s = toy_struct(&mut t, 0, "ResourcePoolReference", None);
        let dt_mod_s = toy_struct(&mut t, 0, "DamageTypeExpModifier", None);
        let weight_s = toy_struct(&mut t, 0, "ExpAwardWeight", None);
        let bm_entry_s = toy_struct(&mut t, 0, "BalanceModification", None);
        let init_s = toy_struct(&mut t, 0, "AttributeInitializationData", None);
        t.prop("Float", init_s, "BaseValueConstant", 0, 0);
        t.prop("Object", init_s, "BaseValueAttribute", 0, obj_c);
        t.prop("Object", init_s, "InitializationDefinition", 0, obj_c);
        t.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);
        t.prop("Int", bm_entry_s, "MinEffectiveLevel", 0, 0);
        t.prop("Float", bm_entry_s, "XPGainedFromCombatMultiplier", 0, 0);
        t.prop_tail("Class", dt_mod_s, "DamageSource", 0, &ints(&[obj_c, obj_c]));
        t.prop("Object", dt_mod_s, "TypeDefinition", 0, obj_c);
        t.prop("Float", dt_mod_s, "Multiplier", 0, 0);
        t.prop("Float", weight_s, "KillerExpBonus", 0, 0);
        t.prop("Float", weight_s, "ExpWeight", 0, 0);

        let bm_c = t.class("BalanceModifierDefinition", obj_c);
        toy_array_of(&mut t, bm_c, "BalanceModifiers", "Struct", bm_entry_s);

        let gdef_c = t.class("GlobalsDefinition", obj_c);
        t.prop("Struct", gdef_c, "BaseEnemyExperienceFormula", 0, init_s);
        toy_array_of(&mut t, gdef_c, "DamageTypeExpModifiers", "Struct", dt_mod_s);
        toy_array_of(&mut t, gdef_c, "ExpAwardWeights", "Struct", weight_s);

        let wg_c = t.class("WillowGlobals", obj_c);
        t.prop("Object", wg_c, "TheGlobalsDefinition", 0, obj_c);
        toy_array_of(&mut t, wg_c, "PlayThroughBasedBalanceModifiers", "Object", bm_c);

        let wpc_c = t.class("WillowPlayerController", obj_c);
        t.prop("Struct", wpc_c, "ExpPool", 0, pool_ref_s);
        t.prop("Object", wpc_c, "PlayerClass", 0, obj_c);
        t.prop("Object", wpc_c, "PlayerReplicationInfo", 0, obj_c);
        t.prop("Bool", wpc_c, "bSuppressCoopLevelUpDing", 0, 0);

        // Helper to emit an export with a malformed (skipped) property tag + an archetype child inheriting the skip.
        let mut add_skip_pair = |class_ref: i32, base_name: &str, prop_name: &str| {
            let mut body = ints(&[0]);
            body.extend(t.p.tag(prop_name, "IntProperty", &ints(&[1, 2]))); // 8 bytes for IntProperty -> decode skip!
            body.extend_from_slice(&t.none);
            let arch = t.p.add_export(class_ref, &format!("{base_name}_Direct"), body);
            let mut child_body = ints(&[0]);
            child_body.extend_from_slice(&t.none);
            let mut child = Export::new(class_ref, &format!("{base_name}_Inherited"), child_body);
            child.archetype = arch;
            t.p.add_export_with(child);
        };
        add_skip_pair(bm_c, "BM_SkipMods", "BalanceModifiers");
        add_skip_pair(gdef_c, "GD_SkipDtMods", "DamageTypeExpModifiers");
        add_skip_pair(gdef_c, "GD_SkipWeights", "ExpAwardWeights");
        add_skip_pair(wpc_c, "WPC_SkipPool", "ExpPool");
        add_skip_pair(wpc_c, "WPC_SkipClass", "PlayerClass");

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg_bytes.as_slice())],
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
    let load = |vm: &mut Vm, path: &str| -> ObjRef {
        let p = ObjectPath::parse(path).unwrap();
        let h = vm.defs.find(&mut vm.space, &p).unwrap().unwrap();
        vm.defs.ensure_loaded(&mut vm.space, h).unwrap();
        h
    };

    // 1. Direct & inherited skip on BalanceModifierDefinition.BalanceModifiers -> LayerAbsent("ow-defs")!
    let wg_cls = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let wg_o = vm.space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
    let p_mods = vm.space.prop(wg_cls, "PlayThroughBasedBalanceModifiers").unwrap();
    for suffix in ["Direct", "Inherited"] {
        let bm = load(&mut vm, &format!("WillowGame.BM_SkipMods_{suffix}"));
        vm.space
            .write(wg_o, PropAddr::scalar(p_mods), Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(bm))]))
            .unwrap();
        let err = combat_playthrough_multiplier_off(&vm, Some(wg_o), 2, 5, WHAT_AWARD).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs")),
            "BalanceModifiers {suffix} skip must refuse LayerAbsent(\"ow-defs\"): {err:?}"
        );
    }

    // 2. Direct & inherited skip on GlobalsDefinition.DamageTypeExpModifiers -> LayerAbsent("ow-defs")!
    let obj_cls = vm.find_class("WillowGame.Object").unwrap();
    let dt_obj = vm.space.alloc(obj_cls, "DT", None, Origin::Runtime).unwrap();
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(wg_o);
    let p_gdef = vm.space.prop(wg_cls, "TheGlobalsDefinition").unwrap();
    for suffix in ["Direct", "Inherited"] {
        let gdef = load(&mut vm, &format!("WillowGame.GD_SkipDtMods_{suffix}"));
        vm.space.write(wg_o, PropAddr::scalar(p_gdef), Value::Object(Some(gdef))).unwrap();
        let err = calculate_experience_points_for_kill_off(&mut vm, None, None, false, None, Some(dt_obj)).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs")),
            "DamageTypeExpModifiers {suffix} skip must refuse LayerAbsent(\"ow-defs\"): {err:?}"
        );
    }

    // 3. Direct & inherited skip on GlobalsDefinition.ExpAwardWeights -> LayerAbsent("ow-defs")!
    let wi_p = vec![
        decl(&mut vm, "GRI", PropKind::Object { class: obj_cls }),
        decl(&mut vm, "Game", PropKind::Object { class: obj_cls }),
    ];
    let wi_cls = vm.space.classes.define("Engine.WorldInfo", Some(obj_cls), wi_p).unwrap();
    let wi = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let gri = vm.space.alloc(obj_cls, "GRI", None, Origin::Runtime).unwrap();
    let p_gri = vm.space.prop(wi_cls, "GRI").unwrap();
    vm.space.write(wi, PropAddr::scalar(p_gri), Value::Object(Some(gri))).unwrap();
    vm.add_service(crate::hit::CombatState::default()).unwrap();
    with_state(&vm, |s| s.world = Some(wi)).unwrap();
    for suffix in ["Direct", "Inherited"] {
        let gdef = load(&mut vm, &format!("WillowGame.GD_SkipWeights_{suffix}"));
        vm.space.write(wg_o, PropAddr::scalar(p_gdef), Value::Object(Some(gdef))).unwrap();
        let err = award_combat_experience_to_party_off(&mut vm, 50.0, None, None).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs")),
            "ExpAwardWeights {suffix} skip must refuse LayerAbsent(\"ow-defs\"): {err:?}"
        );
    }

    // 4. Direct & inherited skip on WillowPlayerController.ExpPool -> LayerAbsent("ow-defs")!
    for suffix in ["Direct", "Inherited"] {
        let wpc = load(&mut vm, &format!("WillowGame.WPC_SkipPool_{suffix}"));
        let err = resolve_exp_pool_off(&vm, wpc).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs")),
            "ExpPool {suffix} skip must refuse LayerAbsent(\"ow-defs\"): {err:?}"
        );
    }

    // 5. Direct & inherited skip on WillowPlayerController.PlayerClass -> LayerAbsent("ow-defs")!
    let pri_cls = vm
        .space
        .classes
        .define("WillowGame.WillowPlayerReplicationInfo", Some(obj_cls), vec![])
        .unwrap();
    let pri_o = vm.space.alloc(pri_cls, "PRI", None, Origin::Runtime).unwrap();
    let pool_p = vec![
        decl(&mut vm, "Definition", PropKind::Object { class: obj_cls }),
        decl(&mut vm, "Owner", PropKind::Object { class: obj_cls }),
    ];
    let pool_cls = vm
        .space
        .classes
        .define("WillowGame.ExperienceResourcePool", Some(obj_cls), pool_p)
        .unwrap();
    let pool_o = vm.space.alloc(pool_cls, "Pool", None, Origin::Runtime).unwrap();
    let p_def = vm.space.prop(pool_cls, "Definition").unwrap();
    let p_owner = vm.space.prop(pool_cls, "Owner").unwrap();
    vm.space.write(pool_o, PropAddr::scalar(p_def), Value::Object(Some(dt_obj))).unwrap();
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let p_pri = vm.space.prop(wpc_cls, "PlayerReplicationInfo").unwrap();
    for suffix in ["Direct", "Inherited"] {
        let wpc = load(&mut vm, &format!("WillowGame.WPC_SkipClass_{suffix}"));
        vm.space.write(wpc, PropAddr::scalar(p_pri), Value::Object(Some(pri_o))).unwrap();
        vm.space.write(pool_o, PropAddr::scalar(p_owner), Value::Object(Some(wpc))).unwrap();
        let err = apply_exp_points_to_exp_level_off(&mut vm, pool_o, false).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs")),
            "PlayerClass {suffix} skip must refuse LayerAbsent(\"ow-defs\"): {err:?}"
        );
    }

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 finding 4: Party preflight catches failures detectable before the first grant:
/// - Player 2's finite scale overflowing when multiplied by player 2's computed award leaves player 1 untouched.
/// - Player 2's unwritable / malformed timestamp slot (`LastModifiedTime`) leaves player 1 untouched.
/// - A failing `ExpEarn` (e.g. observer error) does NOT record a phantom `Credit` in `CombatState.kills`.
#[test]
fn sol_r1_finding4_party_preflight_catches_second_player_scale_overflow_and_timestamp_write_and_defers_credits() {
    // Case A: Player 2's finite scale overflows when multiplied by computed award -> player 1 gets ZERO XP and ZERO credits!
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc1, pri1, _p1, pool1) = x.player(5, 0);
    let (_wpc2, pri2, _p2, pool2) = x.player(5, 1);
    let enemy = x.enemy(5);
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri1)), Value::Object(Some(pri2))]));
    x.set(pool2, "ExpAllPointsScale", Value::Float(1e38));
    // Record a pending Kill entry so we can verify no phantom credit is pushed.
    let _ = x.calc(Some(wpc1), Some(enemy), false, None, None).unwrap();
    let writes_before = x.vm.space.heap.committed_writes();
    let err = x
        .vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc1)), Value::Object(Some(enemy))])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("not finite")), "{err:?}");
    assert_eq!(x.vm.space.heap.committed_writes(), writes_before, "player 1 must have zero writes on player 2 scale overflow");
    assert_eq!(x.get(pool1, "CurrentValue"), Value::Float(0.0));
    assert_eq!(x.get(pool2, "CurrentValue"), Value::Float(0.0));
    let credits_len = with_state(&x.vm, |s| s.kills.last().unwrap().credits.len()).unwrap();
    assert_eq!(credits_len, 0, "no credit recorded when party preflight fails");

    // Case B: Player 2 has a bad (non-float) LastModifiedTime timestamp slot -> player 1 gets ZERO XP!
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc1, pri1, _p1, pool1) = x.player(5, 0);
    let (wpc2, pri2, _p2, _pool2) = x.player(5, 1);
    let enemy = x.enemy(5);
    let exp_pool_cls = x.vm.space.classes.by_path("WillowGame.ExperienceResourcePool").unwrap();
    let bad_ts_p = vec![decl(&mut x.vm, "PoolIdleDelayStartTime", PropKind::Int)];
    let bad_ts_pool_cls = x
        .vm
        .space
        .classes
        .define("Test.BadTimestampExpPool", Some(exp_pool_cls), bad_ts_p)
        .unwrap();
    let bad_pool2 = x.vm.space.alloc(bad_ts_pool_cls, "BadPool2", None, Origin::Runtime).unwrap();
    x.set(bad_pool2, "PoolGUID", Value::Byte(2));
    x.set(bad_pool2, "CurrentValue", Value::Float(0.0));
    x.set(bad_pool2, "Owner", Value::Object(Some(wpc2)));
    x.set(bad_pool2, "ExpAllPointsScale", Value::Float(1.0));
    x.set(bad_pool2, "ExpCombatPointsScale", Value::Float(1.0));
    let mgr = x.pool_mgr;
    x.set_at(mgr, "ResourcePools", 1, Value::Object(Some(bad_pool2)));
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri1)), Value::Object(Some(pri2))]));
    let _ = x.calc(Some(wpc1), Some(enemy), false, None, None).unwrap();
    let writes_before = x.vm.space.heap.committed_writes();
    let err = x
        .vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc1)), Value::Object(Some(enemy))])
        .unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("PoolIdleDelayStartTime")),
        "{err:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), writes_before, "player 1 must have zero writes on player 2 bad timestamp slot");
    assert_eq!(x.get(pool1, "CurrentValue"), Value::Float(0.0));
    let credits_len = with_state(&x.vm, |s| s.kills.last().unwrap().credits.len()).unwrap();
    assert_eq!(credits_len, 0, "no credit recorded when player 2 timestamp preflight fails");

    // Case C: If WPC.ExpEarn fails during execution, CombatState.kills records NO credit for that player!
    let mut x = fx_in(ParityMode::Off);
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    x.vm.register_native_for(
        x.fn_earn,
        Rc::new(|_| Err(bad(WHAT_EARN, "synthetic ExpEarn failure"))),
    )
    .unwrap();
    let (wpc1, pri1, _p1, _pool1) = x.player(5, 0);
    let enemy = x.enemy(5);
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri1))]));
    with_state(&x.vm, |s| {
        s.kills.push(Kill { killed: Some(enemy), killed_level: 0, award: 100.0, credits: Vec::new() });
    })
    .unwrap();
    let err = award_combat_experience_to_party_off(&mut x.vm, 100.0, Some(wpc1), Some(enemy)).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("synthetic ExpEarn failure")), "{err:?}");
    let credits_len = with_state(&x.vm, |s| s.kills.last().unwrap().credits.len()).unwrap();
    assert_eq!(credits_len, 0, "failed ExpEarn must not push a Credit");
}

/// Sol r1 finding 5:
/// - In `CalculateExperiencePointsForKill`, if `BaseEnemyExperienceFormula` draws RNG (or loads a nested def) before
///   a cold `WillowVehicle` seat refuses with `NotRead`, the refusal carries `"stopped after partial writes: "`.
/// - In `GetExpPointsRequiredForLevel`, if mutating global slot 0 precedes a `NotYet` refusal during curve evaluation,
///   the refusal carries `"stopped after partial writes: "`.
#[test]
fn sol_r1_finding5_formula_side_effects_mark_subsequent_not_yet_after_partial_writes() {
    // Case A: BaseEnemyExperienceFormula draws RNG (RandomVariance), then killed WillowVehicle hits a cold SeatPawn.
    let mut x = fx();
    let (wpc, _pri, _pawn, _pool) = x.player(5, 0);
    let init_data = x.init_data;
    let var_st = x.var_st;
    let const_init = |c: f32| {
        Value::structure(init_data, vec![Value::Float(c), Value::Object(None), Value::Object(None), Value::Float(1.0)])
    };
    let rng_def = x.make("Engine.AttributeInitializationDefinition");
    let var_val = Value::structure(var_st, vec![Value::Bool(true), Value::Bool(false), const_init(10.0), const_init(20.0)]);
    x.set(rng_def, "RandomVariance", var_val);
    let rng_init = Value::structure(
        x.init_data,
        vec![Value::Float(50.0), Value::Object(None), Value::Object(Some(rng_def)), Value::Float(1.0)],
    );
    x.set(x.gdef, "BaseEnemyExperienceFormula", rng_init);

    let veh = x.make("WillowGame.WillowVehicle");
    let cold_seat_pawn = x.lazy("Engine.Pawn");
    let seat_val = Value::structure(x.seat_st, vec![Value::Object(Some(cold_seat_pawn))]);
    x.set(veh, "Seats", Value::array(vec![seat_val]));

    let draws_before = x.vm.rng.draws();
    let err = x.calc(Some(wpc), Some(veh), false, None, None).unwrap_err();
    assert!(x.vm.rng.draws() > draws_before, "base formula must have drawn RNG");
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "cold seat refusal after RNG draw must carry partial-write prefix: {n}"
            );
        }
        other => panic!("expected NotRead after partial writes, got {other:?}"),
    }

    // Case B: GetExpPointsRequiredForLevel mutates global slot 0 (777.0 -> 1.0) before curve evaluation refuses NotYet.
    let mut x = fx();
    let (wpc, _pri, _pawn, _pool) = x.player(1, 0);
    // Point ExpPointsRequiredForLevel at a resident AttributeDefinitionBase with an unknown/unregistered resolver so
    // evaluate_init refuses with NotYet AFTER global slot 0 has been overwritten from 777.0 to 1.0.
    let obj_c = x.vm.space.classes.by_path("Core.Object").unwrap();
    let bad_vr_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.ToyUnreadValueResolver", Some(obj_c), vec![])
        .unwrap();
    let bad_vr = x.vm.space.alloc(bad_vr_cls, "UnreadVR", None, Origin::Runtime).unwrap();
    let ctx_o = x.make("GearboxFramework.NoContextNeededAttributeContextResolver");
    let bad_attr = x.make("Engine.AttributeDefinitionBase");
    x.set(bad_attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctx_o))]));
    x.set(bad_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(bad_vr))]));
    let bad_curve = Value::structure(
        x.init_data,
        vec![Value::Float(0.0), Value::Object(Some(bad_attr)), Value::Object(None), Value::Float(1.0)],
    );
    x.set(x.gdef, "ExpPointsRequiredForLevel", bad_curve);
    x.vm.global_slots.set(0, 777.0).unwrap();

    let err = get_exp_points_required_for_level_off(&mut x.vm, wpc, 10).unwrap_err();
    assert_eq!(x.vm.global_slots.get(0), 1.0, "slot 0 was mutated before refusal");
    match err {
        VmError::NotYet(n) => {
            assert!(
                n.what.starts_with("stopped after partial writes: "),
                "refusal after slot-0 mutation must carry partial-write prefix: {n}"
            );
        }
        other => panic!("expected NotYet after slot-0 mutation, got {other:?}"),
    }
}

/// Sol r1 finding 6: `ExpEarn` and `AwardCombatExperienceToParty` gate LCD on `ow_world::world::is_local_player`
/// and gate telemetry opt-in on whether the grant actually raises the pool:
/// - Remote controller at cap succeeds with headless presentation DISABLED (no telemetry, no LCD).
/// - Remote controller below cap refuses `NotRead` when disabled, and emits telemetry ONLY (no LCD) when enabled.
/// - Local controller at cap refuses `NotRead` write-free when disabled, and emits LCD ONLY (no telemetry) when enabled.
/// - Party preflight mirrors both predicates.
#[test]
fn sol_r1_finding6_remote_controller_at_cap_and_telemetry_gating() {
    let mut x = fx();
    let (local_wpc, local_pri, _lp, local_pool) = x.player(5, 0);
    let (remote_wpc, remote_pri, _rp, remote_pool) = x.remote_player(5, 1);
    let (remote2_wpc, remote2_pri, _rp2, remote2_pool) = x.remote_player(5, 2);
    let cap = get_exp_points_required_for_level_off(&mut x.vm, remote_wpc, 50).unwrap() as f32;
    x.set(local_pool, "CurrentValue", Value::Float(cap));
    x.set(remote_pool, "CurrentValue", Value::Float(cap));
    x.set(remote2_pool, "CurrentValue", Value::Float(0.0));

    // 1. Remote controller at cap with headless presentation DISABLED -> succeeds with 0 gained, zero telemetry/LCD logs!
    let log_start = x.vm.log.len();
    let gained = exp_earn_off(&mut x.vm, remote_wpc, 500, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)).unwrap();
    assert_eq!(gained, 0);
    assert_eq!(x.vm.log.len(), log_start, "remote at-cap ExpEarn must emit neither telemetry nor LCD");

    // 2. Local controller at cap with headless presentation DISABLED -> refuses NotRead write-free (LCD branch!).
    x.vm.global_slots.set(0, 777.0).unwrap();
    let before = x.marks();
    match exp_earn_off(&mut x.vm, local_wpc, 500, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected NotRead for local controller LCD, got {other:?}"),
    }
    assert_eq!(x.marks(), before);
    assert_eq!(x.vm.global_slots.get(0), 777.0);

    // 3. Remote controller below cap (will raise pool) with headless presentation DISABLED -> refuses NotRead for
    //    telemetry strictly write-free (Sol r2 finding 4: global slot 0 stays 777.0, zero heap/RNG/load changes!).
    x.vm.global_slots.set(0, 777.0).unwrap();
    let before_remote = x.marks();
    match exp_earn_off(&mut x.vm, remote2_wpc, 50, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)) {
        Err(VmError::NotYet(n)) => {
            assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION));
        }
        other => panic!("expected clean NotRead for remote telemetry, got {other:?}"),
    }
    assert_eq!(x.marks(), before_remote, "remote telemetry refusal must not mutate heap, RNG, or loads");
    assert_eq!(x.vm.global_slots.get(0), 777.0, "remote telemetry refusal must preserve global slot 0");
    assert_eq!(x.get(remote2_pool, "CurrentValue"), Value::Float(0.0));

    // 4. Party award with non-IBalancedActor victim (no party-level telemetry) and ONLY remote at-cap player,
    //    headless presentation DISABLED -> succeeds cleanly!
    let plain_actor = x.make("Engine.Actor");
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(remote_pri))]));
    let log_start = x.vm.log.len();
    x.vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(remote_wpc)), Value::Object(Some(plain_actor))])
        .unwrap();
    assert_eq!(x.vm.log.len(), log_start);

    // 5. Party award with remote at-cap player 1 + remote below-cap player 2, headless presentation DISABLED ->
    //    fails in preflight for player 2's telemetry with zero heap/RNG/load/slot-0 mutations!
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(remote_pri)), Value::Object(Some(remote2_pri))]));
    x.vm.global_slots.set(0, 777.0).unwrap();
    let before_party_remote = x.marks();
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(remote_wpc)), Value::Object(Some(plain_actor))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && &*n.what == XP_PRESENTATION
    ));
    assert_eq!(x.marks(), before_party_remote);
    assert_eq!(x.vm.global_slots.get(0), 777.0);
    assert_eq!(x.get(remote2_pool, "CurrentValue"), Value::Float(0.0));

    // 6. Party award with remote at-cap player 1 + local at-cap player 2, headless presentation DISABLED ->
    //    fails in static preflight (zero slot-0 writes!) for local player 2's LCD!
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(remote_pri)), Value::Object(Some(local_pri))]));
    x.vm.global_slots.set(0, 777.0).unwrap();
    let before = x.marks();
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(remote_wpc)), Value::Object(Some(plain_actor))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && &*n.what == XP_PRESENTATION
    ));
    assert_eq!(x.marks(), before);
    assert_eq!(x.vm.global_slots.get(0), 777.0);

    // 7. With headless presentation ENABLED:
    //    - local at cap emits LCD ONLY (no Leviathan);
    //    - remote below cap emits Leviathan ONLY (no LCD).
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let log_start = x.vm.log.len();
    assert_eq!(exp_earn_off(&mut x.vm, local_wpc, 100, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)).unwrap(), 0);
    assert_eq!(&x.vm.log[log_start..], &[HEADLESS_LCD_EXP_LINE]);

    let log_start = x.vm.log.len();
    assert_eq!(exp_earn_off(&mut x.vm, remote2_wpc, 50, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)).unwrap(), 50);
    assert_eq!(x.get(remote2_pool, "CurrentValue"), Value::Float(50.0));
    assert_eq!(&x.vm.log[log_start..], &[HEADLESS_LEVIATHAN_XP_LINE]);
}

/// Sol r1 finding 7: A finite negative experience cap (e.g. curve returning `-1.0` with pool `CurrentValue = -2.0`)
/// must refuse with a typed `VmError::Script` error instead of panicking in `f32::clamp(0.0, cap)`.
#[test]
fn sol_r1_finding7_negative_experience_cap_refuses_without_panicking() {
    let mut x = fx();
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let (wpc, _pri, _pawn, pool) = x.player(1, 0);
    // Constant curve returning -1.0 -> base_level1 = -1 <= 0 -> GetExpPointsRequiredForLevel(50) = -1 -> cap = -1.0.
    let neg_curve = Value::structure(
        x.init_data,
        vec![Value::Float(-1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
    );
    x.set(x.gdef, "ExpPointsRequiredForLevel", neg_curve);
    x.set(pool, "CurrentValue", Value::Float(-2.0));

    let writes_before = x.vm.space.heap.committed_writes();
    let err = exp_earn_off(&mut x.vm, wpc, 10, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)).unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("experience cap") && message.contains("negative")),
        "expected typed negative-cap error, got {err:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), writes_before);
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(-2.0));
}

/// Sol r2 finding 1 & finding 4 (RNG-bearing cap formula):
/// - `AwardCombatExperienceToParty` evaluates each player's `ExpEarn` cap formula ONCE during preflight and commits
///   the validated `ExpEarnPlan` without re-evaluating the cap formula (exact RNG draw count: 2 draws per player for
///   level-1 + level-50, never 4 draws per player).
/// - On a remote controller with headless presentation disabled and an RNG-bearing cap formula, `ExpEarn` refuses
///   `NotRead(XP_PRESENTATION)` with zero RNG draws, zero slot-0 mutations, zero loads, and zero heap writes.
#[test]
fn sol_r2_finding1_single_party_cap_eval_and_finding4_rng_cap_refusal() {
    let mut x = fx();
    let init_data = x.init_data;
    let const_init = |v: f32| {
        Value::structure(init_data, vec![Value::Float(v), Value::Object(None), Value::Object(None), Value::Float(1.0)])
    };
    // Attach `RandomVariance` [10, 50] to the fixture's existing `ExpPointsRequiredForLevel` curve definition
    // (`100 * slot0^2`) so level 50 (~250000) is always far above level 1 (~100), keeping cap > 200000 while still
    // drawing RNG twice per `GetExpPointsRequiredForLevel` call.
    let curve_def = ow_attr::eval::init_data(&x.vm.space, &x.get(x.gdef, "ExpPointsRequiredForLevel"))
        .unwrap()
        .initialization_definition
        .unwrap();
    let variance = Value::structure(
        x.var_st,
        vec![Value::Bool(true), Value::Bool(true), const_init(10.0), const_init(50.0)],
    );
    x.set(curve_def, "RandomVariance", variance);

    let (remote_wpc, _rpri, _rp, remote_pool) = x.remote_player(5, 0);
    let (wpc1, pri1, _p1, pool1) = x.player(5, 1);
    let (_wpc2, pri2, _p2, pool2) = x.player(5, 2);

    // Finding 4 with RNG cap formula: remote controller with headless presentation disabled refuses write-free!
    x.vm.global_slots.set(0, 777.0).unwrap();
    let before_remote = x.marks();
    match exp_earn_off(&mut x.vm, remote_wpc, 50, EES_XP_COMBAT, Some(EXPERIENCE_COMBAT)) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, &*n.what), (Missing::NotRead, XP_PRESENTATION)),
        other => panic!("expected write-free NotRead for remote RNG cap, got {other:?}"),
    }
    assert_eq!(x.marks(), before_remote, "RNG cap formula must not draw RNG, load, or write on refusal");
    assert_eq!(x.vm.global_slots.get(0), 777.0);
    assert_eq!(x.get(remote_pool, "CurrentValue"), Value::Float(0.0));

    // Finding 1: 2-player party with headless presentation enabled evaluates each player's cap formula ONCE.
    // Each `GetExpPointsRequiredForLevel` draws RNG twice (level 1 baseline + level 50 cap), so 2 players => 4 draws
    // total (NOT 8 draws from preflight + re-evaluation inside ExpEarn).
    enable_headless_xp_presentation_no_op(&mut x.vm).unwrap();
    let enemy = x.enemy(5);
    x.set(x.game, "EffectiveNumPlayers", Value::Int(2));
    x.set(x.gri, "PRIArray", Value::array(vec![Value::Object(Some(pri1)), Value::Object(Some(pri2))]));
    let draws_before = x.vm.rng.draws();
    x.vm
        .call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc1)), Value::Object(Some(enemy))])
        .unwrap();
    let draws_after = x.vm.rng.draws();
    assert_eq!(
        draws_after - draws_before,
        4,
        "2-player party must evaluate cap formula once per player (4 RNG draws total, not 8)"
    );
    assert_eq!(x.get(pool1, "CurrentValue"), Value::Float(75.0));
    assert_eq!(x.get(pool2, "CurrentValue"), Value::Float(50.0));
}

/// Sol r2 findings 2, 3, and 5 (cooked synthetic DefStore):
/// - Finding 2 (`xp.rs`): a clean whole-slot override on an archetype child whose archetype had a decode-skipped
///   `DamageTypeExpModifiers` is accepted cleanly, while an un-overridden archetype child still refuses.
/// - Finding 3 (`ow-attr` + `xp.rs`): a decode-skipped `RandomVariance` on an `AttributeInitializationDefinition`
///   refuses with `NotRead` during both `CalculateExperiencePointsForKill` and `GetExpPointsRequiredForLevel` rather
///   than silently disabling variance and returning a computed XP value.
/// - Finding 5 (`apply_exp_points_to_exp_level_off`):
///   - Decode-skipped `LastCurrentValue` on an unsuppressed level-up still runs `ExpLevelUp`, increments
///     `PRI.LevelUpCount`, and stops at the required `NotRead(POST_LEVEL_UP_NOTIFICATION)`.
///   - Decode-skipped `LevelUpCount` on an unmet threshold succeeds cleanly (clearing `bSuppressCoopLevelUpDing` and
///     snapshotting `LastCurrentValue`).
#[test]
fn sol_r2_findings_2_3_and_5_clean_override_formula_skip_and_branch_scoped_level_up() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "ow-combat-xp-solr2-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let (core_bytes, engine_bytes, wg_bytes) = {
        let mut core = ScriptToy::with_imports(&["Class"]);
        core.class("Object", 0);

        // Synthetic Engine.upk with AttributeInitializationDefinition + Variance/Range/Formula/Conditional structs.
        let mut eng = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "ArrayProperty",
            "StructProperty",
            "IntProperty",
            "FloatProperty",
            "ByteProperty",
            "BoolProperty",
        ]);
        let core_pkg_e = eng.p.add_import("Core", "Package", 0, "Core");
        let obj_c = eng.p.add_import("Core", "Class", core_pkg_e, "Object");
        let init_s = toy_struct(&mut eng, 0, "AttributeInitializationData", None);
        eng.prop("Float", init_s, "BaseValueConstant", 0, 0);
        eng.prop("Object", init_s, "BaseValueAttribute", 0, obj_c);
        eng.prop("Object", init_s, "InitializationDefinition", 0, obj_c);
        eng.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);

        let formula_s = toy_struct(&mut eng, 0, "BalanceFormula", None);
        eng.prop("Bool", formula_s, "bEnabled", 0, 0);
        for n in ["Multiplier", "Level", "Power", "Offset"] {
            eng.prop("Struct", formula_s, n, 0, init_s);
        }
        let cond_s = toy_struct(&mut eng, 0, "ConditionalInitializationExpressions", None);
        eng.prop("Bool", cond_s, "bEnabled", 0, 0);
        eng.prop("Struct", cond_s, "DefaultBaseValue", 0, init_s);

        let var_s = toy_struct(&mut eng, 0, "Variance", None);
        eng.prop("Bool", var_s, "bEnabled", 0, 0);
        eng.prop("Struct", var_s, "LowerBound", 0, init_s);
        eng.prop("Struct", var_s, "UpperBound", 0, init_s);
        eng.prop("Bool", var_s, "bUseIntegerRandomization", 0, 0);

        let range_s = toy_struct(&mut eng, 0, "Range", None);
        eng.prop("Bool", range_s, "bEnableMinValueRestriction", 0, 0);
        eng.prop("Struct", range_s, "MinValue", 0, init_s);
        eng.prop("Bool", range_s, "bEnableMaxValueRestriction", 0, 0);
        eng.prop("Struct", range_s, "MaxValue", 0, init_s);

        let init_def_c = eng.class("AttributeInitializationDefinition", obj_c);
        eng.prop("Struct", init_def_c, "ValueFormula", 0, formula_s);
        eng.prop("Struct", init_def_c, "ConditionalInitialization", 0, cond_s);
        eng.prop("Struct", init_def_c, "RandomVariance", 0, var_s);
        eng.prop("Struct", init_def_c, "RangeRestriction", 0, range_s);
        eng.prop("Byte", init_def_c, "BaseValueMode", 0, 0);
        eng.prop("Byte", init_def_c, "RoundingMode", 0, 0);

        // Export: InitDef with malformed RandomVariance tag (8-byte IntProperty -> decode skip!).
        let mut skip_var_body = ints(&[0]);
        skip_var_body.extend(eng.p.tag("RandomVariance", "IntProperty", &ints(&[1, 2])));
        skip_var_body.extend_from_slice(&eng.none);
        eng.p.add_export(init_def_c, "InitDef_SkipVariance", skip_var_body);

        // Synthetic WillowGame.upk with GlobalsDefinition, ExperienceResourcePool, WPC, WPRI.
        let mut wg = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "ArrayProperty",
            "StructProperty",
            "IntProperty",
            "FloatProperty",
            "ByteProperty",
            "BoolProperty",
            "ClassProperty",
        ]);
        let core_pkg_w = wg.p.add_import("Core", "Package", 0, "Core");
        let w_obj = wg.p.add_import("Core", "Class", core_pkg_w, "Object");
        let w_init = toy_struct(&mut wg, 0, "AttributeInitializationData", None);
        wg.prop("Float", w_init, "BaseValueConstant", 0, 0);
        wg.prop("Object", w_init, "BaseValueAttribute", 0, w_obj);
        wg.prop("Object", w_init, "InitializationDefinition", 0, w_obj);
        wg.prop("Float", w_init, "BaseValueScaleConstant", 0, 0);

        let dt_mod_s = toy_struct(&mut wg, 0, "DamageTypeExpModifier", None);
        wg.prop_tail("Class", dt_mod_s, "DamageSource", 0, &ints(&[w_obj, w_obj]));
        wg.prop("Object", dt_mod_s, "TypeDefinition", 0, w_obj);
        wg.prop("Float", dt_mod_s, "Multiplier", 0, 0);

        let gdef_c = wg.class("GlobalsDefinition", w_obj);
        wg.prop("Struct", gdef_c, "BaseEnemyExperienceFormula", 0, w_init);
        wg.prop("Struct", gdef_c, "ExpPointsRequiredForLevel", 0, w_init);
        toy_array_of(&mut wg, gdef_c, "DamageTypeExpModifiers", "Struct", dt_mod_s);

        let wg_c = wg.class("WillowGlobals", w_obj);
        wg.prop("Object", wg_c, "TheGlobalsDefinition", 0, w_obj);

        let pool_c = wg.class("ExperienceResourcePool", w_obj);
        wg.prop("Float", pool_c, "CurrentValue", 0, 0);
        wg.prop("Float", pool_c, "MinValue", 0, 0);
        wg.prop("Float", pool_c, "MaxValue", 0, 0);
        wg.prop("Float", pool_c, "LastCurrentValue", 0, 0);
        wg.prop("Float", pool_c, "LastMinValue", 0, 0);
        wg.prop("Float", pool_c, "LastMaxValue", 0, 0);
        wg.prop("Bool", pool_c, "bCreatedAndNotModified", 0, 0);
        wg.prop("Object", pool_c, "Definition", 0, w_obj);
        wg.prop("Object", pool_c, "Owner", 0, w_obj);

        let wpc_c = wg.class("WillowPlayerController", w_obj);
        wg.prop("Object", wpc_c, "PlayerReplicationInfo", 0, w_obj);
        wg.prop("Object", wpc_c, "PlayerClass", 0, w_obj);
        wg.prop("Bool", wpc_c, "bSuppressCoopLevelUpDing", 0, 0);

        let pri_c = wg.class("WillowPlayerReplicationInfo", w_obj);
        wg.prop("Int", pri_c, "ExpLevel", 0, 0);
        wg.prop("Int", pri_c, "ExpPointsNextLevelAt", 0, 0);
        wg.prop("Int", pri_c, "LevelUpCount", 0, 0);

        // Finding 2 exports: archetype with skipped DamageTypeExpModifiers, un-overridden child, and clean override!
        let mut arch_body = ints(&[0]);
        arch_body.extend(wg.p.tag("DamageTypeExpModifiers", "IntProperty", &ints(&[1, 2])));
        arch_body.extend_from_slice(&wg.none);
        let arch_gd = wg.p.add_export(gdef_c, "GD_ArchSkip", arch_body);

        let mut inh_body = ints(&[0]);
        inh_body.extend_from_slice(&wg.none);
        let mut inh_gd = Export::new(gdef_c, "GD_InheritedSkip", inh_body);
        inh_gd.archetype = arch_gd;
        wg.p.add_export_with(inh_gd);

        let mut ovr_body = ints(&[0]);
        ovr_body.extend(wg.p.array_tag("DamageTypeExpModifiers", 0, &[]));
        ovr_body.extend_from_slice(&wg.none);
        let mut ovr_gd = Export::new(gdef_c, "GD_CleanOverride", ovr_body);
        ovr_gd.archetype = arch_gd;
        wg.p.add_export_with(ovr_gd);

        // Finding 5 exports: Pool with skipped LastCurrentValue, and PRI with skipped LevelUpCount.
        let mut pool_skip_body = ints(&[0]);
        pool_skip_body.extend(wg.p.tag("LastCurrentValue", "IntProperty", &ints(&[1, 2])));
        pool_skip_body.extend_from_slice(&wg.none);
        wg.p.add_export(pool_c, "Pool_SkipLastCur", pool_skip_body);

        let mut pri_skip_body = ints(&[0]);
        pri_skip_body.extend(wg.p.tag("LevelUpCount", "IntProperty", &ints(&[1, 2])));
        pri_skip_body.extend_from_slice(&wg.none);
        wg.p.add_export(pri_c, "PRI_SkipLvlCount", pri_skip_body);

        (core.build(), eng.build(), wg.build())
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core_bytes.as_slice()),
            ("Engine.upk", engine_bytes.as_slice()),
            ("WillowGame.upk", wg_bytes.as_slice()),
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
    let load = |vm: &mut Vm, path: &str| -> ObjRef {
        let p = ObjectPath::parse(path).unwrap();
        let h = vm.defs.find(&mut vm.space, &p).unwrap().unwrap();
        vm.defs.ensure_loaded(&mut vm.space, h).unwrap();
        h
    };
    let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let get = |vm: &Vm, o: ObjRef, name: &str| -> Value {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    };

    let wg_cls = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let obj_cls = vm.find_class("Core.Object").unwrap();
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let pri_cls = vm.find_class("WillowGame.WillowPlayerReplicationInfo").unwrap();
    let pool_cls = vm.find_class("WillowGame.ExperienceResourcePool").unwrap();
    let wg_o = vm.space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
    let dt_o = vm.space.alloc(obj_cls, "DT", None, Origin::Runtime).unwrap();
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(wg_o);

    // --- Finding 2: inherited skip refuses, clean whole-slot override is accepted ---
    let gd_inh = load(&mut vm, "WillowGame.GD_InheritedSkip");
    let gd_ovr = load(&mut vm, "WillowGame.GD_CleanOverride");
    let make_init = |vm: &Vm, base_const: f32, init_def: Option<ObjRef>| -> Value {
        let v = get(vm, gd_ovr, "BaseEnemyExperienceFormula");
        let Value::Struct(ref s) = v else { panic!("expected struct") };
        let layout = vm.space.classes.struct_layout(s.ty).unwrap();
        let mut fields = s.fields.clone();
        let set_f = |fields: &mut [Value], name: &str, val: Value| {
            let n = vm.space.names.find(name).unwrap();
            let (idx, _) = layout.field(n).unwrap();
            fields[usize::try_from(idx).unwrap()] = val;
        };
        set_f(&mut fields, "BaseValueConstant", Value::Float(base_const));
        set_f(&mut fields, "BaseValueAttribute", Value::Object(None));
        set_f(&mut fields, "InitializationDefinition", Value::Object(init_def));
        set_f(&mut fields, "BaseValueScaleConstant", Value::Float(1.0));
        Value::structure(s.ty, fields)
    };
    let const50 = make_init(&vm, 50.0, None);
    set(&mut vm, gd_inh, "BaseEnemyExperienceFormula", const50.clone());
    set(&mut vm, gd_ovr, "BaseEnemyExperienceFormula", const50);

    set(&mut vm, wg_o, "TheGlobalsDefinition", Value::Object(Some(gd_inh)));
    let err_inh = calculate_experience_points_for_kill_off(&mut vm, None, None, false, None, Some(dt_o)).unwrap_err();
    assert!(matches!(err_inh, VmError::NotYet(ref n) if n.missing == Missing::LayerAbsent("ow-defs")), "{err_inh:?}");

    set(&mut vm, wg_o, "TheGlobalsDefinition", Value::Object(Some(gd_ovr)));
    let xp = calculate_experience_points_for_kill_off(&mut vm, None, None, false, None, Some(dt_o)).unwrap();
    assert!((xp - 50.0).abs() < 1e-6, "clean override must be accepted, got {xp}");

    // --- Finding 3: decode-skipped RandomVariance on AttributeInitializationDefinition refuses NotRead ---
    let init_def_skip = load(&mut vm, "Engine.InitDef_SkipVariance");
    let formula_with_skip = make_init(&vm, 50.0, Some(init_def_skip));
    set(&mut vm, gd_ovr, "BaseEnemyExperienceFormula", formula_with_skip.clone());
    let err_calc = calculate_experience_points_for_kill_off(&mut vm, None, None, false, None, None).unwrap_err();
    assert!(
        matches!(err_calc, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("RandomVariance")),
        "decode-skipped RandomVariance must refuse NotRead in kill XP formula: {err_calc:?}"
    );
    set(&mut vm, gd_ovr, "ExpPointsRequiredForLevel", formula_with_skip);
    let wpc_o = vm.space.alloc(wpc_cls, "Wpc", None, Origin::Runtime).unwrap();
    let err_req = get_exp_points_required_for_level_off(&mut vm, wpc_o, 50).unwrap_err();
    assert!(
        matches!(err_req, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("RandomVariance")),
        "decode-skipped RandomVariance must refuse NotRead in level cap formula: {err_req:?}"
    );

    // --- Finding 5 Case A: skipped LastCurrentValue on unsuppressed level-up reaches LevelUpCount++ + NotRead ---
    let lvl_wpc_cls = vm.space.classes.define("Test.LvlWpc", Some(wpc_cls), vec![]).unwrap();
    let lvl_wpc_o = vm.space.alloc(lvl_wpc_cls, "LvlWpc", None, Origin::Runtime).unwrap();
    let mut p_cheated = PropertyDecl::new(vm.space.names.intern("bCheated"), PropKind::Bool);
    p_cheated.flags |= PropertyDecl::OPTIONAL;
    let fn_lvlup_decl = FunctionDecl::native(
        ObjectPath::parse("Test.LvlWpc.ExpLevelUp").unwrap(),
        "Test.LvlWpc.ExpLevelUp",
    )
    .with_params(vec![p_cheated]);
    let fn_lvlup = vm.declare_function(fn_lvlup_decl).unwrap();
    vm.declare_method(lvl_wpc_cls, "ExpLevelUp", None, fn_lvlup).unwrap();
    vm.register_native(
        "Test.LvlWpc.ExpLevelUp",
        Rc::new(|c: &mut NativeCall<'_>| {
            let wpc = c.this.unwrap();
            let pri = scalar_object_opt(c.vm, wpc, "PlayerReplicationInfo", "ExpLevelUp")?.unwrap();
            let pri_c = c.vm.space.heap.get(pri)?.class;
            let p_lvl = c.vm.space.prop(pri_c, "ExpLevel").unwrap();
            let p_next = c.vm.space.prop(pri_c, "ExpPointsNextLevelAt").unwrap();
            let lvl = scalar_int(c.vm, pri, "ExpLevel", "ExpLevelUp")?;
            c.vm.space.write(pri, PropAddr::scalar(p_lvl), Value::Int(lvl + 1))?;
            c.vm.space.write(pri, PropAddr::scalar(p_next), Value::Int(10000))?;
            Ok(Value::None)
        }),
    )
    .unwrap();

    let def_o = vm.space.alloc(obj_cls, "Def", None, Origin::Runtime).unwrap();
    let pcls_o = vm.space.alloc(obj_cls, "PCls", None, Origin::Runtime).unwrap();
    let pri_clean = vm.space.alloc(pri_cls, "PriClean", None, Origin::Runtime).unwrap();
    let pool_skip = load(&mut vm, "WillowGame.Pool_SkipLastCur");
    set(&mut vm, lvl_wpc_o, "PlayerReplicationInfo", Value::Object(Some(pri_clean)));
    set(&mut vm, lvl_wpc_o, "PlayerClass", Value::Object(Some(pcls_o)));
    set(&mut vm, lvl_wpc_o, "bSuppressCoopLevelUpDing", Value::Bool(false));
    set(&mut vm, pri_clean, "ExpLevel", Value::Int(1));
    set(&mut vm, pri_clean, "ExpPointsNextLevelAt", Value::Int(300));
    set(&mut vm, pri_clean, "LevelUpCount", Value::Int(0));
    set(&mut vm, pool_skip, "Definition", Value::Object(Some(def_o)));
    set(&mut vm, pool_skip, "Owner", Value::Object(Some(lvl_wpc_o)));
    set(&mut vm, pool_skip, "CurrentValue", Value::Float(500.0));

    let err_lvl = apply_exp_points_to_exp_level_off(&mut vm, pool_skip, false).unwrap_err();
    match err_lvl {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.starts_with("stopped after partial writes: "), "{n}");
            assert!(n.what.contains(POST_LEVEL_UP_NOTIFICATION), "{n}");
        }
        other => panic!("unsuppressed level-up with skipped LastCurrentValue must reach post-LevelUpCount NotRead, got {other:?}"),
    }
    assert_eq!(get(&vm, pri_clean, "ExpLevel"), Value::Int(2));
    assert_eq!(get(&vm, pri_clean, "LevelUpCount"), Value::Int(1));

    // --- Finding 5 Case B: skipped LevelUpCount on unmet threshold succeeds cleanly ---
    let pri_skip = load(&mut vm, "WillowGame.PRI_SkipLvlCount");
    let pool_clean = vm.space.alloc(pool_cls, "PoolClean", None, Origin::Runtime).unwrap();
    set(&mut vm, lvl_wpc_o, "PlayerReplicationInfo", Value::Object(Some(pri_skip)));
    set(&mut vm, lvl_wpc_o, "bSuppressCoopLevelUpDing", Value::Bool(true));
    set(&mut vm, pri_skip, "ExpLevel", Value::Int(1));
    set(&mut vm, pri_skip, "ExpPointsNextLevelAt", Value::Int(1000));
    set(&mut vm, pool_clean, "Definition", Value::Object(Some(def_o)));
    set(&mut vm, pool_clean, "Owner", Value::Object(Some(lvl_wpc_o)));
    set(&mut vm, pool_clean, "CurrentValue", Value::Float(250.0));
    set(&mut vm, pool_clean, "MinValue", Value::Float(0.0));
    set(&mut vm, pool_clean, "MaxValue", Value::Float(1000.0));
    set(&mut vm, pool_clean, "LastCurrentValue", Value::Float(100.0));
    set(&mut vm, pool_clean, "bCreatedAndNotModified", Value::Bool(true));

    apply_exp_points_to_exp_level_off(&mut vm, pool_clean, false).unwrap();
    assert_eq!(get(&vm, lvl_wpc_o, "bSuppressCoopLevelUpDing"), Value::Bool(false));
    assert_eq!(get(&vm, pool_clean, "bCreatedAndNotModified"), Value::Bool(false));
    assert_eq!(get(&vm, pool_clean, "LastCurrentValue"), Value::Float(250.0));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Installed `--slice-gate` L3/L5 regression (Runner R JOB 159 `c106`):
/// - Cold (`Origin::Resource`) `AttributeInitializationDefinition` and `AttributeDefinitionBase` handles in
///   `GlobalsDefinition.BaseEnemyExperienceFormula` and `GlobalsDefinition.ExpPointsRequiredForLevel` are lazy-loaded
///   by `AttributeSystem::evaluate_init` inside `XpMarks` tracking rather than refused upfront as unloaded.
/// - A cold formula whose decoded property was skipped still refuses `NotRead` once loaded.
/// - `resolve_balanced_actor_tables` (Off only) loads `Engine.IBalancedActor`, resolves interface tables, and warms
///   `GetExpLevel` on `WillowGame.WillowAIPawn` and `WillowGame.WillowPlayerController` so
///   `preflight_balanced_exp_level_off` succeeds load-free at runtime.
#[test]
fn cold_formula_definitions_lazy_load_and_resolve_balanced_actor_tables() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::PackageBuilder;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "ow-combat-xp-cold-formula-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let float_bytes = |v: f32| v.to_le_bytes().to_vec();
    let struct_tag = |p: &mut PackageBuilder, prop_name: &str, struct_name: &str, inner: &[u8]| -> Vec<u8> {
        p.struct_tag(prop_name, struct_name, inner)
    };
    let init_struct_bytes = |p: &mut PackageBuilder,
                             base_const: f32,
                             base_attr: i32,
                             init_def: i32,
                             scale_const: f32,
                             none: &[u8]|
     -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(p.tag("BaseValueConstant", "FloatProperty", &float_bytes(base_const)));
        if base_attr != 0 {
            body.extend(p.object_tag("BaseValueAttribute", base_attr));
        }
        if init_def != 0 {
            body.extend(p.object_tag("InitializationDefinition", init_def));
        }
        body.extend(p.tag("BaseValueScaleConstant", "FloatProperty", &float_bytes(scale_const)));
        body.extend_from_slice(none);
        body
    };

    let (core_bytes, engine_bytes, gbx_bytes, wg_bytes) = {
        let mut core = ScriptToy::with_imports(&["Class"]);
        real_class(&mut core, "Object", 0, 1, 2, &[]);

        let mut gbx = ScriptToy::with_imports(&["Class"]);
        let core_pkg_g = gbx.p.add_import("Core", "Package", 0, "Core");
        let g_obj = gbx.p.add_import("Core", "Class", core_pkg_g, "Object");
        let no_ctx_c = gbx.class("NoContextNeededAttributeContextResolver", g_obj);
        let none_g = gbx.none.clone();
        let mut cr_body = ints(&[0]);
        cr_body.extend_from_slice(&none_g);
        gbx.p.add_export(no_ctx_c, "CR_NoCtx", cr_body);

        let mut eng = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "ArrayProperty",
            "StructProperty",
            "IntProperty",
            "FloatProperty",
            "ByteProperty",
            "BoolProperty",
            "Function",
        ]);
        let core_pkg_e = eng.p.add_import("Core", "Package", 0, "Core");
        let obj_c = eng.p.add_import("Core", "Class", core_pkg_e, "Object");
        let gbx_pkg_e = eng.p.add_import("Core", "Package", 0, "GearboxFramework");
        let wg_pkg_e = eng.p.add_import("Core", "Package", 0, "WillowGame");

        let init_s = toy_struct(&mut eng, 0, "AttributeInitializationData", None);
        eng.prop("Float", init_s, "BaseValueConstant", 0, 0);
        eng.prop("Object", init_s, "BaseValueAttribute", 0, obj_c);
        eng.prop("Object", init_s, "InitializationDefinition", 0, obj_c);
        eng.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);

        let formula_s = toy_struct(&mut eng, 0, "BalanceFormula", None);
        eng.prop("Bool", formula_s, "bEnabled", 0, 0);
        for n in ["Multiplier", "Level", "Power", "Offset"] {
            eng.prop("Struct", formula_s, n, 0, init_s);
        }
        let cond_s = toy_struct(&mut eng, 0, "ConditionalInitializationExpressions", None);
        eng.prop("Bool", cond_s, "bEnabled", 0, 0);
        eng.prop("Struct", cond_s, "DefaultBaseValue", 0, init_s);

        let var_s = toy_struct(&mut eng, 0, "Variance", None);
        eng.prop("Bool", var_s, "bEnabled", 0, 0);
        eng.prop("Struct", var_s, "LowerBound", 0, init_s);
        eng.prop("Struct", var_s, "UpperBound", 0, init_s);
        eng.prop("Bool", var_s, "bUseIntegerRandomization", 0, 0);

        let range_s = toy_struct(&mut eng, 0, "Range", None);
        eng.prop("Bool", range_s, "bEnableMinValueRestriction", 0, 0);
        eng.prop("Struct", range_s, "MinValue", 0, init_s);
        eng.prop("Bool", range_s, "bEnableMaxValueRestriction", 0, 0);
        eng.prop("Struct", range_s, "MaxValue", 0, init_s);

        let init_def_c = eng.class("AttributeInitializationDefinition", obj_c);
        eng.prop("Struct", init_def_c, "ValueFormula", 0, formula_s);
        eng.prop("Struct", init_def_c, "ConditionalInitialization", 0, cond_s);
        eng.prop("Struct", init_def_c, "RandomVariance", 0, var_s);
        eng.prop("Struct", init_def_c, "RangeRestriction", 0, range_s);
        eng.prop("Byte", init_def_c, "BaseValueMode", 0, 0);
        eng.prop("Byte", init_def_c, "RoundingMode", 0, 0);

        let attr_c = eng.class("AttributeDefinitionBase", obj_c);
        toy_array_of(&mut eng, attr_c, "ContextResolverChain", "Object", obj_c);
        toy_array_of(&mut eng, attr_c, "ValueResolverChain", "Object", obj_c);

        // Cold attribute reading global slot 0 via cross-package cold resolvers.
        let imp_cr = eng.p.add_import(
            "GearboxFramework",
            "NoContextNeededAttributeContextResolver",
            gbx_pkg_e,
            "CR_NoCtx",
        );
        let imp_vr = eng.p.add_import("WillowGame", "GlobalAttributeValueResolver", wg_pkg_e, "VR_Slot0");
        let none_e = eng.none.clone();
        let mut attr_body = ints(&[0]);
        attr_body.extend(eng.p.array_tag("ContextResolverChain", 1, &imp_cr.to_le_bytes()));
        attr_body.extend(eng.p.array_tag("ValueResolverChain", 1, &imp_vr.to_le_bytes()));
        attr_body.extend_from_slice(&none_e);
        let attr_exp = eng.p.add_export(attr_c, "Attr_ColdSlot0", attr_body);

        // Cold kill XP formula: 10.0 * (5.0^1.0 + 4.0) = 90.0 (BaseValueMode = 0 replaces base).
        let mut kf_inner = Vec::new();
        kf_inner.extend(eng.p.bool_tag("bEnabled", true));
        let m_bytes = init_struct_bytes(&mut eng.p, 10.0, 0, 0, 1.0, &none_e);
        let l_bytes = init_struct_bytes(&mut eng.p, 5.0, 0, 0, 1.0, &none_e);
        let p_bytes = init_struct_bytes(&mut eng.p, 1.0, 0, 0, 1.0, &none_e);
        let o_bytes = init_struct_bytes(&mut eng.p, 4.0, 0, 0, 1.0, &none_e);
        kf_inner.extend(struct_tag(&mut eng.p, "Multiplier", "AttributeInitializationData", &m_bytes));
        kf_inner.extend(struct_tag(&mut eng.p, "Level", "AttributeInitializationData", &l_bytes));
        kf_inner.extend(struct_tag(&mut eng.p, "Power", "AttributeInitializationData", &p_bytes));
        kf_inner.extend(struct_tag(&mut eng.p, "Offset", "AttributeInitializationData", &o_bytes));
        kf_inner.extend_from_slice(&none_e);
        let mut kill_def_body = ints(&[0]);
        kill_def_body.extend(struct_tag(&mut eng.p, "ValueFormula", "BalanceFormula", &kf_inner));
        kill_def_body.extend_from_slice(&none_e);
        eng.p.add_export(init_def_c, "Init_ColdKillXp", kill_def_body);

        // Cold level-requirement curve: 100.0 * (slot0^1.0 + 0.0) -> Level 1 = 100, Level 5 = 500 -> diff = 400.
        let mut lf_inner = Vec::new();
        lf_inner.extend(eng.p.bool_tag("bEnabled", true));
        let lm_bytes = init_struct_bytes(&mut eng.p, 100.0, 0, 0, 1.0, &none_e);
        let ll_bytes = init_struct_bytes(&mut eng.p, 0.0, attr_exp, 0, 1.0, &none_e);
        let lp_bytes = init_struct_bytes(&mut eng.p, 1.0, 0, 0, 1.0, &none_e);
        let lo_bytes = init_struct_bytes(&mut eng.p, 0.0, 0, 0, 1.0, &none_e);
        lf_inner.extend(struct_tag(&mut eng.p, "Multiplier", "AttributeInitializationData", &lm_bytes));
        lf_inner.extend(struct_tag(&mut eng.p, "Level", "AttributeInitializationData", &ll_bytes));
        lf_inner.extend(struct_tag(&mut eng.p, "Power", "AttributeInitializationData", &lp_bytes));
        lf_inner.extend(struct_tag(&mut eng.p, "Offset", "AttributeInitializationData", &lo_bytes));
        lf_inner.extend_from_slice(&none_e);
        let mut lvl_def_body = ints(&[0]);
        lvl_def_body.extend(struct_tag(&mut eng.p, "ValueFormula", "BalanceFormula", &lf_inner));
        lvl_def_body.extend_from_slice(&none_e);
        eng.p.add_export(init_def_c, "Init_ColdLevelCurve", lvl_def_body);

        // Cold formula with decode-skipped RandomVariance.
        let mut skip_body = ints(&[0]);
        skip_body.extend(eng.p.tag("RandomVariance", "IntProperty", &ints(&[1, 2])));
        skip_body.extend_from_slice(&none_e);
        eng.p.add_export(init_def_c, "Init_ColdSkipVariance", skip_body);

        // Engine.IBalancedActor interface for resolve_balanced_actor_tables test.
        let _iface = real_class(&mut eng, "IBalancedActor", obj_c, obj_c, INTERFACE_FLAG, &[]);

        // Synthetic WillowGame.upk with GlobalsDefinition, WillowGlobals, GlobalAttributeValueResolver,
        // WillowAIPawn, and WillowPlayerController.
        let mut wg = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "StructProperty",
            "IntProperty",
            "FloatProperty",
            "ByteProperty",
            "Function",
        ]);
        let core_pkg_w = wg.p.add_import("Core", "Package", 0, "Core");
        let w_obj = wg.p.add_import("Core", "Class", core_pkg_w, "Object");
        let eng_pkg_w = wg.p.add_import("Core", "Package", 0, "Engine");
        let w_iface = wg.p.add_import("Core", "Class", eng_pkg_w, "IBalancedActor");
        let w_init = toy_struct(&mut wg, 0, "AttributeInitializationData", None);
        wg.prop("Float", w_init, "BaseValueConstant", 0, 0);
        wg.prop("Object", w_init, "BaseValueAttribute", 0, w_obj);
        wg.prop("Object", w_init, "InitializationDefinition", 0, w_obj);
        wg.prop("Float", w_init, "BaseValueScaleConstant", 0, 0);

        let vr_c = wg.class("GlobalAttributeValueResolver", w_obj);
        wg.prop("Byte", vr_c, "GlobalAttribute", 0, 0);
        let none_w = wg.none.clone();
        let mut vr_body = ints(&[0]);
        vr_body.extend_from_slice(&none_w);
        wg.p.add_export(vr_c, "VR_Slot0", vr_body);

        let gdef_c = wg.class("GlobalsDefinition", w_obj);
        wg.prop("Struct", gdef_c, "BaseEnemyExperienceFormula", 0, w_init);
        wg.prop("Struct", gdef_c, "ExpPointsRequiredForLevel", 0, w_init);

        let wg_c = wg.class("WillowGlobals", w_obj);
        wg.prop("Object", wg_c, "TheGlobalsDefinition", 0, w_obj);

        let ai_c = real_class(&mut wg, "WillowAIPawn", w_obj, w_obj, 2, &[w_iface]);
        let wpc_c = real_class(&mut wg, "WillowPlayerController", w_obj, w_obj, 2, &[w_iface]);
        let spec = FunctionSpec::new(NATIVE_FN_FLAGS, "GetExpLevel");
        wg.function(ai_c, "GetExpLevel", &[], Some(("Int", 0)), &[], &spec, |_| None);
        wg.function(wpc_c, "GetExpLevel", &[], Some(("Int", 0)), &[], &spec, |_| None);

        // Cooked GlobalsDefinition exports referencing Engine.Init_ColdKillXp / Init_ColdLevelCurve /
        // Init_ColdSkipVariance as cross-package imports so loading GlobalsDefinition leaves all three formula
        // objects as genuine cold (`Origin::Resource`) DefStore handles — exact replica of `--slice-gate`!
        let imp_kill = wg.p.add_import("Engine", "AttributeInitializationDefinition", eng_pkg_w, "Init_ColdKillXp");
        let imp_lvl = wg.p.add_import("Engine", "AttributeInitializationDefinition", eng_pkg_w, "Init_ColdLevelCurve");
        let imp_skip = wg.p.add_import("Engine", "AttributeInitializationDefinition", eng_pkg_w, "Init_ColdSkipVariance");

        let mut gd_body = ints(&[0]);
        let kill_s = init_struct_bytes(&mut wg.p, 0.0, 0, imp_kill, 1.0, &none_w);
        let lvl_s = init_struct_bytes(&mut wg.p, 0.0, 0, imp_lvl, 1.0, &none_w);
        gd_body.extend(struct_tag(&mut wg.p, "BaseEnemyExperienceFormula", "AttributeInitializationData", &kill_s));
        gd_body.extend(struct_tag(&mut wg.p, "ExpPointsRequiredForLevel", "AttributeInitializationData", &lvl_s));
        gd_body.extend_from_slice(&none_w);
        wg.p.add_export(gdef_c, "Globals_ColdTest", gd_body);

        let mut gd_skip_body = ints(&[0]);
        let skip_s = init_struct_bytes(&mut wg.p, 50.0, 0, imp_skip, 1.0, &none_w);
        gd_skip_body.extend(struct_tag(&mut wg.p, "BaseEnemyExperienceFormula", "AttributeInitializationData", &skip_s));
        gd_skip_body.extend_from_slice(&none_w);
        wg.p.add_export(gdef_c, "Globals_ColdSkipTest", gd_skip_body);

        (core.build(), eng.build(), gbx.build(), wg.build())
    };

    let open_vm = |mode: ParityMode| {
        let defs = DefStore::from_synthetic(
            &dir,
            &[
                ("Core.upk", core_bytes.as_slice()),
                ("Engine.upk", engine_bytes.as_slice()),
                ("GearboxFramework.upk", gbx_bytes.as_slice()),
                ("WillowGame.upk", wg_bytes.as_slice()),
            ],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::standard().unwrap()), mode)
    };

    let mut vm = open_vm(ParityMode::Off);
    let wg_cls = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let ai_cls = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let wg_o = vm.space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
    let gdef_o = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Globals_ColdTest").unwrap())
        .unwrap()
        .unwrap();
    let gdef_skip_o = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.Globals_ColdSkipTest").unwrap())
        .unwrap()
        .unwrap();
    let wpc_o = vm.space.alloc(wpc_cls, "Wpc", None, Origin::Runtime).unwrap();
    let ai_o = vm.space.alloc(ai_cls, "Ai", None, Origin::Runtime).unwrap();
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(wg_o);
    let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let read_init_def = |vm: &Vm, gd: ObjRef, prop_name: &str| -> ObjRef {
        let cls = vm.space.heap.get(gd).unwrap().class;
        let p = vm.space.prop(cls, prop_name).unwrap();
        let val = vm.space.read(gd, PropAddr::scalar(p)).unwrap();
        ow_attr::eval::init_data(&vm.space, val)
            .unwrap()
            .initialization_definition
            .expect("expected InitializationDefinition handle")
    };
    set(&mut vm, wg_o, "TheGlobalsDefinition", Value::Object(Some(gdef_o)));

    // 1. Cold BaseEnemyExperienceFormula (unloaded Origin::Resource handle) lazy-loads and evaluates cleanly.
    let cold_kill = read_init_def(&vm, gdef_o, "BaseEnemyExperienceFormula");
    assert!(vm.defs.is_unloaded(&vm.space, cold_kill), "kill formula handle must start cold");
    let xp = calculate_experience_points_for_kill_off(&mut vm, Some(wpc_o), Some(ai_o), false, None, None).unwrap();
    assert!((xp - 90.0).abs() < 1e-5, "expected 90.0 from cold kill XP formula, got {xp}");
    assert!(!vm.defs.is_unloaded(&vm.space, cold_kill), "kill formula handle must now be loaded");

    // 2. Cold ExpPointsRequiredForLevel (with cold nested AttributeDefinitionBase) lazy-loads and evaluates cleanly.
    let cold_lvl = read_init_def(&vm, gdef_o, "ExpPointsRequiredForLevel");
    assert!(vm.defs.is_unloaded(&vm.space, cold_lvl), "level curve handle must start cold");
    let req = get_exp_points_required_for_level_off(&mut vm, wpc_o, 5).unwrap();
    assert_eq!(req, 400, "expected 500 - 100 = 400 from cold level curve");
    assert!(!vm.defs.is_unloaded(&vm.space, cold_lvl), "level curve handle must now be loaded");

    // 3. Cold formula with a decode-skipped property still refuses NotRead once loaded.
    let cold_skip = read_init_def(&vm, gdef_skip_o, "BaseEnemyExperienceFormula");
    assert!(vm.defs.is_unloaded(&vm.space, cold_skip), "skipped formula handle must start cold");
    set(&mut vm, wg_o, "TheGlobalsDefinition", Value::Object(Some(gdef_skip_o)));
    let err_skip = calculate_experience_points_for_kill_off(&mut vm, None, None, false, None, None).unwrap_err();
    assert!(
        matches!(err_skip, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("RandomVariance")),
        "cold decode-skipped formula must still refuse NotRead: {err_skip:?}"
    );

    // 4. resolve_balanced_actor_tables: before set-up -> NotRead (IBalancedActor not loaded / unresolved);
    // after set-up -> preflight_balanced_exp_level_off succeeds load-free on both WillowAIPawn and WPC.
    assert!(matches!(
        preflight_balanced_exp_level_off(&vm, ai_o, WHAT_AWARD),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    let log_before = vm.log.len();
    let resolved = resolve_balanced_actor_tables(&mut vm).unwrap();
    assert!(resolved >= 2, "expected at least 2 interface entries resolved, got {resolved}");
    assert!(
        vm.log[log_before..].iter().any(|l| l.starts_with(BALANCED_ACTOR_TABLES_INPUT) && l.contains("WillowAIPawn")),
        "expected WillowAIPawn harness log line: {:?}",
        &vm.log[log_before..]
    );
    assert!(
        vm.log[log_before..]
            .iter()
            .any(|l| l.starts_with(BALANCED_ACTOR_TABLES_INPUT) && l.contains("WillowPlayerController")),
        "expected WillowPlayerController harness log line: {:?}",
        &vm.log[log_before..]
    );
    let f_ai = vm.find_loaded_method(ai_cls, "GetExpLevel", None).unwrap().unwrap();
    let f_wpc = vm.find_loaded_method(wpc_cls, "GetExpLevel", None).unwrap().unwrap();
    vm.register_native_for(f_ai, Rc::new(|_| Ok(Value::Int(6)))).unwrap();
    vm.register_native_for(f_wpc, Rc::new(|_| Ok(Value::Int(8)))).unwrap();
    let got_ai = preflight_balanced_exp_level_off(&vm, ai_o, WHAT_AWARD).unwrap().unwrap();
    let got_wpc = preflight_balanced_exp_level_off(&vm, wpc_o, WHAT_AWARD).unwrap().unwrap();
    assert_eq!(call_balanced_exp_level_off(&mut vm, ai_o, got_ai, WHAT_AWARD).unwrap(), 6);
    assert_eq!(call_balanced_exp_level_off(&mut vm, wpc_o, got_wpc, WHAT_AWARD).unwrap(), 8);

    // Reference mode: resolve_balanced_actor_tables is a complete no-op.
    let mut vm_ref = open_vm(ParityMode::Reference);
    let ref_log = vm_ref.log.len();
    assert_eq!(resolve_balanced_actor_tables(&mut vm_ref).unwrap(), 0);
    assert_eq!(vm_ref.log.len(), ref_log);

    let _ = std::fs::remove_dir_all(&dir);
}
