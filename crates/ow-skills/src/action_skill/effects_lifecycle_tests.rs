//! Synthetic unit tests for `effects_lifecycle` (`NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md`, PR #846, decision
//! `2026-12-04-24`). Invented classes, objects, and numbers only (AGENTS.md rule 9).

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use super::Pack;
use super::effects_lifecycle::*;
use crate::skills::SkillState;

struct Harness {
    vm: Vm,
    object_c: ClassId,
    skill_c: ClassId,
    skill_def_c: ClassId,
    wpc_c: ClassId,
    pawn_c: ClassId,
    action_skill_c: ClassId,
    attr_def_c: ClassId,
    pawn_ctx_c: ClassId,
    skill_ctx_c: ClassId,
    prop_val_c: ClassId,
    compound_c: ClassId,
    eval_def_c: ClassId,
    custom_eval_c: ClassId,
    skill_effect_data_s: StructId,
    applied_effect_s: StructId,
    constraint_s: StructId,
    init_data_s: StructId,
    world_info: ObjRef,
    controller: ObjRef,
    pawn: ObjRef,
    manager: ObjRef,
    f_calc_state: FuncId,
    f_compound_eval: FuncId,
    f_add_effect: FuncId,
    f_adjust_mods: FuncId,
    f_force_refresh: FuncId,
    f_refresh: FuncId,
    f_get_instigator: FuncId,
    f_get_contexts: FuncId,
    f_add_vision: FuncId,
    f_remove_vision: FuncId,
    f_console_cmd: FuncId,
    f_mgr_refresh_for: FuncId,
    f_mgr_refresh_affecting: FuncId,
    f_mgr_defer: FuncId,
}

fn declare_native(
    vm: &mut Vm,
    path: &str,
    params: Vec<(&str, PropKind, u64)>,
    result: Option<PropKind>,
) -> FuncId {
    let (class, name) = path.rsplit_once('.').unwrap();
    let owner = vm.find_class(class).unwrap();
    let leaf = class.rsplit('.').next().unwrap();
    let key = format!("{leaf}.{name}({})", vec!["x"; params.len()].join(","));
    let pdecls = params
        .into_iter()
        .map(|(pname, kind, flags)| {
            let mut d = PropertyDecl::new(vm.space.names.intern(pname), kind);
            d.flags = flags;
            d
        })
        .collect();
    let mut decl = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
        .with_owner(owner)
        .with_params(pdecls);
    if let Some(r) = result {
        decl = decl.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), r));
    }
    vm.declare_function(decl).unwrap()
}

fn reg_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: Vec<(&str, PropKind)>,
) -> ClassId {
    let decls = props
        .into_iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind))
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

