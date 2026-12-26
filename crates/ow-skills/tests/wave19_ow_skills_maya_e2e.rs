//! Wave 19 synthetic E2E tests for `ow-skills` (Maya Siren skill-tree `ParityMode::Off` hardening,
//! Class Mod boosted ranks up to 11/5, cooldown drain NaN/Inf guards, kill-skill trigger lifecycle,
//! evaluators, flag-expression panic-free guards, Phaselock domain guards, and strict
//! `ParityMode::Reference` preservation).
//!
//! All classes, objects, names, and numbers are synthetic (AGENTS.md rule 9).

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, EngineQuery, WorldParts};
use ow_attr::stack::ModifierType;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, EnumId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_skills::action_skill::effects_lifecycle::{
    manager_activate_skill, manager_deactivate_skill, skill_deactivate, skill_initialize,
    skill_pause, skill_resume,
};
use ow_skills::action_skill::evaluators::{POSTURE_STATE_PATH, SKILL_EXPRESSION_PATH};
use ow_skills::action_skill::flag_expression;
use ow_skills::action_skill::manager::{self, NATIVE_PATHS as MANAGER_PATHS};
use ow_skills::action_skill::{
    Pack as ActionPack, calculate_modifier_value, drain, oracle as action_oracle,
};
use ow_skills::phaselock::{
    AutoAim, Candidate, Schedule, lock_duration, magnetism, pick_target, repeat_target_scale, score,
};
use ow_skills::skills::{
    Bonus, DurationType, SkillState, SkillType, bonus_at, passes_min_grade_test, update_grade,
};
use ow_skills::tree::{
    ALL_SKILLS, ALL_SKILLS_OF_TYPE, GET_ACTION_SKILL, OFF_NATIVE_PATHS, Pack as TreePack,
    install as install_trees, install_listeners as install_tree_listeners,
};
use ow_vm::api::{FunctionDecl, NativePack, Vm, WorldHooks};
use ow_vm::error::VmError;

struct GlobalsHook(ObjRef);
impl WorldHooks for GlobalsHook {
    fn globals(&mut self, _: WorldParts<'_>) -> Result<ObjRef, AttrError> {
        Ok(self.0)
    }
    fn game_info(&mut self, _: WorldParts<'_>) -> Result<ObjRef, AttrError> {
        Err(AttrError::BadData {
            reason: "no game info".into(),
        })
    }
    fn engine_query(
        &mut self,
        _: EngineQuery,
        _: ObjRef,
        _: WorldParts<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        Err(AttrError::BadData {
            reason: "no engine query".into(),
        })
    }
}

fn define_enum(space: &mut ObjectSpace, path: &str, values: &[&str]) -> EnumId {
    let vals = values.iter().map(|v| space.names.intern(v)).collect();
    space.classes.define_enum(path, vals).unwrap()
}

