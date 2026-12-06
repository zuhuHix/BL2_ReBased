//! The class-level part's declaration checks (lane IMPL-LINKS-13-14; NATIVE_LINKS_13_14.md section 8, test 1) on
//! invented classes (AGENTS.md rule 9). Its writes are tested in `pools/tests.rs`, mod `class_part`.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

/// A controller, a pawn whose `EncumbranceResistance` is declared `pawn_kind`, and a class that declares
/// `BaseEncumbranceResistance` only when `with_field`.
fn world(pawn_kind: PropKind, with_field: bool) -> (Vm, ObjRef) {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::standard().unwrap()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let fields = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init = vm.space.classes.define_struct("Engine.ToyClass.AttributeInitializationData", None, fields).unwrap();
    let props = if with_field { vec![decl(&mut vm, "BaseEncumbranceResistance", PropKind::Struct(init))] } else { vec![] };
    let class = vm.space.classes.define("Engine.ToyClass", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "EncumbranceResistance", pawn_kind)];
    let pawn_class = vm.space.classes.define("Engine.Pawn", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "CharacterClass", o.clone()),
        decl(&mut vm, "ResourcePoolManager", o.clone()),
    ];
    let controller_class = vm.space.classes.define("Engine.Controller", Some(object), props).unwrap();
    let alloc = |vm: &mut Vm, c, n: &str| vm.space.alloc(c, n, None, Origin::Runtime).unwrap();
    let (c, p, k) = (alloc(&mut vm, controller_class, "C"), alloc(&mut vm, pawn_class, "P"), alloc(&mut vm, class, "K"));
    let set = |vm: &mut Vm, o: ObjRef, n: &str, v: Value| {
        let pr = vm.space.prop(vm.space.heap.get(o).unwrap().class, n).unwrap();
        vm.space.write(o, PropAddr::scalar(pr), v).unwrap();
    };
    set(&mut vm, c, "Pawn", Value::Object(Some(p)));
    set(&mut vm, c, "CharacterClass", Value::Object(Some(k)));
    (vm, c)
}

/// A class that declares no `BaseEncumbranceResistance`, and a pawn whose `EncumbranceResistance` is an int: each a
/// script error, before any write.
#[test]
fn mistyped_or_missing_fields_are_script_errors_before_any_write() {
    for (kind, with_field) in [(PropKind::Float, false), (PropKind::Int, true)] {
        let (mut vm, c) = world(kind.clone(), with_field);
        let before = vm.space.heap.committed_writes();
        let e = recalculate_attribute_initialized_state(&mut vm, c).unwrap_err();
        assert!(matches!(&e, VmError::Script { .. }), "{kind:?} {with_field}: {e:?}");
        assert_eq!(vm.space.heap.committed_writes(), before);
    }
}