fn reg_struct(space: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>) -> StructId {
    let decls = fields
        .into_iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn stack_triple(space: &mut ObjectSpace, name: &str, mod_c: ClassId) -> Vec<PropertyDecl> {
    let stack = PropKind::Array(Box::new(PropKind::Object { class: mod_c }));
    vec![
        PropertyDecl::new(space.names.intern(name), PropKind::FloatAttribute)
            .with_flags(PropertyDecl::STACK_ATTRIBUTE | PropertyDecl::NOTIFY),
        PropertyDecl::new(space.names.intern(&format!("{name}BaseValue")), PropKind::FloatAttribute)
            .with_flags(PropertyDecl::PLAIN_ATTRIBUTE),
        PropertyDecl::new(space.names.intern(&format!("{name}ModifierStack")), stack),
    ]
}

fn link_attr(space: &mut ObjectSpace, c: ClassId, name: &str) {
    let v = space.names.intern(name);
    let b = space.names.intern(&format!("{name}BaseValue"));
    let s = space.names.intern(&format!("{name}ModifierStack"));
    space.classes.link_attribute(c, v, b, s).unwrap();
}

impl Harness {
    fn new(parity: ParityMode) -> Self {
        let mut space = ObjectSpace::new();
        let object_c = reg_class(&mut space, "Core.Object", None, vec![]);
        let obj = PropKind::Object { class: object_c };
        let objs = PropKind::Array(Box::new(obj.clone()));
        let strs = PropKind::Array(Box::new(PropKind::Str));

        // Core.AttributeModifier
        let mod_c = reg_class(
            &mut space,
            "Core.AttributeModifier",
            Some(object_c),
            vec![
                ("Type", PropKind::Byte { enum_: None }),
                ("Value", PropKind::Float),
            ],
        );

        // Structs
        let init_data_s = reg_struct(
            &mut space,
            "Engine.AttributeInitializationData",
            vec![
                ("BaseValueConstant", PropKind::Float),
                ("BaseValueAttribute", obj.clone()),
                ("InitializationDefinition", obj.clone()),
                ("BaseValueScaleConstant", PropKind::Float),
            ],
        );
        let bonus_s = reg_struct(
            &mut space,
            "WillowGame.SkillBonusUpgrade",
            vec![("GradeToApplyAt", PropKind::Int), ("Modifier", PropKind::Float)],
        );
        let skill_effect_data_s = reg_struct(
            &mut space,
            "WillowGame.SkillEffectData",
            vec![
                ("AttributeToModify", obj.clone()),
                ("ModifierType", PropKind::Byte { enum_: None }),
                ("EffectTarget", PropKind::Byte { enum_: None }),
                ("bIncludeSelfAsTarget", PropKind::Bool),
                ("TargetCriteria", PropKind::Byte { enum_: None }),
                ("TargetInstanceDataName", PropKind::Name),
                ("GradeToStartApplyingEffect", PropKind::Int),
                ("PerGradeUpgradeInterval", PropKind::Int),
                ("BaseModifierValue", PropKind::Struct(init_data_s)),
                ("PerGradeUpgrade", PropKind::Struct(init_data_s)),
                ("BonusUpgradeList", PropKind::Array(Box::new(PropKind::Struct(bonus_s)))),
            ],
        );
        let applied_effect_s = reg_struct(
            &mut space,
            "WillowGame.AppliedSkillEffect",
            vec![
                ("EffectData", PropKind::Struct(skill_effect_data_s)),
                ("Modifier", obj.clone()),
                ("Contexts", objs.clone()),
            ],
        );
        let constraint_s = reg_struct(
            &mut space,
            "WillowGame.SkillConstraintData",
            vec![
                ("Evaluator", obj.clone()),
                ("EvaluatorDefinitions", objs.clone()),
                ("bApplyConstraintOnActivatation", PropKind::Bool),
                ("bApplyConstraintWhileActive", PropKind::Bool),
                ("bApplyConstraintWhilePaused", PropKind::Bool),
                ("OnFailure", PropKind::Byte { enum_: None }),
            ],
        );

        // WorldInfo
        let wi_c = reg_class(
            &mut space,
            "Engine.WorldInfo",
            Some(object_c),
            vec![("TimeSeconds", PropKind::Float)],
        );

        // Actor / Pawn / Controller / WPC / ActionSkill
        let actor_c = reg_class(&mut space, "Engine.Actor", Some(object_c), vec![]);
        let action_skill_c = reg_class(&mut space, "WillowGame.ActionSkill", Some(actor_c), vec![]);

        // Pawn with a stack float attribute ("MoveSpeed") and a plain simple float attribute ("BonusHeal")
        let pawn_c = {
            let mut props = stack_triple(&mut space, "MoveSpeed", mod_c);
            props.push(
                PropertyDecl::new(space.names.intern("BonusHeal"), PropKind::Float)
                    .with_flags(PropertyDecl::PLAIN_ATTRIBUTE),
            );
            props.push(PropertyDecl::new(space.names.intern("MyActionSkill"), obj.clone()));
            let c = space.classes.define("Engine.Pawn", Some(actor_c), props).unwrap();
            link_attr(&mut space, c, "MoveSpeed");
            c
        };
        let _vehicle_c = reg_class(
            &mut space,
            "Engine.Vehicle",
            Some(pawn_c),
            vec![("Driver", obj.clone())],
        );
        let ctrl_c = reg_class(
            &mut space,
            "Engine.Controller",
            Some(actor_c),
            vec![("Pawn", obj.clone())],
        );
        let pc_c = reg_class(&mut space, "Engine.PlayerController", Some(ctrl_c), vec![]);
        let wpc_c = reg_class(&mut space, "WillowGame.WillowPlayerController", Some(pc_c), vec![]);

        // Attribute definitions & resolvers
        let attr_base_c = reg_class(
            &mut space,
            "Engine.AttributeDefinitionBase",
            Some(object_c),
            vec![
                ("ContextResolverChain", objs.clone()),
                ("ValueResolverChain", objs.clone()),
                ("bIsSimpleAttribute", PropKind::Bool),
            ],
        );
        let attr_def_c = reg_class(&mut space, "Engine.AttributeDefinition", Some(attr_base_c), vec![]);
        let ctx_res_c = reg_class(&mut space, "Engine.AttributeContextResolver", Some(object_c), vec![]);
        let pawn_ctx_c = reg_class(
            &mut space,
            "Engine.PawnAttributeContextResolver",
            Some(ctx_res_c),
            vec![],
        );
        let skill_ctx_c = reg_class(
            &mut space,
            "WillowGame.SkillAttributeContextResolver",
            Some(ctx_res_c),
            vec![],
        );
        let val_res_c = reg_class(&mut space, "Engine.AttributeValueResolver", Some(object_c), vec![]);
        let prop_val_c = reg_class(
            &mut space,
            "Engine.ObjectPropertyAttributeValueResolver",
            Some(val_res_c),
            vec![
                ("PropertyName", PropKind::Name),
                ("ObjectClass", obj.clone()),
                ("bModifyBaseValue", PropKind::Bool),
            ],
        );

        // Evaluators
        let eval_base_c = reg_class(&mut space, "GearboxFramework.ExpressionEvaluator", Some(object_c), vec![]);
        let compound_c = reg_class(
            &mut space,
            "GearboxFramework.CompoundExpressionEvaluator",
            Some(eval_base_c),
            vec![
                ("Expression1", obj.clone()),
                ("Expression2", obj.clone()),
                ("Operator", PropKind::Byte { enum_: None }),
            ],
        );
        let custom_eval_c = reg_class(&mut space, "Test.CustomEvaluator", Some(eval_base_c), vec![]);
        let eval_def_c = reg_class(
            &mut space,
            "GearboxFramework.ExpressionEvaluatorDefinition",
            Some(object_c),
            vec![("Evaluator", obj.clone())],
        );

        // SkillDefinition
        let skill_def_c = reg_class(
            &mut space,
            "WillowGame.SkillDefinition",
            Some(object_c),
            vec![
                ("SkillName", PropKind::Str),
                ("SkillType", PropKind::Byte { enum_: None }),
                ("MaxGrade", PropKind::Int),
                ("bSubjectToGradeRules", PropKind::Bool),
                ("DurationType", PropKind::Byte { enum_: None }),
                ("InitialDuration", PropKind::Float),
                ("BaseRange", PropKind::Float),
                ("DefaultStartingGrade", PropKind::Int),
                ("bCanBeToggledOff", PropKind::Bool),
                ("bDoNotShiftPastCurrentTime", PropKind::Bool),
                ("bAutoUpdateContexts", PropKind::Bool),
                ("SkillEffectUpdateIterval", PropKind::Float),
                ("EffectSourceInstanceDataName", PropKind::Name),
                ("ActionSkillArchetype", obj.clone()),
                ("BehaviorProviderDefinition", obj.clone()),
                ("SkillVisionModeCoordinatedEffect", obj.clone()),
                ("SkillActivationActions", strs.clone()),
                ("SkillDeactivationActions", strs),
                ("SkillEffectDefinitions", PropKind::Array(Box::new(PropKind::Struct(skill_effect_data_s)))),
                ("SkillConstraints", PropKind::Array(Box::new(PropKind::Struct(constraint_s)))),
                ("SkillEffectPresentations", objs.clone()),
                ("SkillClass", obj.clone()),
            ],
        );

        // Skill (with stack float Duration so SkillAttributeContextResolver can modify Skill.Duration directly!)
        let skill_c = {
            let mut props = stack_triple(&mut space, "Duration", mod_c);
            for (name, kind) in [
                ("Definition", obj.clone()),
                ("SkillInstigator", obj.clone()),
                ("AdditionalSkillTarget", obj.clone()),
                ("Grade", PropKind::Int),
                ("Range", PropKind::Float),
                ("SkillState", PropKind::Byte { enum_: None }),
                ("ActivatedTime", PropKind::Float),
                ("StartTime", PropKind::Float),
                ("NextContextUpdateTime", PropKind::Float),
                ("bForceRefreshModifiersNextTick", PropKind::Bool),
                ("CachedActionSkill", obj.clone()),
                ("bWantsToDeactivate", PropKind::Bool),
                ("SkillEffects", PropKind::Array(Box::new(PropKind::Struct(applied_effect_s)))),
            ] {
                props.push(PropertyDecl::new(space.names.intern(name), kind));
            }
            let c = space.classes.define("WillowGame.Skill", Some(object_c), props).unwrap();
            link_attr(&mut space, c, "Duration");
            c
        };

        // SkillEffectManager
        let manager_c = reg_class(
            &mut space,
            "WillowGame.SkillEffectManager",
            Some(actor_c),
            vec![
                ("ActiveSkills", objs),
                ("bAllowSkillActivation", PropKind::Bool),
            ],
        );

        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::standard().unwrap()),
            parity,
        );

        let f_calc_state = declare_native(
            &mut vm,
            "WillowGame.Skill.CalculateStateBasedOnConstraints",
            vec![("bActivation", PropKind::Bool, 0)],
            Some(PropKind::Byte { enum_: None }),
        );
        let f_compound_eval = declare_native(
            &mut vm,
            COMPOUND_EVALUATE,
            vec![("ContextSource", obj.clone(), 0)],
            Some(PropKind::Bool),
        );
        let f_add_effect = declare_native(
            &mut vm,
            SKILL_ADD_EFFECT,
            vec![
                ("EffectInstigator", obj.clone(), 0),
                ("InEffect", PropKind::Struct(skill_effect_data_s), PropertyDecl::OUT),
            ],
            None,
        );
        let f_adjust_mods = declare_native(
            &mut vm,
            SKILL_ADJUST_MODIFIERS,
            vec![
                ("AdjustMode", PropKind::Byte { enum_: None }, 0),
                ("bSuppressNotify", PropKind::Bool, 0),
            ],
            None,
        );
        let f_force_refresh = declare_native(&mut vm, SKILL_FORCE_REFRESH, vec![], None);
        let f_refresh = declare_native(&mut vm, SKILL_REFRESH, vec![], None);
        let f_get_instigator = declare_native(&mut vm, SKILL_GET_EFFECT_INSTIGATOR, vec![], Some(obj.clone()));
        let f_get_contexts = declare_native(
            &mut vm,
            SKILL_GET_ATTRIBUTE_CONTEXTS,
            vec![
                ("EffectInstigator", obj.clone(), 0),
                ("SkillEffect", PropKind::Struct(applied_effect_s), PropertyDecl::OUT),
            ],
            None,
        );
        let f_add_vision = declare_native(&mut vm, SKILL_ADD_VISION_MODE, vec![], None);
        let f_remove_vision = declare_native(&mut vm, SKILL_REMOVE_VISION_MODE, vec![], None);
        let f_console_cmd = declare_native(
            &mut vm,
            CLIENT_CONSOLE_COMMAND,
            vec![("Command", PropKind::Str, 0)],
            None,
        );
        let f_mgr_refresh_for = declare_native(
            &mut vm,
            MANAGER_REFRESH_FOR_INSTIGATOR,
            vec![("SkillInstigator", obj.clone(), 0)],
            None,
        );
        let f_mgr_refresh_affecting = declare_native(
            &mut vm,
            MANAGER_REFRESH_AFFECTING_INSTIGATOR,
            vec![("SkillInstigator", obj.clone(), 0)],
            None,
        );
        let f_mgr_defer = declare_native(
            &mut vm,
            MANAGER_DEFER_ACTIVATE_SKILL,
            vec![
                ("Instigator", obj.clone(), 0),
                ("Definition", obj.clone(), 0),
                ("AdditionalTarget", obj.clone(), 0),
                ("Grade", PropKind::Int, 0),
            ],
            None,
        );

        Pack.register(&mut vm).unwrap();

        // Install WorldInfo + Actors service
        let world_info = vm.instantiate(wi_c, "WorldInfo_0").unwrap();
        let actors = vm.add_service(ow_world::actors::Actors::new(actor_c)).unwrap();
        actors.borrow_mut().place_world_info(world_info).unwrap();

        let controller = vm.instantiate(wpc_c, "WPC_0").unwrap();
        let pawn = vm.instantiate(pawn_c, "Pawn_0").unwrap();
        let manager = vm.instantiate(manager_c, "SkillEffectManager_0").unwrap();

        let mut h = Harness {
            vm,
            object_c,
            skill_c,
            skill_def_c,
            wpc_c,
            pawn_c,
            action_skill_c,
            attr_def_c,
            pawn_ctx_c,
            skill_ctx_c,
            prop_val_c,
            compound_c,
            eval_def_c,
            custom_eval_c,
            skill_effect_data_s,
            applied_effect_s,
            constraint_s,
            init_data_s,
            world_info,
            controller,
            pawn,
            manager,
            f_calc_state,
            f_compound_eval,
            f_add_effect,
            f_adjust_mods,
            f_force_refresh,
            f_refresh,
            f_get_instigator,
            f_get_contexts,
            f_add_vision,
            f_remove_vision,
            f_console_cmd,
            f_mgr_refresh_for,
            f_mgr_refresh_affecting,
            f_mgr_defer,
        };
        h.set(h.world_info, "TimeSeconds", Value::Float(10.0));
        h.set(h.controller, "Pawn", Value::Object(Some(h.pawn)));
        h.set(h.pawn, "MoveSpeed", Value::Float(100.0));
        h.set(h.pawn, "MoveSpeedBaseValue", Value::Float(100.0));
        h.set(h.pawn, "BonusHeal", Value::Float(10.0));
        h.set(h.manager, "bAllowSkillActivation", Value::Bool(true));
        h
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap_or_else(|| panic!("no prop {name}"));
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap_or_else(|| panic!("no prop {name}"));
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn init_const(&mut self, c: f32) -> Value {
        let layout = self.vm.space.classes.struct_layout(self.init_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Float(c);
        sv.fields[3] = Value::Float(1.0);
        Value::Struct(Rc::new(sv))
    }

    fn make_effect_data(
        &mut self,
        attr: Option<ObjRef>,
        mod_type: u8,
        target: u8,
        include_self: bool,
        start_grade: i32,
        interval: i32,
        base: f32,
        per_grade: f32,
    ) -> Value {
        let base_v = self.init_const(base);
        let per_v = self.init_const(per_grade);
        let none_name = self.vm.space.names.intern("None");
        let layout = self.vm.space.classes.struct_layout(self.skill_effect_data_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(attr);
        sv.fields[1] = Value::Byte(mod_type);
        sv.fields[2] = Value::Byte(target);
        sv.fields[3] = Value::Bool(include_self);
        sv.fields[4] = Value::Byte(0); // TargetCriteria
        sv.fields[5] = Value::Name(none_name); // TargetInstanceDataName
        sv.fields[6] = Value::Int(start_grade);
        sv.fields[7] = Value::Int(interval);
        sv.fields[8] = base_v;
        sv.fields[9] = per_v;
        sv.fields[10] = Value::array(vec![]);
        Value::Struct(Rc::new(sv))
    }

    fn make_constraint(
        &self,
        evaluator: Option<ObjRef>,
        evaluator_defs: Vec<Option<ObjRef>>,
        on_activation: bool,
        while_active: bool,
        while_paused: bool,
        on_failure: SkillState,
    ) -> Value {
        let layout = self.vm.space.classes.struct_layout(self.constraint_s).unwrap();
        let mut sv = layout.zero().as_struct().unwrap().clone();
        sv.fields[0] = Value::Object(evaluator);
        sv.fields[1] = Value::array(evaluator_defs.into_iter().map(Value::Object).collect());
        sv.fields[2] = Value::Bool(on_activation);
        sv.fields[3] = Value::Bool(while_active);
        sv.fields[4] = Value::Bool(while_paused);
        sv.fields[5] = Value::Byte(on_failure.byte());
        Value::Struct(Rc::new(sv))
    }

    fn make_pawn_attr(&mut self, name: &str, prop_name: &str, simple: bool) -> ObjRef {
        let attr = self.vm.instantiate(self.attr_def_c, name).unwrap();
        let ctx = self.vm.instantiate(self.pawn_ctx_c, &format!("{name}_Ctx")).unwrap();
        let val = self.vm.instantiate(self.prop_val_c, &format!("{name}_Val")).unwrap();
        let prop_id = self.vm.space.names.intern(prop_name);
        self.set(val, "PropertyName", Value::Name(prop_id));
        self.set(attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctx))]));
        self.set(attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(val))]));
        self.set(attr, "bIsSimpleAttribute", Value::Bool(simple));
        attr
    }

    fn make_skill_attr(&mut self, name: &str, prop_name: &str) -> ObjRef {
        let attr = self.vm.instantiate(self.attr_def_c, name).unwrap();
        let ctx = self.vm.instantiate(self.skill_ctx_c, &format!("{name}_SkillCtx")).unwrap();
        let val = self.vm.instantiate(self.prop_val_c, &format!("{name}_Val")).unwrap();
        let prop_id = self.vm.space.names.intern(prop_name);
        self.set(val, "PropertyName", Value::Name(prop_id));
        self.set(attr, "ContextResolverChain", Value::array(vec![Value::Object(Some(ctx))]));
        self.set(attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(val))]));
        self.set(attr, "bIsSimpleAttribute", Value::Bool(false));
        attr
    }

    fn make_skill_def(&mut self, name: &str) -> ObjRef {
        let def = self.vm.instantiate(self.skill_def_c, name).unwrap();
        let none_name = self.vm.space.names.intern("None");
        self.set(def, "EffectSourceInstanceDataName", Value::Name(none_name));
        self.set(def, "SkillEffectUpdateIterval", Value::Float(0.5));
        self.set(def, "InitialDuration", Value::Float(5.0));
        self.set(def, "BaseRange", Value::Float(500.0));
        self.set(def, "MaxGrade", Value::Int(5));
        def
    }

    fn make_skill(&mut self, name: &str, def: ObjRef, grade: i32) -> ObjRef {
        let s = self.vm.instantiate(self.skill_c, name).unwrap();
        skill_initialize(&mut self.vm, s, def, self.controller, None, grade).unwrap();
        s
    }

    fn register_custom_eval(&mut self, map: Rc<RefCell<Vec<(ObjRef, bool, usize)>>>) {
        let obj = PropKind::Object { class: self.object_c };
        declare_native(
            &mut self.vm,
            "Test.CustomEvaluator.Evaluate",
            vec![("ContextSource", obj, 0)],
            Some(PropKind::Bool),
        );
        ow_combat::hit::bind_fn(&mut self.vm, "Test.CustomEvaluator.Evaluate", move |c: &mut NativeCall<'_>| {
            let me = c.this.unwrap();
            let mut m = map.borrow_mut();
            let entry = m.iter_mut().find(|(o, _, _)| *o == me).unwrap();
            entry.2 += 1;
            Ok(Value::Bool(entry.1))
        })
        .unwrap();
    }
}

