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
    let actor = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();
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
    vm.space.classes.define("WillowGame.BalanceModifierDefinition", Some(object), bm_props).unwrap();
    // Minimal BalanceModifierDefinition missing both BalanceModifiers and ModifierToXPGained... (HIGH-1 test).
    vm.space.classes.define("Test.EmptyBalanceModifierDefinition", Some(object), vec![]).unwrap();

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
        decl(&mut vm, "PlayThroughBasedBalanceModifiers", PropKind::Array(Box::new(o.clone()))),
    ];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), wg_props).unwrap();
    let no_mods_wg_props = vec![decl(&mut vm, "TheGlobalsDefinition", o.clone())];
    vm.space
        .classes
        .define("Test.NoModsWillowGlobals", Some(object), no_mods_wg_props)
        .unwrap();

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
    let pc_cls = vm.space.classes.define("Engine.PlayerController", Some(ctrl_cls), vec![]).unwrap();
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

    // 6. Killer in vehicle killing on-foot enemy applies VehicleVSCharacterExpModifier (0.4): 100 * 0.4 * 1.25 = 50.0.
    x.set(pawn, "DrivenVehicle", Value::Object(Some(veh)));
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

    // 3. pt = 2 with slot 2 pointing to BalanceModifierDefinition declaring no BalanceModifiers -> NotRead.
    let empty_bm = x.make("Test.EmptyBalanceModifierDefinition");
    x.set(
        x.wg,
        "PlayThroughBasedBalanceModifiers",
        Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(empty_bm))]),
    );
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // 4. pt = 0 with player_level = 50 and empty_bm missing ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs -> NotRead.
    x.set(x.gri, "CurrentPlaythrough", Value::Int(0));
    x.set(pri, "ExpLevel", Value::Int(50));
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // 5. pt = 1 with player_level = 50 and slot 2 == None -> NotRead.
    x.set(x.gri, "CurrentPlaythrough", Value::Int(1));
    x.set(x.wg, "PlayThroughBasedBalanceModifiers", Value::array(vec![Value::Object(None)]));
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // 6. WillowGlobals declares no PlayThroughBasedBalanceModifiers -> NotRead.
    let no_mods_wg = x.make("Test.NoModsWillowGlobals");
    x.set(no_mods_wg, "TheGlobalsDefinition", Value::Object(Some(x.gdef)));
    x.vm.service::<ow_world::query::WorldQuery>().unwrap().borrow_mut().set_globals(no_mods_wg);
    assert!(matches!(
        x.vm.call(x.fn_award, None, vec![Value::Float(100.0), Value::Object(Some(wpc)), Value::Object(Some(enemy))]),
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

    // MED-4: ApplyExpPointsToExpLevel(false) runs multi-level loop: 1 -> 2 -> 3, updates next-at to 1500, LevelUpCount += 1,
    // NEVER writes MaxValue (stays 42.0!), clears bCreatedAndNotModified, and snapshots Last*Value!
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(3));
    assert_eq!(x.get(pri, "GeneralSkillPoints"), Value::Int(2));
    assert_eq!(x.get(pri, "SpecialistSkillPoints"), Value::Int(2));
    assert_eq!(x.get(pri, "ExpPointsNextLevelAt"), Value::Int(1500));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(1));
    assert_eq!(x.get(pool, "MaxValue"), Value::Float(42.0), "MED-4: MaxValue must NOT be written");
    assert_eq!(x.get(pool, "bCreatedAndNotModified"), Value::Bool(false));
    assert_eq!(x.get(pool, "LastCurrentValue"), Value::Float(1100.0));
    assert_eq!(x.get(pool, "LastMinValue"), Value::Float(0.0));
    assert_eq!(x.get(pool, "LastMaxValue"), Value::Float(42.0));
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

    // Cap clamping: huge ExpEarn clamps CurrentValue at req(50) = 249900; ApplyExpPointsToExpLevel stops at level 50.
    let cap = get_exp_points_required_for_level_off(&mut x.vm, wpc, 50).unwrap();
    assert_eq!(cap, 249_900);
    x.set(pool, "ExpAllPointsScale", Value::Float(1.0));
    x.set(pool, "ExpCombatPointsScale", Value::Float(1.0));
    x.vm.call(x.fn_earn, Some(wpc), vec![Value::Int(1_000_000), Value::Byte(0), Value::Byte(EXPERIENCE_GENERIC)]).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(cap as f32));
    x.vm.call(x.fn_apply, Some(pool), vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(pri, "ExpLevel"), Value::Int(50));
    assert_eq!(x.get(pri, "LevelUpCount"), Value::Int(2));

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

    // 1. Byte MinEffectiveLevel reads cleanly via struct_scalar_int.
    let bm_val = Value::Struct(Rc::new(ow_object::value::StructValue {
        ty: bm_struct,
        fields: vec![Value::Byte(50), Value::Float(1.5)],
    }));
    assert_eq!(struct_scalar_int(&vm, &bm_val, "MinEffectiveLevel", WHAT_AWARD).unwrap(), 50);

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