/// Gaps section 3.4: `WillowPlayerController.RecalculateAttributeInitializedState` writes all 10
/// `StatusEffectsComponent` base + stack-recompute resistance attributes in exact `RESISTANCES` order.
#[test]
fn player_controller_step3_writes_all_ten_status_effect_resistances() {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::standard().unwrap()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let init_fields = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_s = vm
        .space
        .classes
        .define_struct("Engine.ToyClass.AttributeInitializationData", None, init_fields)
        .unwrap();

    let mut class_props = Vec::new();
    for name in RESISTANCES {
        class_props.push(decl(&mut vm, &format!("Base{name}ResistanceModifier"), PropKind::Struct(init_s)));
    }
    let cc_base = vm.space.classes.define("WillowGame.WillowCharacterClassDefinition", Some(object), class_props).unwrap();

    // StatusEffectsComponent with all 10 stack attributes (value + BaseValue + ModifierStack), linked via link_attribute.
    let mut sec_props = Vec::new();
    let mut triples = Vec::new();
    for name in RESISTANCES {
        let v_name = format!("{name}ResistanceModifier");
        let b_name = format!("{v_name}BaseValue");
        let s_name = format!("{v_name}ModifierStack");
        sec_props.push(decl(&mut vm, &v_name, PropKind::FloatAttribute).with_flags(PropertyDecl::STACK_ATTRIBUTE));
        sec_props.push(decl(&mut vm, &b_name, PropKind::FloatAttribute).with_flags(PropertyDecl::PLAIN_ATTRIBUTE));
        sec_props.push(decl(&mut vm, &s_name, PropKind::Array(Box::new(o.clone()))));
        triples.push((
            vm.space.names.intern(&v_name),
            vm.space.names.intern(&b_name),
            vm.space.names.intern(&s_name),
        ));
    }
    let sec_c = vm.space.classes.define("WillowGame.StatusEffectsComponent", Some(object), sec_props).unwrap();
    for (v, b, s) in triples {
        vm.space.classes.link_attribute(sec_c, v, b, s).unwrap();
    }

    let pawn_props = vec![decl(&mut vm, "StatusEffectComp", o.clone())];
    let pawn_c = vm.space.classes.define("Engine.Pawn", Some(object), pawn_props).unwrap();
    let ctrl_props = vec![
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "MyWillowPawn", o.clone()),
        decl(&mut vm, "CharacterClass", o.clone()),
        decl(&mut vm, "ResourcePoolManager", o.clone()),
    ];
    let ctrl_c = vm
        .space
        .classes
        .define("WillowGame.WillowPlayerController", Some(object), ctrl_props)
        .unwrap();

    let ctrl = vm.space.alloc(ctrl_c, "PC", None, Origin::Runtime).unwrap();
    let pawn = vm.space.alloc(pawn_c, "MayaPawn", None, Origin::Runtime).unwrap();
    let sec = vm.space.alloc(sec_c, "SEC", None, Origin::Runtime).unwrap();
    let cc = vm.space.alloc(cc_base, "MayaClass", None, Origin::Runtime).unwrap();

    let set = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
        let p = vm.space.prop(vm.space.heap.get(obj).unwrap().class, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
    };
    let get = |vm: &Vm, obj: ObjRef, name: &str| -> Value {
        let p = vm.space.prop(vm.space.heap.get(obj).unwrap().class, name).unwrap();
        vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
    };

    // Leave Pawn=None (so step 1 skips) and set MyWillowPawn=pawn (so step 3 runs).
    set(&mut vm, pawn, "StatusEffectComp", Value::Object(Some(sec)));
    set(&mut vm, ctrl, "MyWillowPawn", Value::Object(Some(pawn)));
    set(&mut vm, ctrl, "CharacterClass", Value::Object(Some(cc)));
    for (i, name) in RESISTANCES.iter().enumerate() {
        let val = Value::structure(
            init_s,
            vec![
                Value::Float((i + 1) as f32 * 0.1),
                Value::Object(None),
                Value::Object(None),
                Value::Float(1.0),
            ],
        );
        set(&mut vm, cc, &format!("Base{name}ResistanceModifier"), val);
    }

    recalculate_attribute_initialized_state(&mut vm, ctrl).unwrap();
    for (i, name) in RESISTANCES.iter().enumerate() {
        let expected = (i + 1) as f32 * 0.1;
        let v = get(&vm, sec, &format!("{name}ResistanceModifier"));
        let bv = get(&vm, sec, &format!("{name}ResistanceModifierBaseValue"));
        assert_eq!(bv, Value::Float(expected), "{name} BaseValue");
        assert_eq!(v, Value::Float(expected), "{name} effective Value");
    }
}