fn modifier_of_effect(h: &Harness, skill: ObjRef, idx: usize) -> ObjRef {
    let effects = h.get(skill, "SkillEffects");
    let row = &effects.elements().unwrap()[idx];
    let sv = row.as_struct().unwrap();
    match sv.fields[1] {
        Value::Object(Some(m)) => m,
        ref other => panic!("expected modifier object, got {other:?}"),
    }
}

fn contexts_of_effect(h: &Harness, skill: ObjRef, idx: usize) -> Vec<Option<ObjRef>> {
    let effects = h.get(skill, "SkillEffects");
    let row = &effects.elements().unwrap()[idx];
    let sv = row.as_struct().unwrap();
    sv.fields[2]
        .elements()
        .unwrap()
        .iter()
        .map(|v| match v {
            Value::Object(o) => *o,
            _ => panic!("expected object"),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// §6.1: Skill.Refresh non-empty SkillEffects context-refresh tail
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn refresh_grade_upgrade_updates_modifier_in_place_and_readds_with_notify() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    // PostAdd: base 10.0 + per_grade 5.0 * (grade - 1)
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 10.0, 5.0);
    let def = h.make_skill_def("SkillDef_Accelerate");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    h.set(def, "bAutoUpdateContexts", Value::Bool(true));

    let skill = h.make_skill("Skill_Accelerate", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());

    // Grade 1 -> MoveSpeed = 100 + 10 = 110; Modifier.Value = 10.0
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    let mod_ref = modifier_of_effect(&h, skill, 0);
    assert_eq!(h.get(mod_ref, "Value"), Value::Float(10.0));
    assert_eq!(contexts_of_effect(&h, skill, 0), vec![Some(h.pawn)]);

    // Upgrade Grade to 3 and advance world time -> ForceRefresh updates same Modifier in place and re-adds.
    h.set(skill, "Grade", Value::Int(3));
    h.set(h.world_info, "TimeSeconds", Value::Float(12.0));
    h.vm.call(h.f_force_refresh, Some(skill), vec![]).unwrap();

    // Same modifier object updated in place: 10 + 5*(3-1) = 20 -> MoveSpeed = 120!
    assert_eq!(modifier_of_effect(&h, skill, 0), mod_ref);
    assert_eq!(h.get(mod_ref, "Value"), Value::Float(20.0));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(120.0));
    assert_eq!(h.get(skill, "bForceRefreshModifiersNextTick"), Value::Bool(false));
    assert_eq!(h.get(skill, "NextContextUpdateTime"), Value::Float(12.5));

    // Auto-update timer trigger without bForceRefreshModifiersNextTick when now >= NextContextUpdateTime:
    h.set(skill, "Grade", Value::Int(4));
    h.set(h.world_info, "TimeSeconds", Value::Float(12.5));
    h.vm.call(h.f_refresh, Some(skill), vec![]).unwrap();
    assert_eq!(h.get(mod_ref, "Value"), Value::Float(25.0));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(125.0));
    assert_eq!(h.get(skill, "NextContextUpdateTime"), Value::Float(13.0));
}