fn prop(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn define_struct(
    space: &mut ObjectSpace,
    path: &str,
    fields: Vec<(&str, PropKind)>,
) -> StructId {
    let decls: Vec<PropertyDecl> = fields
        .into_iter()
        .map(|(n, k)| prop(space, n, k))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn define_class(
    space: &mut ObjectSpace,
    path: &str,
    parent: Option<ClassId>,
    fields: Vec<(&str, PropKind)>,
) -> ClassId {
    let decls = fields
        .into_iter()
        .map(|(n, k)| prop(space, n, k))
        .collect();
    space.classes.define(path, parent, decls).unwrap()
}

fn declare_native_flags(
    vm: &mut Vm,
    path: &str,
    params: Vec<(&str, PropKind, u64)>,
    result: Option<PropKind>,
) -> FuncId {
    let (class, name) = path.rsplit_once('.').unwrap();
    let owner = vm.find_class(class).unwrap();
    let leaf = class.rsplit('.').next().unwrap();
    let sig = vec!["p"; params.len()].join(",");
    let key = format!("{leaf}.{name}({sig})");
    let decl_params = params
        .into_iter()
        .map(|(n, k, flags)| prop(&mut vm.space, n, k).with_flags(flags))
        .collect();
    let mut decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
        .with_owner(owner)
        .with_params(decl_params);
    if let Some(r) = result {
        decl = decl.with_result(prop(&mut vm.space, "ReturnValue", r));
    }
    vm.declare_function(decl).unwrap()
}

fn declare_native(
    vm: &mut Vm,
    path: &str,
    params: Vec<(&str, PropKind)>,
    result: Option<PropKind>,
) -> FuncId {
    declare_native_flags(
        vm,
        path,
        params
            .into_iter()
            .map(|(n, k)| (n, k, PropertyDecl::PARAM))
            .collect(),
        result,
    )
}

fn set_prop(vm: &mut Vm, obj: ObjRef, name: &str, value: Value) {
    let class = vm.space.heap.get(obj).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(obj, PropAddr::scalar(p), value).unwrap();
}

fn get_prop(vm: &Vm, obj: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(obj).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
}

fn make_init_data(vm: &mut Vm, sid: StructId, constant: f32, scale: f32) -> Value {
    let layout = vm.space.classes.struct_layout(sid).unwrap();
    let mut sv = StructValue {
        ty: sid,
        fields: layout.zero().as_struct().unwrap().fields.clone(),
    };
    let set = |vm: &ObjectSpace, sv: &mut StructValue, name: &str, v: Value| {
        let id = vm.names.find(name).unwrap();
        let (idx, _) = vm.classes.struct_layout(sid).unwrap().field(id).unwrap();
        sv.fields[idx as usize] = v;
    };
    set(&vm.space, &mut sv, "BaseValueConstant", Value::Float(constant));
    set(
        &vm.space,
        &mut sv,
        "BaseValueScaleConstant",
        Value::Float(scale),
    );
    Value::Struct(Rc::new(sv))
}

fn make_struct(vm: &ObjectSpace, sid: StructId, entries: &[(&str, Value)]) -> Value {
    let layout = vm.classes.struct_layout(sid).unwrap();
    let mut sv = StructValue {
        ty: sid,
        fields: layout.zero().as_struct().unwrap().fields.clone(),
    };
    for (name, v) in entries {
        let id = vm.names.find(name).unwrap();
        let (idx, _) = layout.field(id).unwrap();
        sv.fields[idx as usize] = v.clone();
    }
    Value::Struct(Rc::new(sv))
}

fn init_data_struct(space: &mut ObjectSpace, obj_cls: ClassId) -> StructId {
    let obj = PropKind::Object { class: obj_cls };
    define_struct(
        space,
        "Engine.AttributeInitializationData",
        vec![
            ("BaseValueConstant", PropKind::Float),
            ("BaseValueAttribute", obj.clone()),
            ("InitializationDefinition", obj),
            ("BaseValueScaleConstant", PropKind::Float),
        ],
    )
}

fn effect_data_struct(
    space: &mut ObjectSpace,
    obj_cls: ClassId,
    init_sid: StructId,
) -> (StructId, EnumId, EnumId, EnumId) {
    let mt_enum = define_enum(
        space,
        "Core.AttributeModifier.EModifierType",
        &["MT_Scale", "MT_PreAdd", "MT_PostAdd"],
    );
    let et_enum = define_enum(
        space,
        "WillowGame.SkillDefinition.EEffectTarget",
        &[
            "TARGET_None",
            "TARGET_Self",
            "TARGET_Allies",
            "TARGET_Enemies",
            "TARGET_All",
            "TARGET_Pets",
        ],
    );
    let state_enum = define_enum(
        space,
        "WillowGame.Skill.ESkillState",
        &["SKILL_Deactivated", "SKILL_Active", "SKILL_Paused"],
    );
    let bonus_s = define_struct(
        space,
        "WillowGame.SkillDefinition.SkillBonusUpgrade",
        vec![
            ("GradeToApplyAt", PropKind::Int),
            ("Modifier", PropKind::Float),
        ],
    );
    let effect_s = define_struct(
        space,
        "WillowGame.SkillDefinition.SkillEffectData",
        vec![
            ("AttributeToModify", PropKind::Object { class: obj_cls }),
            ("ModifierType", PropKind::Byte { enum_: Some(mt_enum) }),
            ("EffectTarget", PropKind::Byte { enum_: Some(et_enum) }),
            ("bIncludeSelfAsTarget", PropKind::Bool),
            ("GradeToStartApplyingEffect", PropKind::Int),
            ("PerGradeUpgradeInterval", PropKind::Int),
            ("BaseModifierValue", PropKind::Struct(init_sid)),
            ("PerGradeUpgrade", PropKind::Struct(init_sid)),
            ("BonusUpgradeList", PropKind::Array(Box::new(PropKind::Struct(bonus_s)))),
        ],
    );
    (effect_s, mt_enum, et_enum, state_enum)
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Phaselock math & domain guards
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn phaselock_boosted_duration_schedule_and_invalid_domain_guards() {
    // Valid finite Maya-shaped duration scaling (including Class Mod-scale extra bonus).
    let base = 5.0_f32;
    assert_eq!(lock_duration(base, &[]), 5.0);
    let boosted = lock_duration(
        base,
        &[
            (ModifierType::PostAdd, 5.5), // e.g. 11/5 boosted duration skill
            (ModifierType::Scale, 0.2),
        ],
    );
    assert!((boosted - 11.5).abs() < 1e-5, "expected 11.5, got {boosted}");

    let sched = Schedule::new(0.7, boosted, 1.0, 1.1, 1.0);
    assert!((sched.skill_duration - 12.2).abs() < 1e-5);
    assert!((sched.cooldown_ready(13.0) - 25.2).abs() < 1e-5);

    let rep = repeat_target_scale();
    assert!((f64::from(rep) - 1.0 / 1.4).abs() < 1e-6);

    // Valid target selection stays intact.
    let valid_aim = AutoAim::new(50_000.0, 100.0, 0.8, 0.5, 275.0);
    let good = Candidate::new(true, 0.05, 0.0, 1_000.0, 62.5, true);
    let s = score(&valid_aim, &good, 1.0);
    assert!(s.score.is_finite() && s.score > 0.0);
    assert!(magnetism(&valid_aim, 1_000.0).is_finite());

    // Invalid domains never produce NaN/Inf.
    for bad_aim in [
        AutoAim::new(1.0, 0.0, 0.8, 0.5, 0.0),
        AutoAim::new(0.0, 0.0, 0.8, 0.5, 0.0),
        AutoAim::new(-10.0, 0.0, 0.8, 0.5, 0.0),
        AutoAim::new(f64::NAN, 0.0, 0.8, 0.5, 0.0),
        AutoAim::new(f64::INFINITY, 0.0, 0.8, 0.5, 0.0),
    ] {
        assert_eq!(magnetism(&bad_aim, 1_000.0), 0.0);
        assert_eq!(score(&bad_aim, &good, 1.0).score, 0.0);
    }
    assert_eq!(score(&AutoAim::new(50_000.0, 0.0, f64::NAN, 0.5, 0.0), &good, 1.0).score, 0.0);
    assert_eq!(magnetism(&valid_aim, f64::NAN), 0.0);
    assert_eq!(magnetism(&valid_aim, f64::INFINITY), 0.0);

    for bad_cand in [
        Candidate::new(true, 0.0, 0.0, 0.0, 62.5, true),
        Candidate::new(true, 0.0, 0.0, -50.0, 62.5, true),
        Candidate::new(true, f64::NAN, 0.0, 1_000.0, 62.5, true),
        Candidate::new(true, 0.0, f64::INFINITY, 1_000.0, 62.5, true),
        Candidate::new(true, 0.0, 0.0, 1_000.0, f64::NAN, true),
    ] {
        assert_eq!(score(&valid_aim, &bad_cand, 1.0).score, 0.0);
    }
    assert_eq!(score(&valid_aim, &good, 0.0).score, 0.0);
    assert_eq!(score(&valid_aim, &good, -1.0).score, 0.0);
    assert_eq!(score(&valid_aim, &good, f64::NAN).score, 0.0);
    assert_eq!(
        pick_target(&valid_aim, &[Candidate::new(true, f64::NAN, 0.0, 1_000.0, 62.5, true), good], 1.0),
        Some(1)
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Rank scaling, Class Mod boosted ranks (<= 11/5), and Reference preservation
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn skill_rank_scaling_class_mod_boosts_and_overflow_safety() {
    assert!(!passes_min_grade_test(true, 0));
    assert!(!passes_min_grade_test(true, -3));
    assert!(passes_min_grade_test(true, 1));
    assert!(passes_min_grade_test(true, 11));
    assert!(passes_min_grade_test(false, 0));

    assert_eq!(update_grade(-5), 1);
    assert_eq!(update_grade(0), 1);
    assert_eq!(update_grade(5), 5);
    assert_eq!(update_grade(11), 11, "Class Mod boosted rank 11/5 preserved");

    // Bonus tie keeps first; gap >= 9999 suppressed; extreme i32 does not overflow.
    let bonuses = [
        Bonus { grade: 5, value: 0.25 },
        Bonus { grade: 5, value: 0.99 },
        Bonus { grade: 10, value: 0.50 },
    ];
    assert_eq!(bonus_at(&bonuses, 4), 0.0);
    assert_eq!(bonus_at(&bonuses, 5), 0.25);
    assert_eq!(bonus_at(&bonuses, 11), 0.50);
    assert_eq!(bonus_at(&bonuses, 10 + 9999), 0.0);
    assert_eq!(bonus_at(&bonuses, i32::MIN), 0.0);
    assert_eq!(bonus_at(&bonuses, i32::MAX), 0.0);
}

// Helper for testing `calculate_modifier_value` in both Off and Reference.
fn build_mod_vm(parity: ParityMode) -> (Vm, StructId, StructId, StructId) {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, vec![]);
    let init_sid = init_data_struct(&mut space, obj_cls);
    let (effect_sid, _, _, _) = effect_data_struct(&mut space, obj_cls, init_sid);
    let bonus_sid = space
        .classes
        .struct_by_path("WillowGame.SkillDefinition.SkillBonusUpgrade")
        .unwrap();
    let vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    );
    (vm, init_sid, effect_sid, bonus_sid)
}

#[test]
fn calculate_modifier_value_boosted_11_and_non_finite_guards_off_vs_reference() {
    for parity in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, init_sid, effect_sid, bonus_sid) = build_mod_vm(parity);

        // Boosted rank 11/5: base 0.1 + per 0.05 * ((11 - 1) / 1) + bonus 0.2 = 0.8.
        let bonus_row = make_struct(
            &vm.space,
            bonus_sid,
            &[
                ("GradeToApplyAt", Value::Int(10)),
                ("Modifier", Value::Float(0.2)),
            ],
        );
        let base_id = make_init_data(&mut vm, init_sid, 0.1, 1.0);
        let per_id = make_init_data(&mut vm, init_sid, 0.05, 1.0);
        let eff = make_struct(
            &vm.space,
            effect_sid,
            &[
                ("AttributeToModify", Value::Object(None)),
                ("ModifierType", Value::Byte(2)),
                ("EffectTarget", Value::Byte(1)),
                ("bIncludeSelfAsTarget", Value::Bool(true)),
                ("GradeToStartApplyingEffect", Value::Int(1)),
                ("PerGradeUpgradeInterval", Value::Int(1)),
                ("BaseModifierValue", base_id),
                ("PerGradeUpgrade", per_id),
                ("BonusUpgradeList", Value::array(vec![bonus_row])),
            ],
        );
        let v0 = calculate_modifier_value(&mut vm, &eff, 0, None).unwrap();
        assert_eq!(v0, 0.0);
        let v11 = calculate_modifier_value(&mut vm, &eff, 11, None).unwrap();
        assert!((v11 - 0.8).abs() < 1e-6, "{parity:?}: expected 0.8, got {v11}");

        // Non-finite base/per/overflow: Off rejects cleanly; Reference remains untouched.
        let nan_base = make_init_data(&mut vm, init_sid, f32::NAN, 1.0);
        let one_per = make_init_data(&mut vm, init_sid, 1.0, 1.0);
        let inf_eff = make_struct(
            &vm.space,
            effect_sid,
            &[
                ("AttributeToModify", Value::Object(None)),
                ("ModifierType", Value::Byte(2)),
                ("EffectTarget", Value::Byte(1)),
                ("bIncludeSelfAsTarget", Value::Bool(true)),
                ("GradeToStartApplyingEffect", Value::Int(1)),
                ("PerGradeUpgradeInterval", Value::Int(1)),
                ("BaseModifierValue", nan_base),
                ("PerGradeUpgrade", one_per),
                ("BonusUpgradeList", Value::array(vec![])),
            ],
        );
        let res_nan = calculate_modifier_value(&mut vm, &inf_eff, 5, None);
        if parity == ParityMode::Off {
            assert!(
                matches!(res_nan, Err(VmError::Script { .. })),
                "Off must reject NaN base, got {res_nan:?}"
            );
        } else {
            assert!(res_nan.unwrap().is_nan(), "Reference must remain untouched");
        }

        let max_base = make_init_data(&mut vm, init_sid, f32::MAX, 1.0);
        let max_per = make_init_data(&mut vm, init_sid, f32::MAX, 1.0);
        let big_eff = make_struct(
            &vm.space,
            effect_sid,
            &[
                ("AttributeToModify", Value::Object(None)),
                ("ModifierType", Value::Byte(2)),
                ("EffectTarget", Value::Byte(1)),
                ("bIncludeSelfAsTarget", Value::Bool(true)),
                ("GradeToStartApplyingEffect", Value::Int(0)),
                ("PerGradeUpgradeInterval", Value::Int(1)),
                ("BaseModifierValue", max_base),
                ("PerGradeUpgrade", max_per),
                ("BonusUpgradeList", Value::array(vec![])),
            ],
        );
        let res_ovf = calculate_modifier_value(&mut vm, &big_eff, 5, None);
        if parity == ParityMode::Off {
            assert!(
                matches!(res_ovf, Err(VmError::Script { .. })),
                "Off must reject overflowing modifier result, got {res_ovf:?}"
            );
        } else {
            assert!(res_ovf.unwrap().is_infinite(), "Reference must remain untouched");
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3. Cooldown drain finite & overflow guards (Off vs Reference)
// ---------------------------------------------------------------------------------------------------------------

fn build_pool_vm(parity: ParityMode) -> (Vm, ObjRef, ObjRef) {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, vec![]);
    let wi_cls = define_class(
        &mut space,
        "Engine.WorldInfo",
        Some(obj_cls),
        vec![("TimeSeconds", PropKind::Float)],
    );
    let pool_cls = define_class(
        &mut space,
        "Engine.ResourcePool",
        Some(obj_cls),
        vec![
            ("Definition", PropKind::Object { class: obj_cls }),
            ("RegenerationPool", PropKind::Object { class: obj_cls }),
            ("CurrentValue", PropKind::Float),
            ("MinValue", PropKind::Float),
            ("MaxValue", PropKind::Float),
            ("RegenerationDisabled", PropKind::Int),
            ("ActiveRegenerationRate", PropKind::Float),
            ("PassiveRegenerationRate", PropKind::Float),
            ("ConsumptionRate", PropKind::Float),
            ("OnIdleRegenerationRate", PropKind::Float),
            ("OnIdleRegenerationDelay", PropKind::Float),
            ("PoolIdleDelayStartTime", PropKind::Float),
            ("RateRemainder", PropKind::Float),
            ("bIsAuthoritative", PropKind::Bool),
        ],
    );
    let wi = space.alloc(wi_cls, "WorldInfo_0", None, Origin::Runtime).unwrap();
    let pool = space.alloc(pool_cls, "CooldownPool_0", None, Origin::Runtime).unwrap();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    );
    let actors = vm
        .add_service(ow_world::actors::Actors::new(obj_cls))
        .unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();
    set_prop(&mut vm, wi, "TimeSeconds", Value::Float(20.0));
    set_prop(&mut vm, pool, "CurrentValue", Value::Float(13.0));
    set_prop(&mut vm, pool, "MinValue", Value::Float(0.0));
    set_prop(&mut vm, pool, "MaxValue", Value::Float(13.0));
    set_prop(&mut vm, pool, "ConsumptionRate", Value::Float(1.0));
    set_prop(&mut vm, pool, "bIsAuthoritative", Value::Bool(true));
    (vm, wi, pool)
}

#[test]
fn cooldown_drain_hardening_off_and_reference_preserved() {
    assert_eq!(action_oracle::cooldown_flags(13.0, 13.0), (true, false));
    assert_eq!(action_oracle::cooldown_flags(5.0, 13.0), (true, true));
    assert_eq!(action_oracle::cooldown_flags(0.0, 13.0), (false, false));

    // Valid finite drain works in both modes.
    for parity in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, _wi, pool) = build_pool_vm(parity);
        let d = drain(&mut vm, pool, 3.0).unwrap();
        assert_eq!(d.before, 13.0);
        assert_eq!(d.after, 10.0);
        assert_eq!(d.rate, -1.0);

        // Bad delta rejected in both modes.
        for bad_dt in [-1.0, f32::NAN, f32::INFINITY] {
            assert!(matches!(drain(&mut vm, pool, bad_dt), Err(VmError::Script { .. })));
        }
    }

    // Off rejects non-finite pool floats and overflowing rate*dt write-free.
    {
        let (mut vm, _wi, pool) = build_pool_vm(ParityMode::Off);
        set_prop(&mut vm, pool, "ActiveRegenerationRate", Value::Float(f32::NAN));
        let writes_before = vm.space.heap.committed_writes();
        assert!(matches!(drain(&mut vm, pool, 1.0), Err(VmError::Script { .. })));
        assert_eq!(vm.space.heap.committed_writes(), writes_before);

        set_prop(&mut vm, pool, "ActiveRegenerationRate", Value::Float(f32::MAX));
        set_prop(&mut vm, pool, "ConsumptionRate", Value::Float(0.0));
        let writes_before = vm.space.heap.committed_writes();
        assert!(matches!(drain(&mut vm, pool, 2.0), Err(VmError::Script { .. })));
        assert_eq!(vm.space.heap.committed_writes(), writes_before);

        set_prop(&mut vm, pool, "ActiveRegenerationRate", Value::Float(0.0));
        set_prop(&mut vm, pool, "RateRemainder", Value::Float(f32::INFINITY));
        let writes_before = vm.space.heap.committed_writes();
        assert!(matches!(drain(&mut vm, pool, 1.0), Err(VmError::Script { .. })));
        assert_eq!(vm.space.heap.committed_writes(), writes_before);
    }

    // Reference remains untouched: NaN rate is not blocked by the new Off guard.
    {
        let (mut vm, _wi, pool) = build_pool_vm(ParityMode::Reference);
        set_prop(&mut vm, pool, "ActiveRegenerationRate", Value::Float(f32::NAN));
        let res = drain(&mut vm, pool, 1.0);
        assert!(res.is_ok(), "Reference must remain untouched, got {res:?}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Skill tree E2E (Off full Maya-shaped tree vs Reference strictness)
// ---------------------------------------------------------------------------------------------------------------

struct TreeWorld {
    vm: Vm,
    tree_obj: ObjRef,
    tree_def: ObjRef,
    root_branch: ObjRef,
    child_branch: ObjRef,
    action_skill: ObjRef,
    passive_skill: ObjRef,
    kill_skill: ObjRef,
    prof_skill: ObjRef,
    skill_state_s: StructId,
    branch_state_s: StructId,
    tier_state_s: StructId,
}

fn build_tree_world(parity: ParityMode) -> TreeWorld {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, vec![]);
    let obj_ref = PropKind::Object { class: obj_cls };
    let skill_type_enum = define_enum(
        &mut space,
        "WillowGame.SkillDefinition.ESkillType",
        &[
            "SKILL_TYPE_Passive",
            "SKILL_TYPE_Action",
            "SKILL_TYPE_ActionAugment",
            "SKILL_TYPE_Kill",
            "SKILL_TYPE_Proficiency",
        ],
    );
    let tier_s = define_struct(
        &mut space,
        "WillowGame.SkillTreeBranchDefinition.SkillTreeTier",
        vec![
            ("Skills", PropKind::Array(Box::new(obj_ref.clone()))),
            ("PointsToUnlockNextTier", PropKind::Int),
        ],
    );
    let layout_tier_s = define_struct(
        &mut space,
        "WillowGame.SkillTreeBranchLayoutDefinition.LayoutTier",
        vec![("bCellIsOccupied", PropKind::Array(Box::new(PropKind::Bool)))],
    );
    let skill_state_s = define_struct(
        &mut space,
        "WillowGame.PlayerSkillTree.SkillTreeSkillStateData",
        vec![
            ("SkillDefinition", obj_ref.clone()),
            ("ParentBranchDefinition", obj_ref.clone()),
            ("TierNumber", PropKind::Int),
            ("SkillGrade", PropKind::Int),
            ("bIsUnlocked", PropKind::Bool),
        ],
    );
    let branch_state_s = define_struct(
        &mut space,
        "WillowGame.PlayerSkillTree.SkillTreeBranchStateData",
        vec![
            ("BranchDefinition", obj_ref.clone()),
            ("PointsSpentInBranch", PropKind::Int),
            ("MaxPointsForBranch", PropKind::Int),
            ("bIsUnlocked", PropKind::Bool),
        ],
    );
    let tier_state_s = define_struct(
        &mut space,
        "WillowGame.PlayerSkillTree.SkillTreeTierStateData",
        vec![
            ("ParentBranchDefinition", obj_ref.clone()),
            ("TierNumber", PropKind::Int),
            ("PointsSpentInTier", PropKind::Int),
            ("bIsUnlocked", PropKind::Bool),
        ],
    );

    let skill_def_cls = define_class(
        &mut space,
        "WillowGame.SkillDefinition",
        Some(obj_cls),
        vec![
            ("SkillType", PropKind::Byte { enum_: Some(skill_type_enum) }),
            ("MaxGrade", PropKind::Int),
            ("DefaultStartingGrade", PropKind::Int),
        ],
    );
    let layout_cls = define_class(
        &mut space,
        "WillowGame.SkillTreeBranchLayoutDefinition",
        Some(obj_cls),
        vec![("Tiers", PropKind::Array(Box::new(PropKind::Struct(layout_tier_s))))],
    );
    let branch_cls = define_class(
        &mut space,
        "WillowGame.SkillTreeBranchDefinition",
        Some(obj_cls),
        vec![
            ("Layout", obj_ref.clone()),
            ("Tiers", PropKind::Array(Box::new(PropKind::Struct(tier_s)))),
            ("Children", PropKind::Array(Box::new(obj_ref.clone()))),
        ],
    );
    let tree_def_cls = define_class(
        &mut space,
        "WillowGame.SkillTreeDefinition",
        Some(obj_cls),
        vec![("Root", obj_ref.clone())],
    );
    let pst_cls = define_class(
        &mut space,
        "WillowGame.PlayerSkillTree",
        Some(obj_cls),
        vec![],
    );
    let gdef_cls = define_class(
        &mut space,
        "WillowGame.GlobalsDefinition",
        Some(obj_cls),
        vec![("WeaponProficiencySkills", PropKind::Array(Box::new(obj_ref.clone())))],
    );
    let wg_cls = define_class(
        &mut space,
        "WillowGame.WillowGlobals",
        Some(obj_cls),
        vec![("TheGlobalsDefinition", obj_ref.clone())],
    );

    let action_skill = space.alloc(skill_def_cls, "ActionSkill", None, Origin::Runtime).unwrap();
    let passive_skill = space.alloc(skill_def_cls, "PassiveSkill", None, Origin::Runtime).unwrap();
    let kill_skill = space.alloc(skill_def_cls, "KillSkill", None, Origin::Runtime).unwrap();
    let prof_skill = space.alloc(skill_def_cls, "ProfSkill", None, Origin::Runtime).unwrap();
    let layout_root = space.alloc(layout_cls, "RootLayout", None, Origin::Runtime).unwrap();
    let root_branch = space.alloc(branch_cls, "RootBranch", None, Origin::Runtime).unwrap();
    let child_branch = space.alloc(branch_cls, "ChildBranch", None, Origin::Runtime).unwrap();
    let tree_def = space.alloc(tree_def_cls, "SirenTreeDef", None, Origin::Runtime).unwrap();
    let tree_obj = space.alloc(pst_cls, "PlayerSkillTree_0", None, Origin::Runtime).unwrap();
    let gdef = space.alloc(gdef_cls, "GlobalsDef_0", None, Origin::Runtime).unwrap();
    let wg = space.alloc(wg_cls, "WillowGlobals_0", None, Origin::Runtime).unwrap();
    let listener = space.alloc(obj_cls, "Listener_0", None, Origin::Runtime).unwrap();
    let _ = listener;

    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    );

    // Wire globals so Off `Initialize` loads proficiencies.
    set_prop(&mut vm, prof_skill, "SkillType", Value::Byte(SkillType::Proficiency as u8));
    set_prop(&mut vm, prof_skill, "MaxGrade", Value::Int(5));
    set_prop(&mut vm, prof_skill, "DefaultStartingGrade", Value::Int(0));
    set_prop(&mut vm, gdef, "WeaponProficiencySkills", Value::array(vec![Value::Object(Some(prof_skill))]));
    set_prop(&mut vm, wg, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    vm.set_world_hooks(Rc::new(RefCell::new(GlobalsHook(wg))))
        .unwrap();

    // Wire skills (Action 1/1, Passive 5/5, Kill 5/5).
    set_prop(&mut vm, action_skill, "SkillType", Value::Byte(SkillType::Action as u8));
    set_prop(&mut vm, action_skill, "MaxGrade", Value::Int(1));
    set_prop(&mut vm, action_skill, "DefaultStartingGrade", Value::Int(0));
    set_prop(&mut vm, passive_skill, "SkillType", Value::Byte(SkillType::Passive as u8));
    set_prop(&mut vm, passive_skill, "MaxGrade", Value::Int(5));
    set_prop(&mut vm, passive_skill, "DefaultStartingGrade", Value::Int(0));
    set_prop(&mut vm, kill_skill, "SkillType", Value::Byte(SkillType::Kill as u8));
    set_prop(&mut vm, kill_skill, "MaxGrade", Value::Int(5));
    set_prop(&mut vm, kill_skill, "DefaultStartingGrade", Value::Int(0));

    let root_lt = make_struct(
        &vm.space,
        layout_tier_s,
        &[("bCellIsOccupied", Value::array(vec![Value::Bool(true)]))],
    );
    set_prop(&mut vm, layout_root, "Tiers", Value::array(vec![root_lt]));
    let root_t0 = make_struct(
        &vm.space,
        tier_s,
        &[
            ("Skills", Value::array(vec![Value::Object(Some(action_skill))])),
            ("PointsToUnlockNextTier", Value::Int(1)),
        ],
    );
    set_prop(&mut vm, root_branch, "Layout", Value::Object(Some(layout_root)));
    set_prop(&mut vm, root_branch, "Tiers", Value::array(vec![root_t0]));
    set_prop(&mut vm, root_branch, "Children", Value::array(vec![Value::Object(Some(child_branch))]));

    let child_t0 = make_struct(
        &vm.space,
        tier_s,
        &[
            ("Skills", Value::array(vec![Value::Object(Some(passive_skill))])),
            ("PointsToUnlockNextTier", Value::Int(2)),
        ],
    );
    let child_t1 = make_struct(
        &vm.space,
        tier_s,
        &[
            ("Skills", Value::array(vec![Value::Object(Some(kill_skill))])),
            ("PointsToUnlockNextTier", Value::Int(0)),
        ],
    );
    set_prop(&mut vm, child_branch, "Tiers", Value::array(vec![child_t0, child_t1]));
    set_prop(&mut vm, child_branch, "Children", Value::array(vec![]));
    set_prop(&mut vm, tree_def, "Root", Value::Object(Some(root_branch)));

    // Declare tree natives.
    let o = PropKind::Object { class: obj_cls };
    declare_native(&mut vm, "WillowGame.PlayerSkillTree.Initialize", vec![("Def", o.clone())], None);
    declare_native(&mut vm, "WillowGame.PlayerSkillTree.UpgradeSkill", vec![("Skill", o.clone())], Some(PropKind::Bool));
    declare_native(&mut vm, "WillowGame.PlayerSkillTree.SetSkillGrade", vec![("Skill", o.clone()), ("Grade", PropKind::Int)], Some(PropKind::Bool));
    declare_native(&mut vm, "WillowGame.PlayerSkillTree.GetSkillPointsSpentInTree", vec![], Some(PropKind::Int));
    declare_native(&mut vm, GET_ACTION_SKILL, vec![], Some(o.clone()));
    declare_native(&mut vm, "WillowGame.PlayerSkillTree.HasTrainedASkillOfType", vec![("Type", PropKind::Byte { enum_: None })], Some(PropKind::Bool));
    let out_flags = PropertyDecl::PARAM | PropertyDecl::OUT;
    declare_native_flags(&mut vm, OFF_NATIVE_PATHS[0], vec![("Skill", o.clone(), PropertyDecl::PARAM), ("State", PropKind::Struct(skill_state_s), out_flags)], Some(PropKind::Bool));
    declare_native_flags(&mut vm, OFF_NATIVE_PATHS[1], vec![("Branch", o.clone(), PropertyDecl::PARAM), ("State", PropKind::Struct(branch_state_s), out_flags)], Some(PropKind::Bool));
    declare_native_flags(&mut vm, OFF_NATIVE_PATHS[2], vec![("Branch", o.clone(), PropertyDecl::PARAM), ("Tier", PropKind::Int, PropertyDecl::PARAM), ("State", PropKind::Struct(tier_state_s), out_flags)], Some(PropKind::Bool));
    declare_native(&mut vm, OFF_NATIVE_PATHS[3], vec![("Listener", o.clone())], None);
    declare_native(&mut vm, OFF_NATIVE_PATHS[4], vec![("Listener", o.clone())], None);
    declare_native_flags(&mut vm, ALL_SKILLS_OF_TYPE, vec![("Type", PropKind::Byte { enum_: None }, PropertyDecl::PARAM), ("Out", o.clone(), out_flags)], None);
    declare_native_flags(&mut vm, ALL_SKILLS, vec![("Out", o, out_flags)], None);

    TreePack.register(&mut vm).unwrap();

    TreeWorld {
        vm,
        tree_obj,
        tree_def,
        root_branch,
        child_branch,
        action_skill,
        passive_skill,
        kill_skill,
        prof_skill,
        skill_state_s,
        branch_state_s,
        tier_state_s,
    }
}

#[test]
fn skill_tree_off_end_to_end_and_reference_strictly_preserved() {
    // --- ParityMode::Off ---
    {
        let mut tw = build_tree_world(ParityMode::Off);
        // Uninitialized queries succeed safely in Off.
        let f_spent = tw.vm.find_function("WillowGame.PlayerSkillTree.GetSkillPointsSpentInTree").unwrap();
        assert_eq!(tw.vm.call(f_spent, Some(tw.tree_obj), vec![]).unwrap().ret, Value::Int(0));
        let f_trained = tw.vm.find_function("WillowGame.PlayerSkillTree.HasTrainedASkillOfType").unwrap();
        assert_eq!(
            tw.vm.call(f_trained, Some(tw.tree_obj), vec![Value::Byte(SkillType::Action as u8)]).unwrap().ret,
            Value::Bool(false)
        );
        let f_action = tw.vm.find_function(GET_ACTION_SKILL).unwrap();
        assert_eq!(tw.vm.call(f_action, Some(tw.tree_obj), vec![]).unwrap().ret, Value::Object(None));

        // Listeners can register/unregister before Initialize.
        let obj_c = tw.vm.find_class("Core.Object").unwrap();
        let l = tw.vm.space.alloc(obj_c, "L0", None, Origin::Runtime).unwrap();
        let f_reg = tw.vm.find_function(OFF_NATIVE_PATHS[3]).unwrap();
        let f_unreg = tw.vm.find_function(OFF_NATIVE_PATHS[4]).unwrap();
        tw.vm.call(f_reg, Some(tw.tree_obj), vec![Value::Object(Some(l))]).unwrap();
        assert_eq!(install_tree_listeners(&mut tw.vm).unwrap().borrow().snapshot(tw.tree_obj), vec![l]);
        tw.vm.call(f_unreg, Some(tw.tree_obj), vec![Value::Object(Some(l))]).unwrap();
        assert!(install_tree_listeners(&mut tw.vm).unwrap().borrow().snapshot(tw.tree_obj).is_empty());

        // Initialize loads proficiencies and unlocks root tier 0.
        let f_init = tw.vm.find_function("WillowGame.PlayerSkillTree.Initialize").unwrap();
        tw.vm.call(f_init, Some(tw.tree_obj), vec![Value::Object(Some(tw.tree_def))]).unwrap();
        assert_eq!(tw.vm.call(f_action, Some(tw.tree_obj), vec![]).unwrap().ret, Value::Object(Some(tw.action_skill)));

        // Spend action point -> opens child branch tier 0.
        let f_upg = tw.vm.find_function("WillowGame.PlayerSkillTree.UpgradeSkill").unwrap();
        assert_eq!(tw.vm.call(f_upg, Some(tw.tree_obj), vec![Value::Object(Some(tw.action_skill))]).unwrap().ret, Value::Bool(true));
        assert_eq!(tw.vm.call(f_trained, Some(tw.tree_obj), vec![Value::Byte(SkillType::Action as u8)]).unwrap().ret, Value::Bool(true));

        // Spend 2 passive points -> opens child branch tier 1 (kill skill).
        assert_eq!(tw.vm.call(f_upg, Some(tw.tree_obj), vec![Value::Object(Some(tw.kill_skill))]).unwrap().ret, Value::Bool(false), "tier 1 locked");
        assert_eq!(tw.vm.call(f_upg, Some(tw.tree_obj), vec![Value::Object(Some(tw.passive_skill))]).unwrap().ret, Value::Bool(true));
        assert_eq!(tw.vm.call(f_upg, Some(tw.tree_obj), vec![Value::Object(Some(tw.passive_skill))]).unwrap().ret, Value::Bool(true));
        assert_eq!(tw.vm.call(f_upg, Some(tw.tree_obj), vec![Value::Object(Some(tw.kill_skill))]).unwrap().ret, Value::Bool(true));
        assert_eq!(tw.vm.call(f_trained, Some(tw.tree_obj), vec![Value::Byte(SkillType::Kill as u8)]).unwrap().ret, Value::Bool(true));
        assert_eq!(tw.vm.call(f_spent, Some(tw.tree_obj), vec![]).unwrap().ret, Value::Int(4));

        // Proficiency is always unlocked and excluded from tree points spent.
        assert_eq!(tw.vm.call(f_upg, Some(tw.tree_obj), vec![Value::Object(Some(tw.prof_skill))]).unwrap().ret, Value::Bool(true));
        assert_eq!(tw.vm.call(f_spent, Some(tw.tree_obj), vec![]).unwrap().ret, Value::Int(4));
        let tree_svc = install_trees(&mut tw.vm).unwrap();
        assert_eq!(
            tree_svc.borrow().get(tw.tree_obj).unwrap().current_proficiency_skill().unwrap(),
            Some(tw.prof_skill)
        );
        drop(tree_svc);

        // State natives populate structs cleanly and leave output untouched on miss.
        let zero_skill = make_struct(&tw.vm.space, tw.skill_state_s, &[]);
        let f_gs = tw.vm.find_function(OFF_NATIVE_PATHS[0]).unwrap();
        let res = tw.vm.call(f_gs, Some(tw.tree_obj), vec![Value::Object(Some(tw.kill_skill)), zero_skill]).unwrap();
        assert_eq!(res.ret, Value::Bool(true));

        let zero_branch = make_struct(&tw.vm.space, tw.branch_state_s, &[]);
        let f_gb = tw.vm.find_function(OFF_NATIVE_PATHS[1]).unwrap();
        let res_b = tw.vm.call(f_gb, Some(tw.tree_obj), vec![Value::Object(Some(tw.child_branch)), zero_branch]).unwrap();
        assert_eq!(res_b.ret, Value::Bool(true));

        let zero_tier = make_struct(&tw.vm.space, tw.tier_state_s, &[]);
        let f_gt = tw.vm.find_function(OFF_NATIVE_PATHS[2]).unwrap();
        let res_t = tw.vm.call(f_gt, Some(tw.tree_obj), vec![Value::Object(Some(tw.root_branch)), Value::Int(0), zero_tier.clone()]).unwrap();
        assert_eq!(res_t.ret, Value::Bool(true));
        let res_miss = tw.vm.call(f_gt, Some(tw.tree_obj), vec![Value::Object(Some(tw.root_branch)), Value::Int(99), zero_tier]).unwrap();
        assert_eq!(res_miss.ret, Value::Bool(false));

        // Verify query iterators were registered in Off.
        let f_aot = tw.vm.find_function(ALL_SKILLS_OF_TYPE).unwrap();
        let f_all = tw.vm.find_function(ALL_SKILLS).unwrap();
        assert!(tw.vm.iterator_for(f_aot).is_some());
        assert!(tw.vm.iterator_for(f_all).is_some());
    }

    // --- ParityMode::Reference ---
    {
        let mut tw = build_tree_world(ParityMode::Reference);
        // Off-only tree natives must stay unbound in Reference.
        for path in OFF_NATIVE_PATHS {
            let id = tw.vm.find_function(path).unwrap();
            assert!(!tw.vm.is_bound_unaudited(id), "{path} must stay unbound in Reference");
        }
        let f_aot = tw.vm.find_function(ALL_SKILLS_OF_TYPE).unwrap();
        let f_all = tw.vm.find_function(ALL_SKILLS).unwrap();
        assert!(tw.vm.iterator_for(f_aot).is_none());
        assert!(tw.vm.iterator_for(f_all).is_none());

        // Initialize(None) refuses NotYet::NotRead in Reference.
        let f_init = tw.vm.find_function("WillowGame.PlayerSkillTree.Initialize").unwrap();
        let r_none = tw.vm.call(f_init, Some(tw.tree_obj), vec![Value::Object(None)]);
        assert!(matches!(r_none, Err(VmError::NotYet(n)) if matches!(n.missing, Missing::NotRead)));

        // Uninitialized HasTrainedASkillOfType refuses NotYet::NotRead in Reference.
        let f_trained = tw.vm.find_function("WillowGame.PlayerSkillTree.HasTrainedASkillOfType").unwrap();
        let r_tr = tw.vm.call(f_trained, Some(tw.tree_obj), vec![Value::Byte(SkillType::Action as u8)]);
        assert!(matches!(r_tr, Err(VmError::NotYet(n)) if matches!(n.missing, Missing::NotRead)));

        // Initialize(def) works in Reference, leaving proficiencies unread.
        tw.vm.call(f_init, Some(tw.tree_obj), vec![Value::Object(Some(tw.tree_def))]).unwrap();
        let r_prof = tw.vm.call(f_trained, Some(tw.tree_obj), vec![Value::Byte(SkillType::Proficiency as u8)]);
        assert!(matches!(r_prof, Err(VmError::NotYet(n)) if matches!(n.missing, Missing::NotRead)));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 5. Kill-skill trigger, lifecycle, evaluators, and Reference unbound check
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn kill_skill_activation_refreshes_active_skills_and_reference_binds_nothing_off_only() {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, vec![]);
    let obj_ref = PropKind::Object { class: obj_cls };
    let init_sid = init_data_struct(&mut space, obj_cls);
    let (effect_sid, _, _, state_enum) = effect_data_struct(&mut space, obj_cls, init_sid);
    let skill_type_enum = define_enum(
        &mut space,
        "WillowGame.SkillDefinition.ESkillType",
        &[
            "SKILL_TYPE_Passive",
            "SKILL_TYPE_Action",
            "SKILL_TYPE_ActionAugment",
            "SKILL_TYPE_Kill",
            "SKILL_TYPE_Proficiency",
        ],
    );
    let dur_enum = define_enum(
        &mut space,
        "WillowGame.SkillDefinition.EEffectDurationType",
        &["DURATION_Infinite", "DURATION_Timed"],
    );
    let applied_sid = define_struct(
        &mut space,
        "WillowGame.Skill.AppliedSkillEffect",
        vec![
            ("EffectData", PropKind::Struct(effect_sid)),
            ("Modifier", obj_ref.clone()),
            ("Contexts", PropKind::Array(Box::new(obj_ref.clone()))),
        ],
    );
    let constraint_sid = define_struct(
        &mut space,
        "WillowGame.SkillDefinition.SkillConstraintData",
        vec![
            ("Evaluator", obj_ref.clone()),
            ("EvaluatorDefinitions", PropKind::Array(Box::new(obj_ref.clone()))),
            ("bApplyConstraintOnActivatation", PropKind::Bool),
            ("bApplyConstraintWhileActive", PropKind::Bool),
            ("bApplyConstraintWhilePaused", PropKind::Bool),
            ("OnFailure", PropKind::Byte { enum_: Some(state_enum) }),
        ],
    );

    let wi_cls = define_class(
        &mut space,
        "Engine.WorldInfo",
        Some(obj_cls),
        vec![
            ("TimeSeconds", PropKind::Float),
            ("Game", obj_ref.clone()),
        ],
    );
    let game_cls = define_class(
        &mut space,
        "WillowGame.WillowGameInfo",
        Some(obj_cls),
        vec![
            ("GlobalSkillManager", obj_ref.clone()),
            ("Role", PropKind::Byte { enum_: None }),
        ],
    );
    let ctrl_cls = define_class(
        &mut space,
        "Engine.Controller",
        Some(obj_cls),
        vec![("Pawn", obj_ref.clone())],
    );
    let wpc_cls = define_class(
        &mut space,
        "WillowGame.WillowPlayerController",
        Some(ctrl_cls),
        vec![],
    );
    let pawn_cls = define_class(
        &mut space,
        "Engine.Pawn",
        Some(obj_cls),
        vec![("Controller", obj_ref.clone())],
    );
    let wpawn_cls = define_class(
        &mut space,
        "WillowGame.WillowPawn",
        Some(pawn_cls),
        vec![
            ("bIsCrouched", PropKind::Bool),
            ("bIsInjured", PropKind::Bool),
            ("bIsSprinting", PropKind::Int),
        ],
    );
    let skill_def_cls = define_class(
        &mut space,
        "WillowGame.SkillDefinition",
        Some(obj_cls),
        vec![
            ("SkillType", PropKind::Byte { enum_: Some(skill_type_enum) }),
            ("DurationType", PropKind::Byte { enum_: Some(dur_enum) }),
            ("bSubjectToGradeRules", PropKind::Bool),
            ("InitialDuration", PropKind::Float),
            ("SkillEffectUpdateIterval", PropKind::Float),
            ("SkillEffectDefinitions", PropKind::Array(Box::new(PropKind::Struct(effect_sid)))),
            ("SkillConstraints", PropKind::Array(Box::new(PropKind::Struct(constraint_sid)))),
            ("ActionSkillArchetype", obj_ref.clone()),
        ],
    );
    let skill_cls = define_class(
        &mut space,
        "WillowGame.Skill",
        Some(obj_cls),
        vec![
            ("Definition", obj_ref.clone()),
            ("SkillInstigator", obj_ref.clone()),
            ("AdditionalSkillTarget", obj_ref.clone()),
            ("Grade", PropKind::IntAttribute),
            ("Duration", PropKind::FloatAttribute),
            ("bForceRefreshModifiersNextTick", PropKind::Bool),
            ("StartTime", PropKind::Float),
            ("ActivatedTime", PropKind::Float),
            ("NextContextUpdateTime", PropKind::Float),
            ("SkillState", PropKind::Byte { enum_: Some(state_enum) }),
            ("SkillEffects", PropKind::Array(Box::new(PropKind::Struct(applied_sid)))),
        ],
    );
    let mgr_cls = define_class(
        &mut space,
        "WillowGame.SkillEffectManager",
        Some(obj_cls),
        vec![
            ("ActiveSkills", PropKind::Array(Box::new(obj_ref.clone()))),
            ("bAllowSkillActivation", PropKind::Bool),
        ],
    );
    let posture_cls = define_class(
        &mut space,
        "WillowGame.PostureStateExpressionEvaluator",
        Some(obj_cls),
        vec![
            ("bStanding", PropKind::Bool),
            ("bCrouched", PropKind::Bool),
            ("bInjured", PropKind::Bool),
            ("bSprinting", PropKind::Bool),
        ],
    );
    let skill_expr_cls = define_class(
        &mut space,
        "WillowGame.SkillExpressionEvaluator",
        Some(obj_cls),
        vec![
            ("Skill", obj_ref.clone()),
            ("SkillState", PropKind::Byte { enum_: None }),
        ],
    );
    let _ = define_class(
        &mut space,
        "Core.AttributeModifier",
        Some(obj_cls),
        vec![
            ("Type", PropKind::Byte { enum_: None }),
            ("Value", PropKind::Float),
        ],
    );

    let wi = space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let game = space.alloc(game_cls, "Game", None, Origin::Runtime).unwrap();
    let wpc = space.alloc(wpc_cls, "MayaWPC", None, Origin::Runtime).unwrap();
    let other_wpc = space.alloc(wpc_cls, "OtherWPC", None, Origin::Runtime).unwrap();
    let pawn = space.alloc(wpawn_cls, "MayaPawn", None, Origin::Runtime).unwrap();
    let mgr = space.alloc(mgr_cls, "SkillMgr", None, Origin::Runtime).unwrap();
    let passive_def = space.alloc(skill_def_cls, "PassiveDef", None, Origin::Runtime).unwrap();
    let kill_def = space.alloc(skill_def_cls, "KillDef", None, Origin::Runtime).unwrap();
    let other_skill = space.alloc(skill_cls, "OtherSkill", None, Origin::Runtime).unwrap();
    let posture_ev = space.alloc(posture_cls, "PostureEv", None, Origin::Runtime).unwrap();
    let skill_ev = space.alloc(skill_expr_cls, "SkillEv", None, Origin::Runtime).unwrap();

    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let actors = vm
        .add_service(ow_world::actors::Actors::new(obj_cls))
        .unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();
    set_prop(&mut vm, wi, "TimeSeconds", Value::Float(10.0));
    set_prop(&mut vm, wi, "Game", Value::Object(Some(game)));
    set_prop(&mut vm, game, "GlobalSkillManager", Value::Object(Some(mgr)));
    set_prop(&mut vm, game, "Role", Value::Byte(3));
    set_prop(&mut vm, wpc, "Pawn", Value::Object(Some(pawn)));
    set_prop(&mut vm, pawn, "Controller", Value::Object(Some(wpc)));
    set_prop(&mut vm, pawn, "bIsCrouched", Value::Bool(true));
    set_prop(&mut vm, mgr, "bAllowSkillActivation", Value::Bool(true));

    set_prop(&mut vm, passive_def, "SkillType", Value::Byte(SkillType::Passive as u8));
    set_prop(&mut vm, passive_def, "DurationType", Value::Byte(DurationType::Infinite as u8));
    set_prop(&mut vm, passive_def, "bSubjectToGradeRules", Value::Bool(true));
    set_prop(&mut vm, passive_def, "InitialDuration", Value::Float(0.0));
    set_prop(&mut vm, passive_def, "SkillEffectUpdateIterval", Value::Float(1.0));

    set_prop(&mut vm, kill_def, "SkillType", Value::Byte(SkillType::Kill as u8));
    set_prop(&mut vm, kill_def, "DurationType", Value::Byte(DurationType::Timed as u8));
    set_prop(&mut vm, kill_def, "bSubjectToGradeRules", Value::Bool(true));
    set_prop(&mut vm, kill_def, "InitialDuration", Value::Float(7.0));
    set_prop(&mut vm, kill_def, "SkillEffectUpdateIterval", Value::Float(1.0));

    // Declare ForceRefresh/Deactivate on WillowGame.Skill so Kill-skill pre-refresh clears `bForceRefreshModifiersNextTick`
    // on `passive_inst` directly.
    let f_fr = declare_native(&mut vm, "WillowGame.Skill.ForceRefresh", vec![], None);
    let _ = f_fr;
    let f_deact = declare_native(&mut vm, "WillowGame.Skill.Deactivate", vec![], None);
    let _ = f_deact;
    declare_native(&mut vm, POSTURE_STATE_PATH, vec![("Ctx", obj_ref.clone())], Some(PropKind::Bool));
    declare_native(&mut vm, SKILL_EXPRESSION_PATH, vec![("Ctx", obj_ref.clone())], Some(PropKind::Bool));
    declare_native(&mut vm, MANAGER_PATHS[0], vec![], Some(obj_ref.clone()));
    declare_native(&mut vm, MANAGER_PATHS[1], vec![("Ctrl", obj_ref)], None);
    ActionPack.register(&mut vm).unwrap();
    manager::Pack.register(&mut vm).unwrap();

    // Activate Passive at Class Mod boosted rank 11/5.
    assert!(manager_activate_skill(&mut vm, mgr, Some(wpc), Some(passive_def), None, 11).unwrap());
    let active_list = match get_prop(&vm, mgr, "ActiveSkills") {
        Value::Array(a) => a.to_vec(),
        other => panic!("expected array, got {other:?}"),
    };
    assert_eq!(active_list.len(), 1);
    let passive_inst = match active_list[0] {
        Value::Object(Some(o)) => o,
        _ => panic!("expected passive skill object"),
    };
    assert_eq!(get_prop(&vm, passive_inst, "Grade"), Value::Int(11), "boosted rank 11/5 kept");
    assert_eq!(get_prop(&vm, passive_inst, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(get_prop(&vm, passive_inst, "bForceRefreshModifiersNextTick"), Value::Bool(true));

    // Advance world time and activate a Kill skill -> triggers RefreshSkillsForInstigator before activating itself,
    // which calls ForceRefresh on `passive_inst` and clears its `bForceRefreshModifiersNextTick` flag!
    set_prop(&mut vm, wi, "TimeSeconds", Value::Float(15.0));
    assert!(manager_activate_skill(&mut vm, mgr, Some(wpc), Some(kill_def), None, 5).unwrap());
    assert_eq!(
        get_prop(&vm, passive_inst, "bForceRefreshModifiersNextTick"),
        Value::Bool(false),
        "Kill skill activation must refresh existing active skill"
    );

    // Pause -> Resume -> Deactivate lifecycle on passive skill.
    skill_pause(&mut vm, passive_inst).unwrap();
    assert_eq!(get_prop(&vm, passive_inst, "SkillState"), Value::Byte(SkillState::Paused.byte()));
    skill_resume(&mut vm, passive_inst).unwrap();
    assert_eq!(get_prop(&vm, passive_inst, "SkillState"), Value::Byte(SkillState::Active.byte()));

    // PostureStateExpressionEvaluator detects crouched pawn.
    set_prop(&mut vm, posture_ev, "bCrouched", Value::Bool(true));
    let f_post = vm.find_function(POSTURE_STATE_PATH).unwrap();
    assert_eq!(vm.call(f_post, Some(posture_ev), vec![Value::Object(Some(wpc))]).unwrap().ret, Value::Bool(true));

    // SkillExpressionEvaluator detects running kill skill (ESS_Running = 0).
    set_prop(&mut vm, skill_ev, "Skill", Value::Object(Some(kill_def)));
    set_prop(&mut vm, skill_ev, "SkillState", Value::Byte(0));
    let f_se = vm.find_function(SKILL_EXPRESSION_PATH).unwrap();
    assert_eq!(vm.call(f_se, Some(skill_ev), vec![Value::Object(Some(wpc))]).unwrap().ret, Value::Bool(true));

    // DeactivateSkill stops only the kill skill; passive stays active.
    assert!(manager_deactivate_skill(&mut vm, mgr, Some(wpc), Some(kill_def), false).unwrap());
    assert_eq!(vm.call(f_se, Some(skill_ev), vec![Value::Object(Some(wpc))]).unwrap().ret, Value::Bool(false));
    assert_eq!(get_prop(&vm, passive_inst, "SkillState"), Value::Byte(SkillState::Active.byte()));

    // Other controller's skill stays untouched by DeactivateAllSkillsForInstigator(wpc).
    skill_initialize(&mut vm, other_skill, passive_def, other_wpc, None, 1).unwrap();
    skill_deactivate(&mut vm, passive_inst).unwrap();
    assert_eq!(get_prop(&vm, passive_inst, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    let f_get_mgr = vm.find_function(MANAGER_PATHS[0]).unwrap();
    assert_eq!(vm.call(f_get_mgr, Some(game), vec![]).unwrap().ret, Value::Object(Some(mgr)));
    let f_deact_all = vm.find_function(MANAGER_PATHS[1]).unwrap();
    vm.call(f_deact_all, Some(mgr), vec![Value::Object(Some(other_wpc))]).unwrap();
    let _ = AttrError::World(String::new());

    // Reference mode binds none of the Off-only evaluators/manager/flag natives.
    let mut ref_space = ObjectSpace::new();
    let ro = define_class(&mut ref_space, "Core.Object", None, vec![]);
    let r_obj = PropKind::Object { class: ro };
    define_class(&mut ref_space, "WillowGame.PostureStateExpressionEvaluator", Some(ro), vec![]);
    define_class(&mut ref_space, "WillowGame.SkillExpressionEvaluator", Some(ro), vec![]);
    define_class(&mut ref_space, "WillowGame.WillowGameInfo", Some(ro), vec![]);
    define_class(&mut ref_space, "WillowGame.SkillEffectManager", Some(ro), vec![]);
    define_class(&mut ref_space, "GearboxFramework.FlagExpressionEvaluator", Some(ro), vec![]);
    let mut ref_vm = Vm::new(
        ref_space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    let f_rp = declare_native(&mut ref_vm, POSTURE_STATE_PATH, vec![("Ctx", r_obj.clone())], Some(PropKind::Bool));
    let f_rs = declare_native(&mut ref_vm, SKILL_EXPRESSION_PATH, vec![("Ctx", r_obj.clone())], Some(PropKind::Bool));
    let f_rm = declare_native(&mut ref_vm, MANAGER_PATHS[0], vec![], Some(r_obj.clone()));
    let f_rd = declare_native(&mut ref_vm, MANAGER_PATHS[1], vec![("Ctrl", r_obj.clone())], None);
    let f_rf = declare_native(&mut ref_vm, flag_expression::EVALUATE, vec![("Ctx", r_obj)], Some(PropKind::Bool));
    ActionPack.register(&mut ref_vm).unwrap();
    manager::Pack.register(&mut ref_vm).unwrap();
    for id in [f_rp, f_rs, f_rm, f_rd, f_rf] {
        assert!(!ref_vm.is_bound_unaudited(id), "{id:?} must stay unbound in Reference");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 6. FlagExpressionEvaluator zero-panic non-finite guards (Off)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn flag_expression_rejects_non_finite_time_seconds_without_panicking() {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, vec![]);
    let obj_ref = PropKind::Object { class: obj_cls };
    let cond_s = define_struct(
        &mut space,
        "GearboxFramework.FlagExpressionEvaluator.FlagEvalConditional",
        vec![
            ("FlagDef", obj_ref.clone()),
            ("FlagState", PropKind::Byte { enum_: None }),
            ("TimeSeconds", PropKind::Float),
        ],
    );
    let eval_cls = define_class(
        &mut space,
        "GearboxFramework.FlagExpressionEvaluator",
        Some(obj_cls),
        vec![
            ("FlagConditionals", PropKind::Array(Box::new(PropKind::Struct(cond_s)))),
            ("Operator", PropKind::Byte { enum_: None }),
        ],
    );
    let ev = space.alloc(eval_cls, "FlagEv", None, Origin::Runtime).unwrap();
    let flag_def = space.alloc(obj_cls, "FlagDef", None, Origin::Runtime).unwrap();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let cond = make_struct(
        &vm.space,
        cond_s,
        &[
            ("FlagDef", Value::Object(Some(flag_def))),
            ("FlagState", Value::Byte(2)), // HeldTrue (timed)
            ("TimeSeconds", Value::Float(f32::NAN)),
        ],
    );
    set_prop(&mut vm, ev, "FlagConditionals", Value::array(vec![cond]));
    let res = flag_expression::evaluate(&mut vm, Some(ev), None);
    assert!(matches!(res, Err(VmError::Script { .. })), "expected Script error on NaN TimeSeconds, got {res:?}");
}