/// Gaps section 3.3: `WillowMind.RecalculateAttributeInitializedState` refreshes matching active skills via the
/// grade formula (`base + per_grade * steps + bonus`), updates `NextContextUpdateTime`, clears
/// `bForceRefreshModifiersNextTick` & `bUpdatingSkills`, respects `bUpdatingSkills` re-entrancy, and refuses
/// non-empty `SkillConstraints` with `NotPorted` write-free.
#[test]
fn willow_mind_skill_refresh_recomputes_grade_formula_and_guards_reentrancy_and_constraints() {
    use ow_core::Missing;
    use ow_vm::api::{FunctionDecl, NativeCall};

    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::standard().unwrap()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let init_fields = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_s = vm
        .space
        .classes
        .define_struct("Engine.Toy.AttributeInitializationData", None, init_fields)
        .unwrap();
    let bonus_fields = vec![
        decl(&mut vm, "GradeToApplyAt", PropKind::Int),
        decl(&mut vm, "Modifier", PropKind::Float),
    ];
    let bonus_s = vm
        .space
        .classes
        .define_struct("WillowGame.Toy.SkillBonusUpgradeData", None, bonus_fields)
        .unwrap();
    let effect_data_fields = vec![
        decl(&mut vm, "AttributeToModify", o.clone()),
        decl(&mut vm, "GradeToStartApplyingEffect", PropKind::Int),
        decl(&mut vm, "BaseModifierValue", PropKind::Struct(init_s)),
        decl(&mut vm, "PerGradeUpgradeInterval", PropKind::Int),
        decl(&mut vm, "PerGradeUpgrade", PropKind::Struct(init_s)),
        decl(&mut vm, "BonusUpgradeList", PropKind::Array(Box::new(PropKind::Struct(bonus_s)))),
    ];
    let effect_data_s = vm
        .space
        .classes
        .define_struct("WillowGame.Toy.SkillEffectData", None, effect_data_fields)
        .unwrap();
    let applied_effect_fields = vec![
        decl(&mut vm, "EffectData", PropKind::Struct(effect_data_s)),
        decl(&mut vm, "Modifier", o.clone()),
        decl(&mut vm, "Contexts", PropKind::Array(Box::new(o.clone()))),
    ];
    let applied_effect_s = vm
        .space
        .classes
        .define_struct("WillowGame.Toy.AppliedSkillEffect", None, applied_effect_fields)
        .unwrap();

    let wi_fields = vec![decl(&mut vm, "Game", o.clone()), decl(&mut vm, "TimeSeconds", PropKind::Float)];
    let wi_c = vm.space.classes.define("Engine.WorldInfo", Some(object), wi_fields).unwrap();
    let gi_c = vm.space.classes.define("WillowGame.WillowGameInfo", Some(object), vec![]).unwrap();
    let sm_fields = vec![
        decl(&mut vm, "bUpdatingSkills", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
    ];
    let sm_c = vm.space.classes.define("WillowGame.SkillManager", Some(object), sm_fields).unwrap();
    let sdef_fields = vec![
        decl(&mut vm, "DurationType", PropKind::Byte { enum_: None }),
        decl(&mut vm, "SkillEffectUpdateIterval", PropKind::Float),
        decl(&mut vm, "SkillConstraints", PropKind::Array(Box::new(o.clone()))),
    ];
    let sdef_c = vm.space.classes.define("WillowGame.SkillDefinition", Some(object), sdef_fields).unwrap();
    let mod_fields = vec![decl(&mut vm, "Value", PropKind::Float)];
    let mod_c = vm.space.classes.define("Core.AttributeModifier", Some(object), mod_fields).unwrap();
    let skill_fields = vec![
        decl(&mut vm, "SkillInstigator", o.clone()),
        decl(&mut vm, "SkillState", PropKind::Byte { enum_: None }),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "Grade", PropKind::Int),
        decl(&mut vm, "bForceRefreshModifiersNextTick", PropKind::Bool),
        decl(&mut vm, "NextContextUpdateTime", PropKind::Float),
        decl(&mut vm, "SkillEffects", PropKind::Array(Box::new(PropKind::Struct(applied_effect_s)))),
    ];
    let skill_c = vm.space.classes.define("WillowGame.Skill", Some(object), skill_fields).unwrap();
    let mind_fields = vec![
        decl(&mut vm, "WorldInfo", o.clone()),
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "CharacterClass", o.clone()),
        decl(&mut vm, "AIClass", o.clone()),
        decl(&mut vm, "MyWillowPawn", o.clone()),
        decl(&mut vm, "ResourcePoolManager", o.clone()),
    ];
    let mind_c = vm.space.classes.define("WillowGame.WillowMind", Some(object), mind_fields).unwrap();

    let wi = vm.space.alloc(wi_c, "WI", None, Origin::Runtime).unwrap();
    let gi = vm.space.alloc(gi_c, "GI", None, Origin::Runtime).unwrap();
    let sm = vm.space.alloc(sm_c, "SM", None, Origin::Runtime).unwrap();
    let sdef = vm.space.alloc(sdef_c, "SDef", None, Origin::Runtime).unwrap();
    let modifier = vm.space.alloc(mod_c, "Mod0", None, Origin::Runtime).unwrap();
    let skill = vm.space.alloc(skill_c, "Skill0", None, Origin::Runtime).unwrap();
    let mind = vm.space.alloc(mind_c, "Mind0", None, Origin::Runtime).unwrap();

    let f_sm = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowGameInfo.GetSkillManager").unwrap(),
                "WillowGameInfo.GetSkillManager()",
            )
            .with_owner(gi_c),
        )
        .unwrap();
    vm.declare_method(gi_c, "GetSkillManager", None, f_sm).unwrap();
    vm.register_native_for(f_sm, Rc::new(move |_: &mut NativeCall<'_>| Ok(Value::Object(Some(sm)))))
        .unwrap();

    let set = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
        let p = vm.space.prop(vm.space.heap.get(obj).unwrap().class, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
    };
    let get = |vm: &Vm, obj: ObjRef, name: &str| -> Value {
        let p = vm.space.prop(vm.space.heap.get(obj).unwrap().class, name).unwrap();
        vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
    };
    let init_val = |c: f32| {
        Value::structure(init_s, vec![Value::Float(c), Value::Object(None), Value::Object(None), Value::Float(1.0)])
    };

    set(&mut vm, wi, "Game", Value::Object(Some(gi)));
    set(&mut vm, wi, "TimeSeconds", Value::Float(10.0));
    set(&mut vm, mind, "WorldInfo", Value::Object(Some(wi)));
    set(&mut vm, sdef, "SkillEffectUpdateIterval", Value::Float(2.5));
    set(&mut vm, sm, "ActiveSkills", Value::array(vec![Value::Object(Some(skill))]));
    set(&mut vm, skill, "SkillInstigator", Value::Object(Some(mind)));
    set(&mut vm, skill, "SkillState", Value::Byte(1));
    set(&mut vm, skill, "Definition", Value::Object(Some(sdef)));
    // Grade = 5, start = 1, interval = 2 -> steps = (5 - 1) / 2 = 2.
    // base = 10.0, per_grade = 3.0 -> 10 + 3*2 = 16.0.
    // BonusUpgradeList: Grade 3 (+1.5), Grade 5 (+4.0), Grade 7 (+9.0) -> Grade 5 wins (diff 0) -> 20.0.
    set(&mut vm, skill, "Grade", Value::Int(5));
    let ed = Value::structure(
        effect_data_s,
        vec![
            Value::Object(None),
            Value::Int(1),
            init_val(10.0),
            Value::Int(2),
            init_val(3.0),
            Value::array(vec![
                Value::structure(bonus_s, vec![Value::Int(3), Value::Float(1.5)]),
                Value::structure(bonus_s, vec![Value::Int(5), Value::Float(4.0)]),
                Value::structure(bonus_s, vec![Value::Int(7), Value::Float(9.0)]),
            ]),
        ],
    );
    let ae = Value::structure(applied_effect_s, vec![ed, Value::Object(Some(modifier)), Value::array(vec![])]);
    set(&mut vm, skill, "SkillEffects", Value::array(vec![ae]));

    recalculate_attribute_initialized_state(&mut vm, mind).unwrap();
    assert_eq!(get(&vm, modifier, "Value"), Value::Float(20.0));
    assert_eq!(get(&vm, skill, "bForceRefreshModifiersNextTick"), Value::Bool(false));
    assert_eq!(get(&vm, skill, "NextContextUpdateTime"), Value::Float(12.5));
    assert_eq!(get(&vm, sm, "bUpdatingSkills"), Value::Bool(false));

    // Re-entrancy guard: bUpdatingSkills == true skips refresh cleanly with 0 writes.
    set(&mut vm, modifier, "Value", Value::Float(99.0));
    set(&mut vm, sm, "bUpdatingSkills", Value::Bool(true));
    let before = vm.space.heap.committed_writes();
    recalculate_attribute_initialized_state(&mut vm, mind).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), before);
    assert_eq!(get(&vm, modifier, "Value"), Value::Float(99.0));
    set(&mut vm, sm, "bUpdatingSkills", Value::Bool(false));

    // Non-empty SkillConstraints -> NotPorted write-free.
    set(&mut vm, sdef, "SkillConstraints", Value::array(vec![Value::Object(Some(sdef))]));
    let before = vm.space.heap.committed_writes();
    let err = recalculate_attribute_initialized_state(&mut vm, mind).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), before);

    // Paused (SkillState == 2) without failing constraints would transition to Active -> NotPorted write-free.
    set(&mut vm, sdef, "SkillConstraints", Value::array(vec![]));
    set(&mut vm, skill, "SkillState", Value::Byte(2));
    let before = vm.space.heap.committed_writes();
    let err = recalculate_attribute_initialized_state(&mut vm, mind).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), before);
}