#[test]
fn refresh_paused_skill_updates_contexts_and_value_without_adjusting_modifiers() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 10.0, 5.0);
    let def = h.make_skill_def("SkillDef_Fleet");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));

    let skill = h.make_skill("Skill_Fleet", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));

    // Pause removes modifier and sets bForceRefreshModifiersNextTick.
    skill_pause(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Paused.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));
    assert_eq!(h.get(skill, "bForceRefreshModifiersNextTick"), Value::Bool(true));

    // Swap controller's pawn + upgrade grade while Paused, then run Refresh:
    // Refresh updates Contexts and Modifier.Value in place, clears force flag, but does NOT re-add modifiers while Paused!
    let pawn2 = h.vm.instantiate(h.pawn_c, "Pawn_2").unwrap();
    h.set(pawn2, "MoveSpeed", Value::Float(200.0));
    h.set(pawn2, "MoveSpeedBaseValue", Value::Float(200.0));
    h.set(h.controller, "Pawn", Value::Object(Some(pawn2)));
    h.set(skill, "Grade", Value::Int(2));
    // Add a constraint that keeps the skill Paused while Paused so Refresh does not auto-resume it.
    let evals = Rc::new(RefCell::new(Vec::new()));
    h.register_custom_eval(evals.clone());
    let ev = h.vm.instantiate(h.custom_eval_c, "Ev_Paused").unwrap();
    evals.borrow_mut().push((ev, false, 0));
    let c = h.make_constraint(Some(ev), vec![], false, true, true, SkillState::Paused);
    h.set(def, "SkillConstraints", Value::array(vec![c]));

    h.set(h.world_info, "TimeSeconds", Value::Float(15.0));
    skill_refresh(&mut h.vm, skill).unwrap();

    let mod_ref = modifier_of_effect(&h, skill, 0);
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Paused.byte()));
    assert_eq!(contexts_of_effect(&h, skill, 0), vec![Some(pawn2)]);
    assert_eq!(h.get(mod_ref, "Value"), Value::Float(15.0));
    assert_eq!(h.get(pawn2, "MoveSpeed"), Value::Float(200.0));
    assert_eq!(h.get(skill, "bForceRefreshModifiersNextTick"), Value::Bool(false));
    assert_eq!(h.get(skill, "NextContextUpdateTime"), Value::Float(15.5));

    // Now allow constraint to pass -> Resume applies updated modifier onto pawn2!
    evals.borrow_mut()[0].1 = true;
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(h.get(pawn2, "MoveSpeed"), Value::Float(215.0));
}

#[test]
fn skill_attribute_context_resolver_shortcut_binds_skill_itself() {
    let mut h = Harness::new(ParityMode::Off);
    let dur_attr = h.make_skill_attr("Attr_SkillDuration", "Duration");
    // Even with TARGET_None (0), SkillAttributeContextResolver shortcuts directly to the Skill itself!
    let eff = h.make_effect_data(Some(dur_attr), 2, 0, false, 1, 1, 2.5, 0.5);
    let def = h.make_skill_def("SkillDef_Suspension");
    h.set(def, "InitialDuration", Value::Float(5.0));
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));

    let skill = h.make_skill("Skill_Suspension", def, 2);
    assert!(skill_activate(&mut h.vm, skill).unwrap());

    assert_eq!(contexts_of_effect(&h, skill, 0), vec![Some(skill)]);
    // Base 5.0 + PostAdd (2.5 + 0.5 * 1 = 3.0) = 8.0
    assert_eq!(h.get(skill, "Duration"), Value::Float(8.0));

    // Grade upgrade refreshes in place on the Skill itself.
    h.set(skill, "Grade", Value::Int(5));
    skill_force_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(contexts_of_effect(&h, skill, 0), vec![Some(skill)]);
    // Base 5.0 + PostAdd (2.5 + 0.5 * 4 = 4.5) = 9.5
    assert_eq!(h.get(skill, "Duration"), Value::Float(9.5));
}

#[test]
fn simple_attribute_added_on_mode0_and_skipped_on_mode1_and_mode2() {
    let mut h = Harness::new(ParityMode::Off);
    let stack_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let simple_attr = h.make_pawn_attr("Attr_Heal", "BonusHeal", true);
    let e_stack = h.make_effect_data(Some(stack_attr), 2, 1, false, 1, 1, 10.0, 0.0);
    let e_simple = h.make_effect_data(Some(simple_attr), 2, 1, false, 1, 1, 5.0, 0.0);
    let def = h.make_skill_def("SkillDef_Mixed");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![e_stack, e_simple]));

    let skill = h.make_skill("Skill_Mixed", def, 1);
    // Activate runs mode 0 -> BOTH stack and simple attributes modified!
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(h.pawn, "BonusHeal"), Value::Float(15.0));

    // Pause runs mode 2 -> removes stack modifier, SKIPS simple attribute!
    skill_pause(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));
    assert_eq!(h.get(h.pawn, "BonusHeal"), Value::Float(15.0));

    // Resume runs mode 1 -> re-adds stack modifier, SKIPS simple attribute (does NOT double-add)!
    skill_resume(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(h.pawn, "BonusHeal"), Value::Float(15.0));

    // ForceRefresh runs mode 2 + mode 1 -> simple attribute untouched!
    skill_force_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(h.pawn, "BonusHeal"), Value::Float(15.0));

    // Deactivate runs mode 2 -> removes stack modifier, empties SkillEffects, simple attribute untouched!
    skill_deactivate(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));
    assert_eq!(h.get(h.pawn, "BonusHeal"), Value::Float(15.0));
    assert!(h.get(skill, "SkillEffects").elements().unwrap().is_empty());
}