/// Hydrogen High #2 regression: in `WillowMind.RecalculateAttributeInitializedState`'s skill refresh,
/// - `bIsSimpleAttribute == true` skips `check_modifier_chain`, `remove_modifier`, and `add_modifier` cleanly
///   (even with a context/resolver that would fail stack-modifier operations), while still updating `Modifier.Value`.
/// - `evaluate_init` is deferred past preflight into commit, so a preflight refusal on a later skill effect
///   draws 0 RNG and triggers 0 loads even when an earlier effect has `RandomVariance` enabled.
#[test]
fn willow_mind_skill_refresh_skips_simple_attribute_and_defers_rng_past_preflight() {
    use ow_core::Missing;
    use ow_vm::api::{FunctionDecl, NativeCall};

    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::standard().unwrap()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let def_s = |vm: &mut Vm, name: &str, props: Vec<(&str, PropKind)>| {
        let ds: Vec<_> = props.into_iter().map(|(n, k)| decl(vm, n, k)).collect();
        vm.space.classes.define_struct(name, None, ds).unwrap()
    };
    let def_c = |vm: &mut Vm, name: &str, super_c: ow_object::ids::ClassId, props: Vec<(&str, PropKind)>| {
        let ds: Vec<_> = props.into_iter().map(|(n, k)| decl(vm, n, k)).collect();
        vm.space.classes.define(name, Some(super_c), ds).unwrap()
    };

    let init_s = def_s(
        &mut vm,
        "Engine.Toy.AttributeInitializationData",
        vec![
            ("BaseValueConstant", PropKind::Float),
            ("BaseValueAttribute", o.clone()),
            ("InitializationDefinition", o.clone()),
            ("BaseValueScaleConstant", PropKind::Float),
        ],
    );
    let formula_s = def_s(
        &mut vm,
        "Engine.AttributeValueFormula",
        vec![
            ("bEnabled", PropKind::Bool),
            ("Multiplier", PropKind::Struct(init_s)),
            ("Level", PropKind::Struct(init_s)),
            ("Power", PropKind::Struct(init_s)),
            ("Offset", PropKind::Struct(init_s)),
        ],
    );
    let cond_s = def_s(
        &mut vm,
        "Engine.AttributeConditionalInitialization",
        vec![
            ("bEnabled", PropKind::Bool),
            ("ConditionalExpressionList", PropKind::Array(Box::new(o.clone()))),
            ("ConditionalValue", PropKind::Struct(init_s)),
        ],
    );
    let var_s = def_s(
        &mut vm,
        "Engine.AttributeRandomVariance",
        vec![
            ("bEnabled", PropKind::Bool),
            ("LowerBound", PropKind::Struct(init_s)),
            ("UpperBound", PropKind::Struct(init_s)),
            ("bUseIntegerRandomization", PropKind::Bool),
        ],
    );
    let range_s = def_s(
        &mut vm,
        "Engine.AttributeRangeRestriction",
        vec![
            ("bEnableMinValueRestriction", PropKind::Bool),
            ("bEnableMaxValueRestriction", PropKind::Bool),
            ("MinValue", PropKind::Struct(init_s)),
            ("MaxValue", PropKind::Struct(init_s)),
        ],
    );
    let init_def_c = def_c(
        &mut vm,
        "Engine.AttributeInitializationDefinition",
        object,
        vec![
            ("ValueFormula", PropKind::Struct(formula_s)),
            ("ConditionalInitialization", PropKind::Struct(cond_s)),
            ("RandomVariance", PropKind::Struct(var_s)),
            ("RangeRestriction", PropKind::Struct(range_s)),
            ("BaseValueMode", PropKind::Byte { enum_: None }),
            ("RoundingMode", PropKind::Byte { enum_: None }),
        ],
    );

    let bonus_s = def_s(
        &mut vm,
        "WillowGame.Toy.SkillBonusUpgradeData",
        vec![
            ("GradeToApplyAt", PropKind::Byte { enum_: None }),
            ("Modifier", PropKind::Float),
        ],
    );
    let effect_data_s = def_s(
        &mut vm,
        "WillowGame.Toy.SkillEffectData",
        vec![
            ("AttributeToModify", o.clone()),
            ("GradeToStartApplyingEffect", PropKind::Int),
            ("BaseModifierValue", PropKind::Struct(init_s)),
            ("PerGradeUpgradeInterval", PropKind::Int),
            ("PerGradeUpgrade", PropKind::Struct(init_s)),
            ("BonusUpgradeList", PropKind::Array(Box::new(PropKind::Struct(bonus_s)))),
        ],
    );
    let applied_effect_s = def_s(
        &mut vm,
        "WillowGame.Toy.AppliedSkillEffect",
        vec![
            ("EffectData", PropKind::Struct(effect_data_s)),
            ("Modifier", o.clone()),
            ("Contexts", PropKind::Array(Box::new(o.clone()))),
        ],
    );

    let attr_base_c = def_c(
        &mut vm,
        "Engine.AttributeDefinitionBase",
        object,
        vec![
            ("ContextResolverChain", PropKind::Array(Box::new(o.clone()))),
            ("ValueResolverChain", PropKind::Array(Box::new(o.clone()))),
            ("bIsSimpleAttribute", PropKind::Bool),
        ],
    );
    let bad_val_res_c = def_c(&mut vm, "Test.UnsupportedValRes", object, vec![]);
    let wi_c = def_c(
        &mut vm,
        "Engine.WorldInfo",
        object,
        vec![("Game", o.clone()), ("TimeSeconds", PropKind::Float)],
    );
    let gi_c = def_c(&mut vm, "WillowGame.WillowGameInfo", object, vec![]);
    let sm_c = def_c(
        &mut vm,
        "WillowGame.SkillManager",
        object,
        vec![
            ("bUpdatingSkills", PropKind::Bool),
            ("ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        ],
    );
    let sdef_c = def_c(
        &mut vm,
        "WillowGame.SkillDefinition",
        object,
        vec![
            ("DurationType", PropKind::Byte { enum_: None }),
            ("SkillEffectUpdateIterval", PropKind::Float),
            ("SkillConstraints", PropKind::Array(Box::new(o.clone()))),
        ],
    );
    let mod_c = def_c(&mut vm, "Core.AttributeModifier", object, vec![("Value", PropKind::Float)]);
    let skill_c = def_c(
        &mut vm,
        "WillowGame.Skill",
        object,
        vec![
            ("SkillInstigator", o.clone()),
            ("SkillState", PropKind::Byte { enum_: None }),
            ("Definition", o.clone()),
            ("Grade", PropKind::Int),
            ("bForceRefreshModifiersNextTick", PropKind::Bool),
            ("NextContextUpdateTime", PropKind::Float),
            ("SkillEffects", PropKind::Array(Box::new(PropKind::Struct(applied_effect_s)))),
        ],
    );
    let mind_c = def_c(
        &mut vm,
        "WillowGame.WillowMind",
        object,
        vec![
            ("WorldInfo", o.clone()),
            ("Pawn", o.clone()),
            ("CharacterClass", o.clone()),
            ("AIClass", o.clone()),
            ("MyWillowPawn", o.clone()),
            ("ResourcePoolManager", o.clone()),
        ],
    );

    let wi = vm.space.alloc(wi_c, "WI", None, Origin::Runtime).unwrap();
    let gi = vm.space.alloc(gi_c, "GI", None, Origin::Runtime).unwrap();
    let sm = vm.space.alloc(sm_c, "SM", None, Origin::Runtime).unwrap();
    let sdef = vm.space.alloc(sdef_c, "SDef", None, Origin::Runtime).unwrap();
    let mod_simple = vm.space.alloc(mod_c, "ModSimple", None, Origin::Runtime).unwrap();
    let mod_bad = vm.space.alloc(mod_c, "ModBad", None, Origin::Runtime).unwrap();
    let skill = vm.space.alloc(skill_c, "Skill0", None, Origin::Runtime).unwrap();
    let mind = vm.space.alloc(mind_c, "Mind0", None, Origin::Runtime).unwrap();
    let bad_vr = vm.space.alloc(bad_val_res_c, "BadVR", None, Origin::Runtime).unwrap();

    let f_sm = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("WillowGame.WillowGameInfo.GetSkillManager").unwrap(),
                "WillowGameInfo.GetSkillManager()",
            )
            .with_owner(gi_c),
        )
        .unwrap();
    vm.declare_method(gi_c, "GetSkillManager", None, f_sm).unwrap();
    vm.register_native_for(f_sm, Rc::new(move |_: &mut NativeCall<'_>| Ok(Value::Object(Some(sm)))))
        .unwrap();

    let set = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
        let p = vm.space.prop(vm.space.heap.get(obj).unwrap().class, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
    };
    let get = |vm: &Vm, obj: ObjRef, name: &str| -> Value {
        let p = vm.space.prop(vm.space.heap.get(obj).unwrap().class, name).unwrap();
        vm.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
    };
    let init_val = |c: f32, def_opt: Option<ObjRef>| {
        Value::structure(init_s, vec![Value::Float(c), Value::Object(None), Value::Object(def_opt), Value::Float(1.0)])
    };

    // RandomVariance InitDef that draws RNG when evaluated.
    let init_def = vm.space.alloc(init_def_c, "InitDef_Var", None, Origin::Runtime).unwrap();
    let mut var_val = vm.space.classes.struct_layout(var_s).unwrap().zero().as_struct().unwrap().clone();
    var_val.fields[0] = Value::Bool(true);
    var_val.fields[1] = init_val(1.0, None);
    var_val.fields[2] = init_val(10.0, None);
    var_val.fields[3] = Value::Bool(false);
    set(&mut vm, init_def, "RandomVariance", Value::Struct(Rc::new(var_val)));

    // Simple attribute (bIsSimpleAttribute = true) with an unsupported ValueResolverChain:
    // skipped cleanly because simple attributes do not use check_modifier_chain / remove_modifier / add_modifier.
    let simple_attr = vm.space.alloc(attr_base_c, "Attr_Simple", None, Origin::Runtime).unwrap();
    set(&mut vm, simple_attr, "bIsSimpleAttribute", Value::Bool(true));
    set(&mut vm, simple_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(bad_vr))]));

    // Non-simple attribute (bIsSimpleAttribute = false) with an unsupported ValueResolverChain -> fails preflight!
    let stack_bad_attr = vm.space.alloc(attr_base_c, "Attr_StackBad", None, Origin::Runtime).unwrap();
    set(&mut vm, stack_bad_attr, "bIsSimpleAttribute", Value::Bool(false));
    set(&mut vm, stack_bad_attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(bad_vr))]));

    set(&mut vm, wi, "Game", Value::Object(Some(gi)));
    set(&mut vm, wi, "TimeSeconds", Value::Float(10.0));
    set(&mut vm, mind, "WorldInfo", Value::Object(Some(wi)));
    set(&mut vm, sdef, "SkillEffectUpdateIterval", Value::Float(2.0));
    set(&mut vm, sm, "ActiveSkills", Value::array(vec![Value::Object(Some(skill))]));
    set(&mut vm, skill, "SkillInstigator", Value::Object(Some(mind)));
    set(&mut vm, skill, "SkillState", Value::Byte(1));
    set(&mut vm, skill, "Definition", Value::Object(Some(sdef)));
    set(&mut vm, skill, "Grade", Value::Int(3));

    // Effect 0: simple attribute + RandomVariance + byte GradeToApplyAt bonus (+2.5).
    let ed_simple = Value::structure(
        effect_data_s,
        vec![
            Value::Object(Some(simple_attr)),
            Value::Int(1),
            init_val(5.0, Some(init_def)),
            Value::Int(1),
            init_val(1.0, None),
            Value::array(vec![Value::structure(bonus_s, vec![Value::Byte(3), Value::Float(2.5)])]),
        ],
    );
    let ae_simple = Value::structure(
        applied_effect_s,
        vec![ed_simple, Value::Object(Some(mod_simple)), Value::array(vec![Value::Object(Some(mind))])],
    );

    // Effect 1: non-simple unsupported attribute -> preflight refusal!
    let ed_bad = Value::structure(
        effect_data_s,
        vec![
            Value::Object(Some(stack_bad_attr)),
            Value::Int(1),
            init_val(1.0, None),
            Value::Int(1),
            init_val(0.0, None),
            Value::array(vec![]),
        ],
    );
    let ae_bad = Value::structure(
        applied_effect_s,
        vec![ed_bad, Value::Object(Some(mod_bad)), Value::array(vec![Value::Object(Some(mind))])],
    );

    // 1. With [ae_simple, ae_bad]: preflight refuses ae_bad with 0 RNG draws, 0 loads, 0 heap writes!
    set(&mut vm, skill, "SkillEffects", Value::array(vec![ae_simple.clone(), ae_bad]));
    let (w0, d0, l0) = (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions());
    let err = recalculate_attribute_initialized_state(&mut vm, mind).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && !n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX)),
        "expected clean write-free preflight refusal, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w0, "0 heap writes on preflight refusal");
    assert_eq!(vm.rng.draws(), d0, "0 RNG draws on preflight refusal");
    assert_eq!(vm.defs.load_transitions(), l0, "0 loads on preflight refusal");

    // 2. With only [ae_simple]: bIsSimpleAttribute == true skips modifier chain probes/remove/add,
    //    commits once (1 RNG draw), and writes Modifier.Value in [5 + 1*2 + 2.5 + 1.0 ..= 5 + 1*2 + 2.5 + 10.0].
    set(&mut vm, skill, "SkillEffects", Value::array(vec![ae_simple]));
    let d1 = vm.rng.draws();
    recalculate_attribute_initialized_state(&mut vm, mind).unwrap();
    assert_eq!(vm.rng.draws(), d1 + 1, "commit draws RNG exactly once");
    let Value::Float(v) = get(&vm, mod_simple, "Value") else { panic!("expected float") };
    assert!((10.5..=19.5).contains(&v), "expected computed value in [10.5, 19.5], got {v}");
    assert_eq!(get(&vm, sm, "bUpdatingSkills"), Value::Bool(false));
}