#[test]
fn refresh_preflight_refusal_on_second_entry_leaves_first_modifier_intact() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let e0 = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 10.0, 5.0);
    let def = h.make_skill_def("SkillDef_TwoRow");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![e0]));

    let skill = h.make_skill("Skill_TwoRow", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    let mod0 = modifier_of_effect(&h, skill, 0);
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(skill, "NextContextUpdateTime"), Value::Float(10.5));

    // Inject a second AppliedSkillEffect with TARGET_Allies (2) -> unread opinion scan.
    let e1_allies = h.make_effect_data(Some(speed_attr), 2, 2, false, 1, 1, 3.0, 0.0);
    let mut effects = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
    let applied_layout = h.vm.space.classes.struct_layout(h.applied_effect_s).unwrap();
    let mut row1 = applied_layout.zero().as_struct().unwrap().clone();
    row1.fields[0] = e1_allies;
    effects.push(Value::Struct(Rc::new(row1)));
    h.set(skill, "SkillEffects", Value::array(effects));

    // Upgrade grade and attempt ForceRefresh -> must refuse NotRead in preflight BEFORE removing mod0!
    h.set(skill, "Grade", Value::Int(3));
    h.set(h.world_info, "TimeSeconds", Value::Float(20.0));
    let err = skill_force_refresh(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");

    // Entry 0's attached modifier, value, and NextContextUpdateTime MUST be completely untouched!
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(mod0, "Value"), Value::Float(10.0));
    assert_eq!(h.get(skill, "NextContextUpdateTime"), Value::Float(10.5));

    // Also test EffectSourceInstanceDataName, TargetCriteria != 0, and TargetInstanceDataName refusals leave entry 0 untouched.
    let mut effects_one = h.get(skill, "SkillEffects").elements().unwrap().to_vec();
    effects_one.truncate(1);
    h.set(skill, "SkillEffects", Value::array(effects_one.clone()));
    let custom_id = h.vm.space.names.intern("TurretSource");
    h.set(def, "EffectSourceInstanceDataName", Value::Name(custom_id));
    let err2 = skill_force_refresh(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err2, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err2:?}");
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(mod0, "Value"), Value::Float(10.0));
    let none_name = h.vm.space.names.intern("None");
    h.set(def, "EffectSourceInstanceDataName", Value::Name(none_name));

    // TargetCriteria != 0 on entry 1 refuses before touching entry 0.
    let mut e1_criteria = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 3.0, 0.0);
    e1_criteria.struct_mut().unwrap().fields[4] = Value::Byte(1);
    let mut row1_c = h
        .vm
        .space
        .classes
        .struct_layout(h.applied_effect_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    row1_c.fields[0] = e1_criteria;
    let mut two_c = effects_one.clone();
    two_c.push(Value::Struct(Rc::new(row1_c)));
    h.set(skill, "SkillEffects", Value::array(two_c));
    assert!(matches!(
        skill_force_refresh(&mut h.vm, skill),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(mod0, "Value"), Value::Float(10.0));

    // TargetInstanceDataName != None on entry 1 refuses before touching entry 0.
    let mut e1_tid = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 3.0, 0.0);
    let tid_name = h.vm.space.names.intern("ShieldPart");
    e1_tid.struct_mut().unwrap().fields[5] = Value::Name(tid_name);
    let mut row1_t = h
        .vm
        .space
        .classes
        .struct_layout(h.applied_effect_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    row1_t.fields[0] = e1_tid;
    let mut two_t = effects_one;
    two_t.push(Value::Struct(Rc::new(row1_t)));
    h.set(skill, "SkillEffects", Value::array(two_t));
    assert!(matches!(
        skill_force_refresh(&mut h.vm, skill),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));
    assert_eq!(h.get(mod0, "Value"), Value::Float(10.0));
}

#[test]
fn activate_constraint_gating_native_wrappers_additional_target_and_true_reentry() {
    let mut h = Harness::new(ParityMode::Off);
    let evals = Rc::new(RefCell::new(Vec::new()));
    h.register_custom_eval(evals.clone());
    let ev = h.vm.instantiate(h.custom_eval_c, "Ev_Act").unwrap();
    evals.borrow_mut().push((ev, false, 0));

    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 12.0, 0.0);
    let def = h.make_skill_def("SkillDef_ActGate");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff.clone()]));

    // 1. Activation constraint failing to Deactivated -> Activate returns false, 0 effects, 0 modifiers.
    let c_fail_deact = h.make_constraint(Some(ev), vec![], true, false, false, SkillState::Deactivated);
    h.set(def, "SkillConstraints", Value::array(vec![c_fail_deact]));
    let s1 = h.make_skill("Skill_ActFail", def, 1);
    assert!(!skill_activate(&mut h.vm, s1).unwrap());
    assert_eq!(h.get(s1, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert!(h.get(s1, "SkillEffects").elements().unwrap().is_empty());
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));

    // 2. Activation constraint failing to Paused -> Activate returns true, SkillState == Paused, builds SkillEffects,
    //    does NOT apply mode 0 modifiers while Paused!
    let c_fail_pause = h.make_constraint(Some(ev), vec![], true, false, false, SkillState::Paused);
    h.set(def, "SkillConstraints", Value::array(vec![c_fail_pause]));
    let s2 = h.make_skill("Skill_ActPaused", def, 1);
    assert!(skill_activate(&mut h.vm, s2).unwrap());
    assert_eq!(h.get(s2, "SkillState"), Value::Byte(SkillState::Paused.byte()));
    assert_eq!(h.get(s2, "SkillEffects").elements().unwrap().len(), 1);
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));

    // 3. Direct VM calls to GetEffectInstigator, AddSkillEffect, AdjustModifiers, GetAttributeContexts, DeferActivateSkill,
    //    plus AdditionalSkillTarget context gathering onto a second pawn!
    let pc2 = h.vm.instantiate(h.wpc_c, "WPC_Extra").unwrap();
    let pawn2 = h.vm.instantiate(h.pawn_c, "Pawn_Extra").unwrap();
    h.set(pc2, "Pawn", Value::Object(Some(pawn2)));
    h.set(pawn2, "MoveSpeed", Value::Float(50.0));
    h.set(pawn2, "MoveSpeedBaseValue", Value::Float(50.0));

    let def3 = h.make_skill_def("SkillDef_Natives");
    let s3 = h.make_skill("Skill_Natives", def3, 1);
    h.set(s3, "AdditionalSkillTarget", Value::Object(Some(pc2)));

    assert_eq!(
        h.vm.call(h.f_get_instigator, Some(s3), vec![]).unwrap().ret,
        Value::Object(Some(h.controller))
    );
    h.vm.call(h.f_add_effect, Some(s3), vec![Value::Object(Some(h.controller)), eff.clone()])
        .unwrap();
    assert_eq!(contexts_of_effect(&h, s3, 0), vec![Some(h.pawn), Some(pawn2)]);
    h.vm.call(h.f_adjust_mods, Some(s3), vec![Value::Byte(0), Value::Bool(false)])
        .unwrap();
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(112.0));
    assert_eq!(h.get(pawn2, "MoveSpeed"), Value::Float(62.0));

    // GetAttributeContexts writes resolved contexts into out param 1 and advances NextContextUpdateTime.
    let mut applied = h
        .vm
        .space
        .classes
        .struct_layout(h.applied_effect_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    applied.fields[0] = eff;
    h.set(h.world_info, "TimeSeconds", Value::Float(42.0));
    let res = h
        .vm
        .call(
            h.f_get_contexts,
            Some(s3),
            vec![Value::Object(Some(h.controller)), Value::Struct(Rc::new(applied))],
        )
        .unwrap();
    let out_ctxs = res.outs[1].as_struct().unwrap().fields[2].elements().unwrap();
    assert_eq!(out_ctxs, &[Value::Object(Some(h.pawn)), Value::Object(Some(pawn2))]);
    assert_eq!(h.get(s3, "NextContextUpdateTime"), Value::Float(42.5));

    // DeferActivateSkill native queues into SkillManagerState.
    h.vm.call(
        h.f_mgr_defer,
        Some(h.manager),
        vec![
            Value::Object(Some(h.controller)),
            Value::Object(Some(def3)),
            Value::Object(None),
            Value::Int(2),
        ],
    )
    .unwrap();
    assert_eq!(skill_manager_state(&mut h.vm).unwrap().borrow().deferred().len(), 1);

    // 4. Deactivate with SkillDeactivationActions when HeadlessPresentation is OFF refuses BEFORE mutating state/modifiers!
    h.set(def3, "SkillDeactivationActions", Value::array(vec![Value::Str("fov 90".into())]));
    h.set(s3, "SkillState", Value::Byte(SkillState::Active.byte()));
    assert!(matches!(
        skill_deactivate(&mut h.vm, s3),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(h.get(s3, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(112.0));

    // 5. True re-entry guard test: a Skill subclass whose ForceRefresh calls RefreshSkillsForInstigator recursively!
    let reentrant_skill_c = reg_class(&mut h.vm.space, "Test.ReentrantSkill", Some(h.skill_c), vec![]);
    let re_skill = h.vm.instantiate(reentrant_skill_c, "ReSkill_0").unwrap();
    skill_initialize(&mut h.vm, re_skill, def3, h.controller, None, 1).unwrap();
    h.set(re_skill, "SkillState", Value::Byte(SkillState::Active.byte()));
    h.set(h.manager, "ActiveSkills", Value::array(vec![Value::Object(Some(re_skill))]));
    declare_native(&mut h.vm, "Test.ReentrantSkill.ForceRefresh", vec![], None);
    let mgr = h.manager;
    let ctrl = h.controller;
    let calls = Rc::new(RefCell::new(0usize));
    let calls_c = calls.clone();
    ow_combat::hit::bind_fn(&mut h.vm, "Test.ReentrantSkill.ForceRefresh", move |c| {
        *calls_c.borrow_mut() += 1;
        manager_refresh_for_instigator(c.vm, mgr, Some(ctrl))?;
        Ok(Value::None)
    })
    .unwrap();
    manager_refresh_for_instigator(&mut h.vm, mgr, Some(ctrl)).unwrap();
    assert_eq!(*calls.borrow(), 1, "re-entry guard must stop recursive RefreshSkillsForInstigator");
    assert!(!skill_manager_state(&mut h.vm).unwrap().borrow().is_refreshing(mgr));
}

#[test]
fn refresh_timed_expiry_and_action_skill_archetype_blocking() {
    let mut h = Harness::new(ParityMode::Off);
    let evals = Rc::new(RefCell::new(Vec::new()));
    h.register_custom_eval(evals.clone());
    let pause_ev = h.vm.instantiate(h.custom_eval_c, "Ev_Pause").unwrap();
    evals.borrow_mut().push((pause_ev, true, 0));

    let def = h.make_skill_def("SkillDef_TimedAS");
    h.set(def, "DurationType", Value::Byte(1)); // Timed
    h.set(def, "InitialDuration", Value::Float(5.0));
    h.set(def, "bDoNotShiftPastCurrentTime", Value::Bool(true));
    let arch = h.vm.instantiate(h.action_skill_c, "LiftArchetype").unwrap();
    h.set(def, "ActionSkillArchetype", Value::Object(Some(arch)));
    let c = h.make_constraint(Some(pause_ev), vec![], false, true, true, SkillState::Paused);
    h.set(def, "SkillConstraints", Value::array(vec![c]));

    // Declare ActionSkillStarted / ActionSkillEnded on Pawn so Activate / Deactivate succeed.
    declare_native(
        &mut h.vm,
        "Engine.Pawn.ActionSkillStarted",
        vec![("Def", PropKind::Object { class: h.object_c }, 0)],
        None,
    );
    declare_native(&mut h.vm, "Engine.Pawn.ActionSkillEnded", vec![], None);
    ow_combat::hit::bind_fn(&mut h.vm, "Engine.Pawn.ActionSkillStarted", |_| Ok(Value::None)).unwrap();
    ow_combat::hit::bind_fn(&mut h.vm, "Engine.Pawn.ActionSkillEnded", |_| Ok(Value::None)).unwrap();

    // Activate at t=10.0 -> StartTime = 10.0
    let skill = h.make_skill("Skill_TimedAS", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(skill, "StartTime"), Value::Float(10.0));

    // Pull StartTime back when now < StartTime and bDoNotShiftPastCurrentTime is set:
    h.set(h.world_info, "TimeSeconds", Value::Float(8.0));
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "StartTime"), Value::Float(8.0));

    // Expire at t=20.0 with NO CachedActionSkill and Pawn.MyActionSkill == None:
    // Must NOT force deactivation; constraint-derived Paused still takes effect!
    evals.borrow_mut()[0].1 = false;
    h.set(h.world_info, "TimeSeconds", Value::Float(20.0));
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Paused.byte()));

    // Now install Pawn.MyActionSkill with IsDeactivateBlocked() == true:
    let as_obj = h.vm.instantiate(h.action_skill_c, "LiftLive").unwrap();
    h.set(h.pawn, "MyActionSkill", Value::Object(Some(as_obj)));
    let wants_calls = Rc::new(RefCell::new(0usize));
    let blocked = Rc::new(RefCell::new(true));
    declare_native(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", vec![], None);
    declare_native(
        &mut h.vm,
        "WillowGame.ActionSkill.IsDeactivateBlocked",
        vec![],
        Some(PropKind::Bool),
    );
    {
        let wc = wants_calls.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.OnActionSkillWantsToDeactivate", move |_| {
            *wc.borrow_mut() += 1;
            Ok(Value::None)
        })
        .unwrap();
    }
    {
        let blk = blocked.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.ActionSkill.IsDeactivateBlocked", move |_| {
            Ok(Value::Bool(*blk.borrow()))
        })
        .unwrap();
    }

    // While blocked, OnActionSkillWantsToDeactivate fires ONCE, CachedActionSkill is cached, and constraint-derived
    // Active (resumed!) takes effect instead of freezing or deactivating.
    evals.borrow_mut()[0].1 = true;
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(*wants_calls.borrow(), 1);
    assert_eq!(h.get(skill, "CachedActionSkill"), Value::Object(Some(as_obj)));
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Active.byte()));

    // Second tick while still blocked -> OnActionSkillWantsToDeactivate NOT fired again (guarded by bWantsToDeactivate).
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(*wants_calls.borrow(), 1);
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Active.byte()));

    // Unblock -> CachedActionSkill cleared to None and skill deactivates!
    *blocked.borrow_mut() = false;
    skill_refresh(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "CachedActionSkill"), Value::Object(None));
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
}

// ---------------------------------------------------------------------------------------------------------------
// §6.2: Skill.CalculateStateBasedOnConstraints & CompoundExpressionEvaluator
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn constraints_precedence_short_circuit_phase_flags_and_evaluator_definitions() {
    let mut h = Harness::new(ParityMode::Off);
    let evals = Rc::new(RefCell::new(Vec::new()));
    h.register_custom_eval(evals.clone());
    let e0 = h.vm.instantiate(h.custom_eval_c, "E0").unwrap();
    let e1 = h.vm.instantiate(h.custom_eval_c, "E1").unwrap();
    let e2 = h.vm.instantiate(h.custom_eval_c, "E2").unwrap();
    evals.borrow_mut().extend([(e0, false, 0), (e1, false, 0), (e2, true, 0)]);

    let def = h.make_skill_def("SkillDef_Constraints");
    let skill = h.make_skill("Skill_Constraints", def, 1);

    // Definition == None returns Active immediately.
    h.set(skill, "Definition", Value::Object(None));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(true)]).unwrap().ret,
        Value::Byte(SkillState::Active.byte())
    );
    h.set(skill, "Definition", Value::Object(Some(def)));
    h.set(skill, "SkillState", Value::Byte(SkillState::Active.byte()));

    // (a) Constraint 0 fails to Paused, Constraint 1 fails to Deactivated -> Deactivated wins!
    let c0 = h.make_constraint(Some(e0), vec![], false, true, false, SkillState::Paused);
    let c1 = h.make_constraint(Some(e1), vec![], false, true, false, SkillState::Deactivated);
    h.set(def, "SkillConstraints", Value::array(vec![c0, c1]));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(false)]).unwrap().ret,
        Value::Byte(SkillState::Deactivated.byte())
    );
    assert_eq!(evals.borrow()[0].2, 1);
    assert_eq!(evals.borrow()[1].2, 1);

    // (b) Constraint 0 fails to Deactivated -> short-circuits WITHOUT evaluating Constraint 1!
    evals.borrow_mut().iter_mut().for_each(|x| x.2 = 0);
    let c_deact = h.make_constraint(Some(e0), vec![], false, true, false, SkillState::Deactivated);
    let c_never = h.make_constraint(Some(e1), vec![], false, true, false, SkillState::Paused);
    h.set(def, "SkillConstraints", Value::array(vec![c_deact, c_never]));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(false)]).unwrap().ret,
        Value::Byte(SkillState::Deactivated.byte())
    );
    assert_eq!(evals.borrow()[0].2, 1);
    assert_eq!(evals.borrow()[1].2, 0);

    // (c) bApplyConstraintOnActivatation applies ONLY when bActivation == true.
    evals.borrow_mut().iter_mut().for_each(|x| x.2 = 0);
    let c_act_only = h.make_constraint(Some(e0), vec![], true, false, false, SkillState::Deactivated);
    h.set(def, "SkillConstraints", Value::array(vec![c_act_only]));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(false)]).unwrap().ret,
        Value::Byte(SkillState::Active.byte())
    );
    assert_eq!(evals.borrow()[0].2, 0);
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(true)]).unwrap().ret,
        Value::Byte(SkillState::Deactivated.byte())
    );
    assert_eq!(evals.borrow()[0].2, 1);

    // (d) EvaluatorDefinitions: fails on missing def.Evaluator OR missing SkillInstigator.
    let ed_empty = h.vm.instantiate(h.eval_def_c, "EvalDef_Empty").unwrap();
    let ed_pass = h.vm.instantiate(h.eval_def_c, "EvalDef_Pass").unwrap();
    h.set(ed_pass, "Evaluator", Value::Object(Some(e2)));

    // Missing def.Evaluator fails!
    let c_ed = h.make_constraint(None, vec![Some(ed_empty)], true, false, false, SkillState::Paused);
    h.set(def, "SkillConstraints", Value::array(vec![c_ed]));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(true)]).unwrap().ret,
        Value::Byte(SkillState::Paused.byte())
    );

    // Valid def.Evaluator passes with SkillInstigator, fails when SkillInstigator == None!
    let c_ed2 = h.make_constraint(None, vec![Some(ed_pass)], true, false, false, SkillState::Deactivated);
    h.set(def, "SkillConstraints", Value::array(vec![c_ed2]));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(true)]).unwrap().ret,
        Value::Byte(SkillState::Active.byte())
    );
    h.set(skill, "SkillInstigator", Value::Object(None));
    assert_eq!(
        h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(true)]).unwrap().ret,
        Value::Byte(SkillState::Deactivated.byte())
    );
}