/// Direct, cooked-archetype-inherited, and runtime-archetype-inherited decode-skipped properties on a controller
/// refuse write-free with `NotYet::not_read` in Off while leaving Reference untouched.
#[test]
fn skipped_controller_property_refuses_write_free_in_off() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints};
    use ow_package::testkit::script::ScriptToy;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-world-levelup-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let obj = t.class("Object", 0);
    let ctrl = t.class("WillowPlayerController", obj);
    t.prop("Object", ctrl, "CharacterClass", 0, obj);
    t.prop("Object", ctrl, "Pawn", 0, obj);
    t.prop("Object", ctrl, "MyWillowPawn", 0, obj);
    t.prop("Object", ctrl, "ResourcePoolManager", 0, obj);
    let none = t.none;
    let mut bad_p = ints(&[0]);
    bad_p.extend(t.p.tag("CharacterClass", "DelegateProperty", &[0; 12]));
    bad_p.extend_from_slice(&none);
    let direct_exp = t.p.add_export(ctrl, "PcSkipped_0", bad_p);
    let mut child_p = ints(&[0]);
    child_p.extend_from_slice(&none);
    t.p.add_export_with(Export {
        archetype: direct_exp,
        ..Export::new(ctrl, "PcSkippedChild_0", child_p)
    });
    let bytes = t.p.build();

    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let direct = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.PcSkipped_0").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, direct).unwrap();
    let cooked_child = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.PcSkippedChild_0").unwrap())
        .unwrap()
        .unwrap();
    vm.defs.ensure_loaded(&mut vm.space, cooked_child).unwrap();
    let ctrl_cls = vm.space.heap.get(direct).unwrap().class;
    let runtime_child = vm.space.alloc(ctrl_cls, "PcRuntimeChild", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(runtime_child).unwrap().archetype = Some(direct);

    for (label, pc) in [
        ("direct", direct),
        ("cooked archetype", cooked_child),
        ("runtime archetype", runtime_child),
    ] {
        let before = crate::pools::Counters::read(&vm);
        let err = recalculate_attribute_initialized_state(&mut vm, pc).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead && n.what.contains("skipped")), "{label}: {err:?}");
        assert_eq!(crate::pools::Counters::read(&vm), before, "{label}: write-free");
    }

    // Reference mode skips class parts and leaves `CharacterClass` unread (no NotRead refusal).
    let defs_ref = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm_ref = Vm::new(ObjectSpace::new(), defs_ref, Rc::new(AttributeSystem::new_empty()), ParityMode::Reference);
    let direct_ref = vm_ref.defs.find(&mut vm_ref.space, &ow_core::ObjectPath::parse("WillowGame.PcSkipped_0").unwrap()).unwrap().unwrap();
    vm_ref.defs.ensure_loaded(&mut vm_ref.space, direct_ref).unwrap();
    let out = recalculate_attribute_initialized_state(&mut vm_ref, direct_ref).unwrap();
    assert!(out.class_parts_skipped);

    let _ = std::fs::remove_dir_all(&dir);
}