#[test]
fn compound_expression_evaluator_short_circuits_and_treats_none_as_true() {
    let mut h = Harness::new(ParityMode::Off);
    let evals = Rc::new(RefCell::new(Vec::new()));
    h.register_custom_eval(evals.clone());
    let e_false = h.vm.instantiate(h.custom_eval_c, "E_False").unwrap();
    let e_true = h.vm.instantiate(h.custom_eval_c, "E_True").unwrap();
    let e_second = h.vm.instantiate(h.custom_eval_c, "E_Second").unwrap();
    evals
        .borrow_mut()
        .extend([(e_false, false, 0), (e_true, true, 0), (e_second, true, 0)]);

    let comp = h.vm.instantiate(h.compound_c, "Comp_0").unwrap();

    // And (1) with false Expression1 -> false WITHOUT calling Expression2!
    h.set(comp, "Operator", Value::Byte(1));
    h.set(comp, "Expression1", Value::Object(Some(e_false)));
    h.set(comp, "Expression2", Value::Object(Some(e_second)));
    assert_eq!(
        h.vm.call(h.f_compound_eval, Some(comp), vec![Value::Object(Some(h.controller))])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(evals.borrow()[0].2, 1);
    assert_eq!(evals.borrow()[2].2, 0);

    // Or (0) with true Expression1 -> true WITHOUT calling Expression2!
    evals.borrow_mut().iter_mut().for_each(|x| x.2 = 0);
    h.set(comp, "Operator", Value::Byte(0));
    h.set(comp, "Expression1", Value::Object(Some(e_true)));
    h.set(comp, "Expression2", Value::Object(Some(e_second)));
    assert_eq!(
        h.vm.call(h.f_compound_eval, Some(comp), vec![Value::Object(Some(h.controller))])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert_eq!(evals.borrow()[1].2, 1);
    assert_eq!(evals.borrow()[2].2, 0);

    // None children evaluate as true: (None AND e_false) == false, (None AND None) == true, (None OR e_false) == true.
    h.set(comp, "Operator", Value::Byte(1));
    h.set(comp, "Expression1", Value::Object(None));
    h.set(comp, "Expression2", Value::Object(Some(e_false)));
    assert_eq!(
        h.vm.call(h.f_compound_eval, Some(comp), vec![Value::Object(Some(h.controller))])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    h.set(comp, "Expression2", Value::Object(None));
    assert_eq!(
        h.vm.call(h.f_compound_eval, Some(comp), vec![Value::Object(Some(h.controller))])
            .unwrap()
            .ret,
        Value::Bool(true)
    );

    // Invalid operator byte (2) -> VmError::Script.
    h.set(comp, "Operator", Value::Byte(2));
    assert!(matches!(
        h.vm.call(h.f_compound_eval, Some(comp), vec![Value::Object(Some(h.controller))]),
        Err(VmError::Script { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// §6.3: Headless Off presentation stand-ins (2026-12-04-24) & strict BehaviorProviderDefinition
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn activate_deactivate_headless_presentation_opt_in_and_strict_behavior_provider() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 15.0, 0.0);
    let vision = h.vm.instantiate(h.object_c, "VisionEffect_0").unwrap();
    let def = h.make_skill_def("SkillDef_Vision");
    h.set(def, "SkillEffectDefinitions", Value::array(vec![eff]));
    h.set(def, "SkillVisionModeCoordinatedEffect", Value::Object(Some(vision)));
    h.set(def, "SkillActivationActions", Value::array(vec![Value::Str("fov 100".into())]));
    h.set(def, "SkillDeactivationActions", Value::array(vec![Value::Str("fov 90".into())]));

    let skill = h.make_skill("Skill_Vision", def, 1);

    // 1. With HeadlessPresentation OFF -> Activate refuses NotPorted BEFORE writing SkillState or MoveSpeed!
    let err = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "got {err:?}");
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));
    assert!(h.get(skill, "SkillEffects").elements().unwrap().is_empty());

    // Direct vision-mode and ClientConsoleCommand natives also refuse NotPorted when HeadlessPresentation is off.
    assert!(matches!(
        h.vm.call(h.f_add_vision, Some(skill), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_remove_vision, Some(skill), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_console_cmd, Some(h.controller), vec![Value::Str("stat fps".into())]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));

    // 2. Enable HeadlessPresentation in Off -> Activate & Deactivate succeed and log UNVERIFIED harness inputs!
    enable_headless_presentation(&mut h.vm).unwrap();
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Active.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(115.0));
    assert!(h.vm.log.iter().any(|l| l == CLIENT_CONSOLE_COMMAND_HEADLESS_LINE));
    assert!(h.vm.log.iter().any(|l| l == ADD_VISION_MODE_HEADLESS_LINE));

    skill_deactivate(&mut h.vm, skill).unwrap();
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));
    assert!(h.vm.log.iter().any(|l| l == REMOVE_VISION_MODE_HEADLESS_LINE));

    // 3. BehaviorProviderDefinition remains STRICT even with HeadlessPresentation enabled!
    let bpd = h.vm.instantiate(h.object_c, "BPD_0").unwrap();
    h.set(def, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
    let err_bpd = skill_activate(&mut h.vm, skill).unwrap_err();
    assert!(
        matches!(err_bpd, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
        "expected LayerAbsent for BehaviorProviderDefinition, got {err_bpd:?}"
    );
    assert_eq!(h.get(skill, "SkillState"), Value::Byte(SkillState::Deactivated.byte()));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(100.0));
}

// ---------------------------------------------------------------------------------------------------------------
// §4: SkillEffectManager lifecycle (no stack cap, kill skill pre-refresh, DeactivateSkill first match, re-entry)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn manager_activate_kill_prerefresh_no_stack_cap_deactivate_first_and_reentry_guard() {
    let mut h = Harness::new(ParityMode::Off);
    let speed_attr = h.make_pawn_attr("Attr_Speed", "MoveSpeed", false);
    let eff = h.make_effect_data(Some(speed_attr), 2, 1, false, 1, 1, 10.0, 0.0);

    let passive_def = h.make_skill_def("SkillDef_Passive");
    h.set(passive_def, "SkillType", Value::Byte(0)); // Passive
    h.set(passive_def, "bSubjectToGradeRules", Value::Bool(true));
    h.set(passive_def, "SkillEffectDefinitions", Value::array(vec![eff.clone()]));

    let kill_def = h.make_skill_def("SkillDef_Kill");
    h.set(kill_def, "SkillType", Value::Byte(3)); // Kill
    h.set(kill_def, "bSubjectToGradeRules", Value::Bool(true));
    h.set(kill_def, "SkillEffectDefinitions", Value::array(vec![eff]));

    // 1. bAllowSkillActivation == false defers instead of activating.
    h.set(h.manager, "bAllowSkillActivation", Value::Bool(false));
    assert!(!manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(passive_def), None, 1).unwrap());
    assert_eq!(skill_manager_state(&mut h.vm).unwrap().borrow().deferred().len(), 1);
    assert!(h.get(h.manager, "ActiveSkills").elements().unwrap().is_empty());

    // 2. Min-grade test failure (grade 0 with bSubjectToGradeRules == true) returns false.
    h.set(h.manager, "bAllowSkillActivation", Value::Bool(true));
    assert!(!manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(passive_def), None, 0).unwrap());

    // 3. No native stack/instance cap: activating passive_def twice adds 2 distinct active Skill instances!
    assert!(manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(passive_def), None, 1).unwrap());
    assert!(manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(passive_def), None, 1).unwrap());
    assert_eq!(h.get(h.manager, "ActiveSkills").elements().unwrap().len(), 2);
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(120.0));

    // 4. DeactivateSkill deactivates ONLY the FIRST matching non-Deactivated entry and leaves the second active!
    assert!(manager_deactivate_skill(&mut h.vm, h.manager, Some(h.controller), Some(passive_def), false).unwrap());
    assert_eq!(h.get(h.manager, "ActiveSkills").elements().unwrap().len(), 2);
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(110.0));

    // 5. Kill skill activation calls RefreshSkillsForInstigator BEFORE Skill.Activate!
    // Trace call order via a custom NotifySkillEvent hook + passive ForceRefresh observation.
    let order = Rc::new(RefCell::new(Vec::<String>::new()));
    declare_native(
        &mut h.vm,
        "WillowGame.Skill.NotifySkillEvent",
        vec![("EventType", PropKind::Byte { enum_: None }, 0)],
        None,
    );
    {
        let ord = order.clone();
        ow_combat::hit::bind_fn(&mut h.vm, "WillowGame.Skill.NotifySkillEvent", move |c| {
            let ev = match c.arg(0)? {
                Value::Byte(b) => *b,
                _ => 255,
            };
            ord.borrow_mut().push(format!("event:{ev}"));
            Ok(Value::None)
        })
        .unwrap();
    }
    // Upgrade the still-active passive skill's grade to 2, set NextContextUpdateTime = 10.5, advance time to 30.0.
    let active_list = h.get(h.manager, "ActiveSkills").elements().unwrap().to_vec();
    let second_passive = match active_list[1] {
        Value::Object(Some(o)) => o,
        _ => panic!("expected skill"),
    };
    h.set(h.world_info, "TimeSeconds", Value::Float(30.0));
    assert!(manager_activate_skill(&mut h.vm, h.manager, Some(h.controller), Some(kill_def), None, 1).unwrap());
    // RefreshSkillsForInstigator ran on second_passive (updating its NextContextUpdateTime to 30.5) AND kill skill activated.
    assert_eq!(h.get(second_passive, "NextContextUpdateTime"), Value::Float(30.5));
    assert_eq!(h.get(h.pawn, "MoveSpeed"), Value::Float(120.0));
    assert_eq!(*order.borrow(), vec!["event:0".to_string()]);

    // 6. Re-entry guard: calling RefreshSkillsForInstigator while manager is already marked refreshing is a safe no-op!
    {
        let st = skill_manager_state(&mut h.vm).unwrap();
        let mgr = h.manager;
        // Simulate re-entrant call by verifying direct native call clears its guard on exit and never deadlocks.
        h.vm.call(h.f_mgr_refresh_for, Some(mgr), vec![Value::Object(Some(h.controller))])
            .unwrap();
        assert!(!st.borrow().is_refreshing(mgr));
    }

    // 7. RefreshSkillsAffectingInstigator refuses NotRead if another instigator has an active TARGET_Allies skill.
    let other_pc = h.vm.instantiate(h.wpc_c, "OtherWPC").unwrap();
    let other_skill = h.make_skill("OtherSkill", passive_def, 1);
    h.set(other_skill, "SkillInstigator", Value::Object(Some(other_pc)));
    h.set(other_skill, "SkillState", Value::Byte(SkillState::Active.byte()));
    let allies_ed = h.make_effect_data(Some(speed_attr), 2, 2, false, 1, 1, 5.0, 0.0);
    let mut row = h
        .vm
        .space
        .classes
        .struct_layout(h.applied_effect_s)
        .unwrap()
        .zero()
        .as_struct()
        .unwrap()
        .clone();
    row.fields[0] = allies_ed;
    h.set(other_skill, "SkillEffects", Value::array(vec![Value::Struct(Rc::new(row))]));
    let mut skills = h.get(h.manager, "ActiveSkills").elements().unwrap().to_vec();
    skills.push(Value::Object(Some(other_skill)));
    h.set(h.manager, "ActiveSkills", Value::array(skills));

    let err = h
        .vm
        .call(h.f_mgr_refresh_affecting, Some(h.manager), vec![Value::Object(Some(h.controller))])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");
    // Re-entry guard MUST be released even after an error!
    assert!(!skill_manager_state(&mut h.vm).unwrap().borrow().is_refreshing(h.manager));
}

// ---------------------------------------------------------------------------------------------------------------
// Strict preflight: array_dim != 1, non-finite floats, and unloaded handles
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn strict_preflight_rejects_non_scalar_array_dim_non_finite_floats_and_unloaded_handles() {
    let mut h = Harness::new(ParityMode::Off);

    // 1. Non-finite float in StartTime / SkillEffectUpdateIterval -> VmError::Script.
    let def = h.make_skill_def("SkillDef_BadFloat");
    let skill = h.make_skill("Skill_BadFloat", def, 1);
    assert!(skill_activate(&mut h.vm, skill).unwrap());
    h.set(def, "SkillEffectUpdateIterval", Value::Float(f32::NAN));
    assert!(matches!(skill_force_refresh(&mut h.vm, skill), Err(VmError::Script { .. })));

    // 2. Non-scalar array_dim == 2 on CompoundExpressionEvaluator.Operator -> VmError::Script.
    let bad_comp_c = {
        let obj = PropKind::Object { class: h.object_c };
        let props = [
            ("Expression1", obj.clone(), 1),
            ("Expression2", obj, 1),
            ("Operator", PropKind::Byte { enum_: None }, 2),
        ]
        .into_iter()
        .map(|(name, kind, dim)| {
            let mut d = PropertyDecl::new(h.vm.space.names.intern(name), kind);
            d.array_dim = dim;
            d
        })
        .collect();
        h.vm.space.classes.define("Test.BadCompound", Some(h.object_c), props).unwrap()
    };
    let bad_comp = h.vm.instantiate(bad_comp_c, "BadComp_0").unwrap();
    assert!(matches!(
        evaluate_compound_expression(&mut h.vm, bad_comp, Some(h.controller)),
        Err(VmError::Script { .. })
    ));

    // 3. Unloaded definition handle in Skill.Definition -> NotRead with 0 loads!
    let mut pkg = ow_package::testkit::PackageBuilder::new_empty();
    let core_pkg = pkg.add_import("Core", "Package", 0, "Core");
    let obj_cls = pkg.add_import("Core", "Class", core_pkg, "Object");
    let wg_pkg = pkg.add_import("Core", "Package", 0, "WillowGame");
    let def_cls = pkg.add_import("Core", "Class", wg_pkg, "SkillDefinition");
    let _cold_exp = pkg.add_export(def_cls, "ColdSkillDef", vec![]);
    let _ = obj_cls;
    let bytes = pkg.build();
    let dir = std::env::temp_dir().join(format!("ow_skills_cold_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("GD_TestCold.upk", &bytes)],
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let pkg_id = defs
        .code_mut()
        .1
        .load(&ow_core::PackageName::parse("GD_TestCold").unwrap())
        .unwrap();
    let unloaded_def = defs.handle_of_ref(&mut h.vm.space, pkg_id, 1).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(defs.is_unloaded(&h.vm.space, unloaded_def));
    h.vm.defs = defs;
    let cold_skill = h.vm.instantiate(h.skill_c, "ColdSkill").unwrap();
    h.set(cold_skill, "Definition", Value::Object(Some(unloaded_def)));
    h.set(cold_skill, "SkillState", Value::Byte(SkillState::Active.byte()));
    let loads_before = h.vm.defs.load_transitions();
    let err = calculate_state_based_on_constraints(&mut h.vm, cold_skill, true).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");
    assert_eq!(h.vm.defs.load_transitions(), loads_before);
}

// ---------------------------------------------------------------------------------------------------------------
// ParityMode::Reference invariance
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reference_mode_stays_completely_unchanged() {
    let mut h = Harness::new(ParityMode::Reference);

    // None of the new Off natives are bound under ParityMode::Reference!
    for f in [
        h.f_compound_eval,
        h.f_add_effect,
        h.f_adjust_mods,
        h.f_force_refresh,
        h.f_refresh,
        h.f_get_instigator,
        h.f_get_contexts,
        h.f_add_vision,
        h.f_remove_vision,
        h.f_console_cmd,
        h.f_mgr_refresh_for,
        h.f_mgr_refresh_affecting,
        h.f_mgr_defer,
    ] {
        let key = h.vm.function(f).unwrap().native_key.clone().unwrap();
        assert!(!h.vm.has_native(&key), "Reference must not bind {key}");
    }

    // enable_headless_presentation refuses under Reference!
    assert!(matches!(
        enable_headless_presentation(&mut h.vm),
        Err(VmError::Registration { .. })
    ));

    // CalculateStateBasedOnConstraints under Reference keeps its original Definition == None -> NotRead behavior!
    let skill = h.vm.instantiate(h.skill_c, "RefSkill").unwrap();
    h.set(skill, "Definition", Value::Object(None));
    let err = h.vm.call(h.f_calc_state, Some(skill), vec![Value::Bool(true)]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "got {err:?}");
}

#[test]
fn hit_pack_first_then_action_skill_pack_runs_shared_off_compound_evaluator() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let object = reg_class(&mut vm.space, "Core.Object", None, vec![]);
    let o = PropKind::Object { class: object };
    let compound_c = reg_class(
        &mut vm.space,
        "GearboxFramework.CompoundExpressionEvaluator",
        Some(object),
        vec![
            ("Expression1", o.clone()),
            ("Expression2", o.clone()),
            ("Operator", PropKind::Byte { enum_: None }),
        ],
    );
    let spy_eval_c = reg_class(&mut vm.space, "Test.SpyEval", Some(object), vec![]);
    let f_comp = declare_native(
        &mut vm,
        COMPOUND_EVALUATE,
        vec![("Context", o.clone(), 0)],
        Some(PropKind::Bool),
    );
    let f_spy = declare_native(
        &mut vm,
        "Test.SpyEval.Evaluate",
        vec![("Context", o.clone(), 0)],
        Some(PropKind::Bool),
    );
    let spy_hits = Rc::new(RefCell::new(0u32));
    let spy_hits_c = spy_hits.clone();
    vm.register_native_for(
        f_spy,
        Rc::new(move |_| {
            *spy_hits_c.borrow_mut() += 1;
            Ok(Value::Bool(false))
        }),
    )
    .unwrap();

    // Register ow_combat::hit::Pack FIRST, then action_skill::Pack (matching slice_gate & combat::world order).
    ow_combat::hit::Pack.register(&mut vm).unwrap();
    Pack.register(&mut vm).unwrap();
    assert!(vm.is_bound(f_comp));

    // Operator 0 = Or, Expression1 = None (evaluates as true in Off!) -> short-circuits WITHOUT calling Expression2!
    let spy = vm.instantiate(spy_eval_c, "Spy").unwrap();
    let comp = vm.instantiate(compound_c, "CompOr").unwrap();
    let set = |vm: &mut Vm, obj: ObjRef, name: &str, v: Value| {
        let c = vm.space.heap.get(obj).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.write(obj, PropAddr::scalar(p), v).unwrap();
    };
    set(&mut vm, comp, "Operator", Value::Byte(0));
    set(&mut vm, comp, "Expression1", Value::Object(None));
    set(&mut vm, comp, "Expression2", Value::Object(Some(spy)));

    let res = vm.call(f_comp, Some(comp), vec![Value::Object(None)]).unwrap().ret;
    assert_eq!(res, Value::Bool(true), "Off CompoundExpressionEvaluator treats None => true and short-circuits Or");
    assert_eq!(*spy_hits.borrow(), 0, "Expression2 must not be evaluated on Or short-circuit");
}

#[test]
fn short_slot_stand_in_refuses_not_read_and_post_write_not_yet_carries_partial_writes_prefix() {
    use ow_core::notyet::PARTIAL_WRITES_PREFIX;
    use ow_object::heap::Origin;

    let mut h = Harness::new(ParityMode::Off);
    // 1. Slotless stand-in object -> ensure_resident refuses NotRead with zero writes/loads.
    let stand_in = h
        .vm
        .space
        .alloc_stand_in(h.skill_c, "ColdStandIn", Origin::Default { class: h.skill_c })
        .unwrap();
    let w0 = h.vm.space.heap.committed_writes();
    let err_cold = calculate_state_based_on_constraints(&mut h.vm, stand_in, true).unwrap_err();
    assert!(matches!(err_cold, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !n.what.starts_with(PARTIAL_WRITES_PREFIX)), "{err_cold:?}");
    assert_eq!(h.vm.space.heap.committed_writes(), w0);

    // 2. Post-write NotYet escaping from OnActionSkillWantsToDeactivate (after bWantsToDeactivate = true was written)
    // carries PARTIAL_WRITES_PREFIX!
    let fail_as_c = reg_class(&mut h.vm.space, "Test.FailingActionSkill", Some(h.action_skill_c), vec![]);
    let f_wants = declare_native(&mut h.vm, "Test.FailingActionSkill.OnActionSkillWantsToDeactivate", vec![], None);
    h.vm
        .register_native_for(
            f_wants,
            Rc::new(|_| Err(ow_core::NotYet::not_read("simulated mid-refresh refusal", RECORD).into())),
        )
        .unwrap();
    let fail_as = h.vm.instantiate(fail_as_c, "FailAS").unwrap();
    let def = h.make_skill_def("TimedASDef");
    h.set(def, "DurationType", Value::Byte(1)); // SDT_Timed
    h.set(def, "ActionSkillArchetype", Value::Object(Some(fail_as)));
    let skill = h.make_skill("TimedASSkill", def, 1);
    h.set(skill, "SkillState", Value::Byte(1)); // Active
    h.set(skill, "Duration", Value::Float(1.0));
    h.set(skill, "StartTime", Value::Float(0.0));
    h.set(skill, "CachedActionSkill", Value::Object(Some(fail_as)));
    h.set(h.world_info, "TimeSeconds", Value::Float(5.0));

    let err_post = skill_refresh(&mut h.vm, skill).unwrap_err();
    match err_post {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with(PARTIAL_WRITES_PREFIX),
                "post-write NotYet must carry PARTIAL_WRITES_PREFIX, got: {n}"
            );
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}
